//! Custom read-only `kyaru-torrent://` protocol for `libmpv` via
//! `mpv_stream_cb_add_ro`, backed directly by `librqbit::FileStream` and
//! cancellable via `tokio_util::sync::CancellationToken`.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::io::SeekFrom;
use std::sync::atomic::{AtomicUsize, Ordering};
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
/// Tracks active shutdown `CancellationToken`s so unmount/shutdown immediately
/// unblocks pending piece reads.
pub struct TorrentStreamRegistry {
    runtime: TokioHandle,
    torrents: TorrentController,
    tokens_by_id: Mutex<Vec<(usize, CancellationToken)>>,
    next_id: AtomicUsize,
}

impl TorrentStreamRegistry {
    pub fn new(runtime: TokioHandle, torrents: TorrentController) -> Arc<Self> {
        Arc::new(Self {
            runtime,
            torrents,
            tokens_by_id: Mutex::new(Vec::new()),
            next_id: AtomicUsize::new(1),
        })
    }

    fn register_token(&self, token: CancellationToken) -> usize {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut vec) = self.tokens_by_id.lock() {
            vec.push((id, token));
        }
        id
    }

    fn unregister_token(&self, id: usize) {
        if let Ok(mut vec) = self.tokens_by_id.lock() {
            vec.retain(|(tid, _)| *tid != id);
        }
    }

    /// Permanently cancels every currently open `kyaru-torrent://` stream so
    /// pending piece reads unblock immediately before `mpv_terminate_destroy`.
    pub fn cancel_all(&self) {
        if let Ok(vec) = self.tokens_by_id.lock() {
            for (_, tok) in vec.iter() {
                tok.cancel();
            }
        }
    }
}

/// Boxed per-stream state implementing `read`, `seek`, `size`, `cancel`.
///
/// All runtime operations take `&self` using interior mutability (`stream` is
/// guarded by a dedicated `Mutex` only ever locked by `read_into`/`seek_to`,
/// never by `cancel`), avoiding `&mut`/`&` aliasing UB when `libmpv` calls
/// `cancel_fn` asynchronously from another thread during a blocked read.
pub struct StreamHandle<S> {
    runtime: TokioHandle,
    stream: Mutex<S>,
    size: u64,
    /// Permanent shutdown token (cancelled on unmount/shutdown/drop).
    shutdown_cancel: CancellationToken,
    /// Transient operation token (cancelled by `cancel_cb` to abort an
    /// in-flight read during seek, and reset on the subsequent `seek_to`).
    op_cancel: Mutex<CancellationToken>,
    registry: Option<Arc<TorrentStreamRegistry>>,
    token_id: usize,
}

impl<S> StreamHandle<S>
where
    S: AsyncRead + AsyncSeek + Unpin + Send + 'static,
{
    pub fn new(
        runtime: TokioHandle,
        stream: S,
        size: u64,
        shutdown_cancel: CancellationToken,
    ) -> Self {
        Self {
            runtime,
            stream: Mutex::new(stream),
            size,
            shutdown_cancel,
            op_cancel: Mutex::new(CancellationToken::new()),
            registry: None,
            token_id: 0,
        }
    }

    fn current_op_token(&self) -> CancellationToken {
        self.op_cancel
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| {
                let t = CancellationToken::new();
                t.cancel();
                t
            })
    }

    fn reset_op_token(&self) -> CancellationToken {
        let fresh = CancellationToken::new();
        if let Ok(mut g) = self.op_cancel.lock() {
            *g = fresh.clone();
        }
        fresh
    }

    pub fn read_into(&self, buf: &mut [u8]) -> i64 {
        let op_cancel = self.current_op_token();
        if self.shutdown_cancel.is_cancelled() || op_cancel.is_cancelled() {
            return -1;
        }
        let Ok(mut stream) = self.stream.lock() else {
            return -1;
        };
        let shutdown = self.shutdown_cancel.clone();
        let fut = async {
            tokio::select! {
                biased;
                _ = shutdown.cancelled() => Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "stream shut down",
                )),
                _ = op_cancel.cancelled() => Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "stream read cancelled",
                )),
                res = tokio::time::timeout(STREAM_READ_TIMEOUT, stream.read(buf)) => {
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

    pub fn seek_to(&self, offset: i64) -> i64 {
        if self.shutdown_cancel.is_cancelled() || offset < 0 {
            return MPV_ERROR_GENERIC as i64;
        }
        let target = offset as u64;
        if target > self.size {
            return MPV_ERROR_GENERIC as i64;
        }
        // `libmpv` calls `cancel_fn` before `seek_fn` to interrupt an active read;
        // reset the transient op token here so the new seek & subsequent reads succeed.
        let op_cancel = self.reset_op_token();
        let Ok(mut stream) = self.stream.lock() else {
            return MPV_ERROR_GENERIC as i64;
        };
        let shutdown = self.shutdown_cancel.clone();
        let fut = async {
            tokio::select! {
                biased;
                _ = shutdown.cancelled() => Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "stream shut down",
                )),
                _ = op_cancel.cancelled() => Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "stream seek cancelled",
                )),
                res = stream.seek(SeekFrom::Start(target)) => res,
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
}

impl<S> StreamHandle<S> {
    /// Cancels the currently active read/seek operation (safe to call from any thread).
    pub fn cancel(&self) {
        if let Ok(tok) = self.op_cancel.lock() {
            tok.cancel();
        }
    }
}

impl<S> Drop for StreamHandle<S> {
    fn drop(&mut self) {
        self.shutdown_cancel.cancel();
        self.cancel();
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

    let shutdown_cancel = CancellationToken::new();
    let token_id = reg_clone.register_token(shutdown_cancel.clone());
    let mut handle = Box::new(StreamHandle::new(
        reg_clone.runtime.clone(),
        stream,
        size,
        shutdown_cancel,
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
    let handle = &*(cookie as *const ConcreteStream);
    let slice = std::slice::from_raw_parts_mut(buf as *mut u8, nbytes as usize);
    handle.read_into(slice)
}

unsafe extern "C" fn seek_cb(cookie: *mut c_void, offset: i64) -> i64 {
    if cookie.is_null() {
        return MPV_ERROR_GENERIC as i64;
    }
    let handle = &*(cookie as *const ConcreteStream);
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
    fn stream_handle_supports_read_seek_recover_and_permanent_shutdown() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let data = b"0123456789abcdef".to_vec();
        let shutdown = CancellationToken::new();
        let h = StreamHandle::new(
            rt.handle().clone(),
            Cursor::new(data.clone()),
            data.len() as u64,
            shutdown.clone(),
        );

        assert_eq!(h.size(), 16);
        let mut buf = [0u8; 4];
        assert_eq!(h.read_into(&mut buf), 4);
        assert_eq!(&buf, b"0123");

        assert_eq!(h.seek_to(10), 10);
        assert_eq!(h.read_into(&mut buf), 4);
        assert_eq!(&buf, b"abcd");

        assert!(h.seek_to(-1) < 0);
        assert!(h.seek_to(999) < 0);

        // Transient cancel (e.g., libmpv interrupting read before seek) fails reads
        // but recovers cleanly once libmpv calls seek_to.
        h.cancel();
        assert_eq!(h.read_into(&mut buf), -1);
        assert_eq!(h.seek_to(4), 4);
        assert_eq!(h.read_into(&mut buf), 4);
        assert_eq!(&buf, b"4567");

        // Permanent shutdown cancels both reads and seeks forever.
        shutdown.cancel();
        assert_eq!(h.read_into(&mut buf), -1);
        assert!(h.seek_to(0) < 0);
    }
}
