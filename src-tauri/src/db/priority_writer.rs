use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use rusqlite::{Connection, OpenFlags};
use tokio::sync::{oneshot, Semaphore};
use uuid::Uuid;

use super::error::DbError;
use super::schema::{
    ensure_performance_indexes, initialize_or_migrate, inspect_user_version_readonly,
    CURRENT_SCHEMA_VERSION,
};

const HIGH_LANE_CAP: usize = 1024;
const NORMAL_LANE_CAP: usize = 1024;
const LOW_LANE_CAP: usize = 4096;
const READER_POOL_SIZE: usize = 4;
const STMT_CACHE_CAP: usize = 64;
const ANALYTICS_CACHE_MAX_ENTRIES: usize = 32;
const SETTINGS_SYNC_DIRTY: &str = "__sync_dirty";

/// Fairness budgets: guarantee progress for Normal/Low even under continuous High ingress.
const HIGH_BURST_BUDGET: u32 = 8;
const NON_LOW_BURST_BUDGET: u32 = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
enum AnalyticsCacheKey {
    Linguistics {
        work_uid: String,
        min_lookups: i64,
        kanji_sort: String,
        bucket_size: i64,
        section_mask: u8,
    },
    Comprehension {
        work_uid: String,
        familiarity_min_occurrences: i64,
    },
}

enum AnalyticsCacheValue {
    Linguistics(Box<crate::nlp::LinguisticsSnapshot>),
    Comprehension(crate::nlp::ComprehensionSummary),
}

#[derive(Default)]
struct AnalyticsCacheState {
    epoch: u64,
    entries: VecDeque<(AnalyticsCacheKey, AnalyticsCacheValue)>,
}

impl AnalyticsCacheState {
    fn sync_epoch(&mut self, epoch: u64) {
        if self.epoch != epoch {
            self.entries.clear();
            self.epoch = epoch;
        }
    }

    fn get_linguistics(
        &mut self,
        epoch: u64,
        key: &AnalyticsCacheKey,
    ) -> Option<crate::nlp::LinguisticsSnapshot> {
        self.sync_epoch(epoch);
        let pos = self.entries.iter().position(|(k, _)| k == key)?;
        let entry = self.entries.remove(pos)?;
        let snap = match &entry.1 {
            AnalyticsCacheValue::Linguistics(s) => (**s).clone(),
            AnalyticsCacheValue::Comprehension(_) => {
                self.entries.push_back(entry);
                return None;
            }
        };
        self.entries.push_back(entry);
        Some(snap)
    }

    fn put_linguistics(
        &mut self,
        epoch: u64,
        key: AnalyticsCacheKey,
        val: crate::nlp::LinguisticsSnapshot,
    ) {
        self.sync_epoch(epoch);
        if let Some(pos) = self.entries.iter().position(|(k, _)| k == &key) {
            self.entries.remove(pos);
        } else if self.entries.len() >= ANALYTICS_CACHE_MAX_ENTRIES {
            self.entries.pop_front();
        }
        self.entries
            .push_back((key, AnalyticsCacheValue::Linguistics(Box::new(val))));
    }

    fn get_comprehension(
        &mut self,
        epoch: u64,
        key: &AnalyticsCacheKey,
    ) -> Option<crate::nlp::ComprehensionSummary> {
        self.sync_epoch(epoch);
        let pos = self.entries.iter().position(|(k, _)| k == key)?;
        let entry = self.entries.remove(pos)?;
        let summary = match &entry.1 {
            AnalyticsCacheValue::Comprehension(c) => c.clone(),
            AnalyticsCacheValue::Linguistics(_) => {
                self.entries.push_back(entry);
                return None;
            }
        };
        self.entries.push_back(entry);
        Some(summary)
    }

    fn put_comprehension(
        &mut self,
        epoch: u64,
        key: AnalyticsCacheKey,
        val: crate::nlp::ComprehensionSummary,
    ) {
        self.sync_epoch(epoch);
        if let Some(pos) = self.entries.iter().position(|(k, _)| k == &key) {
            self.entries.remove(pos);
        } else if self.entries.len() >= ANALYTICS_CACHE_MAX_ENTRIES {
            self.entries.pop_front();
        }
        self.entries
            .push_back((key, AnalyticsCacheValue::Comprehension(val)));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DbPriority {
    High = 0,
    Normal = 50,
    Low = 100,
}

type WriteJobFn = Box<dyn FnOnce(&mut Connection) + Send + 'static>;

#[derive(Default)]
struct QueueState {
    high: VecDeque<WriteJobFn>,
    normal: VecDeque<WriteJobFn>,
    low: VecDeque<WriteJobFn>,
    closed: bool,
}

impl QueueState {
    fn is_empty(&self) -> bool {
        self.high.is_empty() && self.normal.is_empty() && self.low.is_empty()
    }

    fn push(&mut self, priority: DbPriority, job: WriteJobFn) {
        match priority {
            DbPriority::High => self.high.push_back(job),
            DbPriority::Normal => self.normal.push_back(job),
            DbPriority::Low => self.low.push_back(job),
        }
    }

    fn pop_next(&mut self, high_streak: &mut u32, non_low_streak: &mut u32) -> Option<WriteJobFn> {
        if *non_low_streak >= NON_LOW_BURST_BUDGET {
            if let Some(job) = self.low.pop_front() {
                *high_streak = 0;
                *non_low_streak = 0;
                return Some(job);
            }
        }
        if *high_streak >= HIGH_BURST_BUDGET {
            if let Some(job) = self.normal.pop_front() {
                *high_streak = 0;
                *non_low_streak += 1;
                return Some(job);
            }
        }
        if let Some(job) = self.high.pop_front() {
            *high_streak += 1;
            *non_low_streak += 1;
            return Some(job);
        }
        if let Some(job) = self.normal.pop_front() {
            *high_streak = 0;
            *non_low_streak += 1;
            return Some(job);
        }
        if let Some(job) = self.low.pop_front() {
            *high_streak = 0;
            *non_low_streak = 0;
            return Some(job);
        }
        None
    }
}

struct DbInner {
    path: PathBuf,
    device_id: String,
    sync_dirty: AtomicBool,
    write_generation: AtomicU64,
    analytics_epoch: AtomicU64,
    analytics_cache: Mutex<AnalyticsCacheState>,
    #[cfg(test)]
    analytics_cache_hits: AtomicU64,
    closed: AtomicBool,
    queue: Mutex<QueueState>,
    condvar: Condvar,
    high_sem: Arc<Semaphore>,
    normal_sem: Arc<Semaphore>,
    low_sem: Arc<Semaphore>,
    reader_sem: Arc<Semaphore>,
    readers: Mutex<Vec<Connection>>,
    writer_thread: Mutex<Option<JoinHandle<()>>>,
}

impl DbInner {
    fn lane_semaphore(&self, priority: DbPriority) -> &Arc<Semaphore> {
        match priority {
            DbPriority::High => &self.high_sem,
            DbPriority::Normal => &self.normal_sem,
            DbPriority::Low => &self.low_sem,
        }
    }

    fn checkout_reader(&self) -> Result<Connection, DbError> {
        if self.closed.load(AtomicOrdering::Acquire) {
            return Err(DbError::ChannelClosed);
        }
        if let Ok(mut pool) = self.readers.lock() {
            if let Some(conn) = pool.pop() {
                return Ok(conn);
            }
        }
        let conn = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.execute_batch(
            "PRAGMA query_only = ON;
             PRAGMA busy_timeout = 30000;
             PRAGMA foreign_keys = ON;
             PRAGMA cache_size = -65536;
             PRAGMA temp_store = MEMORY;",
        )?;
        let _ = conn.execute_batch("PRAGMA mmap_size = 268435456;");
        conn.set_prepared_statement_cache_capacity(STMT_CACHE_CAP);
        Ok(conn)
    }

    fn checkin_reader(&self, conn: Connection) {
        if !conn.is_autocommit() {
            let _ = conn.execute_batch("ROLLBACK;");
        }
        if self.closed.load(AtomicOrdering::Acquire) {
            return;
        }
        if let Ok(mut pool) = self.readers.lock() {
            if pool.len() < READER_POOL_SIZE {
                pool.push(conn);
            }
        }
    }

    fn shutdown(&self) {
        self.closed.store(true, AtomicOrdering::Release);
        self.high_sem.close();
        self.normal_sem.close();
        self.low_sem.close();
        self.reader_sem.close();

        if let Ok(mut guard) = self.queue.lock() {
            guard.closed = true;
            self.condvar.notify_all();
        }
        if let Ok(mut thread_guard) = self.writer_thread.lock() {
            if let Some(handle) = thread_guard.take() {
                let _ = handle.join();
            }
        }
        if let Ok(mut pool) = self.readers.lock() {
            pool.clear();
        }
    }
}

impl Drop for DbInner {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn vacuum_backup_conn(conn: &Connection, dest_path: &Path) -> Result<(), DbError> {
    if dest_path.exists() {
        let _ = std::fs::remove_file(dest_path);
    }
    let dest_str = dest_path.to_string_lossy().to_string();
    conn.execute("VACUUM INTO ?1", rusqlite::params![dest_str])?;
    Ok(())
}

pub fn create_pre_cleanup_backup(conn: &Connection, db_path: &Path) {
    let ts = chrono::Utc::now().timestamp_millis();
    let bak_path = db_path.with_file_name(format!("kyaru.pre-cleanup-{ts}.bak"));
    if vacuum_backup_conn(conn, &bak_path).is_ok() {
        if let Some(parent) = db_path.parent() {
            if let Ok(entries) = std::fs::read_dir(parent) {
                let mut backups: Vec<std::path::PathBuf> = entries
                    .filter_map(|e| e.ok().map(|x| x.path()))
                    .filter(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| {
                                n.starts_with("kyaru.pre-cleanup-") && n.ends_with(".bak")
                            })
                    })
                    .collect();
                backups.sort();
                if backups.len() > 3 {
                    let to_remove = backups.len() - 3;
                    for old in backups.into_iter().take(to_remove) {
                        let _ = std::fs::remove_file(old);
                    }
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct DbHandle {
    inner: Arc<DbInner>,
}

impl DbHandle {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let path = path.as_ref().to_path_buf();

        let found_version = inspect_user_version_readonly(&path)?;
        if let Some(v) = found_version {
            if v > CURRENT_SCHEMA_VERSION {
                return Err(DbError::SchemaVersionTooNew {
                    found: v,
                    supported: CURRENT_SCHEMA_VERSION,
                });
            }
        }

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let mut writer_conn = Connection::open(&path)?;
        writer_conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 30000;
             PRAGMA wal_autocheckpoint = 1000;
             PRAGMA journal_size_limit = 67108864;
             PRAGMA cache_size = -65536;
             PRAGMA temp_store = MEMORY;",
        )?;
        let _ = writer_conn.execute_batch("PRAGMA mmap_size = 268435456;");
        writer_conn.set_prepared_statement_cache_capacity(STMT_CACHE_CAP);

        if let Some(v) = found_version {
            if v > 0 && v < CURRENT_SCHEMA_VERSION {
                let backup_name = format!(
                    "{}.v{v}.bak",
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("kyaru.db")
                );
                let backup_path = path.with_file_name(backup_name);
                if !backup_path.exists() {
                    let _ = vacuum_backup_conn(&writer_conn, &backup_path);
                }
            }
        }

        initialize_or_migrate(&mut writer_conn)?;
        let _ = writer_conn.execute_batch("PRAGMA optimize;");
        let device_id = ensure_device_id(&writer_conn)?;
        let initial_dirty = read_persisted_sync_dirty(&writer_conn);

        let inner = Arc::new(DbInner {
            path,
            device_id,
            sync_dirty: AtomicBool::new(initial_dirty),
            write_generation: AtomicU64::new(if initial_dirty { 1 } else { 0 }),
            analytics_epoch: AtomicU64::new(0),
            analytics_cache: Mutex::new(AnalyticsCacheState::default()),
            #[cfg(test)]
            analytics_cache_hits: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            queue: Mutex::new(QueueState::default()),
            condvar: Condvar::new(),
            high_sem: Arc::new(Semaphore::new(HIGH_LANE_CAP)),
            normal_sem: Arc::new(Semaphore::new(NORMAL_LANE_CAP)),
            low_sem: Arc::new(Semaphore::new(LOW_LANE_CAP)),
            reader_sem: Arc::new(Semaphore::new(READER_POOL_SIZE)),
            readers: Mutex::new(Vec::with_capacity(READER_POOL_SIZE)),
            writer_thread: Mutex::new(None),
        });

        let worker_inner = Arc::downgrade(&inner);
        let handle = std::thread::Builder::new()
            .name("kyaru-db-writer".to_string())
            .spawn(move || {
                let mut conn = writer_conn;
                let mut high_streak = 0_u32;
                let mut non_low_streak = 0_u32;

                loop {
                    let next_job = {
                        let Some(arc) = worker_inner.upgrade() else {
                            break;
                        };
                        let mut guard = match arc.queue.lock() {
                            Ok(g) => g,
                            Err(_) => break,
                        };
                        while guard.is_empty() && !guard.closed {
                            guard = match arc.condvar.wait(guard) {
                                Ok(g) => g,
                                Err(_) => return,
                            };
                        }
                        if guard.closed && guard.is_empty() {
                            break;
                        }
                        guard.pop_next(&mut high_streak, &mut non_low_streak)
                    };

                    if let Some(job) = next_job {
                        job(&mut conn);
                    }
                }

                let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            })?;

        if let Ok(mut thread_guard) = inner.writer_thread.lock() {
            *thread_guard = Some(handle);
        }

        Ok(Self { inner })
    }

    pub fn device_id(&self) -> &str {
        &self.inner.device_id
    }

    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    pub fn is_sync_dirty(&self) -> bool {
        self.inner.sync_dirty.load(AtomicOrdering::Acquire)
    }

    pub fn write_generation(&self) -> u64 {
        self.inner.write_generation.load(AtomicOrdering::Acquire)
    }

    pub fn analytics_epoch(&self) -> u64 {
        self.inner.analytics_epoch.load(AtomicOrdering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn analytics_cache_hits(&self) -> u64 {
        self.inner.analytics_cache_hits.load(AtomicOrdering::Acquire)
    }

    pub async fn get_linguistics_snapshot_cached(
        &self,
        req: crate::nlp::LinguisticsQueryRequest,
    ) -> Result<crate::nlp::LinguisticsSnapshot, DbError> {
        let bucket_size = match req.novelty_bucket_chars.unwrap_or(10_000) {
            25_000 => 25_000,
            50_000 => 50_000,
            100_000 => 100_000,
            _ => 10_000,
        };
        let section_mask = (u8::from(req.include_kanji.unwrap_or(true)))
            | (u8::from(req.include_novelty.unwrap_or(true)) << 1)
            | (u8::from(req.include_mining.unwrap_or(true)) << 2)
            | (u8::from(req.include_anki.unwrap_or(true)) << 3)
            | (u8::from(req.include_lookup_density.unwrap_or(true)) << 4);
        let key = AnalyticsCacheKey::Linguistics {
            work_uid: req
                .work_uid
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .to_string(),
            min_lookups: req.min_lookups.unwrap_or(1).max(1),
            kanji_sort: req
                .kanji_sort
                .as_deref()
                .unwrap_or("frequency")
                .to_string(),
            bucket_size,
            section_mask,
        };

        let epoch_before = self.analytics_epoch();
        if let Ok(mut cache) = self.inner.analytics_cache.lock() {
            if let Some(hit) = cache.get_linguistics(epoch_before, &key) {
                #[cfg(test)]
                self.inner
                    .analytics_cache_hits
                    .fetch_add(1, AtomicOrdering::AcqRel);
                return Ok(hit);
            }
        }

        let snap = self
            .read(move |conn| crate::nlp::get_linguistics_snapshot(conn, &req))
            .await?;

        let epoch_after = self.analytics_epoch();
        if epoch_before == epoch_after {
            if let Ok(mut cache) = self.inner.analytics_cache.lock() {
                cache.put_linguistics(epoch_after, key, snap.clone());
            }
        }
        Ok(snap)
    }

    pub async fn get_comprehension_summary_cached(
        &self,
        req: crate::nlp::ComprehensionQueryRequest,
    ) -> Result<crate::nlp::ComprehensionSummary, DbError> {
        let key = AnalyticsCacheKey::Comprehension {
            work_uid: req
                .work_uid
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .to_string(),
            familiarity_min_occurrences: req
                .familiarity_min_occurrences
                .filter(|&n| n > 0)
                .unwrap_or(0),
        };

        let epoch_before = self.analytics_epoch();
        if let Ok(mut cache) = self.inner.analytics_cache.lock() {
            if let Some(hit) = cache.get_comprehension(epoch_before, &key) {
                #[cfg(test)]
                self.inner
                    .analytics_cache_hits
                    .fetch_add(1, AtomicOrdering::AcqRel);
                return Ok(hit);
            }
        }

        let summary = self
            .read(move |conn| crate::nlp::get_comprehension_summary(conn, &req))
            .await?;

        let epoch_after = self.analytics_epoch();
        if epoch_before == epoch_after {
            if let Ok(mut cache) = self.inner.analytics_cache.lock() {
                cache.put_comprehension(epoch_after, key, summary.clone());
            }
        }
        Ok(summary)
    }

    pub fn mark_sync_dirty(&self) {
        self.inner
            .write_generation
            .fetch_add(1, AtomicOrdering::AcqRel);
        self.inner.sync_dirty.store(true, AtomicOrdering::Release);
    }

    pub fn clear_sync_dirty(&self) {
        self.inner.sync_dirty.store(false, AtomicOrdering::Release);
    }

    pub async fn set_sync_dirty_persisted(&self) -> Result<(), DbError> {
        let inner_ref = self.inner.clone();
        self.write_internal(DbPriority::High, move |conn| {
            inner_ref.sync_dirty.store(true, AtomicOrdering::Release);
            set_persisted_sync_dirty(conn, true)?;
            Ok(())
        })
        .await
    }

    pub async fn clear_sync_dirty_if_generation(&self, expected_gen: u64) -> Result<bool, DbError> {
        let inner_ref = self.inner.clone();
        self.write_internal(DbPriority::High, move |conn| {
            if inner_ref.write_generation.load(AtomicOrdering::Acquire) == expected_gen {
                inner_ref.sync_dirty.store(false, AtomicOrdering::Release);
                set_persisted_sync_dirty(conn, false)?;
                Ok(true)
            } else {
                Ok(false)
            }
        })
        .await
    }

    /// Atomically replaces the live database contents from a validated staged SQLite file
    /// while preserving this machine's local `device_id`.
    pub async fn replace_database_from(&self, staged_db_path: &Path) -> Result<(), DbError> {
        let reader_permits = self
            .inner
            .reader_sem
            .clone()
            .acquire_many_owned(READER_POOL_SIZE as u32)
            .await
            .map_err(|_| DbError::ChannelClosed)?;

        let staged_path = staged_db_path.to_path_buf();
        let inner_ref = self.inner.clone();
        let device_id = self.inner.device_id.clone();

        self.write_internal(DbPriority::High, move |conn| {
            let _permits = reader_permits;
            if let Ok(mut pool) = inner_ref.readers.lock() {
                pool.clear();
            }

            let staged_conn = Connection::open_with_flags(
                &staged_path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;

            conn.flush_prepared_statement_cache();
            {
                let backup = rusqlite::backup::Backup::new(&staged_conn, conn)?;
                backup.run_to_completion(256, std::time::Duration::from_millis(0), None)?;
            }
            conn.flush_prepared_statement_cache();
            conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA wal_checkpoint(TRUNCATE);")?;
            let _ = ensure_performance_indexes(conn);
            let _ = conn.execute_batch("PRAGMA optimize;");

            let now_ms = chrono::Utc::now().timestamp_millis();
            conn.execute(
                "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                 VALUES ('device_id', ?1, ?2, ?1)
                 ON CONFLICT(key) DO UPDATE SET
                   value = excluded.value,
                   updated_at = excluded.updated_at,
                   updated_by_device_id = excluded.updated_by_device_id",
                rusqlite::params![device_id, now_ms],
            )?;
            conn.execute(
                "DELETE FROM settings WHERE key IN ('__sync_suppress_tombstones', '__sync_apply_commit_marker')",
                [],
            )?;
            set_persisted_sync_dirty(conn, true)?;
            inner_ref
                .write_generation
                .fetch_add(1, AtomicOrdering::AcqRel);
            inner_ref.sync_dirty.store(true, AtomicOrdering::Release);
            Ok(())
        })
        .await?;

        Ok(())
    }

    /// Drains queued writes, checkpoints the WAL, and closes writer + pooled reader handles
    /// so backup/restore operations can safely swap `kyaru.db`.
    pub fn close(&self) {
        self.inner.shutdown();
    }

    /// Enqueues a user/domain mutation that marks `sync_dirty = true` on commit.
    pub async fn write<T, F>(&self, priority: DbPriority, f: F) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, DbError> + Send + 'static,
    {
        self.enqueue_write(priority, true, f).await
    }

    /// Enqueues a derived/cache write (rollups, NLP cache, Anki mirror, sync apply)
    /// without marking local sync state dirty.
    pub async fn write_internal<T, F>(&self, priority: DbPriority, f: F) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, DbError> + Send + 'static,
    {
        self.enqueue_write(priority, false, f).await
    }

    async fn enqueue_write<T, F>(
        &self,
        priority: DbPriority,
        marks_sync_dirty: bool,
        f: F,
    ) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, DbError> + Send + 'static,
    {
        let permit = self
            .inner
            .lane_semaphore(priority)
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| DbError::ChannelClosed)?;

        let (tx, rx) = oneshot::channel();
        let inner_ref = self.inner.clone();
        let job: WriteJobFn = Box::new(move |conn: &mut Connection| {
            let _permit = permit;
            let outcome = catch_unwind(AssertUnwindSafe(|| f(conn)));
            if !conn.is_autocommit() {
                let _ = conn.execute_batch("ROLLBACK;");
            }
            let result = match outcome {
                Ok(Ok(val)) => {
                    inner_ref
                        .analytics_epoch
                        .fetch_add(1, AtomicOrdering::AcqRel);
                    if marks_sync_dirty {
                        inner_ref
                            .write_generation
                            .fetch_add(1, AtomicOrdering::AcqRel);
                        let was_dirty = inner_ref.sync_dirty.swap(true, AtomicOrdering::AcqRel);
                        if !was_dirty {
                            let _ = set_persisted_sync_dirty(conn, true);
                        }
                    }
                    Ok(val)
                }
                Ok(Err(err)) => Err(err),
                Err(_) => Err(DbError::WriterPanicked),
            };
            let _ = tx.send(result);
        });

        {
            let mut guard = self
                .inner
                .queue
                .lock()
                .map_err(|_| DbError::ChannelClosed)?;
            if guard.closed {
                return Err(DbError::ChannelClosed);
            }
            guard.push(priority, job);
            self.inner.condvar.notify_one();
        }

        rx.await.map_err(|_| DbError::ChannelClosed)?
    }

    pub async fn read<T, F>(&self, f: F) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, DbError> + Send + 'static,
    {
        let permit = self
            .inner
            .reader_sem
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| DbError::ChannelClosed)?;

        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let conn = inner.checkout_reader()?;
            let res = f(&conn);
            inner.checkin_reader(conn);
            res
        })
        .await
        .map_err(|_| DbError::ChannelClosed)?
    }
}

fn ensure_device_id(conn: &Connection) -> Result<String, DbError> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'device_id'",
            [],
            |row| row.get(0),
        )
        .ok();

    if let Some(id) = existing {
        if !id.trim().is_empty() {
            return Ok(id);
        }
    }

    let new_id = Uuid::new_v4().to_string();
    let now_ms = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value, updated_at, updated_by_device_id)
         VALUES ('device_id', ?1, ?2, ?1)",
        rusqlite::params![new_id, now_ms],
    )?;
    Ok(new_id)
}

fn read_persisted_sync_dirty(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        rusqlite::params![SETTINGS_SYNC_DIRTY],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .is_some_and(|v| v == "1")
}

fn set_persisted_sync_dirty(conn: &Connection, dirty: bool) -> Result<(), rusqlite::Error> {
    if dirty {
        conn.execute(
            "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
             VALUES (?1, '1', 0, 'local')
             ON CONFLICT(key) DO UPDATE SET value = '1'",
            rusqlite::params![SETTINGS_SYNC_DIRTY],
        )?;
    } else {
        conn.execute(
            "DELETE FROM settings WHERE key = ?1",
            rusqlite::params![SETTINGS_SYNC_DIRTY],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn startup_guard_aborts_on_newer_schema_without_mutating_file() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("future.db");

        {
            let conn = Connection::open(&db_path).expect("create future db");
            conn.pragma_update(None, "journal_mode", "DELETE")
                .expect("set delete mode");
            conn.pragma_update(None, "user_version", 99_u32)
                .expect("set future version");
            conn.execute("CREATE TABLE sentinel (x INTEGER)", [])
                .expect("create sentinel");
        }

        let err = match DbHandle::open(&db_path) {
            Ok(_) => panic!("expected SchemaVersionTooNew error"),
            Err(e) => e,
        };
        assert!(matches!(
            err,
            DbError::SchemaVersionTooNew {
                found: 99,
                supported: CURRENT_SCHEMA_VERSION
            }
        ));

        let check = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("reopen readonly");
        let journal: String = check
            .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
            .expect("read journal mode");
        assert_eq!(journal.to_lowercase(), "delete");
    }

    #[tokio::test]
    async fn fresh_db_sets_wal_pragmas_pools_readers_and_closes_cleanly() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("kyaru.db");
        let db = DbHandle::open(&db_path).expect("open fresh db");

        let (journal, fk, version) = db
            .read(|conn| {
                let journal: String = conn.query_row("PRAGMA journal_mode;", [], |r| r.get(0))?;
                let fk: i64 = conn.query_row("PRAGMA foreign_keys;", [], |r| r.get(0))?;
                let version: u32 = conn.query_row("PRAGMA user_version;", [], |r| r.get(0))?;
                Ok((journal, fk, version))
            })
            .await
            .expect("read pragmas");

        assert_eq!(journal.to_lowercase(), "wal");
        assert_eq!(fk, 1);
        assert_eq!(version, CURRENT_SCHEMA_VERSION);
        assert_eq!(db.inner.readers.lock().expect("pool").len(), 1);

        let write_attempt = db
            .read(|conn| {
                conn.execute("DELETE FROM settings", [])?;
                Ok(())
            })
            .await;
        assert!(write_attempt.is_err());

        db.close();
        assert!(matches!(
            db.read(|_| Ok(())).await,
            Err(DbError::ChannelClosed)
        ));
    }

    #[tokio::test]
    async fn priority_writer_orders_lanes_and_prevents_low_starvation() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("priority.db");
        let db = DbHandle::open(&db_path).expect("open db");

        let order = Arc::new(Mutex::new(Vec::<String>::new()));
        let gate_started = Arc::new(AtomicBool::new(false));
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();

        let gate_started_clone = gate_started.clone();
        let blocker = tokio::spawn({
            let db = db.clone();
            async move {
                db.write_internal(DbPriority::High, move |_conn| {
                    gate_started_clone.store(true, AtomicOrdering::SeqCst);
                    let _ = release_rx.recv();
                    Ok(())
                })
                .await
            }
        });

        while !gate_started.load(AtomicOrdering::SeqCst) {
            tokio::task::yield_now().await;
        }

        let push = |label: String, prio: DbPriority| {
            let db = db.clone();
            let order = order.clone();
            tokio::spawn(async move {
                db.write_internal(prio, move |_conn| {
                    order.lock().expect("lock order").push(label);
                    Ok(())
                })
                .await
            })
        };

        // Queue 1 Low, 1 Normal, and 20 High jobs behind the blocker.
        let mut handles = Vec::new();
        handles.push(push("low-1".into(), DbPriority::Low));
        handles.push(push("norm-1".into(), DbPriority::Normal));
        for i in 0..20 {
            handles.push(push(format!("high-{i}"), DbPriority::High));
        }

        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        release_tx.send(()).expect("release blocker");

        blocker.await.expect("join blocker").expect("blocker ok");
        for h in handles {
            h.await.expect("join job").expect("job ok");
        }

        let recorded = order.lock().expect("lock").clone();
        let pos = |s: &str| recorded.iter().position(|x| x == s).expect(s);

        // High jobs start immediately, Normal runs after at most HIGH_BURST_BUDGET High jobs,
        // and Low runs before all 20 High jobs finish (no starvation).
        assert_eq!(pos("high-0"), 0);
        assert!(pos("norm-1") < pos("high-19"));
        assert!(pos("low-1") < pos("high-19"));
        assert!(!db.is_sync_dirty(), "write_internal must not mark sync dirty");
    }

    #[tokio::test]
    async fn writer_survives_panic_rolls_back_and_tracks_sync_dirty_flag() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("panic.db")).expect("open db");

        let panic_res: Result<(), DbError> = db
            .write(DbPriority::High, |conn| {
                conn.execute_batch(
                    "BEGIN;
                     INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                     VALUES ('uncommitted', '1', 1, 'dev');",
                )?;
                panic!("simulated closure crash");
            })
            .await;

        assert!(matches!(panic_res, Err(DbError::WriterPanicked)));
        assert!(!db.is_sync_dirty(), "panicked write must not mark sync dirty");

        // Writer thread is still alive and rolled back the uncommitted row.
        let count: i64 = db
            .write(DbPriority::High, |conn| {
                let c: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM settings WHERE key = 'uncommitted'",
                    [],
                    |r| r.get(0),
                )?;
                Ok(c)
            })
            .await
            .expect("subsequent write succeeds");
        assert_eq!(count, 0);
        assert!(db.is_sync_dirty());
        db.clear_sync_dirty();
        assert!(!db.is_sync_dirty());
    }

    #[tokio::test]
    async fn sync_dirty_persists_across_reopen_and_respects_write_generation() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("dirty_persist.db");

        {
            let db = DbHandle::open(&db_path).expect("open db");
            assert!(!db.is_sync_dirty());
            db.write(DbPriority::High, |conn| {
                conn.execute(
                    "INSERT INTO tags (uid, namespace, name, color, updated_at, updated_by_device_id)
                     VALUES ('t1', 'tag', 'DirtyTest', '', 1, 'dev')",
                    [],
                )?;
                Ok(())
            })
            .await
            .expect("write succeeds");
            assert!(db.is_sync_dirty());
            assert!(db.write_generation() >= 1);
            db.close();
        }

        // Reopen: dirty state must survive process/handle restart.
        let reopened = DbHandle::open(&db_path).expect("reopen db");
        assert!(
            reopened.is_sync_dirty(),
            "sync_dirty must persist in SQLite across reopen"
        );
        let stale_gen = reopened.write_generation();

        // Concurrent write advances write_generation; clearing with stale_gen must be rejected.
        reopened
            .write(DbPriority::High, |conn| {
                conn.execute(
                    "UPDATE tags SET color = '#123456' WHERE uid = 't1'",
                    [],
                )?;
                Ok(())
            })
            .await
            .expect("concurrent write succeeds");
        let fresh_gen = reopened.write_generation();
        assert!(fresh_gen > stale_gen);

        let cleared_stale = reopened
            .clear_sync_dirty_if_generation(stale_gen)
            .await
            .expect("stale clear returns Ok(false)");
        assert!(!cleared_stale);
        assert!(reopened.is_sync_dirty());
        reopened.close();

        let reopened_again = DbHandle::open(&db_path).expect("reopen again");
        assert!(reopened_again.is_sync_dirty());
        let cleared_fresh = reopened_again
            .clear_sync_dirty_if_generation(reopened_again.write_generation())
            .await
            .expect("fresh clear returns Ok(true)");
        assert!(cleared_fresh);
        assert!(!reopened_again.is_sync_dirty());
        reopened_again.close();

        let reopened_clean = DbHandle::open(&db_path).expect("reopen clean");
        assert!(!reopened_clean.is_sync_dirty());
    }

    #[tokio::test]
    async fn analytics_cache_hits_on_same_epoch_and_invalidates_after_write() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("analytics_cache.db")).expect("open db");

        // Verify reader performance PRAGMAs
        let (cache_size, temp_store): (i64, i64) = db
            .read(|conn| {
                let cs: i64 = conn.query_row("PRAGMA cache_size;", [], |r| r.get(0))?;
                let ts: i64 = conn.query_row("PRAGMA temp_store;", [], |r| r.get(0))?;
                Ok((cs, ts))
            })
            .await
            .expect("read pragmas");
        assert_eq!(cache_size, -65536);
        assert_eq!(temp_store, 2); // MEMORY

        let e0 = db.analytics_epoch();
        assert_eq!(db.analytics_cache_hits(), 0);

        // First linguistics call: cache miss -> populates cache
        let snap1 = db
            .get_linguistics_snapshot_cached(crate::nlp::LinguisticsQueryRequest::default())
            .await
            .expect("first linguistics");
        assert_eq!(snap1.total_unique_words, 0);
        assert_eq!(db.analytics_cache_hits(), 0);

        // Second linguistics call with same canonical request: cache hit
        let snap2 = db
            .get_linguistics_snapshot_cached(crate::nlp::LinguisticsQueryRequest {
                include_kanji: Some(true),
                include_novelty: Some(true),
                include_mining: Some(true),
                include_anki: Some(true),
                include_lookup_density: Some(true),
                ..Default::default()
            })
            .await
            .expect("second linguistics");
        assert_eq!(snap2.total_unique_words, 0);
        assert_eq!(db.analytics_cache_hits(), 1);

        // Comprehension summary miss then hit
        let comp1 = db
            .get_comprehension_summary_cached(crate::nlp::ComprehensionQueryRequest::default())
            .await
            .expect("first comprehension");
        assert_eq!(comp1.total_sentences, 0);
        assert_eq!(db.analytics_cache_hits(), 1);

        let _comp2 = db
            .get_comprehension_summary_cached(crate::nlp::ComprehensionQueryRequest::default())
            .await
            .expect("second comprehension");
        assert_eq!(db.analytics_cache_hits(), 2);

        // write_internal bumps analytics_epoch and invalidates cached entries
        db.write_internal(DbPriority::Low, |conn| {
            conn.execute(
                "INSERT INTO words (headword, reading) VALUES ('猫', 'ねこ')",
                [],
            )?;
            Ok(())
        })
        .await
        .expect("write_internal succeeds");
        let e1 = db.analytics_epoch();
        assert!(e1 > e0, "write_internal must bump analytics_epoch");

        let snap3 = db
            .get_linguistics_snapshot_cached(crate::nlp::LinguisticsQueryRequest::default())
            .await
            .expect("linguistics after write_internal");
        assert_eq!(snap3.total_unique_words, 1);
        assert_eq!(db.analytics_cache_hits(), 2, "must recompute after epoch bump");

        // Regular write also bumps analytics_epoch
        db.write(DbPriority::High, |conn| {
            conn.execute(
                "INSERT INTO words (headword, reading) VALUES ('犬', 'いぬ')",
                [],
            )?;
            Ok(())
        })
        .await
        .expect("write succeeds");
        let e2 = db.analytics_epoch();
        assert!(e2 > e1, "write must bump analytics_epoch");

        let snap4 = db
            .get_linguistics_snapshot_cached(crate::nlp::LinguisticsQueryRequest::default())
            .await
            .expect("linguistics after write");
        assert_eq!(snap4.total_unique_words, 2);
        assert_eq!(db.analytics_cache_hits(), 2);
    }
}
