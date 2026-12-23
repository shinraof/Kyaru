# Kyaru — Architecture & Implementation Blueprint

> **Phase 1 Scope:** Local-first Japanese immersion statistics engine, two-level media library, metadata enrichment, morphological tokenization (`lindera`), word-level lookup ledger, local AnkiConnect mirror, goals & projections, GSM-compatible Local HTTP telemetry API, and pluggable 3-way multi-device sync.
>
> **Phase 2 Status (M6–M8c Implemented):** Built-in EPUB reader, Manga/Mokuro viewer + Catalog, Watch tab (`libmpv` native GPU underlay + HTML5 fallback, `yt-dlp` YouTube import, Desktop-only zero-seeding `librqbit` torrents + Nyaa search, Watch subtitle intelligence & mining), Hachidori Relay + zero-fork embedded Wasm runtime, and Hoshi-Reader-Android progress adapters all attach directly to `units` and emit live events into Phase 1's internal telemetry bus with zero schema rework.

---

## 1. Overview, Product Arc & Architectural Lineage

### 1.1 Two-Phase Product Arc

Kyaru is designed as a single local-first desktop application (with a clean hexagonal boundary for Android and self-hosted Web) built in two deliberate phases:

1. **Phase 1 (Current Scope — Statistics, Library & Linguistic Intelligence):**
   * Tracks immersion across **Prose** (`Novel`, `WebNovel`, `NonFiction`, `Visual Novel`), **Manga**, **Audiovisual** (`Anime`, `Movie`, `Drama`, `Audio`), and **Interactive** (`Videogame`) modalities.
   * Collects both **coarse session logs** (manual entries, CSV imports, Kechimochi/GSM sync) and **fine-grained event telemetry** (timestamped lines/pages/playback spans, explicit breaks, word-level dictionary lookups, and Anki mining events).
   * Runs a background Rust Japanese morphological tokenizer (`lindera`) and maintains a local AnkiConnect SQLite mirror for offline Kanji Grids, vocabulary novelty curves, lookup leech detection, and retention analytics.
2. **Phase 2 (Integrated Media Consumption — M6–M8c Implemented):**
   * **M6 (Media Asset Binding, Range Streaming & Reader Shell):** `MediaAssetStore` manages `in-place` local disk references (with streaming 64 KiB SHA-256 hashing), content-addressed `managed://<sha256>.<ext>` blobs, `http(s)://` stream URLs, and folder SHA-256/number relinking. `kyaru-media://` and `/api/v1/units/{uid}/media` serve RFC 7233 `206 Partial Content` streams (LAN-safe with local path redaction). `units.reader_progress_json` stores Hoshi-aligned EPUB/Manga/Playback state driving Dashboard **Continue Immersion** and `ReaderShell`.
   * **M7 (Clean-Room Hoshi-Compatible EPUB Reader Engine):** `src-tauri/src/epub.rs` and `src/reader/epub/*` deliver a clean-room EPUB 2/3 engine maintaining 100% schema compatibility with `HoshiEpubProgress` (`bookmark`, 5-color `highlights` with `textFurigana` & `note`, `sasayaki`, and appearance prefs). Supports non-destructive publisher/imprint/store bonus tag stripping on import/open, single/batch direct EPUB import (`EpubImportModal`), `vertical-rl` / `horizontal-tb` paginated & continuous views, full-text search, and live high-water-mark `kyaru:epub` telemetry.
   * **M8a (Interactive Manga / Mokuro Archive Viewer & Mokuro Catalog):** `src-tauri/src/manga.rs`, `src-tauri/src/mokuro_catalog.rs`, `src/reader/MokuroCatalogPanel.tsx`, and `src/reader/manga/*` deliver `.cbz`/`.zip`/`.mokuro`/legacy `_ocr/*.json` archive viewing with ZIP traversal/symlink/size caps, `Attached > Sibling > Embedded > None` OCR resolution, `kyaru-media://localhost/manga/<unitUid>/<pageIndex>` and `/api/v1/units/{uid}/manga*` + `/api/v1/manga/import/*` delivery (with `allow_lan = true` `403 FORBIDDEN` guards and `mokuroAssetUri` preservation), `mokuro.moe` / WebDAV catalog browsing and direct `.cbz`/`.mokuro` URL resolution inside `Import Manga`, RTL/LTR spread/single/long-strip reading, selectable Mokuro OCR overlays, full-text OCR search, and high-water-mark `kyaru:manga` telemetry.
   * **M8b (Watch Tab, `yt-dlp`, `librqbit` Torrents, `libmpv` Native Underlay & Watch Mining):** Dedicated `WatchView` tab with `VideoImportModal` (local video/subtitles, YouTube `yt-dlp` inspect/stream/download, and Desktop-only zero-seeding `librqbit` + Nyaa.si RSS search with live `kyaru-media://` / `kyaru-torrent://` streaming), single-window `libmpv` (`mpv_render_context`) GPU underlay with HTML5 `<video>` fallback via `useVideoEngine`, embedded MKV text subtitle extraction (`matroska-demuxer`), audio track switching, `lindera` UTF-16 transcript annotations, `@tanstack/react-virtual` transcript sidebar, SubMiner `ffmpeg` cue audio & WebP/Animated AVIF capture, and GSM-style **Update Last Card** (`Shift+M`).
   * **M8c (Unified Hachidori Dictionary & Hoshi-Reader-Android Progress Adapters):** **Hachidori** (`dictionary.rs`, `hachidori.rs`, `hachidori_shims/`) runs in Relay mode (`127.0.0.1:19633`) or zero-fork embedded Wasm mode (`19638` with response-time `chrome.*`/fetch-relay shims), powering `DictionaryPopup` across EPUB/Manga/Watch; `hoshi_android.rs` + `HoshiAndroidSyncPanel.tsx` sync `UnitReaderProgress` and sessions with **Hoshi-Reader-Android** via Google Drive (`Hoshi Reader/state/`, `drive.file` scope), Local/Syncthing folders, and `.hoshi`/`.zip`/`ttu` backup archives.
   * All Phase 2 readers/players and the dictionary bridge emit the exact same `ReadingEvent`, `BreakEvent`, `LookupEvent`, and `MiningEvent` payloads directly into Rust's `LiveSessionTracker` and `TelemetryIngestor`.

### 1.2 Architectural Lineage (GSM vs. Kechimochi vs. Kyaru)

| Concern | GameSentenceMiner (GSM) | Kechimochi | Kyaru (Unified Design) |
| :--- | :--- | :--- | :--- |
| **Runtime & Storage** | Electron + Python + SQLite WAL (single-writer priority queue) | Tauri v2 (Rust) + Vanilla TS + 2-file SQLite (`user.db` + `shared_media.db`, rollback journal) | **Tauri v2 (Rust) + React/TS + single `kyaru.db` in WAL mode** with 3-lane priority writer queue |
| **Media Hierarchy** | Flat `games` table (`obs_scene_name` + UUID) | Flat `shared.media` with `UNIQUE(title, variant)` + `milestones` | **Two-level `works -> units`** (Series/Work + optional Volumes/Episodes) with `(title, variant)` uniqueness & private UUIDs |
| **Tagging & Attributes** | `genres` / `tags` JSON arrays on `games` | Schema-less `extra_data` JSON (`""` = boolean tag, leading-number inference, DNF filters) | **Hybrid:** First-class relational `tags` (`genre`/`tag`/`custom`) for rollups + `extra_data` facets for dynamic DNF filter/sort |
| **Telemetry Granularity** | Raw `game_lines` events + adaptive 2.5x median speed + `reading_breaks` | Session-level `activity_logs` (`duration_minutes`, `characters`, `day`/`month`/`year` precision) | **Unified Two-Tier:** First-class `sessions` (with `day`/`month`/`year` precision) + optional fine-grained `reading_events`, `lookup_events`, `mining_events` |
| **Time & Day Rollover** | Split: `04:00` rollover on Today overlay vs `00:00` on `daily_stats_rollup` | Calendar date (`YYYY-MM-DD`) | **Unified `logical_stats_date(ts, tz, rollover_hour)`** across live stats, rollups, and queries + `rollup_config_hash` staleness tracking |
| **Speed & Lookup Time** | Single active time (brief lookups absorbed in 2.5x cap); global CPH | Manual/wall-clock minutes; per-`content_type` speed | **Dual Time Accounting** (`active_reading_seconds` vs `lookup_seconds`) + **Category/Subcategory-Isolated Speeds** (Reading Novel/Prose CPH, Reading Manga PPH/CPH, Playing VN CPH, Watching & Listening study/runtime ratio) |
| **NLP & Anki** | Out-of-process MeCab + `word_stats_cache` triggers + AnkiConnect SQLite mirror | None | **In-process Rust `lindera` worker** (`DbPriority::Low`) + `word_stats_cache` + **Lookup Leech** & **Relookup** analytics + AnkiConnect SQLite mirror |
| **Multi-Device Sync** | Incremental line outbox to custom cloud relay | Google Drive `appDataFolder` 3-way aggregate snapshot merge + SHA-256 cover blobs | **Pluggable `SyncTransport` 3-way merge** (Local/Syncthing Folder + Google Drive `appDataFolder`) with split aggregate snapshot + immutable content-addressed event chunks |

### 1.3 System Topology

```mermaid
flowchart TD
    Ingest["Event Ingress (Built-in UI / HTTP /api/v1 & /api/*)"] --> Clean["Text Normalizer & Revision Ledger"]
    Clean --> Speed["Speed Layer: LiveSessionTracker (In-Memory)"]
    Speed -->|WebSocket / Tauri Events| LiveUI["Live Dashboard & External Overlays"]

    Clean -->|"DbPriority::High"| DB[("kyaru.db (SQLite WAL + Priority Writer)")]
    DB -->|"DbPriority::Low"| NLP["Background Lindera Tokenizer"]
    DB -->|"DbPriority::Low"| Anki["AnkiConnect Mirror Sync"]
    DB -->|"DbPriority::Low"| Rollup["Daily / Work / Tag Rollup Builder"]

    Anki --> DB
    NLP --> DB
    Rollup --> DB

    DB --> Combiner["Hybrid Query Combiner (Rollups <= Yesterday + Live Today)"]
    Combiner --> Services["Hexagonal AppServices Contract (Desktop IPC / Web REST)"]
    Services --> UI["3-Pillar React UI (Library / Watch / Stats + Settings)"]

    DB <-->|"3-Way Snapshot + Event Chunks"| Sync["SyncOrchestrator (Pluggable SyncTransport)"]
```

---

## 2. Stack, Hexagonal Runtime & CachyOS/Hyprland Desktop Integration

### 2.1 Core Technology Stack

* **Backend (`src-tauri/`):**
  * **Framework:** Tauri v2 (`tauri` with `macos-private-api`), sharing its core library crate with a standalone Axum binary (`src-tauri/src/bin/web_server.rs`) for self-hosted Web mode.
  * **Persistence:** `rusqlite` (`bundled`, `functions`, `backup`) managing a single `kyaru.db`.
  * **Async & HTTP:** `tokio`, `tokio-util`, `axum` (`ws`), `tower-http` (`cors`), `reqwest` (`rustls-tls`, `stream`, no system proxy on local/SSRF-guarded paths).
  * **Japanese NLP & Text:** `lindera` (`embed-ipadic`) for zero-external-dependency morphological analysis, `unicode-normalization` (NFC storage keys for Hoshi Android parity), `quick-xml`, `regex`.
  * **Media, Torrents & Native Video:** `librqbit` (`9.1`, `rust-tls`, `disable-upload` so uploading/seeding is compiled out), `libloading` (dynamic runtime loading of `libmpv` v2 without compile-time linking), `matroska-demuxer` (embedded MKV text subtitle extraction), plus optional runtime binaries (`libmpv`, `ffmpeg` for MP3/Opus/Animated AVIF watch mining, `yt-dlp` for YouTube inspection/streaming/downloading).
  * **Utilities:** `serde` / `serde_json`, `flate2`, `sha2`, `hex`, `uuid` (`v4`, `v5`), `chrono` + `chrono-tz`, `image` (`jpeg`, `png`, `webp`, `gif`), `zip` (`deflate-flate2`), `csv`, `base64`, `futures-util`, `tempfile`.
* **Frontend (`src/`):**
  * **UI & State:** React 19, TypeScript (`strict: true`), Vite.
  * **Styling:** Tailwind CSS v4 + CSS custom-property theme tokens (`--bg-base`, `--surface-1`, `--accent`, etc.) supporting dark/light modes and custom/Noctalia palettes.
  * **Visualization & Virtualization:** `@tanstack/react-virtual` (virtualizing Kanji Grid, large libraries, and the Watch player transcript sidebar), Apache ECharts or uPlot for time-series/speed charts, and custom SVG 365-day heatmaps.

### 2.2 Hexagonal `AppServices` Contract (`src/services/types.ts`)

Following Kechimochi's strict adapter pattern, **no React component or domain helper outside `src/services/desktop.ts` may import from `@tauri-apps/*`**. Every feature talks exclusively to `AppServices` resolved once at boot via `initServices()`:

```typescript
export interface AppServices {
  // Library & Tagging
  getLibrarySnapshot(req?: LibrarySnapshotRequest): Promise<LibrarySnapshot>;
  getWorkDetail(workUid: string): Promise<WorkDetail>;
  createWork(input: CreateWorkInput): Promise<WorkDetail>;
  updateWork(input: UpdateWorkInput): Promise<WorkDetail>;
  applyMetadataImport(input: ApplyMetadataImportInput): Promise<WorkDetail>;
  deleteWork(workUid: string): Promise<void>;
  upsertUnit(unit: UpsertUnitInput): Promise<Unit>;
  deleteUnit(unitUid: string): Promise<void>;
  setWorkTags(workUid: string, tagUids: string[]): Promise<void>;

  // Telemetry & Statistics
  getDashboardSnapshot(req: DashboardSnapshotRequest): Promise<DashboardSnapshot>;
  getDashboardRange(req: DashboardRangeRequest): Promise<DashboardRangeResponse>;
  getLiveStats(): Promise<LiveStatsSnapshot>;
  subscribeLiveStats(cb: (snap: LiveStatsSnapshot) => void): Promise<() => void>;
  logManualSession(input: ManualSessionInput): Promise<Session>;
  deleteSession(sessionUid: string): Promise<void>;

  // Linguistic, Lookup & Anki
  getKanjiGrid(filter: StatsScopeFilter): Promise<KanjiGridResponse>;
  getKanjiDetail(character: string): Promise<KanjiDetailResponse>;
  getVocabularyNovelty(filter: StatsScopeFilter): Promise<VocabNoveltyResponse>;
  getLookupCandidates(params: LookupCandidatesQuery): Promise<LookupCandidateRow[]>;
  triggerAnkiSync(full?: boolean): Promise<AnkiSyncSummary>;

  // Goals & Projections
  getGoalsDashboard(): Promise<GoalsDashboardResponse>;
  upsertGoal(goal: GoalInput): Promise<Goal>;
  deleteGoal(goalUid: string): Promise<void>;

  // Metadata Proxy & Covers
  fetchExternalText(url: string, method: "GET" | "POST", body?: string, headers?: Record<string, string>): Promise<string>;
  downloadAndStoreCover(url: string, headers?: Record<string, string>): Promise<string>; // returns sha256
  loadCoverUrl(sha256: string): Promise<string | null>;

  // Sync, CSV & Backups
  getSyncStatus(): Promise<SyncStatus>;
  runSync(): Promise<SyncActionResult>;
  getSyncConflicts(): Promise<SyncConflictView[]>;
  resolveSyncConflict(index: number, token: string, resolution: SyncConflictResolution): Promise<SyncActionResult>;
  analyzeMediaCsv(csvBytes: Uint8Array): Promise<MediaConflict[]>;
  applyMediaCsv(selections: MediaCsvImportSelection[]): Promise<number>;
  exportFullBackup(): Promise<boolean>;
  importFullBackup(zipBytes: Uint8Array): Promise<void>;
}
```

### 2.3 CachyOS / Hyprland Desktop Constraints

Verified against `~/.config/hypr/config/windowrules.lua`:
1. **Window Title Invariant:** `windowrules.lua` matches `title = "^(File Upload|Choose wallpaper|Library)(.*)$"` and `title = "^(.*dialog.*)$"` to force windows into floating mode. Therefore, Kyaru's OS window title **must** remain `"Kyaru"` or `"Kyaru — <View>"` (for example, `"Kyaru — Media Collection"` — never starting with `"Library"` and never containing `"dialog"`).
2. **Tiling-First Chrome:** `windowrules.lua` sets `suppress_event = "maximize"` globally (`class = ".*"`). On Linux/Wayland, Kyaru uses native/tiling-friendly window behavior without fake Windows-style minimize/maximize titlebar buttons.

---

## 3. SQLite Concurrency, Versioning & Complete Data Model

### 3.1 Single-File WAL + Three-Lane Priority Writer Queue

Unlike Kechimochi's two-file rollback-journal bundle, Kyaru stores all local state in **one unified `kyaru.db` file** configured with:
* `PRAGMA journal_mode = WAL;`
* `PRAGMA synchronous = FULL;`
* `PRAGMA foreign_keys = ON;`
* `PRAGMA busy_timeout = 30000;`
* `PRAGMA wal_autocheckpoint = 1000;`
* `PRAGMA journal_size_limit = 67108864;` (64 MiB)

A single-file WAL database provides atomic transactions across library, telemetry, NLP, and rollup tables while allowing concurrent per-thread `PRAGMA query_only = ON` readers alongside a **single dedicated writer thread** consuming a 3-lane priority queue:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DbPriority {
    High = 0,   // Interactive UI mutations & live /api/v1/events/* ingress
    Normal = 50, // Metadata/CSV imports & manual sync actions
    Low = 100,  // Background lindera tokenization, AnkiConnect sync, rollup rebuilds
}
```

### 3.2 Startup Versioning Guard

Before opening a writable connection or applying persistent pragmas, startup inspects `PRAGMA user_version` in read-only mode (`OpenFlags::SQLITE_OPEN_READ_ONLY`):
1. If `db_version > CURRENT_SCHEMA_VERSION`, abort cleanly with an upgrade-required error **without** touching journal mode or running migrations.
2. If `db_version < CURRENT_SCHEMA_VERSION`, execute sequential `vN_to_vN+1` migrations inside an explicit transaction and stamp `PRAGMA user_version` only after completion.
3. Fresh installs execute `SCHEMA_V1_SQL` + `SCHEMA_V2_MIGRATION_SQL` directly and stamp `CURRENT_SCHEMA_VERSION = 2`.

### 3.3 Dual-Boundary Identity Rule

* **Human / CSV Boundary:** `works` are identified exclusively by `(title, variant)` (where `variant = ''` is an explicit blank variant). `units` are identified by `(work_title, work_variant, unit_kind, number_label, title)`. Internal integer IDs and UUIDs **never** cross CSV import/export boundaries.
* **Internal & Sync Boundary:** Every syncable entity (`works`, `units`, `tags`, `milestones`, `sessions`, `reading_events`, `reading_breaks`, `lookup_events`, `mining_events`, `goals`) carries an immutable `uid TEXT NOT NULL UNIQUE` (UUIDv4 on creation; deterministic UUIDv5 when importing legacy records without UIDs).

### 3.4 Entity-Relationship Diagram

```mermaid
erDiagram
    works ||--o{ units : "contains"
    works ||--o{ work_tags : "tagged with"
    tags ||--o{ work_tags : "applied to"
    works ||--o{ milestones : "tracks"
    works ||--o{ sessions : "logged in"
    units ||--o{ sessions : "scoped to"
    sessions ||--o{ reading_events : "records"
    sessions ||--o{ reading_breaks : "pauses"
    sessions ||--o{ lookup_events : "records"
    sessions ||--o{ mining_events : "records"
    reading_events ||--o{ word_occurrences : "tokenizes into"
    words ||--o{ word_occurrences : "appears in"
    words ||--o{ lookup_events : "looked up"
    words ||--o{ word_anki_links : "linked to"
    anki_notes ||--o{ word_anki_links : "covers"
```

### 3.5 Complete SQLite DDL (`CURRENT_SCHEMA_VERSION = 2`)

```sql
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
    extra_data TEXT NOT NULL DEFAULT '{}', -- Canonical JSON object for Kechimochi-style facets & Source links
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
    -- Phase 2 Consumption Extensions (unused in Phase 1, zero migration needed later)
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
    date TEXT, -- Optional YYYY-MM-DD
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
    source TEXT NOT NULL DEFAULT 'manual', -- 'manual', 'csv', 'http:kechimochi', 'http:telemetry', 'reader:epub', 'player:anime'
    source_external_id TEXT NOT NULL DEFAULT '',
    category TEXT NOT NULL CHECK (category IN ('Watching', 'Listening', 'Reading', 'Playing')),
    started_at_ms INTEGER,
    ended_at_ms INTEGER,
    anchor_date TEXT NOT NULL CHECK (anchor_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' AND date(anchor_date) IS NOT NULL), -- YYYY-MM-DD (logical date or period start anchor)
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
    logical_date TEXT NOT NULL, -- Precomputed YYYY-MM-DD in logical rollover day
    raw_text TEXT NOT NULL DEFAULT '',
    cleaned_char_count INTEGER NOT NULL DEFAULT 0 CHECK (cleaned_char_count >= 0),
    pages_delta INTEGER NOT NULL DEFAULT 0 CHECK (pages_delta >= 0),
    media_position_ms INTEGER,
    revision INTEGER NOT NULL DEFAULT 1,
    tokenized INTEGER NOT NULL DEFAULT 0 CHECK (tokenized IN (0, 1)),
    source TEXT NOT NULL DEFAULT 'live',
    external_line_id TEXT,
    normalized_hash TEXT NOT NULL DEFAULT '',
    token_count INTEGER NOT NULL DEFAULT 0 CHECK (token_count >= 0),
    unique_word_count INTEGER NOT NULL DEFAULT 0 CHECK (unique_word_count >= 0),
    anki_note_id INTEGER
);

CREATE INDEX idx_reading_events_time ON reading_events(timestamp_ms);
CREATE INDEX idx_reading_events_date_work ON reading_events(logical_date, work_id);
CREATE INDEX idx_reading_events_session_time ON reading_events(session_uid, timestamp_ms);
CREATE INDEX idx_reading_events_work_unit ON reading_events(work_id, unit_id);
CREATE INDEX idx_reading_events_untokenized ON reading_events(tokenized) WHERE tokenized = 0;
CREATE UNIQUE INDEX idx_reading_events_source_ext ON reading_events(source, external_line_id) WHERE external_line_id IS NOT NULL;
CREATE INDEX idx_reading_events_norm_hash ON reading_events(normalized_hash) WHERE normalized_hash != '';
CREATE INDEX idx_reading_events_anki_note ON reading_events(anki_note_id) WHERE anki_note_id IS NOT NULL;

CREATE VIRTUAL TABLE reading_events_fts USING fts5(
    raw_text,
    content='reading_events',
    content_rowid='id',
    tokenize='trigram'
);

CREATE TABLE reading_breaks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL UNIQUE,
    session_uid TEXT NOT NULL REFERENCES sessions(uid) ON DELETE CASCADE,
    timestamp_ms INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('pause', 'lookup_open', 'lookup_close', 'window_unfocus'))
);

CREATE INDEX idx_reading_breaks_session_time ON reading_breaks(session_uid, timestamp_ms);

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
    fields_json TEXT NOT NULL DEFAULT '{}', -- Allowlisted fields only (word_field, sentence_field)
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
    review_id TEXT PRIMARY KEY, -- "{card_id}_{review_time_ms}"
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

-- Triggers maintaining word_stats_cache incrementally across INSERT, UPDATE, and DELETE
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
    logical_date TEXT PRIMARY KEY, -- YYYY-MM-DD (only persisted for date < today)
    rollup_config_hash TEXT NOT NULL,
    prose_chars INTEGER NOT NULL DEFAULT 0,
    prose_reading_seconds REAL NOT NULL DEFAULT 0.0,
    manga_chars INTEGER NOT NULL DEFAULT 0,
    manga_pages INTEGER NOT NULL DEFAULT 0,
    manga_reading_seconds REAL NOT NULL DEFAULT 0.0,
    av_chars INTEGER NOT NULL DEFAULT 0,
    av_active_seconds REAL NOT NULL DEFAULT 0.0,
    av_media_seconds REAL NOT NULL DEFAULT 0.0,
    interactive_chars INTEGER NOT NULL DEFAULT 0,
    interactive_active_seconds REAL NOT NULL DEFAULT 0.0,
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
    PRIMARY KEY (logical_date, work_id, unit_id_or_zero)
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
    end_date TEXT, -- NULL for open-ended/daily-recurring goals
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

-- Automatic tombstone triggers (including ON DELETE CASCADE children); suppressed during remote snapshot replace via settings('__sync_suppress_tombstones' = '1')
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
```

---

## 4. Core Time, Adaptive Speed & Rollup Engine

### 4.1 Unified Logical Day Rollover (`logical_stats_date`)

GSM's `04:00` Today-overlay vs `00:00` historical-rollup mismatch is eliminated at the core:
* Every timestamp is stored as UTC epoch milliseconds (`i64`).
* A single pure Rust function `logical_stats_date(timestamp_ms: i64, tz: Tz, rollover_hour: u8) -> NaiveDate` converts `timestamp_ms` into local wall-clock time in `tz` (handling DST transitions cleanly), subtracting 1 calendar day if `local_time.hour() < rollover_hour` (default `4`).
* Both `LiveSessionTracker` and `daily_rollups` key every bucket by `logical_stats_date`.
* **`rollup_config_hash`:** Each `daily_rollups` row records a SHA-256 hash of `(day_rollover_hour, session_gap_seconds, adaptive_tolerance, max_lookup_credit_seconds, regex_out_repetitions, extra_punctuation_regex, timezone_id)`. On startup or config save, any historical date whose hash differs is queued at `DbPriority::Low` for incremental rebuild.

### 4.2 Text Cleaning & Revision Ledger

* `clean_text_for_stats` strips all Unicode punctuation, symbols, and whitespace (`[\p{P}\p{S}\p{Z}]` + optional user `extra_punctuation_regex`), and optionally clamps hook/OCR stutters of 3+ consecutive repeats (`(.+?)\1{2,}` → `\1\1\1`).
* **Deferred Next-Event Attribution:** `LiveSessionTracker` credits event $i$'s cleaned character count $c_i$ and reading duration only when event $i+1$ arrives (preventing instantaneous `Chars/Hour` spikes when a long paragraph renders).
* **Anti-Spike Guard:** Live speed returns `0` until `events_count >= 5` and `active_reading_seconds > 5.0`.
* **Revision Ledger:** `_line_ledger` keys by `event_uid` and stores `(revision, cleaned_char_count, credited, gap_index)`. Higher revisions (from two-pass OCR or progressive texthook updates) retroactively adjust `characters_read` and reprice the session duration without double-counting.
* **Clock-Paced Replay Deduplication:** For `Watching` and `Listening` sessions, `LiveSessionTracker` tracks seen `(media_position_ms, cue_hash)` spans per session so rewinding or replaying a subtitle cue still credits active listening time (`av_active_seconds`) and any new `LookupEvent`s without double-counting `cleaned_char_count` or duplicating `lindera` `word_occurrences`.

### 4.3 Dual Time Accounting (`active_reading_seconds` vs. `lookup_seconds`)

When the user opens a dictionary popup (`lookup_open` → `lookup_close` in `reading_breaks`, or `lookup_events.dwell_ms`), Kyaru separates dictionary time from reading time:
* Lookup intervals overlapping an inter-event gap $[t_i, t_{i+1})$ accrue to `lookup_seconds` (individually capped at `max_lookup_credit_seconds`, default `120.0s`) and are subtracted from the raw gap to yield the net reading gap $\Delta t_i^{\text{net}} = \max(0.0,\ (t_{i+1} - t_i) - \text{lookup\_overlap}_i)$.
* **Immersion Goals** count `total_immersion_seconds = active_reading_seconds + lookup_seconds`.
* **Pure Reading Speed** divides only by `active_reading_seconds`, preventing heavy vocabulary lookup sessions from artificially depressing reading speed.

### 4.4 Self-Calibrating Adaptive Per-Span Cap

1. Usable pace samples filter to `c_i >= 5` and `1.0 <= net_gap <= 300.0` (never filtered by the adaptive cap itself, avoiding fast-bias feedback loops).
2. The session's `median_cps` is the median of usable `c_i / net_gap` samples.
3. Each net gap is capped at $2.5\times$ its expected duration at the session median (falling back to `3.0s/char` until a median exists, floored at `2.0s` for non-empty events and hard-capped at `300.0s`):

$$
\text{credited}_i = \min\left(\Delta t_i^{\text{net}},\ \min\left(300.0,\ \max\left(2.0,\ \frac{c_i}{\text{median\_cps}} \times 2.5\right)\right)\right)
$$

4. `LiveSessionTracker` retains raw `(net_gap, c_i)` pairs in memory so every new event **reprices earlier gaps in the active session** as `median_cps` converges.
5. Gaps exceeding `session_gap_seconds` (default `1800s`), crossing a `pause`/`window_unfocus` break (checked via binary search), or interrupted by switching to another work (`Work A → Work B → Work A`) close the current reading run and receive `0` time credit.
6. **Text-Paced vs. Clock-Paced Playback Accounting:** `Reading` and `Playing` sessions use the $2.5\times$ median CPS cap above on inter-event gaps. In contrast, `Watching` and `Listening` sessions receiving playback heartbeats (`media_duration_delta_ms` / playback speed while `!paused && focused`) accrue wall-clock `av_active_seconds` and `av_media_seconds` ($\Delta t_{\text{wall}} \times \text{playback\_speed}$) through dialogue-free scenes, halting immediately on `BreakEvent(pause | window_unfocus)` (falling back to session/gap duration when external logs omit heartbeats).

### 4.5 Category/Subcategory-Isolated Speeds & Lambda Combiner Algebra

* **Reading — Novel / Prose:** `chars/hour`; work/unit completion ETA computes `(target_chars - chars_read) / prose_cph`.
* **Reading — Manga:** `pages/hour` and `chars/hour` tracked in dedicated rollup columns, never blended into Novel/Prose CPH.
* **Watching & Listening:** Track `media_duration_seconds` alongside `active_immersion_seconds` to report **Study-to-Runtime Ratio** (e.g., `1.35x` when pausing frequently to mine, or `0.85x` at 1.2x playback).
* **Playing — Visual Novel vs. JRPG / Game:** Hooked `Visual Novel` CPH is tracked separately from unhooked `JRPG / Videogame` immersion hours.
* **Lambda Query Combiner:** Historical dates (`logical_date < today`) read pre-aggregated `daily_rollups` / `work_daily_rollups` / `tag_daily_rollups`; `today` is computed live from `sessions` + `reading_events` and merged using exact algebraic rules (`SUM` for counts/chars/time, `MAX` for peak speed/longest session, non-zero `MIN` for shortest session, **active-time-weighted mean** for reading speeds, and set union for unique works).

---

## 5. Hybrid Media Tagging, `extra_data` Facets & Multi-Stage Sorting

1. **First-Class Multi-Valued Tags (`tags` + `work_tags`):**
   * Supports namespaced tags (`genre`, `tag`, `custom`) with optional colors.
   * Powers clickable filter pills and `tag_daily_rollups` so users can chart immersion hours, reading speed, lookup density, and mined cards by genre/tag.
2. **Kechimochi-Style `extra_data` Facets:**
   * Stored as canonical JSON `Record<string, string>` with case-insensitive key lookup.
   * Empty-string values (`{"NSFW": ""}`) are auto-indexed as ad-hoc boolean tags; non-empty values are dynamically typed across the library via leading-number parsing (`/^[+-]?(?:\d{1,3}(?:,\d{3})+|\d+)(?:\.\d+)?/`) into `'numeric'` vs `'text'`.
   * **Reserved Semantic Keys:** `"Source (<Provider>)"` enables one-click metadata refresh; `"Character count"` and `"Reading speed"` provide manual overrides when unset on typed columns; `"gsm_sync"` is preserved untouched for GSM compatibility.
3. **DNF Filter Engine & Multi-Stage Schwartzian Sort:**
   * Filter bar evaluates left-associative `AND`/`OR` chains with per-rule negation across built-in fields, `tags`, and `extra_data` facets.
   * `applyLibrarySort()` pre-decorates each work with pinned tier ranks (`keepArchivedLast`, `keepOngoingFirst`) followed by $N$ user-configured sort stages (built-in metrics or `extra_data` fields, pushing missing values last, with `variant` tie-breaking).

---

## 6. Metadata Importer Registry & Hardened Rust Fetch Proxy

### 6.1 SSRF & DNS-Rebinding Hardened Proxy (`src-tauri/src/remote_fetch.rs`)

All external metadata requests and cover downloads flow through Rust's `fetch_public()`:
* Disables system proxies (`.no_proxy()`), validates `http`/`https` without embedded credentials, and resolves DNS upfront via `tokio::net::lookup_host`.
* Rejects all non-public IPv4/IPv6 ranges (loopback, RFC1918, link-local, CGNAT `100.64.0.0/10`, multicast, NAT64 `64:ff9b::/96`, IPv4-mapped IPv6).
* **Pins validated `SocketAddr`s into `reqwest::ClientBuilder::resolve_to_addrs`** to prevent DNS-rebinding attacks.
* Manually follows up to 5 redirects (re-validating IPs at each hop and stripping caller headers on cross-origin redirects), enforces streaming byte caps (`10 MiB` text / `25 MiB` binary), and sniffs image magic bytes (`image::guess_format`) before writing covers to `covers/<sha256>.<ext>`.

### 6.2 Phase 1 Metadata Importers (`src/importers/*`)

| Provider | Transport | Key Capabilities |
| :--- | :--- | :--- |
| **Jiten.moe** | REST JSON API | Search + `/decks/<id>` import; `parentDeckId` fallback with `fieldSources: 'entireSeries'` provenance; **one-click Volume Unit Scaffolding** from `children` decks (populating `units` with per-volume `character_count` & difficulty). |
| **AniList** | GraphQL API | Search + `/anime/<id>` & `/manga/<id>` import; maps `NOVEL`/`MANGA`/`ANIME`, imports genres/tags into `work_tags`, populates `unit_count_target`. |
| **VNDB** | Kana JSON API v2 | Search + `/v<id>` import; BBCode sanitizer, earliest-release developer/publisher/date extraction, VN tags. |
| **Bookmeter** | HTML Scraper | Extracts Japanese book synopsis, page count, author, publisher, and cover from `bookmeter.com`. |
| **Backloggd** | HTML Scraper | Extracts videogame description, release date, platforms, genres, and cover from `backloggd.com`. |
| **DMM** | HTML Scraper | Extracts Japanese PC/digital release metadata, circle/maker, and cover from `dmm.co.jp`. |

### 6.3 Interactive Diff-Merge Modal

Scraped results never overwrite user data silently. The Diff-Merge modal diffs proposed `description`, `cover`, `tags`, `units`, and `extra_data` entries against current state—showing side-by-side `OLD → NEW` cover previews, strikethrough text diffs, and `(From Entire Series)` badges—letting the user cherry-pick checkboxes while stamping `Source (<Name>)` into `extra_data`.

---

## 7. Linguistic, Lookup Frequency & Anki Intelligence Engine

### 7.1 Background Rust Tokenizer (`src-tauri/src/nlp/tokenizer.rs`)

* Runs `lindera` on a dedicated bounded worker channel (`mpsc::channel(4096)`), persisting results at `DbPriority::Low`.
* Normalizes surface tokens to dictionary lemma + hiragana reading + POS (filtering punctuation/symbols); records `words.first_seen_ms`, `first_seen_event_uid`, and `first_seen_work_id` on first encounter; populates `word_occurrences` and `kanji_occurrences` (triggering incremental `word_stats_cache` updates); and marks `reading_events.tokenized = 1`.
* Backfill mode uses adaptive sleep throttling so large corpus imports never starve interactive UI queries.

### 7.2 Lookup Frequency & Leech / Mining-Candidate Analytics

* **Lookup Density Curves:** `lookups_per_1k_chars` (Prose/Manga) and `lookups_per_active_hour` (Audiovisual) tracked daily and across consecutive `units` (e.g., Volume 1 → Volume 10 comprehension decay).
* **High-Value Mining Candidates ("Lookup Leeches"):** Ranked SQL query over `word_stats_cache` + `words` (`lookup_count >= min_lookups AND in_anki = 0`) ordered by composite score combining `lookup_count`, `occurrence_count`, and `active_global_rank`, joined with the latest `lookup_events.context_sentence`.
* **Anki Effectiveness:** Computes `Lookup → Mined Conversion %` and **Post-Mining Relookup Rate** (lookups occurring *after* an Anki card's creation timestamp, surfacing leeches that are failing to stick).

### 7.3 Kanji Grid, Novelty Curves & Local AnkiConnect Mirror

* **Kanji Grid:** Virtualized grid with Zipf square-root color interpolation ($\sqrt{\text{freq} / \text{max\_freq}}$), Anki maturity overlay, JLPT/Joyo/Frequency sort presets, and click-to-inspect source sentences.
* **Vocabulary Novelty:** Global & per-work `new_words_per_10k_chars` and character-position bucketed discovery curves (`10k`, `25k`, `50k`, `100k` buckets).
* **Local AnkiConnect Mirror (`src-tauri/src/anki/sync.rs`):** Incremental + daily background sync (`notesInfo`, `cardsInfo`, `getReviewsOfCards` in 500/100 batches at `DbPriority::Low`, caching allowlisted `word_field` / `sentence_field` only) + `word_anki_links` joiner.

---

## 8. Local HTTP Telemetry API & GSM / Kechimochi Compatibility

### 8.1 Listener Security & Configuration (`src-tauri/src/http_server.rs`, `src-tauri/src/web_api.rs`)

* Disabled by default; desktop-configurable port (default `3031`), `127.0.0.1` Local vs `0.0.0.0` LAN bind, strict `Host`-header IP-class validation, explicit CORS origin allowlist, `X-Kyaru-API: 1` (or `X-Kechimochi-API: 1`) CSRF header check on non-JSON mutations, and `automation` vs `full` scopes. Every mutating request marks `SyncLifecycleStatus::Dirty`.

### 8.2 Native Telemetry Endpoints (`/api/v1/*`)

| Endpoint | Purpose |
| :--- | :--- |
| `POST /api/v1/events/reading` & `/reading/batch` | Ingest single or batched reading/page/playback events (`event_uid`, `revision`, `work_uid`/`title` + optional `variant`, `unit_uid` or `unit_number_label`, `raw_text`, `pages_delta`, `media_position_ms`, `timestamp_ms`, `external_line_id`, `anki_note_id`, `dedupe_consecutive`). Auto-resolves `(title, variant)` + `unit_number_label` onto scaffolded `units` so external `mpv` scripts and SubMiner hooks need no internal UIDs. Updates `LiveSessionTracker`, persists `reading_events`, and enqueues `lindera`. |
| `POST /api/v1/sentences/search`, `GET .../context`, `POST .../comprehension`, `.../cleanup/preview`, `.../bulk`, `.../export`, `.../gsm/preview`, `.../gsm/import` | Hybrid FTS5 `trigram` + kanji/lemma sentence search, surrounding context lines, `i+1` comprehension summary, noise cleanup preview/bulk edit, CSV/JSONL/Anki TSV export, and read-only GameSentenceMiner (`gsm.db`) history import. |
| `POST /api/v1/events/heartbeat` | Record clock-paced `Watching` / `Listening` playback deltas (`media_duration_delta_ms`, `playback_speed`, `paused`, `focused`, `media_position_ms`) for dialogue-free scenes. |
| `POST /api/v1/events/break` | Record `pause`, `lookup_open`, `lookup_close`, or `window_unfocus` break boundary. |
| `POST /api/v1/events/lookup` | Record dictionary lookup (`headword`, `reading`, `surface`, `context_sentence`, `dwell_ms`), auto-resolving `word_id`. |
| `POST /api/v1/events/mining` | Link an `anki_note_id` to an active `reading_event_uid` / `lookup_event_uid`. |
| `POST /api/v1/anki-proxy` | Optional local AnkiConnect relay forwarding allowlisted actions (`addNote`, `storeMediaFile`, `updateNoteFields`, `guiBrowse`, etc.) to `127.0.0.1:8765` (dedicated loopback `reqwest::Client`) while keeping destructive Anki actions blocked in automation scope. Records `MiningEvent`s and injects cue audio + WebP/Animated AVIF media for built-in mining and **Update Last Card**. |
| `GET /api/v1/stats/live` & `WS /api/v1/ws/live` | Real-time session stats + throttled live goals stream for external overlays, mpv scripts, or Yomitan bridges. |
| `GET/POST/PUT/DELETE /api/v1/works`, `/units`, `/sessions`, `/goals` | Full CRUD automation surface. |
| **Phase 2 (`ApiScope::Full` only):** `/api/v1/watch/*`, `/api/v1/video/*`, `/api/v1/units/{uid}/{subtitles,video-stream,epub,manga,media}`, `/api/v1/manga/catalog*`, `/api/v1/dictionary/*`, `/hachidori/*`, `/api/v1/hoshi-android/*` | Watch shelf, subtitle annotation/extraction, cue audio/AVIF capture, `yt-dlp` YouTube inspect/import, Mokuro Catalog, Hachidori Relay + embedded runtime proxy, and Hoshi-Reader-Android adapters (with `allow_lan` `403 FORBIDDEN` guards and local path redaction). BitTorrent routes are **desktop IPC only** and are never exposed over HTTP. |

### 8.3 Drop-In Kechimochi Compatibility Shim (`/api/*`)

Exposes `/api/version`, `/api/media`, `/api/media/:id`, `/api/logs`, `/api/logs/:id`, and `/api/covers/:media_id`, mapping Kechimochi `Media` ↔ Kyaru `works` and `ActivityLog` ↔ `sessions(source = 'http:kechimochi')`. Preserves `extra_data["gsm_sync"]` and `[GSM sync:...]` log markers verbatim so **GameSentenceMiner's built-in Kechimochi sync works against Kyaru out of the box**.

---

## 9. Pluggable 3-Way Multi-Device Sync & Backup Architecture

### 9.1 `SyncTransport` Trait (`src-tauri/src/sync/transport.rs`)

```rust
#[async_trait]
pub trait SyncTransport: Send + Sync {
    async fn list_files(&self, prefix: &str) -> Result<Vec<RemoteFileMeta>, SyncError>;
    async fn get_bytes(&self, key: &str) -> Result<Option<(Vec<u8>, String)>, SyncError>; // (bytes, etag)
    async fn put_bytes_cas(
        &self,
        key: &str,
        bytes: &[u8],
        expected_etag: Option<&str>,
    ) -> Result<String, SyncError>; // returns new etag or LostRace
    async fn delete_file(&self, key: &str) -> Result<(), SyncError>;
}
```

Two implementations ship on the `SyncTransport` trait:
1. **`LocalFolderTransport`:** Syncs against any local/mounted folder (ideal for **Syncthing**, NAS, or rclone) using temp-file + `fsync` + atomic rename.
2. **`GoogleDriveTransport`:** Syncs Kyaru state privately inside Google Drive `appDataFolder` via loopback OAuth 2.0 + PKCE (`S256`) with tokens stored strictly outside `kyaru.db` in `<app_data_dir>/sync/google_drive_auth.json` (`0o600` on Unix). Also requests `drive.file` (`DRIVE_COMBINED_SCOPES`) so `hoshi_android.rs` can read/upsert `Hoshi Reader/state/<syncKey>.json` for Hoshi-Reader-Android sync.

### 9.2 Split Aggregate Snapshot + Content-Addressed Blobs & Event Chunks

* `kyaru-manifest-<profile_id>.json`: Small pointer with `sync_protocol_version`, `db_schema_version`, `snapshot_id`, `snapshot_sha256`, monotonic `remote_generation`, and `last_writer_device_id`.
* `kyaru-snapshot-<id>.json.gz`: Aggregate-root tree (`works[work_uid]` with scalar fields, `tags`, sorted `extra_data`, child `units[unit_uid]`, `sessions[session_uid]`, `milestones[milestone_uid]`), plus `goals`, `settings`, `sync_tombstones`, and `event_chunk_index`.
* `kyaru-blob-<sha256>`: Immutable cover image blobs materialized atomically to `covers/<sha256>.<ext>`.
* `kyaru-events-<sha256>.json.gz`: Immutable content-addressed batches of `reading_events`, `reading_breaks`, `lookup_events`, and `mining_events`. Receiving devices fetch only missing chunks, merge by `event.uid` minus `sync_tombstones`, and run local `lindera` tokenization + rollup rebuilds on newly ingested dates.

### 9.3 Three-Way Merge Rules & Crash-Consistent Journal

* **3-Way Merge (`base`, `local`, `remote`):**
  * Scalar fields and `extra_data` keys merge independently (raising `MediaFieldConflict` / `ExtraDataEntryConflict` only when both devices edit the same field/key to different values).
  * `work_tags`, `units`, `sessions`, and `milestones` merge by `uid` with tombstones; `DeleteVsUpdate` prompts `RespectDelete` vs `Restore`.
  * Whitelisted `settings` resolve deterministically via Last-Writer-Wins `(updated_at, device_id)`.
  * **`DuplicateWorkIdentity` Collision Guard:** If two devices offline-create the same `(title, variant)` under distinct `work_uid`s, sync pauses before touching SQLite and prompts the user to either **Merge Histories** under one canonical UID or **Rename/Re-Variant** one entry.
* **Crash-Consistent Journal & Live-Edit Rebase:**
  * `sync/pending_sync_state.json.gz` persists `local_baseline`, `merged_snapshot`, `remote_base_snapshot`, and `PendingSyncPhase`.
  * SQLite snapshot application writes a non-synced commit marker (`__sync_apply_commit_marker` with `operation_id` and cover hashes) inside the DB transaction so crash recovery resumes cover materialization idempotently, and live UI edits made while resolving conflicts rebase cleanly against `local_baseline`.
  * Any destructive recovery (`replace_local_from_remote` / `force_publish_local`) creates an emergency ZIP backup (`manifest.json`, atomic `kyaru.db` snapshot, `covers/`) first.

---

## 10. 4-Tab Phase 1 UI Architecture, Repo Layout & Phased Roadmap

### 10.1 Navigation Surfaces

1. **Library (`BookshelfView`, `"Kyaru — Bookshelf"`):** 100% stat-free bookshelf for active bound `Reading` EPUB/Manga units, owning **`Import Novel`**, **`Import Manga`** (including **Mokuro Catalog**), `MediaAssetBindModal`, `Relink Folder`, and launching `ReaderShell`.
2. **Watch (`WatchView`, `"Kyaru — Watch"`):** Stat-free video shelf + **Continue Watching** owning **`Import Video`** (Local files/subtitles, YouTube `yt-dlp` inspect/stream/download, and Desktop-only zero-seeding BitTorrent + Nyaa search), Downloads drawer, `Relink Folder`, and launching `VideoPlayer` inside `ReaderShell`.
3. **Stats (`StatsView`, `"Kyaru — Stats"`):** 6-tab analytics workspace in order — `Overview | Media | Goals | Vocab | Sentences | Anki Stats` (with Kanji Grid & Novelty folded into `Vocab`). **Stats → Media** embeds `LibraryView` + `WorkDetailView` across all 4 categories with manual `Add Work`, 6-provider Import/Refresh Diff-Merge modal, per-work `Log Session`, speed overrides, and telemetry (zero Reader/Watch import/bind/relink controls).
4. **Settings, Integrations & Sync (Drawer/Modal):** `day_rollover_hour` & adaptive timer tuning, Theme/Noctalia palette editor, AnkiConnect mapping & sync trigger, Local HTTP API controls, Hachidori Dictionary mode (Relay vs Embedded Wasm runtime), Watch Mining & Audio Timing settings, 3-way multi-device sync + conflict resolution + **Hoshi-Reader-Android** progress adapters, ZIP Backup/Restore & OCC CSV import/export.

### 10.2 Repository Structure

```text
Kyaru/
├── AGENTS.md
├── ARCHITECTURE.md
├── docs/
├── package.json
├── tsconfig.json
├── vite.config.ts
├── src/
│   ├── main.tsx
│   ├── App.tsx
│   ├── bookshelf/                # Stat-free Reading bookshelf (EPUB/Manga, Import, Bind, Relink)
│   ├── components/               # Shared UI components (logo, modals)
│   ├── dashboard/                # 6-tab StatsView, Today card, Heatmaps, Activity Flow
│   ├── dictionary/               # Hachidori DictionaryPopup, Relay & embedded Wasm runtime bridge
│   ├── goals/                    # Daily/Deadline Goals, Easy Days, 30-day Projections
│   ├── importers/                # Jiten, AniList, VNDB, Bookmeter, Backloggd, DMM + Diff-Merge modal
│   ├── library/                  # Stats -> Media catalog (LibraryView) & WorkDetailView
│   ├── linguistics/              # Kanji Grid, Vocab Novelty, Sentences, Lookup Leeches, Anki Analytics
│   ├── reader/                   # ReaderShell, BindModal, EpubImportModal, MokuroCatalogPanel, epub/*, manga/*
│   ├── services/                 # AppServices contract (types, index, desktop, web, mock, mockEpub, mockManga)
│   ├── settings/                 # Telemetry/Anki/HTTP/Theme/SyncSettingsPanel & HoshiAndroidSyncPanel
│   ├── theme/                    # Material 3 Expressive + Noctalia palette engine
│   └── watch/                    # WatchView, VideoImportModal, TorrentImportPanel/Drawer, VideoPlayer, useVideoEngine, VirtualizedTranscriptSidebar
└── src-tauri/
    ├── Cargo.toml
    ├── tauri.conf.json
    └── src/
        ├── lib.rs                # Tauri setup, kyaru-media:// protocol & command registration
        ├── main.rs
        ├── commands.rs           # Tauri IPC handlers
        ├── bin/web_server.rs     # Standalone Axum server
        ├── web_api.rs            # /api/v1/* Axum router & handlers
        ├── http_server.rs        # HTTP listener lifecycle & host/CSRF/scope security
        ├── kechimochi_api.rs     # Drop-in Kechimochi /api/* compat shim
        ├── db/                   # WAL priority writer, schema/migrations, models
        ├── telemetry/            # LiveSessionTracker, adaptive speed, dual time, rollups
        ├── nlp/                  # Background lindera tokenizer (with UTF-16 spans), kanji/vocab/sentences
        ├── anki/                 # AnkiConnect client & SQLite mirror sync
        ├── goals/                # Goal & Easy Day projections
        ├── covers.rs             # Content-addressed cover store
        ├── remote_fetch.rs       # DNS-pinned SSRF-hardened fetch proxy
        ├── csv_import.rs         # Two-phase OCC CSV analyze/apply
        ├── backup.rs             # Atomic ZIP backup & staged restore
        ├── media_assets.rs       # Asset binding, managed blobs, relinking, Hoshi progress types
        ├── epub.rs               # Clean-room Hoshi-compatible EPUB 2/3 parser & sanitizer
        ├── manga.rs              # CBZ/ZIP/Mokuro archive engine
        ├── mokuro_catalog.rs     # mokuro.moe / WebDAV catalog & direct URL resolver
        ├── video.rs              # Watch shelf, subtitles (SRT/VTT/ASS) & yt-dlp YouTube helpers
        ├── watch_mining.rs       # Subtitle token annotations, SubMiner timing, safe ffmpeg MP3/Opus/AVIF
        ├── dictionary.rs         # Hachidori Relay bridge & dictionary mining
        ├── hachidori.rs          # Zero-fork embedded Hachidori archive installer & loopback shim proxy
        ├── hachidori_shims/      # Response-injected chrome.* & fetch-relay JS shims
        ├── hoshi_android.rs      # Hoshi-Reader-Android Drive/Local/Archive sync adapters
        ├── mpv/                  # Dynamic libmpv FFI, cross-platform GPU underlay, stream_cb, matroska-demuxer
        ├── torrent/              # Desktop-only zero-seeding librqbit controller, episodes & Nyaa RSS
        ├── sync/                 # SyncTransport (LocalFolder, GoogleDrive), snapshot, 3-way merge, orchestrator
        └── theme.rs              # Host/Noctalia palette reader
```

### 10.3 5-Milestone Implementation & Verification Roadmap

| Milestone | Scope | Key Verification Gates |
| :--- | :--- | :--- |
| **1. Foundation & 2-Level Library** | Tauri v2 + React/Tailwind scaffold, `kyaru.db` WAL priority writer & v1 schema, `works`/`units`/`tags`/`extra_data` CRUD, DNF filter & multi-stage sort, Library & Work Detail UI, Hyprland title/tiling check. | `cargo test`, `cargo clippy -- -D warnings`, `npm run typecheck`, `npm run test`; verify OS window title never starts with `Library`. |
| **2. Metadata Importers & Proxy** | `remote_fetch.rs` DNS-pinned SSRF proxy, content-addressed cover store, 6 importers (`Jiten`, `AniList`, `VNDB`, `Bookmeter`, `Backloggd`, `DMM`), Jiten child-volume unit scaffolder, Diff-Merge modal. | SSRF unit tests (private/loopback/NAT64 IPv6 rejection), mock importer fixture tests, cover magic-byte validation tests. |
| **3. Telemetry, Rollups & Dashboard** | `sessions` + `reading_events`/`breaks`, `LiveSessionTracker` (including `Watching`/`Listening` playback heartbeats & cue replay deduplication), dual time accounting & adaptive 2.5x speed, `logical_stats_date` + `rollup_config_hash`, `/api/v1/*` (with `(title, unit_number_label)` unit auto-resolution) + `/api/*` Kechimochi shim, Dashboard UI. | `proptest` invariants for adaptive time capping, `logical_stats_date` DST rollover tests, GSM-Kechimochi shim integration test. |
| **4. NLP, Lookups, Anki & Goals** | Background `lindera` worker, `word_stats_cache` triggers, `lookup_events` & leech/relookup queries, AnkiConnect mirror, Vocab/Kanji/Anki tab, Goals + Easy Days + 30d Projections tab. | Tokenization accuracy & trigger consistency tests, leech-ranking & relookup SQL tests, goal projection math tests. |
| **5. Pluggable 3-Way Sync & Backups** | `SyncTransport` (`LocalFolderTransport` + `GoogleDriveTransport`), split snapshot + event-chunk 3-way merge, `DuplicateWorkIdentity` & conflict UI, `__sync_apply_commit_marker` recovery, ZIP backup & OCC CSV. | `proptest` 3-way merge commutativity/convergence tests, simulated crash-recovery tests, OCC `review_token` staleness tests. |

### 10.4 Phase 2 Consumption Architecture (M6–M8c Implemented)

#### M6 — Media Asset Binding, Range Streaming & Reader Shell (Implemented)
* **Hybrid Asset Storage (`media_assets.rs`):** Each `Unit` binds either an `in-place` local filesystem path (streaming 64 KiB SHA-256 hashing; >32 MiB hashed asynchronously via `DbPriority::Low`), a content-addressed managed blob (`managed://<sha256>.<ext>` under `<app_data_dir>/media/` with reference-counted orphan pruning on delete/rebind/unbind), or a portable `http(s)://` stream URL. `relink_work_assets_in_folder` rebinds moved folders by exact SHA-256 first, then filename/title/unit number heuristics.
* **Range-Capable Media Serving & LAN Security:** Desktop registers `kyaru-media://` via `register_asynchronous_uri_scheme_protocol` (clamping open-ended `206 Partial Content` slices to 4 MiB chunks and capping un-ranged `200 OK` responses at 256 MiB); HTTP `/api/v1/units/{uid}/media` streams async 64 KiB chunks via `Body::from_stream` with full RFC 7233 `200`/`206`/`416` semantics. Under `allow_lan = true`, local `bind-path` and `relink-folder` return `403 FORBIDDEN` and local paths are redacted to `local:///<basename>`.
* **Hoshi-Aligned Typed Progress (`units.reader_progress_json`):** Persists `{ schemaVersion: 1, activeSurface, percentComplete, updatedAt, lastOpenedAt, epub, manga, playback }` alongside unknown extension keys. `epub` stores Hoshi-compatible `bookmark: { chapterIndex, progress, characterCount }`, 5-color `highlights` (`yellow | green | blue | pink | purple`, plus optional `textFurigana` & `note`), appearance settings, and `sasayaki: { lastPosition, delay, rate, volume, audioPath }`.
* **M6 `ReaderShell` & Dashboard Continue Immersion:** `DashboardView` surfaces Continue Immersion cards (`GET /api/v1/reader/continue`); `ReaderShell` provides unit switching, live pulse + focus-break telemetry, playable HTML5 Audio/Video with resume & heartbeat sync, Manga page controls, and direct `ReadingEvent` ingestion.

#### M7 — Clean-Room Hoshi-Compatible EPUB Reader Engine (Implemented)
* **Backend EPUB 2/3 Package, Sanitization & Direct Import (`src-tauri/src/epub.rs`):** Unpacks EPUB ZIP archives using existing workspace crates (`zip`, `quick-xml`, `regex`) with path-traversal rejection, symlink rejection, and decompression/entry size caps (`EpubCache` LRU-8 keyed by `(unit_uid, path, mtime, len, strip_options)`). Parses OPF `<dc:publisher>`, `calibre:series` / EPUB 3 `belongs-to-collection`, `<nav epub:type="toc">`, and EPUB 2 `.ncx` hierarchies (stripping `<rt>`/`<rp>` furigana from labels), non-destructively strips common bracketed publisher/imprint/store bonus tags (`clean_epub_title` with `TelemetryConfig` toggle + custom regex/literal patterns, preserving raw EPUB bytes & `media_asset_sha256`), extracts covers into `CoverStore`, backfills empty `unit.title` / `0` `character_count` on bind, resolves `#fragment` offsets, counts Hoshi/ttu countable characters excluding furigana and `\u3000`, sanitizes chapter XHTML (`<script>`/event/dangerous-scheme stripping + asset URI rewriting) and scopes styles under `.kyaru-epub-content`, and indexes chapter plain text for full-text search.
* **Dual Delivery & Import (`kyaru-media://localhost/epub/*`, `/api/v1/units/{uid}/epub/*`, `/api/v1/epub/import/*`, & Browser Mock ZIP Engine):** Exposes `open_unit_epub`, `load_unit_epub_chapter`, `search_unit_epub`, `get_unit_epub_resource_url`, and single/batch EPUB inspect & import across `AppServices` (`desktop.ts`, `web.ts`, `index.ts`, plus `mockEpub.ts` supporting both a seeded Bookworm demo book and browser `DecompressionStream("deflate-raw")` unboxing for uploaded `.epub` files), with LAN `403 FORBIDDEN` guards on local-path endpoints.
* **`HoshiEpubReader` UI & Live Telemetry (`src/reader/epub/`, `src/reader/EpubImportModal.tsx`):** Provides single/batch import with cleaned title/tag diff preview, and renders `vertical-rl` (`rtl` navigation) and `horizontal-tb` (`ltr` navigation) layouts in both CSS Multi-Column `paginated` and `continuous` scroll modes with paper/sepia/night/oled/auto themes, Mincho/Gothic fonts, furigana visibility toggles, TOC/Highlights/Search drawers, `#fragment` TOC/anchor jumps, clean-room DOM highlight wrapping (`epubDomEngine.ts`), lookup break + lookup ledger emission, and high-water-mark `ReadingEvent` (`source: "kyaru:epub"`) ingestion inside `ReaderShell`.

#### M8a — Interactive Manga / Mokuro Archive Viewer & Mokuro Catalog (Implemented)
* **Backend Archive & Mokuro Engine (`src-tauri/src/manga.rs`, `src-tauri/src/media_assets.rs`):** Unpacks `.cbz`/`.zip` archives with natural page ordering, `__MACOSX`/dotfile filtering, ZIP path-traversal/symlink rejection, strict entry/image/sidecar size caps, `image::ImageReader` dimension sniffing, and LRU-8 `MangaCache`. Supports standard `.mokuro` (`v0.2.x`) and legacy `_ocr/*.json` with precedence `Attached > Sibling (in-place local files only) > Embedded > None`, plus standalone `.mokuro` (`Direct`) resolution confined to canonicalized parent/stem directories. Managed `.mokuro` sidecars survive orphan pruning via `referenced_managed_asset_uris`, and `validate_unit_reader_progress` always preserves existing `manga.mokuro_asset_uri` so `PUT /api/v1/units/{uid}/progress` cannot inject or overwrite filesystem paths.
* **Mokuro Catalog (`src-tauri/src/mokuro_catalog.rs`, `src/reader/MokuroCatalogPanel.tsx`):** Browses and filters `https://mokuro.moe` (or custom WebDAV catalog base URLs) with multi-select genre tag pills, resolves pasted direct `.cbz`/`.mokuro` URLs, and downloads/imports volumes via `remote_fetch.rs` into `managed://` storage inside `Import Manga`.
* **Dual Delivery, Import & Security (`kyaru-media://localhost/manga/*`, `/api/v1/units/{uid}/manga*`, `/api/v1/manga/import/*`, `/api/v1/manga/catalog*`):** Exposes manifest, page image (`nosniff`), OCR search, sidecar attach/detach, archive inspect/import, and catalog endpoints across `AppServices` (`desktop.ts`, `web.ts`, `index.ts`, plus `mockManga.ts`). Under `allow_lan = true`, local-path endpoints return `403 FORBIDDEN` and local `mokuroAssetUri` values are redacted.
* **`MangaReader` UI & Live Telemetry (`src/reader/manga/`, `src/reader/EpubImportModal.tsx`, `src/bookshelf/BookshelfView.tsx`):** `EpubImportModal` unifies `.epub`/`.cbz`/`.zip`/`.mokuro` imports with matching-stem auto-pairing and zero stats in `Library`. `MangaReader` renders inside `ReaderShell` with `Single | Spread | Long Strip`, RTL/LTR direction & smart landscape spread soloing (`mangaLayoutEngine.ts`), zoom/pan, keyboard shortcuts, image preloading, percentage-positioned selectable Mokuro OCR bubbles (`hover | always | outline` in `MokuroPageCanvas.tsx`), 5 modal bottom sheets (`MangaReaderPanels.tsx`), floating lookup popup (`lookup_open`/`LookupEvent`/`lookup_close`), and high-water-mark `kyaru:manga` telemetry (`pages/hour` + OCR `chars/hour`).

#### M8b — Watch Tab, `yt-dlp`, `librqbit` Torrents, `libmpv` Native Underlay & Watch Mining (Implemented)
* **Dedicated Watch Pillar (`src/watch/WatchView.tsx`, `src/watch/VideoImportModal.tsx`):** Stat-free active `Watching` shelf + **Continue Watching** row (OS window title `"Kyaru — Watch"`). `VideoImportModal` supports (1) local video + subtitle import, (2) YouTube inspect/stream/download via optional `yt-dlp` (`src-tauri/src/video.rs`) with Japanese subtitle auto-pairing (SRT/VTT rolling dedupe/ASS parser), and (3) Desktop-only BitTorrent import (`TorrentImportPanel.tsx` + `TorrentDownloadsDrawer.tsx`).
* **Desktop-Only Zero-Seeding `librqbit` Engine & Nyaa.si Search (`src-tauri/src/torrent/`):** `TorrentController` runs a single lazily started `librqbit` (`9.1`, `disable-upload`) session with fast-resume, JSON session persistence, and DHT under `<app_data_dir>/torrents/`. Uploading is compiled out and torrents auto-pause upon completion so Kyaru never seeds. `jobs.json` and `settings.json` stay strictly device-local (excluded from sync and never exposed over Web/LAN). `torrent/nyaa.rs` fetches Nyaa.si RSS via `remote_fetch.rs` and builds magnets with public trackers; `torrent/episodes.rs` cleans release titles, detects episode numbers, masks padding entries, and auto-pairs Japanese subtitle tracks. While downloading, incomplete video files stream through `librqbit::FileStream` (prioritizing pieces under the playhead) via both `kyaru-media://localhost/unit/<uid>` (`serve_torrent_stream_range`, HTTP `206` / `200`) and `libmpv`'s custom read-only `kyaru-torrent://<info_hash>/<file_index>` (`mpv_stream_cb_add_ro` with `CancellationToken` seek/shutdown unblocking in `src-tauri/src/mpv/stream_cb.rs`). On completion, `TorrentController::tick` re-binds finalized videos (computing SHA-256) and auto-attaches paired subtitles.
* **Single-Window Embedded `libmpv` Underlay (`src-tauri/src/mpv/`, `src/watch/useVideoEngine.ts`):** Loads `libmpv` v2 dynamically at runtime via `libloading` (zero compile-time link requirement; falls back gracefully to HTML5 `<video>` and `ReaderShell` `<audio>` served over Kyaru's lazy token-guarded loopback HTTP media server `src-tauri/src/media_stream_server.rs` to avoid WebKitGTK GStreamer's custom-scheme `FormatError`, with `KYARU_DISABLE_LIBMPV=1` available for troubleshooting). Configures `vo=libmpv`, `hwdec=auto-safe`, `sub-visibility=no`, `osc=no`, `osd-level=0`, `keep-open=yes`, and `idle=yes` so React remains the sole owner of interactive subtitles, Hachidori lookups, A-B looping, and Watching telemetry. Platform surfaces (`surface/{linux,windows,macos}.rs`) render `mpv_render_context` (`OPENGL`) behind the transparent WebView (`"transparent": true`, `macOSPrivateApi: true`, scoped `html[data-native-video-active="true"]` cutout in `src/index.css`), using `gtk::Overlay` + `gtk::Layout` + `gtk::GLArea` on Linux so tiling WM minimum size (Hyprland) never inflates. Also supports live audio track switching, pure-Rust Matroska embedded text subtitle extraction (`src-tauri/src/mpv/mkv.rs` via `matroska-demuxer`, flagging bitmap PGS/VobSub tracks as non-text and deferring extraction while a torrent is incomplete), and raw `screenshot-raw` BGRA → downscaled WebP capture.
* **Watch Subtitle Intelligence & Mining (`src-tauri/src/watch_mining.rs`, `src/watch/VirtualizedTranscriptSidebar.tsx`, `src/watch/cueTiming.ts`):** Extends `lindera` IPADIC tokenization with UTF-16 character spans (`tokenize_with_spans`). `annotateSubtitleCues` runs a single `PRAGMA query_only = ON` SQLite lookup returning sparse inline highlights (`lapsed_anki`, `lookup_leech`, `i1_target`) rendered with semantic underlines strictly inside the `@tanstack/react-virtual` transcript sidebar (auto-follow with manual-scroll pause & "Jump to current", search, single-click seek, Shift-click multi-cue range Loop/Mine/Update Last Card). SubMiner-style cue timing (`audioPadStartMs`, `audioPadEndMs`, `subOffsetMs` compensation, overlap merge, live `sub-start`/`sub-end` fallback, start/end `±250ms` nudges) drives safe shell-free `ffmpeg` MP3/Opus audio slicing (`-map 0:a:<index>`) and optional WebP / Animated AVIF capture (graceful WebP fallback when AV1 encoding or `ffmpeg` is unavailable). Built-in mining and GSM-style **Update Last Card** (`Shift+M`) inject audio/picture via `/api/v1/anki-proxy` (`storeMediaFile`, `updateNoteFields`, `guiBrowse`), persist `MiningEvent` flags, and respect overwrite/field settings.

#### M8c — Unified Hachidori Dictionary & Hoshi-Reader-Android Progress Adapters (Implemented)
* **Hachidori Relay & Zero-Fork Embedded Wasm Runtime (`src-tauri/src/dictionary.rs`, `src-tauri/src/hachidori.rs`, `src-tauri/src/hachidori_shims/`, `src/dictionary/`):** Unmodified **Hachidori** (`hoshidicts` Wasm + OPFS/IDBFS) integrates in two modes: (1) **Relay Bridge** forwarding lookups to an external Hachidori server (`127.0.0.1:19633`), or (2) **Embedded Runtime** storing extracted extension files unmodified under `<app_data_dir>/hachidori/ext/` (installed via ZIP upload or public fetch) served over loopback HTTP (`127.0.0.1:19638`, or `/hachidori` in `web_server` under `ApiScope::Full`) with response-time injected `chrome.*` polyfill and fetch-relay JS shims (`kyaru_shim.js`, `kyaru_worker_shim.js`, `kyaru_host_bridge.js`). `DictionaryPopup` emits `lookup_open`/`LookupEvent`/`lookup_close` and routes mining through `/api/v1/anki-proxy`.
* **Hoshi-Reader-Android Progress Adapters (`src-tauri/src/hoshi_android.rs`, `src/settings/HoshiAndroidSyncPanel.tsx`):** Translates bidirectionally (with zero schema bump) between Kyaru's `units.reader_progress_json` (`HoshiEpubProgress`) + `sessions` and **Hoshi-Reader-Android** across three targets inside **Settings → Multi-Device Sync**: (1) **Google Drive** (`Hoshi Reader/state/<syncKey>.json`, `formatVersion: 1`, `drive.file` scope), (2) **Local / Syncthing Folder** (auto-detecting `state/<syncKey>.json` or Android `Books/<folder>/` sidecars with Apple Core Foundation epoch conversion and NFC `hoshi_storage_name`), and (3) **Backup Archive** (`.hoshi`/`.zip` upload import including `ttu` `progress_*.json`/`statistics_*.json`/`audioBook_*.json`, plus Kyaru EPUB progress `.zip` export). CRDT merges preserve unknown fields, local Kyaru notes, and device-local audio settings; imported `hoshi:android` sessions use deterministic UUIDv5 IDs respecting `sync_tombstones` and invalidating/rebuilding rollups. Local-folder endpoints enforce `allow_lan = true` `403 FORBIDDEN` guards and redact `localFolderPath`.
