use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use uuid::Uuid;

use super::transport::{
    legacy_flat_key, normalize_etag, normalize_legacy_flat_name, validate_object_key,
    ProgressCallback, RemoteFileMeta, SyncError, SyncFuture, SyncNamespace, SyncTransport,
};

const LOCK_FILENAME: &str = ".kyaru-cas.lock";
const STALE_LOCK_AGE: Duration = Duration::from_secs(30);
const STREAM_CHUNK_BYTES: usize = 256 * 1024;

pub struct LocalFolderTransport {
    root_dir: PathBuf,
    profile_id: String,
    in_proc_lock: Arc<Mutex<()>>,
}

impl LocalFolderTransport {
    pub fn new(root_dir: impl AsRef<Path>, profile_id: impl AsRef<str>) -> Result<Self, SyncError> {
        let root = root_dir.as_ref();
        if root.as_os_str().is_empty() {
            return Err(SyncError::Validation(
                "Sync folder path cannot be empty".into(),
            ));
        }
        let pid = profile_id.as_ref().trim();
        let pid = if pid.is_empty() { "default" } else { pid };
        if pid.len() > 64
            || !pid
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(SyncError::Validation(
                "Sync profile ID must use 1-64 ASCII letters, digits, '-' or '_'".into(),
            ));
        }
        fs::create_dir_all(root).map_err(|e| {
            SyncError::Transport(format!(
                "Failed to access sync folder '{}': {e}",
                root.display()
            ))
        })?;
        Ok(Self {
            root_dir: root.to_path_buf(),
            profile_id: pid.to_string(),
            in_proc_lock: Arc::new(Mutex::new(())),
        })
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn profile_id(&self) -> &str {
        &self.profile_id
    }

    fn profile_dir(&self) -> PathBuf {
        self.root_dir.join(&self.profile_id)
    }

    fn namespace_dir(&self, ns: SyncNamespace) -> PathBuf {
        self.profile_dir().join(ns.as_dir_name())
    }

    fn legacy_candidates(&self, ns: SyncNamespace, key: &str) -> Vec<PathBuf> {
        if ns == SyncNamespace::Media {
            return Vec::new();
        }
        let mut out = Vec::new();
        // Flat under <root>/<profile_id>/<key>
        out.push(self.profile_dir().join(key));
        if let Some(flat) = legacy_flat_key(&self.profile_id, ns, key) {
            // Flat under <root>/<profile_id>/<legacy>
            out.push(self.profile_dir().join(&flat));
            // Pre-refactor flat under <root>/<legacy>
            out.push(self.root_dir.join(&flat));
        }
        out
    }

    fn resolve_read_path(&self, ns: SyncNamespace, key: &str) -> Option<PathBuf> {
        let primary = self.namespace_dir(ns).join(key);
        if primary.is_file() {
            return Some(primary);
        }
        self.legacy_candidates(ns, key)
            .into_iter()
            .find(|cand| cand.is_file())
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

struct LockFileGuard {
    path: PathBuf,
}

impl Drop for LockFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn acquire_dir_lock(dir: &Path) -> Result<LockFileGuard, SyncError> {
    fs::create_dir_all(dir)?;
    let lock_path = dir.join(LOCK_FILENAME);
    let mut attempts = 0usize;
    loop {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
        {
            Ok(mut f) => {
                let _ = writeln!(f, "{}", chrono::Utc::now().timestamp_millis());
                let _ = f.sync_all();
                return Ok(LockFileGuard { path: lock_path });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if let Ok(meta) = fs::metadata(&lock_path) {
                    if let Ok(modified) = meta.modified() {
                        if SystemTime::now()
                            .duration_since(modified)
                            .is_ok_and(|age| age > STALE_LOCK_AGE)
                        {
                            let _ = fs::remove_file(&lock_path);
                            continue;
                        }
                    }
                }
                attempts += 1;
                if attempts >= 40 {
                    return Err(SyncError::LostRace);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                return Err(SyncError::Transport(format!(
                    "Failed to acquire CAS lock in '{}': {e}",
                    dir.display()
                )));
            }
        }
    }
}

impl SyncTransport for LocalFolderTransport {
    fn list_objects<'a>(&'a self, ns: SyncNamespace) -> SyncFuture<'a, Vec<RemoteFileMeta>> {
        Box::pin(async move {
            let ns_dir = self.namespace_dir(ns);
            let profile_dir = self.profile_dir();
            let root_dir = self.root_dir.clone();
            let profile_id = self.profile_id.clone();

            tokio::task::spawn_blocking(move || -> Result<Vec<RemoteFileMeta>, SyncError> {
                let mut by_key: HashMap<String, RemoteFileMeta> = HashMap::new();

                if ns_dir.is_dir() {
                    for entry in fs::read_dir(&ns_dir)? {
                        let entry = entry?;
                        let path = entry.path();
                        if !path.is_file() {
                            continue;
                        }
                        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                            continue;
                        };
                        if name.starts_with('.') {
                            continue;
                        }
                        let size_bytes = entry.metadata()?.len();
                        by_key.insert(
                            name.to_string(),
                            RemoteFileMeta {
                                key: name.to_string(),
                                size_bytes,
                                etag: None,
                            },
                        );
                    }
                }

                // Transparent legacy flat-file discovery for non-Media namespaces.
                if ns != SyncNamespace::Media {
                    for legacy_dir in [&profile_dir, &root_dir] {
                        if !legacy_dir.is_dir() {
                            continue;
                        }
                        for entry in fs::read_dir(legacy_dir)? {
                            let entry = entry?;
                            let path = entry.path();
                            if !path.is_file() {
                                continue;
                            }
                            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                                continue;
                            };
                            if name.starts_with('.') {
                                continue;
                            }
                            let Some(norm_key) = normalize_legacy_flat_name(&profile_id, ns, name)
                            else {
                                continue;
                            };
                            let size_bytes = entry.metadata()?.len();
                            by_key.entry(norm_key.clone()).or_insert(RemoteFileMeta {
                                key: norm_key,
                                size_bytes,
                                etag: None,
                            });
                        }
                    }
                }

                let mut out: Vec<RemoteFileMeta> = by_key.into_values().collect();
                out.sort_by(|a, b| a.key.cmp(&b.key));
                Ok(out)
            })
            .await
            .map_err(|e| SyncError::Transport(format!("List task failed: {e}")))?
        })
    }

    fn get_bytes<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
    ) -> SyncFuture<'a, Option<(Vec<u8>, String)>> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            let resolved = self.resolve_read_path(ns, &key);
            tokio::task::spawn_blocking(move || -> Result<Option<(Vec<u8>, String)>, SyncError> {
                let Some(target) = resolved else {
                    return Ok(None);
                };
                match fs::read(&target) {
                    Ok(bytes) => {
                        let etag = sha256_hex(&bytes);
                        Ok(Some((bytes, etag)))
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                    Err(e) => Err(SyncError::Transport(format!("Read '{key}' failed: {e}"))),
                }
            })
            .await
            .map_err(|e| SyncError::Transport(format!("Read task failed: {e}")))?
        })
    }

    fn put_bytes_cas<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
        bytes: &'a [u8],
        expected_version: Option<&'a str>,
    ) -> SyncFuture<'a, String> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            let expected = expected_version.map(normalize_etag);
            let data = bytes.to_vec();
            let ns_dir = self.namespace_dir(ns);
            let legacy_paths = self.legacy_candidates(ns, &key);
            let _proc_guard = self.in_proc_lock.lock().await;

            tokio::task::spawn_blocking(move || -> Result<String, SyncError> {
                let _dir_lock = acquire_dir_lock(&ns_dir)?;
                let target = ns_dir.join(&key);

                let cur_read = match fs::read(&target) {
                    Ok(b) => Some(b),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        // Support transparent CAS migration when reading from legacy flat layout.
                        let mut found = None;
                        for cand in &legacy_paths {
                            if let Ok(b) = fs::read(cand) {
                                found = Some(b);
                                break;
                            }
                        }
                        found
                    }
                    Err(e) => {
                        return Err(SyncError::Transport(format!(
                            "Failed to inspect '{key}': {e}"
                        )));
                    }
                };

                match (&expected, cur_read) {
                    (None, Some(_)) => return Err(SyncError::LostRace),
                    (None, None) => {}
                    (Some(_), None) => return Err(SyncError::LostRace),
                    (Some(exp), Some(cur_bytes)) => {
                        let cur_etag = sha256_hex(&cur_bytes);
                        if cur_etag != *exp {
                            return Err(SyncError::LostRace);
                        }
                    }
                }

                let new_etag = sha256_hex(&data);
                let tmp_path = ns_dir.join(format!(".tmp-{key}-{}", Uuid::new_v4()));
                {
                    let mut tmp = File::create(&tmp_path)?;
                    tmp.write_all(&data)?;
                    tmp.sync_all()?;
                }
                fs::rename(&tmp_path, &target)?;
                if let Ok(dir_handle) = File::open(&ns_dir) {
                    let _ = dir_handle.sync_all();
                }
                Ok(new_etag)
            })
            .await
            .map_err(|e| SyncError::Transport(format!("CAS write task failed: {e}")))?
        })
    }

    fn delete_object<'a>(&'a self, ns: SyncNamespace, key: &'a str) -> SyncFuture<'a, ()> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            let target = self.namespace_dir(ns).join(&key);
            let legacy_paths = self.legacy_candidates(ns, &key);
            let _proc_guard = self.in_proc_lock.lock().await;
            tokio::task::spawn_blocking(move || -> Result<(), SyncError> {
                match fs::remove_file(&target) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        return Err(SyncError::Transport(format!("Delete '{key}' failed: {e}")));
                    }
                }
                for cand in legacy_paths {
                    let _ = fs::remove_file(cand);
                }
                Ok(())
            })
            .await
            .map_err(|e| SyncError::Transport(format!("Delete task failed: {e}")))?
        })
    }

    fn upload_file<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
        local_path: &'a Path,
        progress_cb: Option<ProgressCallback>,
    ) -> SyncFuture<'a, String> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            let src_path = local_path.to_path_buf();
            let ns_dir = self.namespace_dir(ns);
            let _proc_guard = self.in_proc_lock.lock().await;

            tokio::task::spawn_blocking(move || -> Result<String, SyncError> {
                fs::create_dir_all(&ns_dir)?;
                let mut src = File::open(&src_path).map_err(|e| {
                    SyncError::Transport(format!(
                        "Failed to open '{}' for upload: {e}",
                        src_path.display()
                    ))
                })?;
                let total_bytes = src.metadata()?.len();
                let tmp_path = ns_dir.join(format!(".tmp-up-{key}-{}", Uuid::new_v4()));
                let target = ns_dir.join(&key);

                let copy_res: Result<String, SyncError> = (|| {
                    let mut dst = File::create(&tmp_path)?;
                    let mut hasher = Sha256::new();
                    let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
                    let mut transferred = 0u64;
                    if let Some(ref cb) = progress_cb {
                        cb(0, total_bytes);
                    }
                    loop {
                        let n = src.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        dst.write_all(&buf[..n])?;
                        hasher.update(&buf[..n]);
                        transferred += n as u64;
                        if let Some(ref cb) = progress_cb {
                            cb(transferred, total_bytes);
                        }
                    }
                    dst.sync_all()?;
                    Ok(hex::encode(hasher.finalize()))
                })();

                match copy_res {
                    Ok(sha) => {
                        fs::rename(&tmp_path, &target)?;
                        if let Ok(dir_handle) = File::open(&ns_dir) {
                            let _ = dir_handle.sync_all();
                        }
                        Ok(sha)
                    }
                    Err(e) => {
                        let _ = fs::remove_file(&tmp_path);
                        Err(e)
                    }
                }
            })
            .await
            .map_err(|e| SyncError::Transport(format!("Streaming upload task failed: {e}")))?
        })
    }

    fn download_file<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
        dest_path: &'a Path,
        expected_sha256: Option<&'a str>,
        progress_cb: Option<ProgressCallback>,
    ) -> SyncFuture<'a, u64> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            let src_opt = self.resolve_read_path(ns, &key);
            let dst_path = dest_path.to_path_buf();
            let exp_sha = expected_sha256.map(ToString::to_string);

            tokio::task::spawn_blocking(move || -> Result<u64, SyncError> {
                let Some(src_path) = src_opt else {
                    return Err(SyncError::Transport(format!(
                        "Remote sync object '{key}' not found in '{}'",
                        ns.as_dir_name()
                    )));
                };
                if let Some(parent) = dst_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                let tmp_path = dst_path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(format!(".tmp-dl-{}", Uuid::new_v4().simple()));

                let stream_res: Result<(u64, String), SyncError> = (|| {
                    let mut src = File::open(&src_path)?;
                    let total_bytes = src.metadata()?.len();
                    let mut dst = File::create(&tmp_path)?;
                    let mut hasher = Sha256::new();
                    let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
                    let mut transferred = 0u64;
                    if let Some(ref cb) = progress_cb {
                        cb(0, total_bytes);
                    }
                    loop {
                        let n = src.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        dst.write_all(&buf[..n])?;
                        hasher.update(&buf[..n]);
                        transferred += n as u64;
                        if let Some(ref cb) = progress_cb {
                            cb(transferred, total_bytes);
                        }
                    }
                    dst.sync_all()?;
                    Ok((transferred, hex::encode(hasher.finalize())))
                })();

                match stream_res {
                    Ok((bytes, actual_sha)) => {
                        if let Some(ref exp) = exp_sha {
                            if !actual_sha.eq_ignore_ascii_case(exp) {
                                let _ = fs::remove_file(&tmp_path);
                                return Err(SyncError::CorruptPayload(format!(
                                    "Downloaded '{key}' SHA-256 mismatch: expected {exp}, got {actual_sha}"
                                )));
                            }
                        }
                        fs::rename(&tmp_path, &dst_path)?;
                        Ok(bytes)
                    }
                    Err(e) => {
                        let _ = fs::remove_file(&tmp_path);
                        Err(e)
                    }
                }
            })
            .await
            .map_err(|e| SyncError::Transport(format!("Streaming download task failed: {e}")))?
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn local_folder_transport_enforces_namespaced_cas_list_and_delete() {
        let dir = tempdir().unwrap();
        let transport = LocalFolderTransport::new(dir.path(), "default").unwrap();

        let etag1 = transport
            .put_bytes_cas(SyncNamespace::State, "manifest.json", b"{\"gen\":1}", None)
            .await
            .unwrap();
        assert!(dir
            .path()
            .join("default")
            .join("state")
            .join("manifest.json")
            .is_file());

        // Second create-if-absent must lose race.
        let race_create = transport
            .put_bytes_cas(SyncNamespace::State, "manifest.json", b"{\"gen\":2}", None)
            .await;
        assert!(matches!(race_create, Err(SyncError::LostRace)));

        // Wrong expected etag must lose race.
        let race_wrong = transport
            .put_bytes_cas(
                SyncNamespace::State,
                "manifest.json",
                b"{\"gen\":2}",
                Some("bad-etag"),
            )
            .await;
        assert!(matches!(race_wrong, Err(SyncError::LostRace)));

        // Matching etag succeeds.
        let etag2 = transport
            .put_bytes_cas(
                SyncNamespace::State,
                "manifest.json",
                b"{\"gen\":2}",
                Some(&etag1),
            )
            .await
            .unwrap();
        assert_ne!(etag1, etag2);

        let (bytes, got_etag) = transport
            .get_bytes(SyncNamespace::State, "manifest.json")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(bytes, b"{\"gen\":2}");
        assert_eq!(got_etag, etag2);

        let files = transport.list_objects(SyncNamespace::State).await.unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].key, "manifest.json");

        transport
            .delete_object(SyncNamespace::State, "manifest.json")
            .await
            .unwrap();
        assert!(transport
            .get_bytes(SyncNamespace::State, "manifest.json")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn local_folder_transport_reads_legacy_flat_files_and_migrates_on_cas_write() {
        let dir = tempdir().unwrap();
        // Seed pre-refactor flat layout at <root>/kyaru-manifest-default.json
        fs::write(
            dir.path().join("kyaru-manifest-default.json"),
            b"{\"gen\":1}",
        )
        .unwrap();
        // Also seed <root>/default/kyaru-blob-abc123
        fs::create_dir_all(dir.path().join("default")).unwrap();
        fs::write(dir.path().join("default").join("kyaru-blob-abc123"), b"img").unwrap();

        let transport = LocalFolderTransport::new(dir.path(), "default").unwrap();
        let (bytes, etag1) = transport
            .get_bytes(SyncNamespace::State, "manifest.json")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(bytes, b"{\"gen\":1}");

        let (cover, _) = transport
            .get_bytes(SyncNamespace::Covers, "abc123")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cover, b"img");

        // CAS update writes into namespaced directory cleanly using the legacy etag.
        let etag2 = transport
            .put_bytes_cas(
                SyncNamespace::State,
                "manifest.json",
                b"{\"gen\":2}",
                Some(&etag1),
            )
            .await
            .unwrap();
        assert_ne!(etag1, etag2);
        assert!(dir
            .path()
            .join("default")
            .join("state")
            .join("manifest.json")
            .is_file());
        let (updated, _) = transport
            .get_bytes(SyncNamespace::State, "manifest.json")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(updated, b"{\"gen\":2}");
    }

    #[tokio::test]
    async fn local_folder_streaming_upload_download_verifies_sha256_and_commits_atomically() {
        let sync_dir = tempdir().unwrap();
        let work_dir = tempdir().unwrap();
        let transport = LocalFolderTransport::new(sync_dir.path(), "default").unwrap();

        // Create >256 KiB payload so multiple chunks are streamed.
        let payload: Vec<u8> = (0..(STREAM_CHUNK_BYTES * 2 + 12345))
            .map(|i| (i % 251) as u8)
            .collect();
        let expected_sha = sha256_hex(&payload);
        let src_path = work_dir.path().join("novel.epub");
        fs::write(&src_path, &payload).unwrap();

        let up_seen = Arc::new(AtomicU64::new(0));
        let up_seen_cb = up_seen.clone();
        let up_sha = transport
            .upload_file(
                SyncNamespace::Media,
                &format!("{expected_sha}.epub"),
                &src_path,
                Some(Arc::new(move |done, _total| {
                    up_seen_cb.store(done, Ordering::SeqCst);
                })),
            )
            .await
            .unwrap();
        assert_eq!(up_sha, expected_sha);
        assert_eq!(up_seen.load(Ordering::SeqCst), payload.len() as u64);

        // Corrupt expected SHA must be rejected and leave no destination or temp file behind.
        let bad_dst = work_dir.path().join("bad.epub");
        let err = transport
            .download_file(
                SyncNamespace::Media,
                &format!("{expected_sha}.epub"),
                &bad_dst,
                Some("0000000000000000000000000000000000000000000000000000000000000000"),
                None,
            )
            .await;
        assert!(matches!(err, Err(SyncError::CorruptPayload(_))));
        assert!(!bad_dst.exists());
        let leftover_tmps: Vec<_> = fs::read_dir(work_dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(".tmp-dl-"))
            .collect();
        assert!(leftover_tmps.is_empty());

        // Valid SHA streams and atomically commits destination file.
        let good_dst = work_dir.path().join("good.epub");
        let dl_seen = Arc::new(AtomicU64::new(0));
        let dl_seen_cb = dl_seen.clone();
        let bytes = transport
            .download_file(
                SyncNamespace::Media,
                &format!("{expected_sha}.epub"),
                &good_dst,
                Some(&expected_sha),
                Some(Arc::new(move |done, _total| {
                    dl_seen_cb.store(done, Ordering::SeqCst);
                })),
            )
            .await
            .unwrap();
        assert_eq!(bytes, payload.len() as u64);
        assert_eq!(dl_seen.load(Ordering::SeqCst), payload.len() as u64);
        assert_eq!(fs::read(&good_dst).unwrap(), payload);
    }
}
