# AGENTS.md

Map of **Kyaru** — a local-first Japanese immersion tracker, linguistic intelligence engine, and future media consumption platform built with **Tauri v2 (Rust) + React 19 / TypeScript / Vite / Tailwind CSS v4**.

This file maps the territory and non-negotiable invariants. Follow progressive disclosure: start here, then read only the canonical docs triggered by your task.

---

## 1. Project Scope

### Phase 1 (Active Scope — Statistics, Library & Linguistic Engine)
* **2-Level Media Library:** `works -> units` (Series/Work + optional Volumes/Chapters/Episodes) across `Watching`, `Listening`, `Reading`, and `Playing` categories with free-text `subcategory` (e.g. `Anime`, `Podcast`, `Light Novel`, `Manga`, `Visual Novel`, `Game`).
* **Hybrid Tagging & Facets:** First-class relational `tags` (`genre`, `tag`, `custom`) for per-tag rollups + Kechimochi-style `extra_data` JSON facets (`""` boolean flags, leading-number numeric inference, DNF `AND`/`OR`/negation filter builder, multi-stage Schwartzian sorting).
* **Metadata Enrichment:** 6 providers (`Jiten.moe` with child-volume unit scaffolding, `AniList`, `VNDB`, `Bookmeter`, `Backloggd`, `DMM`) routed through Rust's DNS-pinned SSRF-hardened proxy into content-addressed `covers/<sha256>.<ext>` via an interactive Diff-Merge modal.
* **Unified Two-Tier Telemetry & Rollups:** First-class `sessions` (`day | month | year` date precision) + fine-grained `reading_events`, `reading_breaks`, `lookup_events`, and `mining_events` feeding pre-aggregated `daily_rollups`, `work_daily_rollups`, and `tag_daily_rollups` (`< today`) combined at query time with live `today` calculations.
* **Linguistic, Lookup & Anki Intelligence:** Background Rust `lindera` morphological tokenizer, trigger-maintained `word_stats_cache`, virtualized Kanji Grid, `new_words_per_10k_chars` novelty curves, lookup density & repeat-lookup **"Mining Candidates" (Lookup Leeches)**, post-mining relookup rate, local SQLite AnkiConnect mirror, and Goals/Projections with day-of-week "Easy Days".
* **External Telemetry & Multi-Device Sync:** Desktop Axum Local HTTP API (`/api/v1/*` telemetry + drop-in Kechimochi `/api/*` compatibility shim so GameSentenceMiner syncs out of the box), two-phase OCC CSV import/export, atomic ZIP backups, and pluggable 3-way multi-device sync (`SyncTransport`: Local/Syncthing Folder + Google Drive `appDataFolder` via loopback OAuth 2.0 PKCE `S256`) with split aggregate snapshots and content-addressed event chunks.

### Phase 2 (Media Consumption — M6–M8a Complete, M8b+ Planned)
* **M6 (Media Asset Binding, Range Streaming & Reader Shell):** `MediaAssetStore` supports `in-place` local filesystem paths, content-addressed `managed://<sha256>.<ext>` storage, `http(s)://` stream URLs, and folder SHA-256/number relinking. `kyaru-media://` (Desktop) and `/api/v1/units/{uid}/media` (Web) serve RFC 7233 `206 Partial Content` byte ranges while strictly redacting host filesystem paths when `allow_lan = true`. `units.reader_progress_json` stores typed Hoshi-aligned EPUB bookmarks/highlights/Sasayaki state, Manga pages, and A/V playback positions powering Dashboard **Continue Immersion** and `ReaderShell` (playable HTML5 Audio/Video + live telemetry).
* **M7 (Clean-Room Hoshi-Compatible EPUB Reader Engine):** Built cleanly from first principles with 100% schema parity to `HoshiEpubProgress` (`bookmark`, 5-color `highlights` with `textFurigana` & `note`, `sasayaki`, and appearance prefs): `src-tauri/src/epub.rs` parses EPUB 2/3 OPF/Nav/NCX packages, enforces ZIP traversal/size caps, strips common bracketed publisher/imprint/store bonus tags non-destructively (`clean_epub_title` with user toggle + custom patterns while keeping raw EPUB bytes & SHA-256 intact), supports single/batch direct EPUB import & cover extraction, counts Hoshi/ttu characters excluding `<rt>`/`<rp>` furigana and `\u3000`, sanitizes XHTML/styles, serves internal assets via `kyaru-media://localhost/epub/<unitUid>/<path>` & `/api/v1/units/{uid}/epub/*`, and supports full-text search. `src/reader/epub/` renders `vertical-rl` / `horizontal-tb` paginated & continuous reading with live high-water-mark `ReadingEvent` (`source: "kyaru:epub"`), `LookupEvent`, and focus/lookup break telemetry.
* **M8a (Interactive Manga / Mokuro Archive Viewer):** `src-tauri/src/manga.rs` parses `.cbz`/`.zip` archives, embedded/sibling/attached/direct `.mokuro` (`v0.2.x`), and legacy `_ocr/*.json` with ZIP traversal/symlink/size caps and dimension sniffing, serving pages via `kyaru-media://localhost/manga/<unitUid>/<pageIndex>` and `/api/v1/units/{uid}/manga*` + `/api/v1/manga/import/*` (enforcing `allow_lan = true` `403 FORBIDDEN` guards on local-path routes and preserving `manga.mokuroAssetUri` on `PUT /api/v1/units/{uid}/progress`). `EpubImportModal` supports `mode: "novel" | "manga"` launched from separate **`Import Novel`** and **`Import Manga`** buttons on `Library` (matching-stem `.cbz`+`.mokuro` auto-pairing, zero stats on `Library`), and `src/reader/manga/` (`MangaReader`, `MokuroPageCanvas`, `MangaReaderPanels`, `mangaLayoutEngine`) provides single/spread/long-strip RTL/LTR reading, selectable OCR overlays (toggled inside `Layout & Mokuro` or via `M`, no header `Mokuro`/`Import` buttons), full-text OCR search, sidecar management, and high-water-mark `kyaru:manga` telemetry (`pages/hour` + OCR `chars/hour`).
* **M8b+ Consumption & Dictionary Engines (Planned):** Single-window embedded `libmpv` Anime player (with HTML5 `<video>` Web fallback), **Hachidori** (`bee-san/hachidori` / `hoshidicts` Wasm) unified popup lookups + AnkiConnect relay mining, and Android target adapters for Hoshi EPUB progress.

---

## 2. Start Here: Canonical Docs & `read_when` Triggers

| Document | Read When |
| :--- | :--- |
| [docs/core-beliefs.md](docs/core-beliefs.md) | Deciding how much context to inject, where docs should live, when to split pages, or how agents should navigate the repo. |
| [docs/planning.md](docs/planning.md) | Deciding whether work needs a lightweight vs. execution plan, where task-scoped plans live (never committed under `docs/`), and required plan contents. |
| [docs/testing-guidelines.md](docs/testing-guidelines.md) | Writing, reviewing, or deleting Rust (`cargo test` / `proptest`) or TypeScript (`vitest`) tests. |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Implementing or modifying any subsystem. Section map below. |

### `ARCHITECTURE.md` Section Map
* **§1** Overview, Product Arc & Lineage ([ARCHITECTURE.md#1-overview-product-arc--architectural-lineage](ARCHITECTURE.md#1-overview-product-arc--architectural-lineage))
* **§2** Stack, `AppServices` Contract & Hyprland Rules ([ARCHITECTURE.md#2-stack-hexagonal-runtime--cachyoshyprland-desktop-integration](ARCHITECTURE.md#2-stack-hexagonal-runtime--cachyoshyprland-desktop-integration))
* **§3** SQLite WAL Priority Queue & Full v2 DDL ([ARCHITECTURE.md#3-sqlite-concurrency-versioning--complete-data-model](ARCHITECTURE.md#3-sqlite-concurrency-versioning--complete-data-model))
* **§4** Logical Rollover, Dual Time & Adaptive `2.5x` Speed Math ([ARCHITECTURE.md#4-core-time-adaptive-speed--rollup-engine](ARCHITECTURE.md#4-core-time-adaptive-speed--rollup-engine))
* **§5** Hybrid Tags, `extra_data` DNF Filter & Multi-Stage Sort ([ARCHITECTURE.md#5-hybrid-media-tagging-extra_data-facets--multi-stage-sorting](ARCHITECTURE.md#5-hybrid-media-tagging-extra_data-facets--multi-stage-sorting))
* **§6** SSRF Fetch Proxy & 6 Metadata Importers ([ARCHITECTURE.md#6-metadata-importer-registry--hardened-rust-fetch-proxy](ARCHITECTURE.md#6-metadata-importer-registry--hardened-rust-fetch-proxy))
* **§7** `lindera` NLP, Lookup Leeches & Anki Mirror ([ARCHITECTURE.md#7-linguistic-lookup-frequency--anki-intelligence-engine](ARCHITECTURE.md#7-linguistic-lookup-frequency--anki-intelligence-engine))
* **§8** Local HTTP API (`/api/v1/*` & GSM/Kechimochi `/api/*` Shim) ([ARCHITECTURE.md#8-local-http-telemetry-api--gsm--kechimochi-compatibility](ARCHITECTURE.md#8-local-http-telemetry-api--gsm--kechimochi-compatibility))
* **§9** Pluggable 3-Way Sync & Crash Journal ([ARCHITECTURE.md#9-pluggable-3-way-multi-device-sync--backup-architecture](ARCHITECTURE.md#9-pluggable-3-way-multi-device-sync--backup-architecture))
* **§10** 4-Tab UI, Repo Tree & 5-Milestone Roadmap ([ARCHITECTURE.md#10-4-tab-phase-1-ui-architecture-repo-layout--phased-roadmap](ARCHITECTURE.md#10-4-tab-phase-1-ui-architecture-repo-layout--phased-roadmap))

---

## 3. Non-Negotiable Invariants

* **Hexagonal `AppServices` Boundary:** Zero `@tauri-apps/*` imports outside `src/services/desktop.ts`. Every UI feature calls `AppServices` (`src/services/types.ts`), keeping `src/services/web.ts` + `src-tauri/src/bin/web_server.rs` in parity.
* **Single-File SQLite WAL & 3-Lane Priority Writer (`kyaru.db`):** `WAL` + `synchronous = FULL` + `foreign_keys = ON`. Route writes through `DbPriority::{High, Normal, Low}` so background `lindera` tokenization, AnkiConnect sync, and rollup rebuilds (`Low`) never block live telemetry or UI writes (`High`). Route user/HTTP mutations through `DbHandle::write` (auto-marking `sync_dirty = true`) and derived/cache writes (rollups, `lindera` NLP, Anki mirror, sync apply) through `DbHandle::write_internal`. Readers use `PRAGMA query_only = ON`. Inspect `PRAGMA user_version` read-only on startup and abort before touching pragmas if `db_version > CURRENT_SCHEMA_VERSION`.
* **Dual-Boundary Identity:** Human/CSV interfaces identify works by `(title, variant)` and never expose rowids or UUIDs (CSV conflicts use stateless SHA-256 OCC `review_token`s). Internal links, sync snapshots, and `sync_tombstones` use immutable `uid` UUIDs. Never serialize SQLite integer `id` / `work_id` rowids over IPC or HTTP (`/api/v1/*`); always reference entities by immutable `uid` (`workUid`, `unitUid`, `tagUids`). Rely on SQLite `AFTER DELETE` triggers for `sync_tombstones` (suppressed only during M5 remote snapshot replace via `settings('__sync_suppress_tombstones' = '1')`) rather than manual Rust tombstone loops.
* **Time, Dual Accounting & Category/Subcategory Isolation:** Store UTC epoch ms (`i64`); bucket all live stats and historical rollups via the single `logical_stats_date(ts, tz, day_rollover_hour)` function (default `04:00`) guarded by `rollup_config_hash`. Separate `active_reading_seconds` from `lookup_seconds` (crediting both toward immersion hour goals, but computing reading speed from `active_reading_seconds` only using session median CPS $\times 2.5$ adaptive capping with deferred next-event attribution for text-paced sessions (`Reading` + `Playing` VN), and clock-paced playback heartbeats + cue replay deduplication for `Watching` and `Listening`). Isolate `Reading` (`Novel/Prose` CPH vs `Manga` PPH/CPH), `Playing` (`Visual Novel` CPH vs `Game` hours), `Watching`, and `Listening` study-to-runtime ratios.
* **Network, Sync & Data Safety:** Route all external scraping/cover downloads through `remote_fetch.rs` (`.no_proxy()`, public-IP validation, DNS `SocketAddr` pinning, redirect re-validation, byte caps, magic-byte sniffing into `covers/<sha256>.<ext>`). Never overwrite user metadata without Diff-Merge confirmation (preserving `extra_data["gsm_sync"]` and `[GSM sync:...]` markers on `/api/*`). Create an atomic emergency ZIP backup before any destructive sync or restore, and mark sync dirty on HTTP mutations.
* **Single Canonical Surface (No Feature Duplication):** Every user-facing feature or action lives in one canonical surface; before duplicating any control or feature across locations, stop, alert the user, and wait for explicit approval. **Two-Pillar UI Split:** Top-level **Library** (`src/bookshelf/BookshelfView.tsx`, window title `"Kyaru — Bookshelf"`) is a 100% stat-free bookshelf for bound active `Reading` EPUB/Manga files and owns separate **`Import Novel`** and **`Import Manga`** buttons (`EpubImportModal` with `mode: "novel" | "manga"`), file binding (`MediaAssetBindModal`), `Relink Folder`, and launching `ReaderShell`. Top-level **Stats** (`src/dashboard/StatsView.tsx`) hosts 6 tabs in order — `Overview | Media | Goals | Vocab | Sentences | Anki Stats` (with Kanji Grid & Novelty folded into `Vocab`) — where **Stats → Media** embeds `LibraryView` + `WorkDetailView` across all 4 categories with manual `Add Work`, metadata enrichment, per-work `Log Session`, speed overrides, and telemetry (no global `+ Log` FAB in the rail or `Stats`, and zero Reader/EPUB-import/bind/relink controls inside `Stats`).
* **CachyOS / Hyprland Window Rules:**
  * **OS Window Title Prefix:** Always keep the OS window title as `"Kyaru"` or `"Kyaru — <View>"` (e.g. `"Kyaru — Bookshelf"`, `"Kyaru — Stats"`). **Never** start a window title with `"Library"` or include `"dialog"`, because `~/.config/hypr/config/windowrules.lua` forces matching titles to float as modals.
  * **Tiling-First Chrome:** Do not render fake Windows-style minimize/maximize titlebar controls on Linux/Wayland (`windowrules.lua` suppresses maximize events globally); use CSS custom-property theme tokens compatible with dark/light and custom/Noctalia palettes.

---

## 4. Repository Layout, Milestones & Verification

```text
/mnt/Meiya/Kyaru/
├── AGENTS.md                 # This map
├── ARCHITECTURE.md           # Full technical spec & v2 DDL
├── docs/
│   ├── core-beliefs.md       # Agent-first doc & navigation principles
│   ├── planning.md           # Plan types, scratch placement, required contents
│   └── testing-guidelines.md # Behavioral testing & anti-pattern rules
├── src/                      # React 19 + TS + Tailwind v4 frontend (Milestone 1+)
│   ├── bookshelf/            # Stat-free Reading bookshelf (EPUB/Manga, Import, Bind, Relink, Read)
│   ├── dashboard/            # 6-tab StatsView (Overview, Media, Goals, Vocab [with Kanji & Novelty], Sentences, Anki Stats)
│   ├── library/              # Stats -> Media catalog (LibraryView) & per-work telemetry (WorkDetailView)
│   └── reader/               # M6 ReaderShell, BindModal, EpubImportModal, Hoshi progress, M7 src/reader/epub/* & M8a src/reader/manga/*
└── src-tauri/                # Tauri v2 + Rust core + web_server (Milestone 1+)
```

### Phase 1 & Phase 2 Milestone Sequence
1. **M1 — Foundation & 2-Level Library:** Tauri v2 + React/Tailwind scaffold, `kyaru.db` WAL priority writer & schema, `works`/`units`/`tags`/`extra_data` CRUD, DNF filter & multi-stage sort, Library & Work Detail UI, Hyprland title/tiling check.
2. **M2 — Metadata Importers & Proxy:** `remote_fetch.rs` DNS-pinned SSRF proxy, content-addressed cover store, 6 importers (`Jiten.moe`, `AniList`, `VNDB`, `Bookmeter`, `Backloggd`, `DMM`), Jiten child-volume unit scaffolder, Diff-Merge modal.
3. **M3 — Telemetry, Rollups, HTTP API & Dashboard:** `sessions` + `reading_events`/`reading_breaks`, `LiveSessionTracker` (`2.5x` adaptive speed + `Watching`/`Listening` playback heartbeats & cue replay deduplication), dual time accounting, `logical_stats_date` + `rollup_config_hash`, `/api/v1/*` (with `(title, unit_number_label)` unit auto-resolution) + `/api/*` Kechimochi shim, Dashboard UI.
4. **M4 — NLP, Sentence Corpus, Anki & Goals:** Background `lindera` worker, `word_stats_cache` triggers, `reading_events_fts` (`fts5` `trigram`) & `i+1` sentence comprehension, GSM `gsm.db` importer, `lookup_events` & leech/relookup queries, AnkiConnect mirror, Vocab/Kanji/Sentences/Anki tab, Goals + Easy Days + 30d Projections tab.
5. **M5 — Pluggable 3-Way Sync & Backups:** `SyncTransport` (`LocalFolderTransport` + `GoogleDriveTransport`), split snapshot + event-chunk 3-way merge, `DuplicateWorkIdentity` & conflict UI, `__sync_apply_commit_marker` recovery, ZIP backup & OCC CSV.
6. **M6 — Media Asset Binding, Range Streaming & Reader Shell:** `MediaAssetStore` (`in-place` paths, `managed://<sha256>.<ext>`, `http(s)://` stream URLs, folder relinking), `kyaru-media://` & `/api/v1/units/{uid}/media` HTTP 206 streaming + LAN redaction, Hoshi-aligned `UnitReaderProgress`, Continue Immersion strip, `MediaAssetBindModal`, and `ReaderShell` (playable HTML5 Audio/Video + live heartbeats/events).
7. **M7 — Clean-Room Hoshi-Compatible EPUB Reader Engine:** Clean-room Rust EPUB 2/3 parser & XHTML/CSS sanitizer (`src-tauri/src/epub.rs`), non-destructive publisher/imprint/store tag stripping + direct single/batch EPUB import (`EpubImportModal`), `kyaru-media://localhost/epub/*` & `/api/v1/units/{uid}/epub/*` delivery + browser mock ZIP unpacker, and `HoshiEpubReader` (`vertical-rl` / `horizontal-tb` paginated & continuous views, 5-color highlights + notes, full-text search, live `kyaru:epub` telemetry).
8. **M8a — Interactive Manga / Mokuro Archive Viewer:** Rust `.cbz`/`.zip`/`.mokuro`/legacy `_ocr/*.json` engine (`src-tauri/src/manga.rs`), `kyaru-media://localhost/manga/*` & `/api/v1/units/{uid}/manga*` + `/api/v1/manga/import/*` delivery with LAN guards and `mokuroAssetUri` preservation, mode-aware `EpubImportModal` (`mode: "novel" | "manga"`) launched from separate `Import Novel` and `Import Manga` buttons on `Library` (`.cbz`+`.mokuro` auto-pairing), and `MangaReader` (`src/reader/manga/`) with RTL/LTR spread/single/long-strip layouts, selectable OCR overlays (toggled inside `Layout & Mokuro` or via `M`), full-text OCR search, sidecar management, and `kyaru:manga` telemetry.
9. **M8b+ — `libmpv`, Hachidori & Android Hoshi Adapters:** Single-window `libmpv` player, **Hachidori** Wasm lookup/Anki relay, and Android Hoshi progress adapters.

### Mechanical Verification Commands (Active Once M1 Is Scaffolded)
```bash
PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path src-tauri/Cargo.toml
PATH="$HOME/.cargo/bin:$PATH" cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
npm run typecheck
npm run lint
npm run test
```
