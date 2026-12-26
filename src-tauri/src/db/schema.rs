use std::path::Path;

use rusqlite::{Connection, OpenFlags};

use super::error::DbError;

pub const CURRENT_SCHEMA_VERSION: u32 = 2;

pub const SCHEMA_V1_SQL: &str = r#"
-- ============================================================================
-- 1. LIBRARY ENTITIES (2-Level Works -> Units + Hybrid Tags + Milestones)
-- ============================================================================

CREATE TABLE works (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL CHECK (length(trim(title)) > 0),
    variant TEXT NOT NULL DEFAULT '',
    category TEXT NOT NULL CHECK (category IN ('Watching', 'Listening', 'Reading', 'Playing')),
    subcategory TEXT NOT NULL DEFAULT 'Unknown',
    status TEXT NOT NULL DEFAULT 'Active' CHECK (status IN ('Active', 'Archived')),
    tracking_status TEXT NOT NULL DEFAULT 'Ongoing' CHECK (tracking_status IN ('Ongoing', 'Complete', 'Paused', 'Dropped', 'Not Started', 'Untracked')),
    language TEXT NOT NULL DEFAULT 'Japanese',
    description TEXT NOT NULL DEFAULT '',
    cover_blob_sha256 TEXT,
    character_count_target INTEGER NOT NULL DEFAULT 0 CHECK (character_count_target >= 0),
    unit_count_target INTEGER NOT NULL DEFAULT 0 CHECK (unit_count_target >= 0),
    extra_data TEXT NOT NULL DEFAULT '{}',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    updated_by_device_id TEXT NOT NULL,
    UNIQUE(title, variant)
);

CREATE TABLE units (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL UNIQUE,
    work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    work_uid TEXT NOT NULL,
    unit_kind TEXT NOT NULL DEFAULT 'volume' CHECK (unit_kind IN ('volume', 'chapter', 'episode', 'route', 'part')),
    sort_index INTEGER NOT NULL DEFAULT 0,
    number_label TEXT NOT NULL DEFAULT '',
    title TEXT NOT NULL DEFAULT '',
    character_count INTEGER NOT NULL DEFAULT 0 CHECK (character_count >= 0),
    page_count INTEGER NOT NULL DEFAULT 0 CHECK (page_count >= 0),
    duration_seconds INTEGER NOT NULL DEFAULT 0 CHECK (duration_seconds >= 0),
    cover_blob_sha256 TEXT,
    tracking_status TEXT NOT NULL DEFAULT 'Not Started' CHECK (tracking_status IN ('Ongoing', 'Complete', 'Paused', 'Dropped', 'Not Started', 'Untracked')),
    media_asset_uri TEXT,
    media_asset_sha256 TEXT,
    reader_progress_json TEXT NOT NULL DEFAULT '{}',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    updated_by_device_id TEXT NOT NULL,
    UNIQUE(work_id, unit_kind, number_label, title)
);

CREATE INDEX idx_units_work_sort ON units(work_id, sort_index, id);

CREATE TABLE tags (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL UNIQUE,
    namespace TEXT NOT NULL DEFAULT 'tag' CHECK (namespace IN ('genre', 'tag', 'custom')),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    color TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL,
    updated_by_device_id TEXT NOT NULL,
    UNIQUE(namespace, name)
);

CREATE TABLE work_tags (
    work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (work_id, tag_id)
);

CREATE INDEX idx_work_tags_tag_id ON work_tags(tag_id);

CREATE TABLE milestones (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL UNIQUE,
    work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    work_uid TEXT NOT NULL,
    unit_uid TEXT,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    duration_minutes INTEGER NOT NULL DEFAULT 0 CHECK (duration_minutes >= 0),
    characters INTEGER NOT NULL DEFAULT 0 CHECK (characters >= 0),
    date TEXT,
    updated_at INTEGER NOT NULL,
    updated_by_device_id TEXT NOT NULL
);

CREATE INDEX idx_milestones_work ON milestones(work_id, date);

-- ============================================================================
-- 2. UNIFIED TWO-TIER TELEMETRY (Sessions + Fine-Grained Events)
-- ============================================================================

CREATE TABLE sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL UNIQUE,
    work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    work_uid TEXT NOT NULL,
    unit_id INTEGER REFERENCES units(id) ON DELETE SET NULL,
    unit_uid TEXT,
    source TEXT NOT NULL DEFAULT 'manual',
    source_external_id TEXT NOT NULL DEFAULT '',
    category TEXT NOT NULL CHECK (category IN ('Watching', 'Listening', 'Reading', 'Playing')),
    started_at_ms INTEGER,
    ended_at_ms INTEGER,
    anchor_date TEXT NOT NULL CHECK (anchor_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' AND date(anchor_date) IS NOT NULL),
    date_precision TEXT NOT NULL DEFAULT 'day' CHECK (date_precision IN ('day', 'month', 'year')),
    effective_end TEXT GENERATED ALWAYS AS (
        CASE date_precision
            WHEN 'day' THEN anchor_date
            WHEN 'month' THEN date(anchor_date, '+1 month', '-1 day')
            WHEN 'year' THEN CASE
                WHEN substr(anchor_date, 1, 4) = '9999' THEN '9999-12-31'
                ELSE date(anchor_date, '+1 year', '-1 day')
            END
        END
    ) VIRTUAL,
    precision_key_length INTEGER GENERATED ALWAYS AS (
        CASE date_precision WHEN 'day' THEN 10 WHEN 'month' THEN 7 ELSE 4 END
    ) VIRTUAL,
    active_reading_seconds REAL NOT NULL DEFAULT 0.0 CHECK (active_reading_seconds >= 0.0),
    lookup_seconds REAL NOT NULL DEFAULT 0.0 CHECK (lookup_seconds >= 0.0),
    raw_seconds REAL NOT NULL DEFAULT 0.0 CHECK (raw_seconds >= 0.0),
    media_duration_seconds REAL NOT NULL DEFAULT 0.0 CHECK (media_duration_seconds >= 0.0),
    characters_read INTEGER NOT NULL DEFAULT 0 CHECK (characters_read >= 0),
    pages_read INTEGER NOT NULL DEFAULT 0 CHECK (pages_read >= 0),
    lines_count INTEGER NOT NULL DEFAULT 0 CHECK (lines_count >= 0),
    lookups_count INTEGER NOT NULL DEFAULT 0 CHECK (lookups_count >= 0),
    cards_mined INTEGER NOT NULL DEFAULT 0 CHECK (cards_mined >= 0),
    notes TEXT NOT NULL DEFAULT '',
    is_event_backed INTEGER NOT NULL DEFAULT 0 CHECK (is_event_backed IN (0, 1)),
    updated_at INTEGER NOT NULL,
    updated_by_device_id TEXT NOT NULL
);

CREATE INDEX idx_sessions_recency ON sessions(effective_end DESC, precision_key_length ASC, id DESC);
CREATE INDEX idx_sessions_work_date ON sessions(work_id, anchor_date);
CREATE INDEX idx_sessions_unit ON sessions(unit_id) WHERE unit_id IS NOT NULL;
CREATE INDEX idx_sessions_source_ext ON sessions(source, source_external_id) WHERE source_external_id != '';

CREATE TABLE reading_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL UNIQUE,
    session_uid TEXT NOT NULL REFERENCES sessions(uid) ON DELETE CASCADE,
    work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    unit_id INTEGER REFERENCES units(id) ON DELETE SET NULL,
    timestamp_ms INTEGER NOT NULL,
    logical_date TEXT NOT NULL,
    raw_text TEXT NOT NULL DEFAULT '',
    cleaned_char_count INTEGER NOT NULL DEFAULT 0 CHECK (cleaned_char_count >= 0),
    pages_delta INTEGER NOT NULL DEFAULT 0 CHECK (pages_delta >= 0),
    media_position_ms INTEGER,
    revision INTEGER NOT NULL DEFAULT 1,
    tokenized INTEGER NOT NULL DEFAULT 0 CHECK (tokenized IN (0, 1))
);

CREATE INDEX idx_reading_events_time ON reading_events(timestamp_ms);
CREATE INDEX idx_reading_events_date_work ON reading_events(logical_date, work_id);
CREATE INDEX idx_reading_events_session_time ON reading_events(session_uid, timestamp_ms);
CREATE INDEX idx_reading_events_work_unit ON reading_events(work_id, unit_id);
CREATE INDEX idx_reading_events_untokenized ON reading_events(tokenized) WHERE tokenized = 0;

CREATE TABLE reading_breaks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL UNIQUE,
    session_uid TEXT NOT NULL REFERENCES sessions(uid) ON DELETE CASCADE,
    timestamp_ms INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('pause', 'lookup_open', 'lookup_close', 'window_unfocus'))
);

CREATE INDEX idx_reading_breaks_session_time ON reading_breaks(session_uid, timestamp_ms);

CREATE TABLE words (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    headword TEXT NOT NULL,
    reading TEXT NOT NULL DEFAULT '',
    pos TEXT NOT NULL DEFAULT '',
    first_seen_ms INTEGER,
    first_seen_event_uid TEXT,
    first_seen_work_id INTEGER REFERENCES works(id) ON DELETE SET NULL,
    last_seen_ms INTEGER,
    in_anki INTEGER NOT NULL DEFAULT 0 CHECK (in_anki IN (0, 1)),
    UNIQUE(headword, reading)
);

CREATE INDEX idx_words_first_seen ON words(first_seen_ms);
CREATE INDEX idx_words_first_seen_work ON words(first_seen_work_id) WHERE first_seen_work_id IS NOT NULL;
CREATE INDEX idx_words_in_anki ON words(in_anki);

CREATE TABLE lookup_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL UNIQUE,
    session_uid TEXT NOT NULL REFERENCES sessions(uid) ON DELETE CASCADE,
    work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    unit_id INTEGER REFERENCES units(id) ON DELETE SET NULL,
    reading_event_uid TEXT REFERENCES reading_events(uid) ON DELETE SET NULL,
    word_id INTEGER REFERENCES words(id) ON DELETE SET NULL,
    headword TEXT NOT NULL,
    reading TEXT NOT NULL DEFAULT '',
    surface TEXT NOT NULL DEFAULT '',
    context_sentence TEXT NOT NULL DEFAULT '',
    timestamp_ms INTEGER NOT NULL,
    logical_date TEXT NOT NULL,
    dwell_ms INTEGER NOT NULL DEFAULT 0 CHECK (dwell_ms >= 0),
    mined_event_uid TEXT
);

CREATE INDEX idx_lookup_events_word_time ON lookup_events(word_id, timestamp_ms);
CREATE INDEX idx_lookup_events_date_work ON lookup_events(logical_date, work_id);
CREATE INDEX idx_lookup_events_session_time ON lookup_events(session_uid, timestamp_ms);
CREATE INDEX idx_lookup_events_work_unit ON lookup_events(work_id, unit_id);
CREATE INDEX idx_lookup_events_reading_event ON lookup_events(reading_event_uid) WHERE reading_event_uid IS NOT NULL;

CREATE TABLE mining_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL UNIQUE,
    session_uid TEXT NOT NULL REFERENCES sessions(uid) ON DELETE CASCADE,
    work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    unit_id INTEGER REFERENCES units(id) ON DELETE SET NULL,
    reading_event_uid TEXT REFERENCES reading_events(uid) ON DELETE SET NULL,
    lookup_event_uid TEXT REFERENCES lookup_events(uid) ON DELETE SET NULL,
    word_id INTEGER REFERENCES words(id) ON DELETE SET NULL,
    anki_note_id INTEGER,
    headword TEXT NOT NULL DEFAULT '',
    has_audio INTEGER NOT NULL DEFAULT 0,
    has_screenshot INTEGER NOT NULL DEFAULT 0,
    timestamp_ms INTEGER NOT NULL,
    logical_date TEXT NOT NULL
);

CREATE INDEX idx_mining_events_date_work ON mining_events(logical_date, work_id);
CREATE INDEX idx_mining_events_session_time ON mining_events(session_uid, timestamp_ms);
CREATE INDEX idx_mining_events_work_unit ON mining_events(work_id, unit_id);
CREATE INDEX idx_mining_events_reading_event ON mining_events(reading_event_uid) WHERE reading_event_uid IS NOT NULL;
CREATE INDEX idx_mining_events_lookup_event ON mining_events(lookup_event_uid) WHERE lookup_event_uid IS NOT NULL;
CREATE INDEX idx_mining_events_note ON mining_events(anki_note_id);

-- ============================================================================
-- 3. LINGUISTIC CORPUS & ANKI MIRROR
-- ============================================================================

CREATE TABLE kanji (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    character TEXT NOT NULL UNIQUE
);

CREATE TABLE word_occurrences (
    word_id INTEGER NOT NULL REFERENCES words(id) ON DELETE CASCADE,
    reading_event_uid TEXT NOT NULL REFERENCES reading_events(uid) ON DELETE CASCADE,
    occurrence_count INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (word_id, reading_event_uid)
);

CREATE INDEX idx_word_occ_event ON word_occurrences(reading_event_uid);

CREATE TABLE kanji_occurrences (
    kanji_id INTEGER NOT NULL REFERENCES kanji(id) ON DELETE CASCADE,
    reading_event_uid TEXT NOT NULL REFERENCES reading_events(uid) ON DELETE CASCADE,
    occurrence_count INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (kanji_id, reading_event_uid)
);

CREATE INDEX idx_kanji_occ_event ON kanji_occurrences(reading_event_uid);

CREATE TABLE word_stats_cache (
    word_id INTEGER PRIMARY KEY REFERENCES words(id) ON DELETE CASCADE,
    occurrence_count INTEGER NOT NULL DEFAULT 0,
    lookup_count INTEGER NOT NULL DEFAULT 0,
    mined_count INTEGER NOT NULL DEFAULT 0,
    active_global_rank INTEGER
);

CREATE INDEX idx_word_stats_leech ON word_stats_cache(lookup_count DESC, occurrence_count DESC);

CREATE TABLE global_frequency_sources (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    is_default INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE word_global_frequencies (
    source_id INTEGER NOT NULL REFERENCES global_frequency_sources(id) ON DELETE CASCADE,
    word TEXT NOT NULL,
    rank INTEGER NOT NULL,
    PRIMARY KEY (source_id, word)
);

CREATE TABLE anki_notes (
    note_id INTEGER PRIMARY KEY,
    model_name TEXT NOT NULL DEFAULT '',
    fields_json TEXT NOT NULL DEFAULT '{}',
    tags_json TEXT NOT NULL DEFAULT '[]',
    mod_time INTEGER NOT NULL DEFAULT 0,
    synced_at INTEGER NOT NULL
);

CREATE TABLE anki_cards (
    card_id INTEGER PRIMARY KEY,
    note_id INTEGER NOT NULL REFERENCES anki_notes(note_id) ON DELETE CASCADE,
    deck_name TEXT NOT NULL DEFAULT '',
    queue INTEGER NOT NULL DEFAULT 0,
    card_type INTEGER NOT NULL DEFAULT 0,
    interval_days INTEGER NOT NULL DEFAULT 0,
    factor INTEGER NOT NULL DEFAULT 0,
    reps INTEGER NOT NULL DEFAULT 0,
    lapses INTEGER NOT NULL DEFAULT 0,
    synced_at INTEGER NOT NULL
);

CREATE INDEX idx_anki_cards_note ON anki_cards(note_id);

CREATE TABLE anki_reviews (
    review_id TEXT PRIMARY KEY,
    card_id INTEGER NOT NULL REFERENCES anki_cards(card_id) ON DELETE CASCADE,
    note_id INTEGER NOT NULL,
    review_time_ms INTEGER NOT NULL,
    ease INTEGER NOT NULL,
    interval_days INTEGER NOT NULL,
    last_interval_days INTEGER NOT NULL,
    time_taken_ms INTEGER NOT NULL
);

CREATE INDEX idx_anki_reviews_card ON anki_reviews(card_id, review_time_ms);

CREATE TABLE word_anki_links (
    word_id INTEGER NOT NULL REFERENCES words(id) ON DELETE CASCADE,
    note_id INTEGER NOT NULL REFERENCES anki_notes(note_id) ON DELETE CASCADE,
    PRIMARY KEY (word_id, note_id)
);

CREATE INDEX idx_word_anki_links_note ON word_anki_links(note_id);

CREATE TRIGGER trg_word_anki_ins AFTER INSERT ON word_anki_links BEGIN
    UPDATE words SET in_anki = 1 WHERE id = NEW.word_id;
END;

CREATE TRIGGER trg_word_anki_del AFTER DELETE ON word_anki_links BEGIN
    UPDATE words
    SET in_anki = CASE
        WHEN EXISTS (SELECT 1 FROM word_anki_links WHERE word_id = OLD.word_id) THEN 1
        ELSE 0
    END
    WHERE id = OLD.word_id;
END;

CREATE TRIGGER trg_word_occ_ins AFTER INSERT ON word_occurrences BEGIN
    INSERT OR IGNORE INTO word_stats_cache(word_id, occurrence_count) VALUES (NEW.word_id, 0);
    UPDATE word_stats_cache SET occurrence_count = occurrence_count + NEW.occurrence_count WHERE word_id = NEW.word_id;
END;

CREATE TRIGGER trg_word_occ_upd AFTER UPDATE OF word_id, occurrence_count ON word_occurrences BEGIN
    UPDATE word_stats_cache SET occurrence_count = MAX(0, occurrence_count - OLD.occurrence_count) WHERE word_id = OLD.word_id;
    INSERT OR IGNORE INTO word_stats_cache(word_id, occurrence_count) VALUES (NEW.word_id, 0);
    UPDATE word_stats_cache SET occurrence_count = occurrence_count + NEW.occurrence_count WHERE word_id = NEW.word_id;
END;

CREATE TRIGGER trg_word_occ_del AFTER DELETE ON word_occurrences BEGIN
    UPDATE word_stats_cache SET occurrence_count = MAX(0, occurrence_count - OLD.occurrence_count) WHERE word_id = OLD.word_id;
END;

CREATE TRIGGER trg_lookup_ins AFTER INSERT ON lookup_events WHEN NEW.word_id IS NOT NULL BEGIN
    INSERT OR IGNORE INTO word_stats_cache(word_id, lookup_count) VALUES (NEW.word_id, 0);
    UPDATE word_stats_cache SET lookup_count = lookup_count + 1 WHERE word_id = NEW.word_id;
END;

CREATE TRIGGER trg_lookup_upd AFTER UPDATE OF word_id ON lookup_events BEGIN
    UPDATE word_stats_cache SET lookup_count = MAX(0, lookup_count - 1) WHERE OLD.word_id IS NOT NULL AND word_id = OLD.word_id;
    INSERT OR IGNORE INTO word_stats_cache(word_id, lookup_count) SELECT NEW.word_id, 0 WHERE NEW.word_id IS NOT NULL;
    UPDATE word_stats_cache SET lookup_count = lookup_count + 1 WHERE NEW.word_id IS NOT NULL AND word_id = NEW.word_id;
END;

CREATE TRIGGER trg_lookup_del AFTER DELETE ON lookup_events WHEN OLD.word_id IS NOT NULL BEGIN
    UPDATE word_stats_cache SET lookup_count = MAX(0, lookup_count - 1) WHERE word_id = OLD.word_id;
END;

CREATE TRIGGER trg_mining_ins AFTER INSERT ON mining_events WHEN NEW.word_id IS NOT NULL BEGIN
    INSERT OR IGNORE INTO word_stats_cache(word_id, mined_count) VALUES (NEW.word_id, 0);
    UPDATE word_stats_cache SET mined_count = mined_count + 1 WHERE word_id = NEW.word_id;
END;

CREATE TRIGGER trg_mining_upd AFTER UPDATE OF word_id ON mining_events BEGIN
    UPDATE word_stats_cache SET mined_count = MAX(0, mined_count - 1) WHERE OLD.word_id IS NOT NULL AND word_id = OLD.word_id;
    INSERT OR IGNORE INTO word_stats_cache(word_id, mined_count) SELECT NEW.word_id, 0 WHERE NEW.word_id IS NOT NULL;
    UPDATE word_stats_cache SET mined_count = mined_count + 1 WHERE NEW.word_id IS NOT NULL AND word_id = NEW.word_id;
END;

CREATE TRIGGER trg_mining_del AFTER DELETE ON mining_events WHEN OLD.word_id IS NOT NULL BEGIN
    UPDATE word_stats_cache SET mined_count = MAX(0, mined_count - 1) WHERE word_id = OLD.word_id;
END;

-- ============================================================================
-- 4. PRE-AGGREGATED ROLLUPS, GOALS, SETTINGS & SYNC TOMBSTONES
-- ============================================================================

CREATE TABLE daily_rollups (
    logical_date TEXT PRIMARY KEY,
    rollup_config_hash TEXT NOT NULL,
    watching_chars INTEGER NOT NULL DEFAULT 0,
    watching_active_seconds REAL NOT NULL DEFAULT 0.0,
    watching_lookup_seconds REAL NOT NULL DEFAULT 0.0,
    watching_media_seconds REAL NOT NULL DEFAULT 0.0,
    listening_chars INTEGER NOT NULL DEFAULT 0,
    listening_active_seconds REAL NOT NULL DEFAULT 0.0,
    listening_lookup_seconds REAL NOT NULL DEFAULT 0.0,
    listening_media_seconds REAL NOT NULL DEFAULT 0.0,
    reading_prose_chars INTEGER NOT NULL DEFAULT 0,
    reading_prose_active_seconds REAL NOT NULL DEFAULT 0.0,
    reading_prose_lookup_seconds REAL NOT NULL DEFAULT 0.0,
    reading_manga_chars INTEGER NOT NULL DEFAULT 0,
    reading_manga_pages INTEGER NOT NULL DEFAULT 0,
    reading_manga_active_seconds REAL NOT NULL DEFAULT 0.0,
    reading_manga_lookup_seconds REAL NOT NULL DEFAULT 0.0,
    playing_vn_chars INTEGER NOT NULL DEFAULT 0,
    playing_vn_active_seconds REAL NOT NULL DEFAULT 0.0,
    playing_vn_lookup_seconds REAL NOT NULL DEFAULT 0.0,
    playing_game_active_seconds REAL NOT NULL DEFAULT 0.0,
    playing_game_lookup_seconds REAL NOT NULL DEFAULT 0.0,
    lookup_seconds REAL NOT NULL DEFAULT 0.0,
    raw_seconds REAL NOT NULL DEFAULT 0.0,
    sessions_count INTEGER NOT NULL DEFAULT 0,
    longest_session_seconds REAL NOT NULL DEFAULT 0.0,
    shortest_session_seconds REAL NOT NULL DEFAULT 0.0,
    lookups_count INTEGER NOT NULL DEFAULT 0,
    cards_mined INTEGER NOT NULL DEFAULT 0,
    unique_works_count INTEGER NOT NULL DEFAULT 0,
    hourly_activity_json TEXT NOT NULL DEFAULT '{}',
    hourly_speed_json TEXT NOT NULL DEFAULT '{}',
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE work_daily_rollups (
    logical_date TEXT NOT NULL,
    work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    unit_id_or_zero INTEGER NOT NULL DEFAULT 0,
    category TEXT NOT NULL,
    chars_read INTEGER NOT NULL DEFAULT 0,
    pages_read INTEGER NOT NULL DEFAULT 0,
    active_reading_seconds REAL NOT NULL DEFAULT 0.0,
    lookup_seconds REAL NOT NULL DEFAULT 0.0,
    media_duration_seconds REAL NOT NULL DEFAULT 0.0,
    lines_count INTEGER NOT NULL DEFAULT 0,
    lookups_count INTEGER NOT NULL DEFAULT 0,
    cards_mined INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (logical_date, work_id, unit_id_or_zero, category)
);

CREATE INDEX idx_work_daily_rollups_work ON work_daily_rollups(work_id, logical_date);

CREATE TABLE tag_daily_rollups (
    logical_date TEXT NOT NULL,
    tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    chars_read INTEGER NOT NULL DEFAULT 0,
    active_immersion_seconds REAL NOT NULL DEFAULT 0.0,
    lookups_count INTEGER NOT NULL DEFAULT 0,
    cards_mined INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (logical_date, tag_id)
);

CREATE TABLE goals (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    metric_type TEXT NOT NULL CHECK (metric_type IN ('immersion_hours', 'characters', 'cards_mined', 'works_completed', 'units_completed', 'custom')),
    target_value REAL NOT NULL CHECK (target_value > 0.0),
    start_date TEXT NOT NULL,
    end_date TEXT,
    easy_days_json TEXT NOT NULL DEFAULT '{"mon":100,"tue":100,"wed":100,"thu":100,"fri":100,"sat":100,"sun":100}',
    updated_at INTEGER NOT NULL,
    updated_by_device_id TEXT NOT NULL
);

CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    updated_by_device_id TEXT NOT NULL
);

CREATE TABLE sync_tombstones (
    entity_kind TEXT NOT NULL CHECK (entity_kind IN ('work', 'unit', 'tag', 'milestone', 'session', 'reading_event', 'lookup_event', 'mining_event', 'goal')),
    entity_uid TEXT NOT NULL,
    deleted_at INTEGER NOT NULL,
    deleted_by_device_id TEXT NOT NULL,
    PRIMARY KEY (entity_kind, entity_uid)
);

CREATE TRIGGER trg_tombstone_works AFTER DELETE ON works
WHEN NOT EXISTS (SELECT 1 FROM settings WHERE key = '__sync_suppress_tombstones' AND value = '1') BEGIN
    INSERT OR REPLACE INTO sync_tombstones(entity_kind, entity_uid, deleted_at, deleted_by_device_id)
    VALUES ('work', OLD.uid, CAST(unixepoch('subsec') * 1000 AS INTEGER), COALESCE((SELECT value FROM settings WHERE key = 'device_id'), 'local'));
END;
CREATE TRIGGER trg_tombstone_units AFTER DELETE ON units
WHEN NOT EXISTS (SELECT 1 FROM settings WHERE key = '__sync_suppress_tombstones' AND value = '1') BEGIN
    INSERT OR REPLACE INTO sync_tombstones(entity_kind, entity_uid, deleted_at, deleted_by_device_id)
    VALUES ('unit', OLD.uid, CAST(unixepoch('subsec') * 1000 AS INTEGER), COALESCE((SELECT value FROM settings WHERE key = 'device_id'), 'local'));
END;
CREATE TRIGGER trg_tombstone_tags AFTER DELETE ON tags
WHEN NOT EXISTS (SELECT 1 FROM settings WHERE key = '__sync_suppress_tombstones' AND value = '1') BEGIN
    INSERT OR REPLACE INTO sync_tombstones(entity_kind, entity_uid, deleted_at, deleted_by_device_id)
    VALUES ('tag', OLD.uid, CAST(unixepoch('subsec') * 1000 AS INTEGER), COALESCE((SELECT value FROM settings WHERE key = 'device_id'), 'local'));
END;
CREATE TRIGGER trg_tombstone_milestones AFTER DELETE ON milestones
WHEN NOT EXISTS (SELECT 1 FROM settings WHERE key = '__sync_suppress_tombstones' AND value = '1') BEGIN
    INSERT OR REPLACE INTO sync_tombstones(entity_kind, entity_uid, deleted_at, deleted_by_device_id)
    VALUES ('milestone', OLD.uid, CAST(unixepoch('subsec') * 1000 AS INTEGER), COALESCE((SELECT value FROM settings WHERE key = 'device_id'), 'local'));
END;
CREATE TRIGGER trg_tombstone_sessions AFTER DELETE ON sessions
WHEN NOT EXISTS (SELECT 1 FROM settings WHERE key = '__sync_suppress_tombstones' AND value = '1') BEGIN
    INSERT OR REPLACE INTO sync_tombstones(entity_kind, entity_uid, deleted_at, deleted_by_device_id)
    VALUES ('session', OLD.uid, CAST(unixepoch('subsec') * 1000 AS INTEGER), COALESCE((SELECT value FROM settings WHERE key = 'device_id'), 'local'));
END;
CREATE TRIGGER trg_tombstone_reading_events AFTER DELETE ON reading_events
WHEN NOT EXISTS (SELECT 1 FROM settings WHERE key = '__sync_suppress_tombstones' AND value = '1') BEGIN
    INSERT OR REPLACE INTO sync_tombstones(entity_kind, entity_uid, deleted_at, deleted_by_device_id)
    VALUES ('reading_event', OLD.uid, CAST(unixepoch('subsec') * 1000 AS INTEGER), COALESCE((SELECT value FROM settings WHERE key = 'device_id'), 'local'));
END;
CREATE TRIGGER trg_tombstone_lookup_events AFTER DELETE ON lookup_events
WHEN NOT EXISTS (SELECT 1 FROM settings WHERE key = '__sync_suppress_tombstones' AND value = '1') BEGIN
    INSERT OR REPLACE INTO sync_tombstones(entity_kind, entity_uid, deleted_at, deleted_by_device_id)
    VALUES ('lookup_event', OLD.uid, CAST(unixepoch('subsec') * 1000 AS INTEGER), COALESCE((SELECT value FROM settings WHERE key = 'device_id'), 'local'));
END;
CREATE TRIGGER trg_tombstone_mining_events AFTER DELETE ON mining_events
WHEN NOT EXISTS (SELECT 1 FROM settings WHERE key = '__sync_suppress_tombstones' AND value = '1') BEGIN
    INSERT OR REPLACE INTO sync_tombstones(entity_kind, entity_uid, deleted_at, deleted_by_device_id)
    VALUES ('mining_event', OLD.uid, CAST(unixepoch('subsec') * 1000 AS INTEGER), COALESCE((SELECT value FROM settings WHERE key = 'device_id'), 'local'));
END;
CREATE TRIGGER trg_tombstone_goals AFTER DELETE ON goals
WHEN NOT EXISTS (SELECT 1 FROM settings WHERE key = '__sync_suppress_tombstones' AND value = '1') BEGIN
    INSERT OR REPLACE INTO sync_tombstones(entity_kind, entity_uid, deleted_at, deleted_by_device_id)
    VALUES ('goal', OLD.uid, CAST(unixepoch('subsec') * 1000 AS INTEGER), COALESCE((SELECT value FROM settings WHERE key = 'device_id'), 'local'));
END;
"#;

pub const SCHEMA_V2_MIGRATION_SQL: &str = r#"
-- ============================================================================
-- SCHEMA v2: FULL-SENTENCE IMMERSION CORPUS, FTS5 SEARCH & i+1 METRICS
-- ============================================================================

ALTER TABLE reading_events ADD COLUMN source TEXT NOT NULL DEFAULT 'live';
ALTER TABLE reading_events ADD COLUMN external_line_id TEXT;
ALTER TABLE reading_events ADD COLUMN normalized_hash TEXT NOT NULL DEFAULT '';
ALTER TABLE reading_events ADD COLUMN token_count INTEGER NOT NULL DEFAULT 0 CHECK (token_count >= 0);
ALTER TABLE reading_events ADD COLUMN unique_word_count INTEGER NOT NULL DEFAULT 0 CHECK (unique_word_count >= 0);
ALTER TABLE reading_events ADD COLUMN anki_note_id INTEGER;

CREATE UNIQUE INDEX idx_reading_events_source_ext
    ON reading_events(source, external_line_id)
    WHERE external_line_id IS NOT NULL;
CREATE INDEX idx_reading_events_norm_hash
    ON reading_events(normalized_hash)
    WHERE normalized_hash != '';
CREATE INDEX idx_reading_events_anki_note
    ON reading_events(anki_note_id)
    WHERE anki_note_id IS NOT NULL;

UPDATE reading_events
SET unique_word_count = COALESCE(
        (SELECT COUNT(*) FROM word_occurrences wo WHERE wo.reading_event_uid = reading_events.uid),
        0
    ),
    token_count = COALESCE(
        (SELECT SUM(wo.occurrence_count) FROM word_occurrences wo WHERE wo.reading_event_uid = reading_events.uid),
        0
    )
WHERE tokenized = 1;

CREATE VIRTUAL TABLE reading_events_fts USING fts5(
    raw_text,
    content='reading_events',
    content_rowid='id',
    tokenize='trigram'
);

CREATE TRIGGER trg_reading_events_fts_ai AFTER INSERT ON reading_events BEGIN
    INSERT INTO reading_events_fts(rowid, raw_text) VALUES (new.id, new.raw_text);
END;

CREATE TRIGGER trg_reading_events_fts_ad AFTER DELETE ON reading_events BEGIN
    INSERT INTO reading_events_fts(reading_events_fts, rowid, raw_text) VALUES ('delete', old.id, old.raw_text);
END;

CREATE TRIGGER trg_reading_events_fts_au AFTER UPDATE OF raw_text ON reading_events BEGIN
    INSERT INTO reading_events_fts(reading_events_fts, rowid, raw_text) VALUES ('delete', old.id, old.raw_text);
    INSERT INTO reading_events_fts(rowid, raw_text) VALUES (new.id, new.raw_text);
END;

INSERT INTO reading_events_fts(reading_events_fts) VALUES('rebuild');
"#;

pub fn inspect_user_version_readonly(path: &Path) -> Result<Option<u32>, DbError> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(None);
    };
    if meta.len() == 0 {
        return Ok(None);
    }

    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let version: u32 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;
    Ok(Some(version))
}

pub const PERFORMANCE_INDEXES_SQL: &str = r#"
CREATE INDEX IF NOT EXISTS idx_word_occ_event_word
    ON word_occurrences(reading_event_uid, word_id);
CREATE INDEX IF NOT EXISTS idx_kanji_occ_kanji_cnt
    ON kanji_occurrences(kanji_id, occurrence_count);
CREATE INDEX IF NOT EXISTS idx_kanji_occ_event_kanji_cnt
    ON kanji_occurrences(reading_event_uid, kanji_id, occurrence_count);
CREATE INDEX IF NOT EXISTS idx_anki_reviews_note_ease
    ON anki_reviews(note_id, ease);
CREATE INDEX IF NOT EXISTS idx_mining_events_word_time
    ON mining_events(word_id, timestamp_ms)
    WHERE word_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_lookup_events_work_word_time
    ON lookup_events(work_id, word_id, timestamp_ms);
CREATE INDEX IF NOT EXISTS idx_reading_events_work_time
    ON reading_events(work_id, timestamp_ms DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_reading_events_tok_time
    ON reading_events(tokenized, timestamp_ms, id);
"#;

pub fn ensure_performance_indexes(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(PERFORMANCE_INDEXES_SQL)?;
    Ok(())
}

pub fn initialize_or_migrate(conn: &mut Connection) -> Result<(), DbError> {
    let version: u32 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;

    if version > CURRENT_SCHEMA_VERSION {
        return Err(DbError::SchemaVersionTooNew {
            found: version,
            supported: CURRENT_SCHEMA_VERSION,
        });
    }

    if version == 0 {
        let tx = conn.transaction()?;
        tx.execute_batch(SCHEMA_V1_SQL)?;
        tx.execute_batch(SCHEMA_V2_MIGRATION_SQL)?;
        tx.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)?;
        tx.commit()?;
    } else if version == 1 {
        let tx = conn.transaction()?;
        tx.execute_batch(SCHEMA_V2_MIGRATION_SQL)?;
        tx.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)?;
        tx.commit()?;
    }

    ensure_performance_indexes(conn)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    fn open_test_conn() -> Connection {
        let mut conn = Connection::open_in_memory().expect("open memory db");
        conn.pragma_update(None, "foreign_keys", "ON")
            .expect("enable fk");
        initialize_or_migrate(&mut conn).expect("init schema");
        conn
    }

    #[test]
    fn sessions_anchor_date_rejects_unpadded_strings_and_computes_effective_end() {
        let conn = open_test_conn();
        conn.execute(
            "INSERT INTO works (uid, title, variant, category, subcategory, status, tracking_status, language, description, created_at, updated_at, updated_by_device_id)
             VALUES ('w1', 'Test Work', '', 'Reading', 'Novel', 'Active', 'Ongoing', 'Japanese', '', 1, 1, 'dev1')",
            [],
        )
        .expect("insert work");

        let bad_month = conn.execute(
            "INSERT INTO sessions (uid, work_id, work_uid, category, anchor_date, date_precision, updated_at, updated_by_device_id)
             VALUES ('s-bad-m', 1, 'w1', 'Reading', '2026-05', 'month', 1, 'dev1')",
            [],
        );
        assert!(bad_month.is_err(), "unpadded YYYY-MM must be rejected");

        let bad_year = conn.execute(
            "INSERT INTO sessions (uid, work_id, work_uid, category, anchor_date, date_precision, updated_at, updated_by_device_id)
             VALUES ('s-bad-y', 1, 'w1', 'Reading', '2026', 'year', 1, 'dev1')",
            [],
        );
        assert!(bad_year.is_err(), "unpadded YYYY must be rejected");

        conn.execute(
            "INSERT INTO sessions (uid, work_id, work_uid, category, anchor_date, date_precision, updated_at, updated_by_device_id)
             VALUES ('s-ok-m', 1, 'w1', 'Reading', '2026-02-01', 'month', 1, 'dev1')",
            [],
        )
        .expect("insert valid month session");

        let effective_end: String = conn
            .query_row(
                "SELECT effective_end FROM sessions WHERE uid = 's-ok-m'",
                [],
                |r| r.get(0),
            )
            .expect("query effective_end");
        assert_eq!(effective_end, "2026-02-28");
    }

    #[test]
    fn word_anki_links_triggers_maintain_words_in_anki() {
        let conn = open_test_conn();
        conn.execute(
            "INSERT INTO words (headword, reading) VALUES ('猫', 'ねこ')",
            [],
        )
        .expect("insert word");
        let word_id = conn.last_insert_rowid();

        conn.execute(
            "INSERT INTO anki_notes (note_id, synced_at) VALUES (101, 1), (102, 1)",
            [],
        )
        .expect("insert anki notes");

        conn.execute(
            "INSERT INTO word_anki_links (word_id, note_id) VALUES (?1, 101), (?1, 102)",
            params![word_id],
        )
        .expect("link notes");

        let in_anki: i64 = conn
            .query_row("SELECT in_anki FROM words WHERE id = ?1", params![word_id], |r| r.get(0))
            .expect("query in_anki");
        assert_eq!(in_anki, 1);

        conn.execute(
            "DELETE FROM word_anki_links WHERE word_id = ?1 AND note_id = 101",
            params![word_id],
        )
        .expect("unlink one note");
        let still_in_anki: i64 = conn
            .query_row("SELECT in_anki FROM words WHERE id = ?1", params![word_id], |r| r.get(0))
            .expect("query still_in_anki");
        assert_eq!(still_in_anki, 1);

        conn.execute(
            "DELETE FROM anki_notes WHERE note_id = 102",
            [],
        )
        .expect("delete second note (cascades to word_anki_links)");
        let cleared: i64 = conn
            .query_row("SELECT in_anki FROM words WHERE id = ?1", params![word_id], |r| r.get(0))
            .expect("query cleared");
        assert_eq!(cleared, 0);
    }

    #[test]
    fn schema_v1_migrates_to_v2_and_indexes_japanese_with_fts5_trigram() {
        let mut conn = Connection::open_in_memory().expect("open memory db");
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(SCHEMA_V1_SQL).unwrap();
            tx.pragma_update(None, "user_version", 1u32).unwrap();
            tx.commit().unwrap();
        }

        conn.execute(
            "INSERT INTO works (uid, title, variant, category, subcategory, status, tracking_status, language, description, created_at, updated_at, updated_by_device_id)
             VALUES ('w1', 'Test VN', '', 'Playing', 'Visual Novel', 'Active', 'Ongoing', 'Japanese', '', 1, 1, 'dev1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (uid, work_id, work_uid, category, anchor_date, date_precision, is_event_backed, updated_at, updated_by_device_id)
             VALUES ('s1', 1, 'w1', 'Playing', '2026-12-12', 'day', 1, 1, 'dev1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO reading_events (uid, session_uid, work_id, timestamp_ms, logical_date, raw_text, cleaned_char_count, tokenized)
             VALUES ('ev1', 's1', 1, 1000, '2026-12-12', '魔法少女が異世界を冒険する物語。', 15, 0)",
            [],
        )
        .unwrap();

        initialize_or_migrate(&mut conn).expect("migrate v1 -> v2");
        let ver: u32 = conn
            .query_row("PRAGMA user_version;", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ver, CURRENT_SCHEMA_VERSION);

        // Verify FTS5 trigram rebuild indexed pre-existing Japanese sentence
        let matched: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM reading_events_fts WHERE reading_events_fts MATCH '\"異世界\"'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(matched, 1);

        // Verify AFTER INSERT trigger indexes newly added Japanese sentence
        conn.execute(
            "INSERT INTO reading_events (uid, session_uid, work_id, timestamp_ms, logical_date, raw_text, cleaned_char_count, tokenized)
             VALUES ('ev2', 's1', 1, 2000, '2026-12-12', '図書館で古い魔導書を見つけた。', 13, 0)",
            [],
        )
        .unwrap();
        let matched_new: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM reading_events_fts WHERE reading_events_fts MATCH '\"魔導書\"'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(matched_new, 1);
    }

    #[test]
    fn performance_indexes_created_for_fresh_and_existing_v2_databases() {
        let expected_indexes = [
            "idx_word_occ_event_word",
            "idx_kanji_occ_kanji_cnt",
            "idx_kanji_occ_event_kanji_cnt",
            "idx_anki_reviews_note_ease",
            "idx_mining_events_word_time",
            "idx_lookup_events_work_word_time",
            "idx_reading_events_work_time",
            "idx_reading_events_tok_time",
        ];

        // 1. Fresh DB
        let fresh = open_test_conn();
        for name in expected_indexes {
            let count: i64 = fresh
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    params![name],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "expected fresh DB to have index {name}");
        }

        // 2. Existing v2 DB opened without performance indexes
        let mut existing = Connection::open_in_memory().expect("open memory db");
        existing.pragma_update(None, "foreign_keys", "ON").unwrap();
        {
            let tx = existing.transaction().unwrap();
            tx.execute_batch(SCHEMA_V1_SQL).unwrap();
            tx.execute_batch(SCHEMA_V2_MIGRATION_SQL).unwrap();
            tx.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)
                .unwrap();
            tx.commit().unwrap();
        }
        initialize_or_migrate(&mut existing).expect("ensure indexes on existing v2 db");
        let ver: u32 = existing
            .query_row("PRAGMA user_version;", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ver, CURRENT_SCHEMA_VERSION);
        for name in expected_indexes {
            let count: i64 = existing
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    params![name],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "expected existing v2 DB to have index {name}");
        }
    }
}
