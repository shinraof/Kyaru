use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use uuid::Uuid;

use super::transport::{
    normalize_etag, validate_list_prefix, validate_object_key, RemoteFileMeta, SyncError,
    SyncFuture, SyncTransport,
};

const LOCK_FILENAME: &str = ".kyaru-cas.lock";
const STALE_LOCK_AGE: Duration = Duration::from_secs(30);

pub struct LocalFolderTransport {
    root_dir: PathBuf,
    in_proc_lock: Arc<Mutex<()>>,
}

impl LocalFolderTransport {
    pub fn new(root_dir: impl AsRef<Path>) -> Result<Self, SyncError> {
        let root = root_dir.as_ref();
        if root.as_os_str().is_empty() {
            return Err(SyncError::Validation(
                "Sync folder path cannot be empty".into(),
            ));
        }
        fs::create_dir_all(root).map_err(|e| {
            SyncError::Transport(format!("Failed to access sync folder '{}': {e}", root.display()))
        })?;
        Ok(Self {
            root_dir: root.to_path_buf(),
            in_proc_lock: Arc::new(Mutex::new(())),
        })
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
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

fn acquire_dir_lock(root_dir: &Path) -> Result<LockFileGuard, SyncError> {
    let lock_path = root_dir.join(LOCK_FILENAME);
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
                    root_dir.display()
                )));
            }
        }
    }
}

impl SyncTransport for LocalFolderTransport {
    fn list_files<'a>(&'a self, prefix: &'a str) -> SyncFuture<'a, Vec<RemoteFileMeta>> {
        Box::pin(async move {
            let prefix = validate_list_prefix(prefix)?.to_string();
            let root = self.root_dir.clone();
            tokio::task::spawn_blocking(move || -> Result<Vec<RemoteFileMeta>, SyncError> {
                let mut out = Vec::new();
                for entry in fs::read_dir(&root)? {
                    let entry = entry?;
                    let path = entry.path();
                    if !path.is_file() {
                        continue;
                    }
                    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if name.starts_with('.') || !name.starts_with(&prefix) {
                        continue;
                    }
                    let size_bytes = entry.metadata()?.len();
                    out.push(RemoteFileMeta {
                        key: name.to_string(),
                        size_bytes,
                        etag: None,
                    });
                }
                out.sort_by(|a, b| a.key.cmp(&b.key));
                Ok(out)
            })
            .await
            .map_err(|e| SyncError::Transport(format!("List task failed: {e}")))?
        })
    }

    fn get_bytes<'a>(&'a self, key: &'a str) -> SyncFuture<'a, Option<(Vec<u8>, String)>> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            let target = self.root_dir.join(&key);
            tokio::task::spawn_blocking(move || -> Result<Option<(Vec<u8>, String)>, SyncError> {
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
        key: &'a str,
        bytes: &'a [u8],
        expected_etag: Option<&'a str>,
    ) -> SyncFuture<'a, String> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            let expected = expected_etag.map(normalize_etag);
            let data = bytes.to_vec();
            let root = self.root_dir.clone();
            let _proc_guard = self.in_proc_lock.lock().await;

            tokio::task::spawn_blocking(move || -> Result<String, SyncError> {
                let _dir_lock = acquire_dir_lock(&root)?;
                let target = root.join(&key);

                match (&expected, fs::read(&target)) {
                    (None, Ok(_)) => return Err(SyncError::LostRace),
                    (None, Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
                    (None, Err(e)) => {
                        return Err(SyncError::Transport(format!(
                            "Failed to inspect '{key}': {e}"
                        )));
                    }
                    (Some(_), Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                        return Err(SyncError::LostRace);
                    }
                    (Some(_), Err(e)) => {
                        return Err(SyncError::Transport(format!(
                            "Failed to read '{key}' for CAS: {e}"
                        )));
                    }
                    (Some(exp), Ok(cur_bytes)) => {
                        let cur_etag = sha256_hex(&cur_bytes);
                        if cur_etag != *exp {
                            return Err(SyncError::LostRace);
                        }
                    }
                }

                let new_etag = sha256_hex(&data);
                let tmp_path = root.join(format!(".tmp-{key}-{}", Uuid::new_v4()));
                {
                    let mut tmp = File::create(&tmp_path)?;
                    tmp.write_all(&data)?;
                    tmp.sync_all()?;
                }
                fs::rename(&tmp_path, &target)?;
                if let Ok(dir_handle) = File::open(&root) {
                    let _ = dir_handle.sync_all();
                }
                Ok(new_etag)
            })
            .await
            .map_err(|e| SyncError::Transport(format!("CAS write task failed: {e}")))?
        })
    }

    fn delete_file<'a>(&'a self, key: &'a str) -> SyncFuture<'a, ()> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            let target = self.root_dir.join(&key);
            let _proc_guard = self.in_proc_lock.lock().await;
            tokio::task::spawn_blocking(move || -> Result<(), SyncError> {
                match fs::remove_file(&target) {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(SyncError::Transport(format!("Delete '{key}' failed: {e}"))),
                }
            })
            .await
            .map_err(|e| SyncError::Transport(format!("Delete task failed: {e}")))?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn local_folder_transport_enforces_cas_create_update_list_and_delete() {
        let dir = tempdir().unwrap();
        let transport = LocalFolderTransport::new(dir.path()).unwrap();

        let etag1 = transport
            .put_bytes_cas("kyaru-manifest-default.json", b"{\"gen\":1}", None)
            .await
            .unwrap();
        // Second create-if-absent must lose race.
        let race_create = transport
            .put_bytes_cas("kyaru-manifest-default.json", b"{\"gen\":2}", None)
            .await;
        assert!(matches!(race_create, Err(SyncError::LostRace)));

        // Wrong expected etag must lose race.
        let race_wrong = transport
            .put_bytes_cas("kyaru-manifest-default.json", b"{\"gen\":2}", Some("bad-etag"))
            .await;
        assert!(matches!(race_wrong, Err(SyncError::LostRace)));

        // Matching etag succeeds.
        let etag2 = transport
            .put_bytes_cas("kyaru-manifest-default.json", b"{\"gen\":2}", Some(&etag1))
            .await
            .unwrap();
        assert_ne!(etag1, etag2);

        let (bytes, got_etag) = transport
            .get_bytes("kyaru-manifest-default.json")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(bytes, b"{\"gen\":2}");
        assert_eq!(got_etag, etag2);

        let files = transport.list_files("kyaru-manifest-").await.unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].key, "kyaru-manifest-default.json");

        transport
            .delete_file("kyaru-manifest-default.json")
            .await
            .unwrap();
        assert!(transport
            .get_bytes("kyaru-manifest-default.json")
            .await
            .unwrap()
            .is_none());
    }
}
