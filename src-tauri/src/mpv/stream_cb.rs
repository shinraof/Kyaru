//! Custom read-only `kyaru-torrent://` protocol for `libmpv` via
//! `mpv_stream_cb_add_ro`, backed directly by `librqbit::FileStream` and
//! cancellable via `tokio_util::sync::CancellationToken`.

use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::io::SeekFrom;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeek, AsyncSeekExt};
use tokio::runtime::Handle as TokioHandle;
use tokio_util::sync::CancellationToken;

use crate::mpv::ffi::{mpv_stream_cb_info, MPV_ERROR_GENERIC, MPV_ERROR_SUCCESS};
use crate::torrent::TorrentController;

const STREAM_OPEN_TIMEOUT: Duration = Duration::from_secs(30);
const STREAM_READ_TIMEOUT: Duration = Duration::from_secs(90);

/// Parses `kyaru-torrent://<info_hash>/<file_index>` into `(info_hash, file_index)`.
pub fn parse_torrent_uri(uri: &str) -> Option<(String, usize)> {
    let rest = uri.strip_prefix("kyaru-torrent://")?;
    let (hash, idx_str) = rest.split_once('/')?;
    let hash_clean = hash.trim().to_ascii_lowercase();
    if hash_clean.is_empty()
        || !hash_clean.bytes().all(|b| b.is_ascii_hexdigit())
        || hash_clean.len() < 8
    {
        return None;
    }
    let idx = idx_str.split(['?', '#']).next()?.parse::<usize>().ok()?;
    Some((hash_clean, idx))
}

/// Shared context passed as `user_data` to `mpv_stream_cb_add_ro`.
/// Tracks active `CancellationToken`s so shutdown immediately unblocks reads.
pub struct TorrentStreamRegistry {
    runtime: TokioHandle,
    torrents: TorrentController,
    active_tokens: Mutex<HashSet<usize>>,
    tokens_by_id: Mutex<Vec<(usize, CancellationToken)>>,
    next_id: std::sync::atomic::AtomicUsize,
}

impl TorrentStreamRegistry {
    pub fn new(runtime: TokioHandle, torrents: TorrentController) -> Arc<Self> {
        Arc::new(Self {
            runtime,
            torrents,
            active_tokens: Mutex::new(HashSet::new()),
            tokens_by_id: Mutex::new(Vec::new()),
            next_id: std::sync::atomic::AtomicUsize::new(1),
        })
    }

    fn register_token(&self, token: CancellationToken) -> usize {
        let id = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut set) = self.active_tokens.lock() {
            set.insert(id);
        }
        if let Ok(mut vec) = self.tokens_by_id.lock() {
            vec.push((id, token));
        }
        id
    }

    fn unregister_token(&self, id: usize) {
        if let Ok(mut set) = self.active_tokens.lock() {
            set.remove(&id);
        }
        if let Ok(mut vec) = self.tokens_by_id.lock() {
            vec.retain(|(tid, _)| *tid != id);
        }
    }

    /// Cancels every currently open `kyaru-torrent://` stream so pending piece
    /// reads unblock immediately before `mpv_terminate_destroy`.
    pub fn cancel_all(&self) {
        if let Ok(vec) = self.tokens_by_id.lock() {
            for (_, tok) in vec.iter() {
                tok.cancel();
            }
        }
    }
}

/// Boxed per-stream state implementing `read`, `seek`, `size`, `cancel`.
pub struct StreamHandle<S> {
    runtime: TokioHandle,
    stream: S,
    size: u64,
    cancel: CancellationToken,
    registry: Option<Arc<TorrentStreamRegistry>>,
    token_id: usize,
}

impl<S> StreamHandle<S>
where
    S: AsyncRead + AsyncSeek + Unpin + Send + 'static,
{
    pub fn new(runtime: TokioHandle, stream: S, size: u64, cancel: CancellationToken) -> Self {
        Self {
            runtime,
            stream,
            size,
            cancel,
            registry: None,
            token_id: 0,
        }
    }

    pub fn read_into(&mut self, buf: &mut [u8]) -> i64 {
        if self.cancel.is_cancelled() {
            return -1;
        }
        let cancel = self.cancel.clone();
        let fut = async {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "stream cancelled",
                )),
                res = tokio::time::timeout(STREAM_READ_TIMEOUT, self.stream.read(buf)) => {
                    match res {
                        Ok(inner) => inner,
                        Err(_) => Err(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "timed out waiting for torrent pieces",
                        )),
                    }
                }
            }
        };
        match self.runtime.block_on(fut) {
            Ok(n) => n as i64,
            Err(_) => -1,
        }
    }

    pub fn seek_to(&mut self, offset: i64) -> i64 {
        if self.cancel.is_cancelled() || offset < 0 {
            return MPV_ERROR_GENERIC as i64;
        }
        let target = offset as u64;
        if target > self.size {
            return MPV_ERROR_GENERIC as i64;
        }
        let cancel = self.cancel.clone();
        let fut = async {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "stream cancelled",
                )),
                res = self.stream.seek(SeekFrom::Start(target)) => res,
            }
        };
        match self.runtime.block_on(fut) {
            Ok(pos) => pos as i64,
            Err(_) => MPV_ERROR_GENERIC as i64,
        }
    }

    pub fn size(&self) -> i64 {
        self.size as i64
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

impl<S> Drop for StreamHandle<S> {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(reg) = self.registry.take() {
            reg.unregister_token(self.token_id);
        }
    }
}

type ConcreteStream = StreamHandle<Box<dyn crate::torrent::AsyncReadSeek>>;

/// # Safety
///
/// Called by `libmpv` via `mpv_stream_cb_add_ro`. `user_data` must be the live
/// `Arc<TorrentStreamRegistry>` pointer registered with `mpv`, `uri` must be a
/// valid NUL-terminated C string, and `info` must be a valid writable pointer
/// to `mpv_stream_cb_info`.
pub unsafe extern "C" fn open_ro_cb(
    user_data: *mut c_void,
    uri: *mut c_char,
    info: *mut mpv_stream_cb_info,
) -> c_int {
    if user_data.is_null() || uri.is_null() || info.is_null() {
        return MPV_ERROR_GENERIC;
    }
    let registry = Arc::from_raw(user_data as *const TorrentStreamRegistry);
    // Keep the caller's Arc alive across calls.
    let reg_clone = Arc::clone(&registry);
    std::mem::forget(registry);

    let uri_str = match CStr::from_ptr(uri).to_str() {
        Ok(s) => s,
        Err(_) => return MPV_ERROR_GENERIC,
    };
    let Some((info_hash, file_index)) = parse_torrent_uri(uri_str) else {
        return MPV_ERROR_GENERIC;
    };

    let open_res = reg_clone.runtime.block_on(async {
        tokio::time::timeout(
            STREAM_OPEN_TIMEOUT,
            reg_clone.torrents.open_file_stream(&info_hash, file_index),
        )
        .await
    });
    let Ok(Ok((stream, size))) = open_res else {
        return MPV_ERROR_GENERIC;
    };

    let cancel = CancellationToken::new();
    let token_id = reg_clone.register_token(cancel.clone());
    let mut handle = Box::new(StreamHandle::new(
        reg_clone.runtime.clone(),
        stream,
        size,
        cancel,
    ));
    handle.registry = Some(reg_clone);
    handle.token_id = token_id;

    let info_ref = &mut *info;
    info_ref.cookie = Box::into_raw(handle) as *mut c_void;
    info_ref.read_fn = Some(read_cb);
    info_ref.seek_fn = Some(seek_cb);
    info_ref.size_fn = Some(size_cb);
    info_ref.cancel_fn = Some(cancel_cb);
    info_ref.close_fn = Some(close_cb);
    MPV_ERROR_SUCCESS
}

unsafe extern "C" fn read_cb(cookie: *mut c_void, buf: *mut c_char, nbytes: u64) -> i64 {
    if cookie.is_null() || buf.is_null() {
        return -1;
    }
    let handle = &mut *(cookie as *mut ConcreteStream);
    let slice = std::slice::from_raw_parts_mut(buf as *mut u8, nbytes as usize);
    handle.read_into(slice)
}

unsafe extern "C" fn seek_cb(cookie: *mut c_void, offset: i64) -> i64 {
    if cookie.is_null() {
        return MPV_ERROR_GENERIC as i64;
    }
    let handle = &mut *(cookie as *mut ConcreteStream);
    handle.seek_to(offset)
}

unsafe extern "C" fn size_cb(cookie: *mut c_void) -> i64 {
    if cookie.is_null() {
        return MPV_ERROR_GENERIC as i64;
    }
    let handle = &*(cookie as *const ConcreteStream);
    handle.size()
}

unsafe extern "C" fn cancel_cb(cookie: *mut c_void) {
    if cookie.is_null() {
        return;
    }
    let handle = &*(cookie as *const ConcreteStream);
    handle.cancel();
}

unsafe extern "C" fn close_cb(cookie: *mut c_void) {
    if cookie.is_null() {
        return;
    }
    drop(Box::from_raw(cookie as *mut ConcreteStream));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn parses_valid_and_invalid_torrent_uris() {
        assert_eq!(
            parse_torrent_uri("kyaru-torrent://0123456789ABCDEF0123456789abcdef01234567/3"),
            Some(("0123456789abcdef0123456789abcdef01234567".into(), 3))
        );
        assert_eq!(parse_torrent_uri("kyaru-torrent://not-hex/0"), None);
        assert_eq!(parse_torrent_uri("https://example.com/0"), None);
        assert_eq!(parse_torrent_uri("kyaru-torrent://abcdef1234/no"), None);
    }

    #[test]
    fn stream_handle_supports_read_seek_size_and_cancel() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let data = b"0123456789abcdef".to_vec();
        let cancel = CancellationToken::new();
        let mut h = StreamHandle::new(rt.handle().clone(), Cursor::new(data.clone()), data.len() as u64, cancel);

        assert_eq!(h.size(), 16);
        let mut buf = [0u8; 4];
        assert_eq!(h.read_into(&mut buf), 4);
        assert_eq!(&buf, b"0123");

        assert_eq!(h.seek_to(10), 10);
        assert_eq!(h.read_into(&mut buf), 4);
        assert_eq!(&buf, b"abcd");

        assert!(h.seek_to(-1) < 0);
        assert!(h.seek_to(999) < 0);

        h.cancel();
        assert_eq!(h.read_into(&mut buf), -1);
        assert!(h.seek_to(0) < 0);
    }
}
