export type MediaCategory = "Watching" | "Listening" | "Reading" | "Playing";
export type WorkStatus = "Active" | "Archived";
export type TrackingStatus =
  | "Ongoing"
  | "Complete"
  | "Paused"
  | "Dropped"
  | "Not Started"
  | "Untracked";
export type UnitKind = "volume" | "chapter" | "episode" | "route" | "part";
export type TagNamespace = "genre" | "tag" | "custom";

export interface Work {
  uid: string;
  title: string;
  variant: string;
  category: MediaCategory;
  subcategory: string;
  status: WorkStatus;
  trackingStatus: TrackingStatus;
  language: string;
  description: string;
  coverBlobSha256: string | null;
  characterCountTarget: number;
  unitCountTarget: number;
  extraData: Record<string, string>;
  createdAt: number;
  updatedAt: number;
  updatedByDeviceId: string;
}

export interface WorkSummary extends Omit<Work, "description"> {
  tagUids: string[];
  unitCount: number;
  completedUnitCount: number;
  totalUnitChars: number;
  firstActivityDate: string | null;
  lastActivityDate: string | null;
  loggedSeconds: number;
  loggedCharacters: number;
  sessionCount: number;
}

export type LibrarySortDirection = "asc" | "desc";

export type LibrarySortBuiltinField =
  | "title"
  | "updatedAt"
  | "createdAt"
  | "lastActivity"
  | "firstActivity"
  | "loggedSeconds"
  | "loggedCharacters"
  | "characterCountTarget"
  | "unitCount"
  | "trackingStatus"
  | "category"
  | "subcategory";

export type LibrarySortField =
  | { kind: "builtin"; field: LibrarySortBuiltinField }
  | { kind: "extraData"; key: string };

export interface LibrarySortStage {
  id: string;
  field: LibrarySortField;
  direction: LibrarySortDirection;
}

export interface LibrarySortConfig {
  keepArchivedLast: boolean;
  keepOngoingFirst: boolean;
  stages: LibrarySortStage[];
}

export interface LibraryUiPreferences {
  viewMode: "poster" | "grid" | "list";
  gridZoom: number;
  includeArchived: boolean;
  groupByCategory: boolean;
  sortConfig: LibrarySortConfig | null;
}

export interface CreateWorkInput {
  title: string;
  variant: string;
  category: MediaCategory;
  subcategory: string;
  status: WorkStatus;
  trackingStatus: TrackingStatus;
  language: string;
  description: string;
  coverBlobSha256?: string | null;
  characterCountTarget: number;
  unitCountTarget: number;
  extraData: Record<string, string>;
  tagUids: string[];
}

export interface UpdateWorkInput {
  uid: string;
  title: string;
  variant: string;
  category: MediaCategory;
  subcategory: string;
  status: WorkStatus;
  trackingStatus: TrackingStatus;
  language: string;
  description: string;
  coverBlobSha256?: string | null;
  characterCountTarget: number;
  unitCountTarget: number;
  extraData: Record<string, string>;
  tagUids?: string[];
  expectedUpdatedAt?: number;
}

export interface Unit {
  uid: string;
  workUid: string;
  unitKind: UnitKind;
  sortIndex: number;
  numberLabel: string;
  title: string;
  characterCount: number;
  pageCount: number;
  durationSeconds: number;
  coverBlobSha256: string | null;
  trackingStatus: TrackingStatus;
  mediaAssetUri: string | null;
  mediaAssetSha256: string | null;
  readerProgressJson: string;
  createdAt: number;
  updatedAt: number;
  updatedByDeviceId: string;
}

export interface UpsertUnitInput {
  uid?: string | null;
  workUid: string;
  unitKind: UnitKind;
  sortIndex: number;
  numberLabel: string;
  title: string;
  characterCount: number;
  pageCount: number;
  durationSeconds: number;
  coverBlobSha256?: string | null;
  trackingStatus: TrackingStatus;
}

export interface ScaffoldUnitInput {
  unitKind: UnitKind;
  sortIndex: number;
  numberLabel: string;
  title: string;
  characterCount: number;
  pageCount: number;
  durationSeconds: number;
  coverBlobSha256?: string | null;
}

export interface ApplyMetadataImportInput {
  workUid?: string | null;
  expectedUpdatedAt?: number;
  title?: string;
  variant?: string;
  category?: MediaCategory;
  subcategory?: string;
  language?: string;
  description?: string;
  coverBlobSha256?: string | null;
  characterCountTarget?: number;
  unitCountTarget?: number;
  extraDataPatch: Record<string, string>;
  addTags: CreateTagInput[];
  scaffoldUnits: ScaffoldUnitInput[];
}

export interface Tag {
  uid: string;
  namespace: TagNamespace;
  name: string;
  color: string;
  updatedAt: number;
  updatedByDeviceId: string;
}

export interface CreateTagInput {
  namespace: TagNamespace;
  name: string;
  color: string;
}

export interface LibrarySnapshotRequest {
  includeArchived?: boolean;
}

export interface LibrarySnapshot {
  works: WorkSummary[];
  tags: Tag[];
}

export interface WorkDetail {
  work: Work;
  tags: Tag[];
  units: Unit[];
}

export interface MergeWorksInput {
  sourceWorkUid: string;
  targetWorkUid: string;
}

export interface MergeWorksResult {
  targetWork: WorkDetail;
  mergedSourceWorkUid: string;
  movedUnits: number;
  mergedUnits: number;
  movedSessions: number;
  movedMilestones: number;
  movedEvents: number;
  addedTags: number;
}

export type DatePrecision = "day" | "month" | "year";
export type RangeBucket = "day" | "week" | "month" | "year";
export type RangeGroupBy = "category" | "subcategory" | "tag" | "work";

export interface DashboardFilterRequest {
  category?: MediaCategory | null;
  subcategory?: string | null;
}

export interface TelemetryConfig {
  dayRolloverHour: number;
  timezoneId: string;
  sessionGapSeconds: number;
  adaptiveTolerance: number;
  maxLookupCreditSeconds: number;
  clampRepetitions: boolean;
  extraPunctuationRegex: string;
  httpApiEnabled: boolean;
  httpApiPort: number;
  httpApiAllowLan: boolean;
  httpApiScope: "automation" | "full" | string;
  epubStripPublisherTags: boolean;
  epubCustomStripPatterns: string[];
}

export interface HttpServerStatus {
  running: boolean;
  bindAddr: string | null;
  scope: string;
  lastError: string | null;
}

export interface TelemetryConfigResponse {
  config: TelemetryConfig;
  httpServerStatus: HttpServerStatus;
}

export interface ManualSessionInput {
  workUid: string;
  unitUid?: string | null;
  category?: MediaCategory | null;
  date: string;
  datePrecision: DatePrecision;
  durationMinutes: number;
  charactersRead: number;
  pagesRead: number;
  cardsMined: number;
  notes: string;
}

export interface SessionSummary {
  uid: string;
  workUid: string;
  workTitle: string;
  workVariant: string;
  unitUid: string | null;
  unitLabel: string | null;
  source: string;
  category: MediaCategory;
  workCategory: MediaCategory;
  subcategory: string;
  anchorDate: string;
  datePrecision: DatePrecision;
  activeReadingSeconds: number;
  lookupSeconds: number;
  mediaDurationSeconds: number;
  charactersRead: number;
  pagesRead: number;
  lookupsCount: number;
  cardsMined: number;
  notes: string;
  isEventBacked: boolean;
  updatedAt: number;
}

export interface TodaySummary {
  logicalDate: string;
  watchingImmersionSeconds: number;
  watchingActiveSeconds: number;
  watchingMediaSeconds: number;
  watchingChars: number;
  watchingStudyRatio: number;
  listeningImmersionSeconds: number;
  listeningActiveSeconds: number;
  listeningMediaSeconds: number;
  listeningChars: number;
  listeningStudyRatio: number;
  readingImmersionSeconds: number;
  readingProseChars: number;
  readingProseActiveSeconds: number;
  readingProseCph: number;
  readingMangaChars: number;
  readingMangaPages: number;
  readingMangaActiveSeconds: number;
  readingMangaPph: number;
  readingMangaCph: number;
  playingImmersionSeconds: number;
  playingVnChars: number;
  playingVnActiveSeconds: number;
  playingVnCph: number;
  playingGameImmersionSeconds: number;
  activeReadingSeconds: number;
  lookupSeconds: number;
  totalImmersionSeconds: number;
  totalCharacters: number;
  totalPages: number;
  lookupsCount: number;
  cardsMined: number;
  sessionsCount: number;
}

export interface StreakSummary {
  currentStreakDays: number;
  longestStreakDays: number;
  activeDaysTotal: number;
}

export interface HeatmapCell {
  logicalDate: string;
  immersionSeconds: number;
  characters: number;
  cardsMined: number;
  lookupsCount: number;
}

export interface HourlyRhythmBin {
  hour: number;
  immersionSeconds: number;
  weightedCph: number;
}

export interface WeekdayRhythmBin {
  weekdayIndex: number;
  label: string;
  immersionSeconds: number;
  characters: number;
  activeDays: number;
}

export interface DashboardSnapshot {
  today: TodaySummary;
  allTimeImmersionSeconds: number;
  allTimeCharacters: number;
  allTimeCardsMined: number;
  streaks: StreakSummary;
  heatmap: HeatmapCell[];
  hourlyRhythm: HourlyRhythmBin[];
  weekdayRhythm: WeekdayRhythmBin[];
  recentSessions: SessionSummary[];
}

export interface DashboardRangeRequest {
  startDate: string;
  endDate: string;
  bucket: RangeBucket;
  groupBy: RangeGroupBy;
  category?: MediaCategory | null;
  subcategory?: string | null;
}

export interface RangeBucketSeriesPoint {
  key: string;
  label: string;
  immersionSeconds: number;
  characters: number;
}

export interface DashboardRangeBucket {
  bucketKey: string;
  label: string;
  totalImmersionSeconds: number;
  totalCharacters: number;
  series: RangeBucketSeriesPoint[];
}

export interface DashboardRangeResponse {
  buckets: DashboardRangeBucket[];
  seriesKeys: string[];
}

export interface UnitTelemetryRow {
  unitUid: string;
  charsRead: number;
  pagesRead: number;
  activeSeconds: number;
  lookupSeconds: number;
  mediaDurationSeconds: number;
  lookupsCount: number;
  cardsMined: number;
  cph: number;
  lookupsPer1kChars: number;
  lookupsPerActiveHour: number;
}

export interface WorkTelemetrySummary {
  workUid: string;
  category: MediaCategory;
  subcategory: string;
  totalCharsRead: number;
  totalPagesRead: number;
  totalActiveSeconds: number;
  totalLookupSeconds: number;
  totalMediaDurationSeconds: number;
  totalLookups: number;
  totalCardsMined: number;
  effectiveSpeedCph: number;
  effectiveSpeedPph: number;
  studyToRuntimeRatio: number;
  effectiveCharacterTarget: number;
  estimatedHoursRemaining: number | null;
  perUnit: UnitTelemetryRow[];
}

export interface LiveStatsSnapshot {
  logicalDate: string;
  activeSessionUid: string | null;
  activeWorkUid: string | null;
  activeWorkTitle: string | null;
  activeUnitUid: string | null;
  activeUnitLabel: string | null;
  activeCategory: MediaCategory | null;
  activeWorkCategory: MediaCategory | null;
  activeSubcategory: string | null;
  activeReadingSeconds: number;
  lookupSeconds: number;
  mediaDurationSeconds: number;
  charactersRead: number;
  pagesRead: number;
  lookupsCount: number;
  cardsMined: number;
  liveCph: number;
  livePph: number;
  todayTotalImmersionSeconds: number;
  todayTotalCharacters: number;
  todayCardsMined: number;
  todayLookupsCount: number;
  updatedAtMs: number;
}

export interface AppServices {
  getLibrarySnapshot(req?: LibrarySnapshotRequest): Promise<LibrarySnapshot>;
  getLibraryPreferences(): Promise<LibraryUiPreferences>;
  saveLibraryPreferences(prefs: LibraryUiPreferences): Promise<LibraryUiPreferences>;
  getWorkDetail(workUid: string): Promise<WorkDetail>;
  createWork(input: CreateWorkInput): Promise<WorkDetail>;
  updateWork(input: UpdateWorkInput): Promise<WorkDetail>;
  applyMetadataImport(input: ApplyMetadataImportInput): Promise<WorkDetail>;
  deleteWork(workUid: string): Promise<void>;
  mergeWorks(input: MergeWorksInput): Promise<MergeWorksResult>;
  upsertUnit(input: UpsertUnitInput): Promise<Unit>;
  deleteUnit(unitUid: string): Promise<void>;
  listTags(): Promise<Tag[]>;
  createTag(input: CreateTagInput): Promise<Tag>;
  deleteTag(tagUid: string): Promise<void>;
  setWorkTags(workUid: string, tagUids: string[]): Promise<void>;
  getDashboardSnapshot(filter?: DashboardFilterRequest): Promise<DashboardSnapshot>;
  getDashboardRange(req: DashboardRangeRequest): Promise<DashboardRangeResponse>;
  getWorkTelemetry(workUid: string): Promise<WorkTelemetrySummary>;
  listWorkSessions(workUid: string, limit?: number): Promise<SessionSummary[]>;
  getLiveStats(): Promise<LiveStatsSnapshot>;
  subscribeLiveStats(cb: (snap: LiveStatsSnapshot) => void): Promise<() => void>;
  logManualSession(input: ManualSessionInput): Promise<SessionSummary>;
  deleteSession(sessionUid: string): Promise<void>;
  getTelemetryConfig(): Promise<TelemetryConfigResponse>;
  updateTelemetryConfig(input: TelemetryConfig): Promise<TelemetryConfigResponse>;
  getPortableUiPrefs(): Promise<Record<string, unknown>>;
  savePortableUiPrefs(
    prefs: Record<string, unknown>,
  ): Promise<Record<string, unknown>>;
  subscribeDataChanged(cb: () => void): Promise<() => void>;
  fetchExternalText(
    url: string,
    method: "GET" | "POST",
    body?: string,
    headers?: Record<string, string>,
  ): Promise<string>;
  downloadAndStoreCover(
    url: string,
    headers?: Record<string, string>,
  ): Promise<string>;
  uploadCoverBytes(bytes: Uint8Array): Promise<string>;
  previewCover(
    url: string,
    headers?: Record<string, string>,
  ): Promise<string>;
  loadCoverUrl(sha256: string): Promise<string | null>;
  setWindowTitle(viewLabel?: string): Promise<void>;
  isWindowFullscreen(): Promise<boolean>;
  setWindowFullscreen(fullscreen: boolean): Promise<boolean>;

  // Milestone 4 — NLP, Lookups, Anki & Goals
  getLinguisticsSnapshot(req?: LinguisticsQueryRequest): Promise<LinguisticsSnapshot>;
  getKanjiDetail(character: string, workUid?: string | null): Promise<KanjiDetailResponse>;
  runNlpBackfill(): Promise<NlpBackfillResult>;
  getAnkiConfig(): Promise<AnkiSyncConfig>;
  updateAnkiConfig(input: AnkiSyncConfig): Promise<AnkiSyncConfig>;
  syncAnkiMirror(): Promise<AnkiSyncResult>;
  listGoals(): Promise<GoalWithProgress[]>;
  createGoal(input: GoalInput): Promise<GoalWithProgress[]>;
  updateGoal(uid: string, input: GoalInput): Promise<GoalWithProgress[]>;
  deleteGoal(uid: string): Promise<void>;
  getSystemThemePalette(): Promise<SystemThemePalette>;

  // Full-Sentence Corpus, Comprehension & GameSentenceMiner Import
  searchSentences(req?: SentenceSearchRequest): Promise<SentenceSearchResponse>;
  getSentenceContext(
    uid: string,
    radius?: number,
    familiarityMinOccurrences?: number | null,
  ): Promise<SentenceContextResponse>;
  getComprehensionSummary(
    req?: ComprehensionQueryRequest,
  ): Promise<ComprehensionSummary>;
  previewSentenceCleanup(
    req: SentenceCleanupPreviewRequest,
  ): Promise<SentenceCleanupPreviewResponse>;
  bulkModifySentences(
    req: BulkSentenceActionRequest,
  ): Promise<BulkSentenceActionResult>;
  exportSentences(req: SentenceExportRequest): Promise<SentenceExportResponse>;
  previewGsmImport(input: {
    dbPath?: string | null;
    dbBase64?: string | null;
  }): Promise<GsmImportPreview>;
  applyGsmImport(req: GsmImportApplyRequest): Promise<GsmImportResult>;
  exportFullBackup(): Promise<FullBackupExportResponse>;
  importFullBackup(zipBase64: string): Promise<FullBackupRestoreResult>;
  exportMediaCsv(): Promise<CsvExportResponse>;
  analyzeMediaCsv(csvContent: string): Promise<MediaCsvAnalysis>;
  applyMediaCsv(req: MediaCsvApplyRequest): Promise<MediaCsvApplyResult>;
  analyzeActivityCsv(csvContent: string): Promise<ActivityCsvAnalysis>;
  applyActivityCsv(req: ActivityCsvApplyRequest): Promise<ActivityCsvApplyResult>;
  getSyncStatus(): Promise<SyncStatus>;
  updateSyncConfig(config: SyncConfigUpdate): Promise<SyncStatus>;
  testSyncConnection(config?: SyncConfigUpdate | null): Promise<SyncConnectionTestResult>;
  runSync(): Promise<SyncRunResult>;
  replaceLocalFromRemote(): Promise<SyncRunResult>;
  forcePublishLocal(): Promise<SyncRunResult>;
  updateGoogleDriveOAuthConfig(
    config: GoogleDriveOAuthConfigUpdate,
  ): Promise<SyncStatus>;
  startGoogleDriveAuth(): Promise<GoogleDriveAuthStartResult>;
  cancelGoogleDriveAuth(): Promise<SyncStatus>;
  disconnectGoogleDrive(): Promise<SyncStatus>;
  downloadSyncedUnitMedia(unitUid: string): Promise<DownloadSyncedMediaResult>;
  subscribeMediaDownloadProgress(
    cb: (progress: SyncTransferProgress) => void,
  ): Promise<() => void>;

  // Milestone 6 — Media Asset Binding, Hoshi Progress & Reader Telemetry
  inspectUnitMediaAsset(unitUid: string): Promise<MediaAssetInfo>;
  bindUnitLocalMedia(unitUid: string, localPath: string): Promise<MediaAssetInfo>;
  bindUnitStreamMedia(unitUid: string, streamUrl: string): Promise<MediaAssetInfo>;
  uploadUnitMediaFile(
    unitUid: string,
    fileName: string,
    bytes: Uint8Array,
  ): Promise<MediaAssetInfo>;
  unbindUnitMedia(unitUid: string): Promise<Unit>;
  relinkWorkMediaFolder(
    workUid: string,
    folderPath: string,
  ): Promise<RelinkWorkAssetsResult>;
  saveUnitReaderProgress(input: SaveUnitReaderProgressInput): Promise<Unit>;
  listContinueImmersion(limit?: number): Promise<ContinueImmersionEntry[]>;
  getReadingBookshelf(): Promise<BookshelfWork[]>;
  resolveUnitMediaStreamUrl(
    unitUid: string,
    mediaAssetUri: string | null,
  ): string | null;
  subscribeFileDrop(onDrop: DesktopFileDropHandler): Promise<() => void>;
  ingestReadingEvents(events: ReadingEventInput[]): Promise<LiveStatsSnapshot>;
  ingestHeartbeat(heartbeat: HeartbeatEventInput): Promise<LiveStatsSnapshot>;
  ingestBreakEvent(event: BreakEventInput): Promise<LiveStatsSnapshot>;
  ingestLookupEvent(event: LookupEventInput): Promise<LiveStatsSnapshot>;
  ingestMiningEvent(event: MiningEventInput): Promise<LiveStatsSnapshot>;
  openUnitEpub(unitUid: string): Promise<EpubBookManifest>;
  loadUnitEpubChapter(unitUid: string, chapterIndex: number): Promise<EpubChapterContent>;
  searchUnitEpub(unitUid: string, query: string, limit?: number): Promise<EpubSearchMatch[]>;
  getUnitEpubResourceUrl(unitUid: string, epubPath: string): string;
  inspectUploadedEpubFile(file: File): Promise<EpubImportPreview>;
  inspectLocalEpubPath(localPath: string): Promise<EpubImportPreview>;
  importUploadedEpubFile(
    file: File,
    target?: ImportEpubTargetInput,
  ): Promise<ImportedEpubResult>;
  importLocalEpubPath(
    localPath: string,
    target?: ImportEpubTargetInput,
  ): Promise<ImportedEpubResult>;
  openUnitManga(unitUid: string): Promise<MangaVolumeManifest>;
  getUnitMangaPageUrl(unitUid: string, pageIndex: number): string;
  searchUnitManga(
    unitUid: string,
    query: string,
    limit?: number,
  ): Promise<MangaSearchMatch[]>;
  attachUnitUploadedMokuro(
    unitUid: string,
    file: File,
  ): Promise<MangaVolumeManifest>;
  attachUnitLocalMokuro(
    unitUid: string,
    localPath: string,
  ): Promise<MangaVolumeManifest>;
  detachUnitMokuro(unitUid: string): Promise<MangaVolumeManifest>;
  inspectUploadedMangaFile(file: File): Promise<MangaImportPreview>;
  inspectLocalMangaPath(localPath: string): Promise<MangaImportPreview>;
  importUploadedMangaFile(
    file: File,
    target?: ImportMangaTargetInput,
  ): Promise<ImportedMangaResult>;
  importLocalMangaPath(
    localPath: string,
    target?: ImportMangaTargetInput,
  ): Promise<ImportedMangaResult>;
  fetchMokuroCatalog(baseUrl?: string): Promise<MokuroCatalogIndex>;
  fetchMokuroSeriesDetail(
    seriesTitle: string,
    baseUrl?: string,
  ): Promise<MokuroCatalogSeriesDetail>;
  resolveMokuroCatalogUrl(
    url: string,
    baseUrl?: string,
  ): Promise<MokuroCatalogUrlResolution>;
  importMokuroCatalogVolume(
    input: ImportMokuroCatalogVolumeInput,
  ): Promise<ImportedMangaResult>;
  getDictionaryConfig(): Promise<DictionaryConfig>;
  updateDictionaryConfig(config: DictionaryConfig): Promise<DictionaryConfig>;
  testDictionaryConnection(endpoint?: string): Promise<DictionaryStatus>;
  lookupDictionaryTerms(
    req: DictionaryLookupRequest,
  ): Promise<DictionaryLookupResponse>;
  mineDictionaryEntry(
    input: DictionaryMineInput,
  ): Promise<DictionaryMineResult>;
  listWatchShelf(): Promise<WatchShelfWork[]>;
  getUnitSubtitles(unitUid: string): Promise<VideoSubtitleTrack>;
  attachUnitSubtitleBytes(
    unitUid: string,
    fileName: string,
    bytes: number[],
  ): Promise<VideoSubtitleTrack>;
  importLocalVideo(req: LocalVideoImportRequest): Promise<YoutubeImportResult>;
  openExternalUrl(url: string): Promise<void>;
  pickLocalFolder(title?: string): Promise<string | null>;
  pickLocalFile(options?: PickLocalFileOptions): Promise<string | null>;
  scanLocalVideoFolder(
    input: ScanLocalVideoFolderInput,
  ): Promise<ScannedVideoFolderResult>;
  importScannedVideoShows(
    input: ImportScannedVideoShowsInput,
  ): Promise<ImportScannedVideoShowsResult>;
  checkYtdlpStatus(): Promise<YtdlpStatus>;
  inspectYoutubeUrl(url: string): Promise<YoutubeInspectResult>;
  importYoutubeVideo(req: YoutubeImportRequest): Promise<YoutubeImportResult>;
  resolveUnitVideoStream(
    unitUid: string,
    quality?: ConnectVideoQuality,
    startSeconds?: number,
  ): Promise<ResolvedVideoStream>;
  /** Runtime adapter discriminator (`"desktop"` Tauri IPC, `"web"` HTTP API, `"mock"` in-memory). */
  kind: "desktop" | "web" | "mock";
  /** Torrent downloads are desktop-only; the web adapter reports `torrentsSupported = false`. */
  torrentsSupported: boolean;
  searchNyaa(input: NyaaSearchInput): Promise<NyaaSearchResult[]>;
  inspectTorrent(input: InspectTorrentInput): Promise<TorrentInspectResult>;
  importTorrent(input: ImportTorrentInput): Promise<ImportTorrentResult>;
  listTorrents(): Promise<TorrentJobSnapshot[]>;
  pauseTorrent(infoHash: string): Promise<void>;
  resumeTorrent(infoHash: string): Promise<void>;
  removeTorrent(infoHash: string, deleteFiles: boolean): Promise<void>;
  getTorrentSettings(): Promise<TorrentSettings>;
  updateTorrentSettings(settings: TorrentSettings): Promise<TorrentSettings>;
  subscribeTorrents(cb: (jobs: TorrentJobSnapshot[]) => void): Promise<() => void>;
  // Single-window native libmpv GPU underlay (desktop; HTML5 fallback on Web)
  getVideoBackendCapabilities(): Promise<VideoBackendCapabilities>;
  nativeVideoMount(rect: NativeSurfaceRect): Promise<NativeVideoState>;
  nativeVideoSetRect(rect: NativeSurfaceRect): Promise<void>;
  nativeVideoLoad(unitUid: string): Promise<NativeVideoLoadResult>;
  nativeVideoCommand(command: NativeVideoCommand): Promise<NativeVideoState>;
  nativeVideoUnmount(): Promise<void>;
  subscribeNativeVideoState(
    cb: (state: NativeVideoState) => void,
  ): Promise<() => void>;
  extractEmbeddedUnitSubtitle(
    unitUid: string,
    trackIndex: number,
  ): Promise<VideoSubtitleTrack>;
  captureNativeVideoFrame(maxWidth?: number): Promise<string>;
  // Watch player subtitle intelligence, cue media slicing & Update Last Card
  annotateSubtitleCues(
    req: AnnotateSubtitleCuesRequest,
  ): Promise<AnnotateSubtitleCuesResponse>;
  getWatchMiningSettings(): Promise<WatchMiningSettings>;
  updateWatchMiningSettings(
    settings: WatchMiningSettings,
  ): Promise<WatchMiningSettings>;
  extractCueAudio(req: {
    unitUid: string;
    startSeconds: number;
    endSeconds: number;
    audioStreamIndex?: number;
    format?: CueAudioFormat;
  }): Promise<ExtractedCueMedia>;
  captureCueAvif(req: {
    unitUid: string;
    startSeconds: number;
    endSeconds: number;
  }): Promise<ExtractedCueMedia>;
  updateLastAnkiCard(
    input: UpdateLastAnkiCardInput,
  ): Promise<UpdateLastAnkiCardResult>;
  browseAnkiNote(noteId: number): Promise<void>;
  // Embedded Hachidori (hoshidicts Wasm) runtime lifecycle
  getEmbeddedHachidoriStatus(): Promise<EmbeddedHachidoriStatus>;
  installEmbeddedHachidori(): Promise<EmbeddedHachidoriStatus>;
  importEmbeddedHachidoriZip(
    fileName: string,
    bytes: number[],
  ): Promise<EmbeddedHachidoriStatus>;
  uninstallEmbeddedHachidori(): Promise<EmbeddedHachidoriStatus>;
  // Hoshi-Reader-Android EPUB progress adapters (Drive, Local/Syncthing, .hoshi/.zip)
  getHoshiAndroidConfig(): Promise<HoshiAndroidConfig>;
  updateHoshiAndroidConfig(
    update: HoshiAndroidConfigUpdate,
  ): Promise<HoshiAndroidConfig>;
  previewHoshiAndroidSync(
    request?: HoshiAndroidRunRequest,
  ): Promise<HoshiAndroidSyncReport>;
  runHoshiAndroidSync(
    request?: HoshiAndroidRunRequest,
  ): Promise<HoshiAndroidSyncReport>;
  importHoshiAndroidArchive(
    input: ImportHoshiArchiveInput,
  ): Promise<HoshiAndroidSyncReport>;
  exportHoshiAndroidArchive(
    input?: ExportHoshiArchiveInput,
  ): Promise<ExportHoshiArchiveResult>;

  // Webnovel EPUB importer (Hameln & Shousetsuka ni Narou)
  inspectWebnovelUrl(url: string): Promise<WebnovelInspectResult>;
  downloadWebnovel(
    request: WebnovelDownloadRequest,
  ): Promise<WebnovelDownloadResult>;
  checkWebnovelUpdates(workUid: string): Promise<WebnovelCheckUpdateResult>;
  updateWebnovel(
    request: WebnovelUpdateRequest,
  ): Promise<WebnovelDownloadResult>;
  cancelWebnovelJob(jobId: string): Promise<boolean>;
  subscribeWebnovelProgress(
    cb: (event: WebnovelProgressEvent) => void,
  ): Promise<() => void>;

  // Self-Hosted Media Servers (Jellyfin & Plex)
  listMediaServers(): Promise<MediaServerSummary[]>;
  saveMediaServer(input: SaveMediaServerInput): Promise<MediaServerSummary>;
  deleteMediaServer(serverUid: string): Promise<void>;
  testMediaServer(serverUid: string): Promise<MediaServerTestResult>;
  signInJellyfinServer(
    input: JellyfinSignInInput,
  ): Promise<MediaServerSummary>;
  listJellyfinUsers(
    input: ListJellyfinUsersInput,
  ): Promise<JellyfinUserOption[]>;
  startPlexPinAuth(): Promise<PlexPinStartResult>;
  pollPlexPinAuth(pinId: number): Promise<PlexPinPollResult>;
  completePlexPinServer(
    input: CompletePlexPinServerInput,
  ): Promise<MediaServerSummary>;
  listMediaServerLibraries(serverUid: string): Promise<MediaServerLibrary[]>;
  listMediaServerSeries(
    serverUid: string,
    libraryId: string,
    searchQuery?: string | null,
  ): Promise<MediaServerSeries[]>;
  getMediaServerSeriesDetail(
    serverUid: string,
    seriesId: string,
  ): Promise<MediaServerSeriesDetail>;
  getMediaServerPosterUrl(serverUid: string, itemId: string): Promise<string>;
  importMediaServerSeries(
    input: ImportMediaServerSeriesInput,
  ): Promise<ImportMediaServerSeriesResult>;
  refreshMediaServerWork(
    workUid: string,
  ): Promise<RefreshMediaServerWorkResult>;
  prepareMediaServerPlayback(
    unitUid: string,
  ): Promise<MediaServerPlaybackContext>;
  fetchMediaServerSubtitle(
    input: FetchMediaServerSubtitleInput,
  ): Promise<VideoSubtitleTrack>;
  reportMediaServerProgress(
    input: ReportMediaServerProgressInput,
  ): Promise<void>;
  getJimakuConfig(): Promise<JimakuConfigSummary>;
  saveJimakuConfig(input: SaveJimakuConfigInput): Promise<JimakuConfigSummary>;
  testJimakuConnection(
    input?: TestJimakuConnectionInput,
  ): Promise<JimakuTestResult>;
  searchJimakuEntries(input: JimakuSearchInput): Promise<JimakuEntry[]>;
  listJimakuEntryFiles(
    entryId: number,
    episode?: number | null,
    nameFilter?: string | null,
  ): Promise<JimakuFile[]>;
  inspectJimakuArchive(
    input: JimakuInspectArchiveInput,
  ): Promise<JimakuArchivePreview>;
  downloadJimakuSubtitle(
    input: JimakuDownloadSubtitleInput,
  ): Promise<VideoSubtitleTrack>;
  getMpvPluginsOverview(): Promise<MpvPluginsOverview>;
  updateMpvPluginsConfig(
    input: UpdateMpvPluginsConfigInput,
  ): Promise<MpvPluginsOverview>;
  installMpvPlugin(pluginId: string): Promise<MpvPluginsOverview>;
  setMpvPluginEnabled(
    pluginId: string,
    enabled: boolean,
  ): Promise<MpvPluginsOverview>;
  uninstallMpvPlugin(pluginId: string): Promise<MpvPluginsOverview>;
  getMpvScriptOpt(name: string): Promise<MpvScriptOptFile>;
  saveMpvScriptOpt(input: SaveMpvScriptOptInput): Promise<MpvScriptOptFile>;

  // Kyaru Connect (Direct Device-to-Device Sync, Streaming & Dictionary Bridge)
  getConnectStatus(): Promise<ConnectStatus>;
  updateConnectConfig(input: ConnectConfigUpdate): Promise<ConnectStatus>;
  createConnectPairingTicket(): Promise<PairingTicketInfo>;
  respondConnectPairingRequest(
    input: ConnectApprovePairingInput,
  ): Promise<PendingPairingRequest>;
  revokeConnectClient(deviceId: string): Promise<ConnectStatus>;
  regenerateConnectHostCert(): Promise<ConnectStatus>;
  discoverConnectLanHosts(): Promise<DiscoveredLanHost[]>;
  pairConnectWithUri(input: ConnectPairingUriInput): Promise<PairedHostSummary>;
  requestConnectPairing(
    input: ConnectPairRequestInput,
  ): Promise<ConnectPairRequestResult>;
  pollConnectPairing(
    hostUrl: string,
    requestId: string,
  ): Promise<ConnectPairRequestResult>;
  completeConnectPinPairing(
    input: ConnectCompletePinInput,
  ): Promise<PairedHostSummary>;
  switchConnectHost(hostId: string | null): Promise<ConnectStatus>;
  removeConnectHost(hostId: string): Promise<ConnectStatus>;
  runConnectSyncNow(reason?: string): Promise<SyncRunResult>;
  refreshConnectWatchShelf(): Promise<WatchShelfWork[]>;
  downloadConnectVideo(unitUid: string): Promise<DownloadConnectVideoResult>;
  lookupConnectHostDictionary(
    text: string,
    scanLength?: number,
  ): Promise<DictionaryLookupResponse>;
  respondConnectDictionaryLookup(
    input: ConnectDictLookupResponseInput,
  ): Promise<{ ok: boolean }>;
  subscribeConnectPairingRequests?(
    cb: (req: PendingPairingRequest) => void,
  ): () => void;
  subscribeConnectStatus?(cb: (status: ConnectStatus) => void): () => void;
  subscribeConnectDictLookupRequests?(
    cb: (req: ConnectDictLookupRequestEvent) => void,
  ): () => void;
}

export type MediaAssetKind = "epub" | "manga" | "video" | "audio";

export type MediaAssetSourceKind =
  | "none"
  | "managed"
  | "local_path"
  | "remote_stream";

export type HoshiHighlightColor =
  | "yellow"
  | "green"
  | "blue"
  | "pink"
  | "purple";

export interface HoshiEpubBookmark {
  chapterIndex: number;
  progress: number;
  characterCount: number;
}

export interface HoshiHighlight {
  id: string;
  character: number;
  offset: number;
  text: string;
  textFurigana?: string | null;
  note?: string | null;
  color: HoshiHighlightColor;
  createdAt: number;
}

export interface HoshiSasayakiProgress {
  lastPosition: number;
  delay: number;
  rate: number;
  volume: number;
  audioPath?: string | null;
}

export interface HoshiEpubProgress {
  bookmark?: HoshiEpubBookmark | null;
  highlights: HoshiHighlight[];
  sasayaki?: HoshiSasayakiProgress | null;
  bookId?: string | null;
  fontSize?: number | null;
  layoutMode?: "vertical" | "horizontal" | string | null;
  flowMode?: "paginated" | "continuous" | null;
  lineHeight?: number | null;
  furiganaMode?: "visible" | "dimmed" | "hover" | "hidden" | string | null;
  readerTheme?:
    | "kyaru-light"
    | "kyaru-dark"
    | "auto"
    | "paper"
    | "sepia"
    | "night"
    | "oled"
    | string
    | null;
  fontFamily?: "mincho" | "gothic" | "system" | null;
  horizontalPadding?: number | null;
}

export interface EpubTocEntry {
  label: string;
  href: string;
  chapterIndex?: number | null;
  charOffset?: number | null;
  children: EpubTocEntry[];
}

export interface EpubSpineChapter {
  index: number;
  href: string;
  id: string;
  mediaType: string;
  title?: string | null;
  charCount: number;
  cumulativeCharStart: number;
  cumulativeCharEnd: number;
}

export interface EpubBookManifest {
  unitUid: string;
  bookId: string;
  title: string;
  rawTitle: string;
  strippedTags: string[];
  author?: string | null;
  publisher?: string | null;
  language?: string | null;
  direction: "rtl" | "ltr" | string;
  coverHref?: string | null;
  totalChars: number;
  spine: EpubSpineChapter[];
  toc: EpubTocEntry[];
  stylesheetHrefs: string[];
}

export interface EpubImportPreview {
  fileName: string;
  sizeBytes: number;
  sha256: string;
  rawTitle: string;
  cleanedTitle: string;
  strippedTags: string[];
  author?: string | null;
  publisher?: string | null;
  language?: string | null;
  bookId: string;
  totalChars: number;
  chapterCount: number;
  direction: "rtl" | "ltr" | string;
  suggestedWorkTitle: string;
  suggestedUnitTitle: string;
  suggestedNumberLabel: string;
  suggestedUnitKind: UnitKind;
  matchedWorkUid?: string | null;
  matchedWorkTitle?: string | null;
  coverPreviewDataUrl?: string | null;
}

export interface ImportEpubTargetInput {
  workUid?: string | null;
  workTitle?: string | null;
  subcategory?: string | null;
  language?: string | null;
  unitKind?: UnitKind | null;
  numberLabel?: string | null;
  unitTitle?: string | null;
  sortIndex?: number | null;
}

export interface ImportedEpubResult {
  work: WorkDetail;
  unit: Unit;
  mediaAsset: MediaAssetInfo;
  manifest: EpubBookManifest;
  createdWork: boolean;
  createdUnit: boolean;
}

export interface EpubChapterContent {
  unitUid: string;
  chapterIndex: number;
  href: string;
  baseDir: string;
  bodyHtml: string;
  scopedStyles: string;
  charCount: number;
  cumulativeCharStart: number;
  cumulativeCharEnd: number;
}

export interface EpubSearchMatch {
  chapterIndex: number;
  chapterTitle?: string | null;
  charOffset: number;
  globalCharOffset: number;
  snippet: string;
  matchText: string;
}

export interface MangaReaderProgress {
  currentPage: number;
  totalPages: number;
  pageMode?: "single" | "spread" | "long_strip" | string | null;
  readingDirection?: "rtl" | "ltr" | string | null;
  zoomMode?: string | null;
  firstPageSingle?: boolean | null;
  mokuroVisible?: boolean | null;
  mokuroDisplayMode?: "hover" | "always" | "outline" | string | null;
  mokuroFontScale?: number | null;
  readerTheme?: string | null;
  mokuroAssetUri?: string | null;
}

export type MangaMokuroSource =
  | "embedded"
  | "sibling"
  | "attached"
  | "direct"
  | "none";

export interface MangaOcrBlock {
  blockIndex: number;
  box: [number, number, number, number];
  vertical: boolean;
  fontSize: number;
  lines: string[];
  text: string;
  charCount: number;
}

export interface MangaPageInfo {
  index: number;
  pageNumber: number;
  fileName: string;
  imageUrl: string;
  width: number;
  height: number;
  charCount: number;
  cumulativeCharStart: number;
  cumulativeCharEnd: number;
  blocks: MangaOcrBlock[];
}

export interface MangaVolumeManifest {
  unitUid: string;
  title: string;
  rawTitle: string;
  strippedTags: string[];
  volumeName?: string | null;
  pageCount: number;
  hasMokuro: boolean;
  mokuroSource: MangaMokuroSource;
  mokuroFileName?: string | null;
  totalChars: number;
  pages: MangaPageInfo[];
}

export interface MangaSearchMatch {
  pageIndex: number;
  pageNumber: number;
  blockIndex: number;
  snippet: string;
  matchText: string;
  charOffset: number;
}

export interface MangaImportPreview {
  fileName: string;
  sizeBytes: number;
  sha256: string;
  rawTitle: string;
  cleanedTitle: string;
  strippedTags: string[];
  volumeName?: string | null;
  pageCount: number;
  hasMokuro: boolean;
  mokuroSource: MangaMokuroSource;
  totalChars: number;
  suggestedWorkTitle: string;
  suggestedUnitTitle: string;
  suggestedNumberLabel: string;
  suggestedUnitKind: UnitKind;
  matchedWorkUid?: string | null;
  matchedWorkTitle?: string | null;
  coverPreviewDataUrl?: string | null;
}

export interface ImportMangaTargetInput {
  workUid?: string | null;
  workTitle?: string | null;
  subcategory?: string | null;
  language?: string | null;
  unitKind?: UnitKind | null;
  numberLabel?: string | null;
  unitTitle?: string | null;
  sortIndex?: number | null;
}

export interface ImportedMangaResult {
  work: WorkDetail;
  unit: Unit;
  mediaAsset: MediaAssetInfo;
  manifest: MangaVolumeManifest;
  createdWork: boolean;
  createdUnit: boolean;
}

export interface MediaPlaybackProgress {
  positionSeconds: number;
  durationSeconds: number;
  playbackRate: number;
  subtitleTrack?: string | null;
  audioTrack?: string | null;
  subtitleOffsetSeconds?: number | null;
  subtitleAssetUri?: string | null;
}

export interface UnitReaderProgress {
  schemaVersion: number;
  activeSurface?: "epub" | "manga" | "video" | "audio" | string | null;
  percentComplete: number;
  epub?: HoshiEpubProgress | null;
  manga?: MangaReaderProgress | null;
  playback?: MediaPlaybackProgress | null;
  updatedAt: number;
  lastOpenedAt?: number | null;
  [extraKey: string]: unknown;
}

export interface MediaAssetInfo {
  unitUid: string;
  workUid: string;
  sourceKind: MediaAssetSourceKind;
  mediaAssetUri: string | null;
  mediaAssetSha256: string | null;
  assetKind: MediaAssetKind | null;
  mimeType: string | null;
  fileName: string | null;
  sizeBytes: number | null;
  exists: boolean;
}

export interface SaveUnitReaderProgressInput {
  unitUid: string;
  progress: UnitReaderProgress;
  markOpened?: boolean;
  autoSetOngoing?: boolean;
}

export interface RelinkedUnitMatch {
  unitUid: string;
  matchedBy: string;
  fileName: string;
  mediaAssetUri: string;
  mediaAssetSha256: string | null;
}

export interface RelinkWorkAssetsResult {
  workUid: string;
  folderPath: string;
  matchedCount: number;
  skippedCount: number;
  unmatchedUnitUids: string[];
  matches: RelinkedUnitMatch[];
}

export interface ContinueImmersionEntry {
  workUid: string;
  workTitle: string;
  workVariant: string;
  category: MediaCategory;
  subcategory: string;
  coverBlobSha256: string | null;
  unit: Unit;
  progress: UnitReaderProgress;
  lastActivityAt: number;
}

export interface ReadingEventInput {
  eventUid?: string;
  workUid?: string;
  title?: string;
  variant?: string;
  category?: MediaCategory;
  subcategory?: string;
  unitUid?: string;
  unitNumberLabel?: string;
  rawText: string;
  pagesDelta?: number;
  mediaPositionMs?: number;
  revision?: number;
  source?: string;
  externalLineId?: string;
  dedupeConsecutive?: boolean;
  ankiNoteId?: number;
  timestampMs?: number;
}

export interface HeartbeatEventInput {
  workUid?: string;
  title?: string;
  variant?: string;
  category?: MediaCategory;
  unitUid?: string;
  unitNumberLabel?: string;
  wallDeltaMs: number;
  mediaDurationDeltaMs?: number;
  playbackSpeed?: number;
  paused?: boolean;
  focused?: boolean;
  timestampMs?: number;
}

export interface BreakEventInput {
  eventUid?: string;
  workUid?: string;
  kind: "pause" | "lookup_open" | "lookup_close" | "window_unfocus";
  timestampMs?: number;
}

export interface LookupEventInput {
  eventUid?: string;
  workUid?: string;
  title?: string;
  variant?: string;
  category?: MediaCategory;
  unitUid?: string;
  unitNumberLabel?: string;
  readingEventUid?: string;
  headword: string;
  reading?: string;
  surface?: string;
  contextSentence?: string;
  dwellMs?: number;
  timestampMs?: number;
}

export interface MiningEventInput {
  eventUid?: string;
  workUid?: string;
  title?: string;
  variant?: string;
  category?: MediaCategory;
  unitUid?: string;
  unitNumberLabel?: string;
  readingEventUid?: string;
  lookupEventUid?: string;
  ankiNoteId?: number;
  headword: string;
  reading?: string;
  hasAudio?: boolean;
  hasScreenshot?: boolean;
  timestampMs?: number;
}

export type DesktopFileDropHandler = (paths: string[]) => void;

export interface SystemThemePalette {
  source: string;
  mode: "dark" | "light" | string;
  primary: string;
  secondary: string | null;
  surface: string | null;
  onSurface: string | null;
  error: string | null;
}

export type KanjiSortPreset =
  | "global_frequency"
  | "frequency"
  | "jlpt"
  | "joyo"
  | "anki_maturity"
  | "codepoint";

export interface LinguisticsQueryRequest {
  workUid?: string | null;
  minLookups?: number;
  kanjiSort?: KanjiSortPreset;
  noveltyBucketChars?: 10000 | 25000 | 50000 | 100000;
  includeKanji?: boolean;
  includeNovelty?: boolean;
  includeMining?: boolean;
  includeAnki?: boolean;
  includeLookupDensity?: boolean;
}

export interface MiningCandidateRow {
  headword: string;
  reading: string;
  pos: string;
  lookupCount: number;
  occurrenceCount: number;
  activeGlobalRank: number | null;
  compositeScore: number;
  contextSentence: string;
  latestWorkTitle: string;
  latestLookupMs: number;
}

export interface AnkiRelookupLeech {
  headword: string;
  reading: string;
  relookupCount: number;
  totalLookups: number;
  maxIntervalDays: number;
  totalLapses: number;
  contextSentence: string;
}

export interface KanjiGridCell {
  character: string;
  frequency: number;
  zipfIntensity: number;
  ankiMaturity: "none" | "learning" | "mature";
  linkedWordsCount: number;
  jlptLevel: number | null;
  joyoGrade: number | null;
  globalRank?: number | null;
}

export interface NoveltyBucketPoint {
  bucketIndex: number;
  charStart: number;
  charEnd: number;
  label: string;
  newWordsCount: number;
  newWordsPer10kChars: number;
}

export interface DailyLookupDensityPoint {
  date: string;
  lookupsCount: number;
  textLookupsCount: number;
  avLookupsCount: number;
  charsRead: number;
  avActiveSeconds: number;
  lookupsPer1kChars: number;
  lookupsPerActiveHour: number;
}

export interface AnkiWorkRetention {
  workUid: string;
  workTitle: string;
  cardsCount: number;
  matureCardsCount: number;
  reviewsCount: number;
  passedReviewsCount: number;
  retentionPct: number;
  avgIntervalDays: number;
  postMiningRelookups: number;
}

export interface AnkiTagRetention {
  tagUid: string;
  tagLabel: string;
  cardsCount: number;
  matureCardsCount: number;
  reviewsCount: number;
  passedReviewsCount: number;
  retentionPct: number;
  avgIntervalDays: number;
  postMiningRelookups: number;
}

export interface AnkiTotalRetention {
  cardsCount: number;
  matureCardsCount: number;
  youngCardsCount: number;
  reviewsCount: number;
  passedReviewsCount: number;
  retentionPct: number;
  matureReviewsCount: number;
  maturePassedReviewsCount: number;
  matureRetentionPct: number;
  youngReviewsCount: number;
  youngPassedReviewsCount: number;
  youngRetentionPct: number;
  avgIntervalDays: number;
}

export interface LinguisticsSnapshot {
  totalUniqueWords: number;
  totalUniqueKanji: number;
  wordsInAnki: number;
  totalLookups: number;
  totalMined: number;
  lookupToMinedConversionPct: number;
  postMiningRelookupRatePct: number;
  untokenizedEventsCount: number;
  ankiSyncedNotesCount: number;
  ankiLastSyncedAtMs: number | null;
  miningCandidates: MiningCandidateRow[];
  relookupLeeches: AnkiRelookupLeech[];
  kanjiGrid: KanjiGridCell[];
  noveltyCurve: NoveltyBucketPoint[];
  lookupDensity: DailyLookupDensityPoint[];
  ankiTotalRetention: AnkiTotalRetention;
  ankiRetentionByWork: AnkiWorkRetention[];
  ankiRetentionByTag: AnkiTagRetention[];
}

export interface KanjiWordMatch {
  headword: string;
  reading: string;
  pos: string;
  occurrenceCount: number;
  lookupCount: number;
  inAnki: boolean;
}

export interface SourceSentenceSample {
  workUid: string;
  workTitle: string;
  logicalDate: string;
  sentence: string;
}

export interface KanjiDetailResponse {
  character: string;
  totalFrequency: number;
  jlptLevel: number | null;
  joyoGrade: number | null;
  globalRank?: number | null;
  words: KanjiWordMatch[];
  samples: SourceSentenceSample[];
}

export interface NlpBackfillResult {
  processedEvents: number;
  remainingUntokenized: number;
}

export interface AnkiSyncConfig {
  enabled: boolean;
  endpoint: string;
  deckFilter: string;
  wordFields: string[];
  sentenceFields: string[];
  lastSyncedAtMs?: number | null;
}

export interface AnkiSyncResult {
  notesSynced: number;
  cardsSynced: number;
  reviewsSynced: number;
  wordsLinked: number;
  syncedAtMs: number;
}

export type GoalMetricType =
  | "immersion_hours"
  | "characters"
  | "cards_mined"
  | "works_completed"
  | "units_completed"
  | "custom";

export interface EasyDays {
  mon: number;
  tue: number;
  wed: number;
  thu: number;
  fri: number;
  sat: number;
  sun: number;
}

export interface GoalInput {
  name: string;
  metricType: GoalMetricType;
  targetValue: number;
  startDate: string;
  endDate: string | null;
  easyDays: EasyDays;
  mediaType?: string | null;
  startDateTime?: string | null;
  endDateTime?: string | null;
  icon?: string | null;
  overrideIcon?: string | null;
}

export interface GoalWithProgress {
  uid: string;
  name: string;
  metricType: GoalMetricType;
  targetValue: number;
  startDate: string;
  endDate: string | null;
  easyDays: EasyDays;
  mediaType?: string | null;
  startDateTime?: string | null;
  endDateTime?: string | null;
  icon?: string | null;
  overrideIcon?: string | null;
  achievedTotal: number;
  achievedToday: number;
  remaining: number;
  percentComplete: number;
  requiredToday: number;
  pace30dPerDay: number;
  projectedCompletionDate: string | null;
  daysAheadOrBehind: number | null;
  updatedAt: number;
}

export type SentenceReadabilityBucket =
  | "i0"
  | "i1"
  | "i2_3"
  | "i4_plus"
  | "untokenized";

export type SentenceSortBy =
  | "newest"
  | "oldest"
  | "easiest"
  | "i1_first"
  | "longest";

export type SentenceSearchMode =
  | "browse"
  | "fts5_trigram"
  | "kanji_index"
  | "substring_word"
  | "hybrid";

export type SentenceSourceFilter =
  | "all"
  | "live"
  | "kyaru:video"
  | "kyaru:epub"
  | "kyaru:manga"
  | "gsm_import"
  | "manual";

export interface SentenceSearchRequest {
  query?: string | null;
  category?: MediaCategory | "all" | null;
  subcategory?: string | null;
  workUid?: string | null;
  unitUid?: string | null;
  source?: SentenceSourceFilter | null;
  dateFrom?: string | null;
  dateTo?: string | null;
  minedFilter?: "all" | "mined" | "unmined";
  readabilityBucket?: "all" | SentenceReadabilityBucket;
  kanjiChar?: string | null;
  wordHeadword?: string | null;
  wordReading?: string | null;
  familiarityMinOccurrences?: number | null;
  sortBy?: SentenceSortBy;
  limit?: number;
  offset?: number;
  includeSummary?: boolean;
}

export interface SentenceWordHint {
  headword: string;
  reading: string;
  pos: string;
  lookupCount: number;
  occurrenceCount: number;
}

export interface SentenceRecord {
  uid: string;
  sessionUid: string;
  workUid: string;
  workTitle: string;
  workCategory?: MediaCategory;
  workSubcategory?: string;
  unitUid: string | null;
  unitLabel: string | null;
  timestampMs: number;
  logicalDate: string;
  rawText: string;
  cleanedCharCount: number;
  source: string;
  tokenized: boolean;
  uniqueWordCount: number;
  knownWordCount: number;
  unknownWordCount: number;
  readabilityBucket: SentenceReadabilityBucket;
  isMined: boolean;
  ankiNoteIds: number[];
  unknownWords: SentenceWordHint[];
}

export interface SentenceSearchResponse {
  totalCount: number;
  totalChars: number;
  minedCount: number;
  i1Count: number;
  searchMode?: SentenceSearchMode;
  items: SentenceRecord[];
}

export interface SentenceContextLine {
  uid: string;
  timestampMs: number;
  logicalDate: string;
  rawText: string;
  cleanedCharCount: number;
  isMined: boolean;
}

export interface SentenceContextResponse {
  target: SentenceRecord;
  before: SentenceContextLine[];
  after: SentenceContextLine[];
}

export interface ComprehensionQueryRequest {
  workUid?: string | null;
  familiarityMinOccurrences?: number | null;
}

export interface WorkComprehensionRow {
  workUid: string;
  workTitle: string;
  subcategory: string;
  tokenizedSentences: number;
  i0Count: number;
  i1Count: number;
  i23Count: number;
  i4PlusCount: number;
  comprehensiblePct: number;
  avgUnknownWords: number;
}

export interface DailyComprehensionPoint {
  logicalDate: string;
  tokenizedSentences: number;
  i0Count: number;
  i1Count: number;
  comprehensiblePct: number;
}

export interface ComprehensionSummary {
  totalSentences: number;
  tokenizedSentences: number;
  untokenizedSentences: number;
  i0Count: number;
  i1Count: number;
  i23Count: number;
  i4PlusCount: number;
  i0Pct: number;
  i1Pct: number;
  comprehensiblePct: number;
  avgUnknownWords: number;
  byWork: WorkComprehensionRow[];
  dailyTrend: DailyComprehensionPoint[];
}

export type SentenceCleanupPreset =
  | "consecutive_duplicates"
  | "exact_duplicates"
  | "short_noise"
  | "punctuation_only";

export interface SentenceCleanupPreviewRequest {
  preset: SentenceCleanupPreset;
  workUid?: string | null;
  maxChars?: number;
  windowSeconds?: number;
}

export interface SentenceCleanupSample {
  uid: string;
  workTitle: string;
  logicalDate: string;
  rawText: string;
  cleanedCharCount: number;
  reason: string;
}

export interface SentenceCleanupPreviewResponse {
  preset: string;
  matchingCount: number;
  totalCharsRemoved: number;
  affectedSessions: number;
  matchingUids: string[];
  samples: SentenceCleanupSample[];
}

export interface BulkSentenceActionRequest {
  action: "delete" | "reassign_work";
  sentenceUids: string[];
  targetWorkUid?: string | null;
  targetUnitUid?: string | null;
}

export interface BulkSentenceActionResult {
  affectedSentences: number;
  affectedSessions: number;
  invalidatedDates: string[];
}

export type SentenceExportFormat = "csv" | "jsonl" | "anki_tsv";

export interface SentenceExportRequest {
  filter?: SentenceSearchRequest;
  selectedUids?: string[] | null;
  format: SentenceExportFormat;
}

export interface SentenceExportResponse {
  filename: string;
  mimeType: string;
  rowCount: number;
  content: string;
}

export interface GsmWorkCandidate {
  gameName: string;
  lineCount: number;
  alreadyImportedCount: number;
  minedLineCount: number;
  totalChars: number;
  firstDate: string;
  lastDate: string;
  matchedWorkUid: string | null;
  matchedWorkTitle: string | null;
  suggestedCategory: MediaCategory;
  suggestedSubcategory: string;
}

export interface GsmImportPreview {
  totalLines: number;
  newLines: number;
  alreadyImportedLines: number;
  minedLines: number;
  firstDate: string | null;
  lastDate: string | null;
  works: GsmWorkCandidate[];
}

export interface GsmWorkMappingInput {
  gameName: string;
  targetWorkUid?: string | null;
  createTitle?: string | null;
  category?: MediaCategory;
  subcategory?: string;
  skip?: boolean;
}

export interface GsmImportApplyRequest {
  dbPath?: string | null;
  dbBase64?: string | null;
  mappings: GsmWorkMappingInput[];
}

export interface GsmImportResult {
  worksCreated: number;
  sessionsCreated: number;
  sentencesImported: number;
  duplicatesSkipped: number;
  miningLinksCreated: number;
  invalidatedDates: string[];
}

export interface FullBackupExportResponse {
  filename: string;
  mimeType: string;
  zipBase64: string;
  byteLength: number;
  worksCount: number;
  sessionsCount: number;
  coversCount: number;
}

export interface FullBackupRestoreResult {
  worksCount: number;
  unitsCount: number;
  sessionsCount: number;
  readingEventsCount: number;
  coversRestored: number;
  emergencyBackupFilename: string;
}

export interface CsvExportResponse {
  filename: string;
  mimeType: string;
  rowCount: number;
  content: string;
}

export interface MediaCsvWorkFields {
  category: MediaCategory;
  subcategory: string;
  status: WorkStatus;
  trackingStatus: TrackingStatus;
  language: string;
  description: string;
  characterCountTarget: number;
  unitCountTarget: number;
  tags: string[];
  extraData: Record<string, string>;
}

export interface MediaCsvNewRow {
  rowIndex: number;
  title: string;
  variant: string;
  reviewToken: string;
  incoming: MediaCsvWorkFields;
}

export interface MediaCsvConflict {
  rowIndex: number;
  title: string;
  variant: string;
  reviewToken: string;
  existing: MediaCsvWorkFields;
  incoming: MediaCsvWorkFields;
  differingFields: string[];
}

export interface MediaCsvAnalysis {
  totalRows: number;
  unchangedCount: number;
  newRows: MediaCsvNewRow[];
  conflicts: MediaCsvConflict[];
}

export type MediaCsvAction =
  | "create"
  | "overwrite"
  | "merge_non_empty"
  | "keep_existing";

export interface MediaCsvImportSelection {
  title: string;
  variant: string;
  reviewToken: string;
  action: MediaCsvAction;
}

export interface MediaCsvApplyRequest {
  csvContent: string;
  selections: MediaCsvImportSelection[];
}

export interface MediaCsvApplyResult {
  createdCount: number;
  overwrittenCount: number;
  mergedCount: number;
  keptCount: number;
}

export interface ActivityCsvRowPreview {
  rowIndex: number;
  date: string;
  title: string;
  variant: string;
  category: MediaCategory;
  durationMinutes: number;
  characters: number;
  language: string;
  notes: string;
  workExists: boolean;
  isDuplicate: boolean;
  hasGsmSyncMarker: boolean;
}

export interface ActivityCsvAnalysis {
  totalRows: number;
  importableCount: number;
  duplicateCount: number;
  missingWorksCount: number;
  missingWorks: string[];
  rows: ActivityCsvRowPreview[];
}

export interface ActivityCsvApplyRequest {
  csvContent: string;
  createMissingWorks: boolean;
}

export interface ActivityCsvApplyResult {
  importedCount: number;
  skippedDuplicates: number;
  skippedMissingWorks: number;
  createdWorksCount: number;
}

export type SyncTransportKind = "disabled" | "local_folder" | "google_drive";

export type SyncMediaPolicy =
  | "progress_only"
  | "auto_novels_ondemand_manga"
  | "auto_all";

export type GoogleDriveCredentialSource = "none" | "custom" | "env" | "bundled";

export type GoogleDriveAuthFlowState = "idle" | "pending" | "succeeded" | "error";

export interface GoogleDriveAuthStatus {
  connected: boolean;
  accountEmail: string | null;
  accountName: string | null;
  tokenExpiresAtMs: number | null;
  oauthConfigured: boolean;
  credentialSource: GoogleDriveCredentialSource;
  customClientId: string;
  hasCustomClientSecret: boolean;
  oauthProjectId?: string | null;
  hoshiDriveScopeGranted?: boolean;
  authFlowState: GoogleDriveAuthFlowState;
  authFlowError: string | null;
}

export interface GoogleDriveOAuthConfigUpdate {
  clientId: string;
  clientSecret?: string | null;
}

export interface GoogleDriveAuthStartResult {
  authUrl: string;
  redirectUri: string;
  expiresAtMs: number;
  openedBrowser: boolean;
}

export interface SyncConfig {
  enabled: boolean;
  transportKind: SyncTransportKind;
  profileId: string;
  localFolderPath: string;
  syncCovers: boolean;
  syncMediaPolicy: SyncMediaPolicy;
  syncPreferences: boolean;
  syncMediaServers?: boolean;
  syncJimaku?: boolean;
  autoSyncIntervalMinutes: number;
}

export interface SyncConfigUpdate {
  enabled: boolean;
  transportKind: SyncTransportKind;
  profileId: string;
  localFolderPath: string;
  syncCovers: boolean;
  syncMediaPolicy: SyncMediaPolicy;
  syncPreferences: boolean;
  syncMediaServers?: boolean;
  syncJimaku?: boolean;
  autoSyncIntervalMinutes: number;
}

export type SyncLifecycleState =
  | "unconfigured"
  | "clean"
  | "dirty"
  | "syncing"
  | "incompatible_remote"
  | "error";

export interface SyncStatus {
  config: SyncConfig;
  state: SyncLifecycleState;
  dirty: boolean;
  lastSyncAtMs: number | null;
  lastSyncDeviceId: string | null;
  remoteGeneration: number | null;
  lastError: string | null;
  googleDrive: GoogleDriveAuthStatus;
}

export interface SyncConnectionTestResult {
  ok: boolean;
  message: string;
  remoteManifestFound: boolean;
  remoteGeneration: number | null;
  remoteFilesCount: number;
}

export interface SyncRunResult {
  status: SyncStatus;
  pushedGeneration: number | null;
  pulledChunks: number;
  pushedChunks: number;
  invalidatedDates: string[];
  localChanged?: boolean;
  pulledWorks?: number;
  pulledSessions?: number;
  autoMergedDuplicates?: number;
  uploadedMediaBlobs?: number;
  downloadedMediaBlobs?: number;
}

export interface SyncTransferProgress {
  unitUid: string | null;
  sha256: string;
  bytesTransferred: number;
  totalBytes: number;
}

export interface DownloadSyncedMediaResult {
  unitUid: string;
  mediaAssetUri: string;
  mediaAssetSha256: string;
  mokuroAssetUri: string | null;
  bytesDownloaded: number;
}

export type BookshelfSurface = "epub" | "manga";

export interface BookshelfUnit {
  uid: string;
  workUid: string;
  unitKind: UnitKind;
  sortIndex: number;
  numberLabel: string;
  title: string;
  coverBlobSha256: string | null;
  mediaAssetUri: string | null;
  mediaAssetSha256: string | null;
  surface: BookshelfSurface;
  assetBadge: string | null;
  percentComplete: number;
  progressLabel: string;
  lastOpenedAt: number | null;
  isBound: boolean;
  isFinished: boolean;
  cloudAvailable?: boolean;
  cloudSizeBytes?: number | null;
  cloudMokuroSha256?: string | null;
  connectHostAvailable?: boolean;
  connectHostName?: string | null;
}

export interface BookshelfWork {
  uid: string;
  title: string;
  variant: string;
  subcategory: string;
  description: string;
  coverBlobSha256: string | null;
  updatedAt: number;
  lastReadAt: number;
  resumeUnitUid: string;
  resumeUnitLabel: string;
  overallPercentComplete: number;
  bookmarkSummary: string;
  isFinished: boolean;
  boundUnitCount: number;
  units: BookshelfUnit[];
  webnovelProvider?: string | null;
  webnovelUrl?: string | null;
  webnovelChaptersCount?: number | null;
  webnovelIncludeNotes?: boolean | null;
}

export interface MokuroCatalogGenreCount {
  name: string;
  count: number;
}

export interface MokuroCatalogSeries {
  seriesTitle: string;
  nativeTitle: string | null;
  romajiTitle: string | null;
  englishTitle: string | null;
  synonyms: string[];
  tag: string | null;
  genres: string[];
  anilistId: number | null;
  malId: number | null;
  updatedAt: string | null;
  coverUrl: string | null;
}

export interface MokuroCatalogIndex {
  baseUrl: string;
  fetchedAtMs: number;
  totalSeries: number;
  tags: string[];
  genreCounts: MokuroCatalogGenreCount[];
  series: MokuroCatalogSeries[];
}

export interface MokuroCatalogVolume {
  volumeTitle: string;
  numberLabel: string;
  mokuroModified: number | null;
  cbzUrl: string;
  mokuroUrl: string;
}

export interface MokuroCatalogSeriesDetail {
  baseUrl: string;
  seriesTitle: string;
  displayTitle: string;
  nativeTitle: string | null;
  romajiTitle: string | null;
  englishTitle: string | null;
  tag: string | null;
  anilistId: number | null;
  malId: number | null;
  volumes: MokuroCatalogVolume[];
}

export type MokuroCatalogUrlResolution =
  | {
      kind: "series";
      baseUrl: string;
      seriesTitle: string;
    }
  | {
      kind: "directCbz";
      cbzUrl: string;
      mokuroUrl: string | null;
      fileName: string;
      suggestedWorkTitle: string;
      suggestedNumberLabel: string;
    };

export interface ImportMokuroCatalogVolumeInput {
  baseUrl?: string | null;
  seriesTitle?: string | null;
  volumeTitle?: string | null;
  cbzUrl: string;
  mokuroUrl?: string | null;
  workUid?: string | null;
  workTitle?: string | null;
  workVariant?: string | null;
  subcategory?: string | null;
  language?: string | null;
  numberLabel?: string | null;
  unitTitle?: string | null;
  anilistId?: number | null;
  malId?: number | null;
}

export type DictionaryTriggerMode =
  | "shift_hover"
  | "alt_hover"
  | "ctrl_hover"
  | "hover"
  | "click";

export type DictionaryMode = "embedded" | "relay";

export interface DictionaryConfig {
  enabled: boolean;
  mode: DictionaryMode;
  embeddedPort: number;
  endpoint: string;
  scanLength: number;
  triggerMode: DictionaryTriggerMode;
  ankiDeck: string;
  ankiModel: string;
}

export interface EmbeddedHachidoriStatus {
  installed: boolean;
  version: string | null;
  pinnedVersion: string;
  running: boolean;
  origin: string | null;
  hostUrl: string | null;
  settingsUrl: string | null;
  port: number;
  extDir: string | null;
  lastError: string | null;
}

export interface EmbeddedHachidoriEngineDictionary {
  id: string;
  title: string;
  revision: string | null;
  enabled: boolean;
  termCount: number;
}

export interface EmbeddedHachidoriEngineStatus {
  ready: boolean;
  loading: boolean;
  dictionaryCount: number;
  storageBackend: string | null;
  threaded: boolean | null;
  version: string | null;
  dictionaries: EmbeddedHachidoriEngineDictionary[];
  error: string | null;
}

export interface DictionaryPackageInfo {
  id: string;
  title: string;
  revision: string | null;
}

export interface DictionaryStatus {
  connected: boolean;
  endpoint: string;
  version: string | null;
  dictionaries: DictionaryPackageInfo[];
  error: string | null;
}

export interface DictionaryPitchAccent {
  dictionary: string;
  positions: number[];
}

export interface DictionaryFrequency {
  dictionary: string;
  displayValue: string;
}

export interface DictionaryDefinitionGroup {
  dictionary: string;
  tags: string[];
  glosses: string[];
}

export interface DictionaryEntry {
  headword: string;
  reading: string;
  deinflectionTrace: string[];
  tags: string[];
  pitchAccents: DictionaryPitchAccent[];
  frequencies: DictionaryFrequency[];
  definitions: DictionaryDefinitionGroup[];
}

export interface DictionaryLookupRequest {
  text: string;
  scanLength?: number;
  endpoint?: string;
}

export interface DictionaryLookupResponse {
  query: string;
  matchedLength: number;
  entries: DictionaryEntry[];
}

export interface DictionaryMineInput {
  headword: string;
  reading?: string | null;
  glossary?: string | null;
  sentence?: string | null;
  pitchAccent?: string | null;
  workUid?: string | null;
  unitUid?: string | null;
  sourceTitle?: string | null;
  screenshotDataUrl?: string | null;
  screenshotFilename?: string | null;
  audioDataUrl?: string | null;
  audioFilename?: string | null;
  pictureField?: string | null;
  sentenceAudioField?: string | null;
  sentenceField?: string | null;
  deckName?: string | null;
  modelName?: string | null;
}

export interface DictionaryMineResult {
  ankiNoteId: number;
  deckName: string;
  modelName: string;
  headword: string;
  hasAudio: boolean;
  hasScreenshot: boolean;
}

export interface SubtitleCue {
  index: number;
  startSeconds: number;
  endSeconds: number;
  text: string;
}

export interface VideoSubtitleTrack {
  unitUid: string;
  subtitleAssetUri: string | null;
  fileName: string | null;
  format: string | null;
  source?: string | null;
  cues: SubtitleCue[];
}

export interface WatchShelfUnit {
  uid: string;
  workUid: string;
  numberLabel: string;
  title: string;
  sortIndex: number;
  durationSeconds: number;
  positionSeconds: number;
  percentComplete: number;
  lastOpenedAt: number | null;
  hasSubtitles: boolean;
  subtitleFileName: string | null;
  mediaAssetUri: string | null;
  sourceKind: MediaAssetSourceKind;
  isYoutubeStream: boolean;
  isMediaServerStream?: boolean;
  isConnectHostStream?: boolean;
  connectHostId?: string | null;
  connectHostName?: string | null;
  remoteFileSizeBytes?: number | null;
}

export interface WatchShelfWork {
  uid: string;
  title: string;
  variant: string;
  subcategory: string;
  description: string;
  coverBlobSha256: string | null;
  updatedAt: number;
  episodeCount: number;
  subtitledCount: number;
  resumeUnitUid: string | null;
  units: WatchShelfUnit[];
  mediaServerUid?: string | null;
  mediaServerKind?: MediaServerKind | null;
  connectHostId?: string | null;
  connectHostName?: string | null;
}

export interface YtdlpStatus {
  available: boolean;
  version: string | null;
  error: string | null;
}

export interface YoutubeInspectResult {
  videoId: string;
  title: string;
  channel: string;
  durationSeconds: number;
  thumbnailUrl: string | null;
  webpageUrl: string;
  manualJaSubs: boolean;
  autoJaSubs: boolean;
  availableJaLangs: string[];
}

export interface YoutubeImportRequest {
  url: string;
  mode: "stream" | "download";
  workUid?: string | null;
  workTitle?: string | null;
  subcategory?: string | null;
}

export interface YoutubeImportResult {
  workUid: string;
  unitUid: string;
  title: string;
  mode: string;
  subtitleCount: number;
  mediaAssetUri: string;
  subtitleAssetUri: string | null;
}

export interface LocalVideoImportRequest {
  videoPath: string;
  subtitlePath?: string | null;
  workUid?: string | null;
  workTitle?: string | null;
  numberLabel?: string | null;
  unitTitle?: string | null;
  subcategory?: string | null;
}

export interface LocalFileFilter {
  name: string;
  extensions: string[];
}

export interface PickLocalFileOptions {
  title?: string;
  filters?: LocalFileFilter[];
}

export interface ScanLocalVideoFolderInput {
  folderPath: string;
}

export interface ScannedVideoEpisode {
  videoPath: string;
  fileName: string;
  relativePath: string;
  fileSizeBytes: number;
  episodeNumber: number | null;
  seasonNumber: number | null;
  numberLabel: string;
  title: string;
  sortIndex: number;
  subtitlePath: string | null;
  subtitleFileName: string | null;
  alreadyImportedUnitUid: string | null;
}

export interface ScannedVideoShow {
  key: string;
  suggestedTitle: string;
  subcategory: string;
  folderPath: string;
  matchedWorkUid: string | null;
  matchedWorkTitle: string | null;
  episodes: ScannedVideoEpisode[];
  subtitledCount: number;
}

export interface ScannedVideoFolderResult {
  rootFolderPath: string;
  shows: ScannedVideoShow[];
  totalVideoCount: number;
  totalSubtitleCount: number;
  matchedSubtitleCount: number;
  unmatchedSubtitles: string[];
  truncated?: boolean;
  scannedEntries?: number;
}

export interface ImportScannedEpisodeSpec {
  videoPath: string;
  numberLabel: string;
  title: string;
  sortIndex: number;
  subtitlePath: string | null;
}

export interface ImportScannedShowSpec {
  workUid: string | null;
  title: string;
  subcategory: string;
  episodes: ImportScannedEpisodeSpec[];
}

export interface ImportScannedVideoShowsInput {
  shows: ImportScannedShowSpec[];
}

export interface ImportedScannedShowSummary {
  workUid: string;
  title: string;
  importedEpisodes: number;
  updatedEpisodes: number;
  pairedSubtitles: number;
  firstUnitUid: string | null;
}

export interface ImportScannedVideoShowsResult {
  shows: ImportedScannedShowSummary[];
  totalImportedEpisodes: number;
  totalUpdatedEpisodes: number;
  totalPairedSubtitles: number;
}

export interface ResolvedVideoStream {
  unitUid: string;
  streamUrl: string;
  isExternal: boolean;
  isConnectHostStream?: boolean;
  connectVideoQuality?: ConnectVideoQuality | null;
  supportsTranscode?: boolean;
}

// ---------------------------------------------------------------------------
// BitTorrent downloads (desktop only; mirrors src-tauri/src/torrent)
// ---------------------------------------------------------------------------

export type TorrentFileKind = "video" | "subtitle" | "other";
export type TorrentMode = "stream" | "download";
export type TorrentJobState =
  | "offline"
  | "initializing"
  | "downloading"
  | "paused"
  | "completed"
  | "error";

export type NyaaCategory =
  | "anime_raw"
  | "anime_all"
  | "anime_english"
  | "anime_non_english"
  | "live_action_raw"
  | "all";
export type NyaaFilter = "none" | "no_remakes" | "trusted_only";

export interface NyaaSearchInput {
  query: string;
  category?: NyaaCategory;
  filter?: NyaaFilter;
}

export interface NyaaSearchResult {
  title: string;
  infoHash: string;
  magnet: string;
  torrentUrl: string | null;
  viewUrl: string | null;
  size: string;
  sizeBytes: number;
  seeders: number;
  leechers: number;
  downloads: number;
  category: string;
  publishedAt: number | null;
  trusted: boolean;
  remake: boolean;
}

export interface InspectTorrentInput {
  magnet?: string | null;
  torrentUrl?: string | null;
  torrentBase64?: string | null;
}

export interface TorrentInspectFile {
  index: number;
  path: string;
  size: number;
  kind: TorrentFileKind;
  episode: number | null;
  pairedSubtitleIndex: number | null;
}

export interface TorrentInspectResult {
  infoHash: string;
  name: string;
  suggestedTitle: string;
  totalBytes: number;
  files: TorrentInspectFile[];
}

export interface ImportTorrentInput {
  infoHash: string;
  mode: TorrentMode;
  workTitle?: string | null;
  workUid?: string | null;
  selectedFileIndices: number[];
}

export interface ImportTorrentResult {
  infoHash: string;
  workUid: string;
  unitUids: string[];
  firstUnitUid: string | null;
  mode: TorrentMode;
}

export interface TorrentFileSnapshot {
  fileIndex: number;
  relPath: string;
  kind: TorrentFileKind;
  unitUid: string | null;
  size: number;
  downloaded: number;
  complete: boolean;
}

export interface TorrentJobSnapshot {
  infoHash: string;
  name: string;
  workUid: string;
  workTitle: string;
  mode: TorrentMode;
  state: TorrentJobState;
  progress: number;
  downloadedBytes: number;
  totalBytes: number;
  downloadSpeedBps: number;
  etaSeconds: number | null;
  error: string | null;
  addedAt: number;
  completedAt: number | null;
  files: TorrentFileSnapshot[];
}

export interface TorrentSettings {
  downloadDir: string | null;
  downloadLimitKbps: number;
  maxPeers: number;
  listenPort: number;
  dhtEnabled: boolean;
}

// ---------------------------------------------------------------------------
// Single-window native libmpv GPU underlay (mirrors src-tauri/src/mpv)
// ---------------------------------------------------------------------------

export interface VideoBackendCapabilities {
  activeBackend: "libmpv" | "html5" | string;
  libmpvAvailable: boolean;
  libmpvVersion: string | null;
  loadedPath: string | null;
  surfaceBackend: string;
  fallbackReason: string | null;
}

export interface NativeSurfaceRect {
  x: number;
  y: number;
  width: number;
  height: number;
  dpr: number;
}

export interface NativeMediaTrack {
  id: number;
  trackType: "audio" | "sub" | "video" | string;
  title: string | null;
  lang: string | null;
  codec: string | null;
  external: boolean;
  selected: boolean;
  isBitmap: boolean;
}

export interface NativeChapter {
  title: string | null;
  time: number;
}

export interface NativeVideoState {
  unitUid: string | null;
  sourceUri: string | null;
  isTorrentStream: boolean;
  mounted: boolean;
  loaded: boolean;
  timePos: number;
  duration: number;
  paused: boolean;
  eofReached: boolean;
  pausedForCache: boolean;
  bufferingPercent: number;
  speed: number;
  volume: number;
  muted: boolean;
  audioTrackId: number | null;
  subtitleTrackId: number | null;
  liveSubText: string | null;
  liveSubStart?: number | null;
  liveSubEnd?: number | null;
  tracks: NativeMediaTrack[];
  chapters?: NativeChapter[];
  error: string | null;
}

export type NativeVideoCommand =
  | { type: "play" }
  | { type: "pause" }
  | { type: "togglePause" }
  | { type: "seek"; seconds: number }
  | { type: "setSpeed"; speed: number }
  | { type: "setVolume"; volume: number }
  | { type: "setMute"; muted: boolean }
  | { type: "setAudioTrack"; trackId: number }
  | { type: "setSubtitleTrack"; trackId: number | null }
  | { type: "keypress"; key: string }
  | { type: "scriptBinding"; name: string }
  | { type: "scriptMessage"; args: string[] }
  | { type: "stop" };

export interface NativeVideoLoadResult {
  unitUid: string;
  sourceUri: string;
  isTorrentStream: boolean;
  state: NativeVideoState;
}

// ---------------------------------------------------------------------------
// Watch subtitle annotations, cue media slicing & Update Last Card
// ---------------------------------------------------------------------------

export type SubtitleAnnotationKind =
  | "lapsed_anki"
  | "lookup_leech"
  | "i1_target";

export interface SubtitleTokenAnnotation {
  startUtf16: number;
  endUtf16: number;
  surface: string;
  headword: string;
  reading: string;
  pos: string;
  kind: SubtitleAnnotationKind;
  lookupCount: number;
  occurrenceCount: number;
  inAnki: boolean;
  lapses: number;
  intervalDays: number;
  queue: number | null;
}

export interface AnnotatedSubtitleCue {
  index: number;
  tokens: SubtitleTokenAnnotation[];
}

export interface AnnotateSubtitleCuesRequest {
  cues: Array<{ index: number; text: string }>;
  familiarityMinOccurrences?: number | null;
}

export interface AnnotateSubtitleCuesResponse {
  cues: AnnotatedSubtitleCue[];
}

export type CueAudioFormat = "mp3" | "opus";
export type ScreenshotMode = "webp" | "animated_avif";

export interface WatchMiningSettings {
  audioPadStartMs: number;
  audioPadEndMs: number;
  audioFormat: CueAudioFormat;
  screenshotMode: ScreenshotMode;
  animatedAvifFps: number;
  animatedAvifMaxWidth: number;
  animatedAvifMaxDurationSec: number;
  pictureField: string | null;
  sentenceAudioField: string | null;
  sentenceField: string | null;
  updateLastCardOverwrite: boolean;
}

export interface ExtractedCueMedia {
  dataUrl: string;
  mimeType: string;
  ext: string;
  byteLen: number;
}

export interface UpdateLastAnkiCardInput {
  sentence?: string | null;
  screenshotDataUrl?: string | null;
  screenshotFilename?: string | null;
  audioDataUrl?: string | null;
  audioFilename?: string | null;
  overwrite?: boolean | null;
  workUid?: string | null;
  unitUid?: string | null;
  sourceTitle?: string | null;
  pictureField?: string | null;
  sentenceAudioField?: string | null;
  sentenceField?: string | null;
}

export interface UpdateLastAnkiCardResult {
  ankiNoteId: number;
  headword: string;
  updatedFields: string[];
  hasAudio: boolean;
  hasScreenshot: boolean;
}

export type HoshiAndroidTargetKind =
  | "google_drive"
  | "local_folder"
  | "backup_archive";

export type HoshiSyncDirection =
  | "bidirectional"
  | "pull_from_hoshi"
  | "push_to_hoshi";

export interface HoshiAndroidConfig {
  targetKind: HoshiAndroidTargetKind;
  direction: HoshiSyncDirection;
  localFolderPath: string;
  importSessions: boolean;
  exportSessions: boolean;
  lastSyncAtMs: number | null;
}

export interface HoshiAndroidConfigUpdate {
  targetKind?: HoshiAndroidTargetKind;
  direction?: HoshiSyncDirection;
  localFolderPath?: string;
  importSessions?: boolean;
  exportSessions?: boolean;
}

export interface HoshiAndroidRunRequest {
  targetKind?: HoshiAndroidTargetKind;
  direction?: HoshiSyncDirection;
  localFolderPath?: string;
  importSessions?: boolean;
  exportSessions?: boolean;
  dryRun?: boolean;
}

export interface ImportHoshiArchiveInput {
  fileName: string;
  base64Bytes: string;
  dryRun?: boolean;
  importSessions?: boolean;
}

export interface ExportHoshiArchiveInput {
  includeSessions?: boolean;
}

export interface ExportHoshiArchiveResult {
  filename: string;
  sizeBytes: number;
  bookCount: number;
  base64Zip: string;
}

export interface HoshiAndroidBookSyncItem {
  syncKey: string;
  hoshiTitle: string;
  matched: boolean;
  workUid: string | null;
  workTitle: string | null;
  unitUid: string | null;
  unitLabel: string | null;
  matchMethod: string | null;
  bookmarkAction: string;
  localCharCount: number | null;
  remoteCharCount: number | null;
  mergedCharCount: number | null;
  highlightsPulled: number;
  highlightsPushed: number;
  sasayakiAction: string;
  sessionsImported: number;
  sessionsExported: number;
  note: string | null;
}

export interface HoshiAndroidSyncReport {
  targetKind: HoshiAndroidTargetKind;
  direction: HoshiSyncDirection;
  dryRun: boolean;
  detectedLayout: string;
  scannedHoshiBooks: number;
  matchedBooks: number;
  unmatchedHoshiBooks: number;
  unitsUpdated: number;
  remoteBooksWritten: number;
  bookmarksPulled: number;
  bookmarksPushed: number;
  highlightsMerged: number;
  sasayakiSynced: number;
  sessionsImported: number;
  sessionsExported: number;
  syncedAtMs: number;
  items: HoshiAndroidBookSyncItem[];
  warnings: string[];
}

// ---------------------------------------------------------------------------
// Webnovel EPUB Importer (Hameln & Shousetsuka ni Narou)
// ---------------------------------------------------------------------------

export type WebnovelProvider = "hameln" | "narou" | "narou18";

export interface WebnovelChapterEntry {
  number: number;
  title: string;
  url: string;
  arc: string | null;
  updatedAt: string | null;
}

export interface WebnovelInspectResult {
  provider: WebnovelProvider;
  novelId: string;
  canonicalUrl: string;
  title: string;
  author: string;
  description: string;
  chapterCount: number;
  status: string | null;
  isShortStory: boolean;
  chapters: WebnovelChapterEntry[];
  matchedWorkUid: string | null;
  matchedWorkTitle: string | null;
  existingChapterCount: number | null;
  existingIncludeNotes: boolean | null;
}

export interface WebnovelDownloadRequest {
  url: string;
  jobId?: string | null;
  workUid?: string | null;
  workTitle?: string | null;
  subcategory?: string | null;
  includeNotes: boolean;
}

export type WebnovelProgressStage =
  | "inspecting"
  | "awaiting_verification"
  | "downloading"
  | "building"
  | "importing"
  | "completed"
  | "failed"
  | "cancelled";

export interface WebnovelProgressEvent {
  jobId: string;
  stage: WebnovelProgressStage | string;
  current: number;
  total: number;
  chapterTitle: string | null;
  message: string | null;
  workUid: string | null;
  unitUid: string | null;
}

export interface WebnovelDownloadResult {
  jobId: string;
  workUid: string;
  unitUid: string;
  title: string;
  chaptersDownloaded: number;
  totalChapters: number;
  newChaptersAdded: number;
  createdWork: boolean;
}

export interface WebnovelCheckUpdateResult {
  workUid: string;
  provider: WebnovelProvider;
  novelId: string;
  canonicalUrl: string;
  localChapters: number;
  remoteChapters: number;
  newChaptersCount: number;
  latestChapterTitle: string | null;
  includeNotes: boolean;
}

export interface WebnovelUpdateRequest {
  workUid: string;
  jobId?: string | null;
  includeNotes?: boolean | null;
}

// ---------------------------------------------------------------------------
// Self-Hosted Media Servers (Jellyfin & Plex)
// ---------------------------------------------------------------------------

export type MediaServerKind = "jellyfin" | "plex";

export interface MediaServerSummary {
  uid: string;
  kind: MediaServerKind;
  name: string;
  baseUrl: string;
  userId: string | null;
  username: string | null;
  machineIdentifier: string | null;
  hasToken: boolean;
  syncProgressTwoWay: boolean;
  createdAt: number;
  updatedAt: number;
}

export interface SaveMediaServerInput {
  uid?: string | null;
  kind: MediaServerKind;
  name: string;
  baseUrl: string;
  token?: string | null;
  userId?: string | null;
  username?: string | null;
  machineIdentifier?: string | null;
  syncProgressTwoWay?: boolean;
}

export interface JellyfinSignInInput {
  existingUid?: string | null;
  name: string;
  baseUrl: string;
  username: string;
  password: string;
  syncProgressTwoWay?: boolean;
}

export interface JellyfinUserOption {
  id: string;
  name: string;
}

export interface ListJellyfinUsersInput {
  baseUrl: string;
  apiKey?: string | null;
  serverUid?: string | null;
}

export interface PlexPinStartResult {
  pinId: number;
  code: string;
  authUrl: string;
  expiresAt: string | null;
}

export interface PlexDiscoveredConnection {
  uri: string;
  local: boolean;
  relay: boolean;
}

export interface PlexDiscoveredServer {
  name: string;
  machineIdentifier: string;
  owned: boolean;
  connections: PlexDiscoveredConnection[];
}

export interface PlexPinPollResult {
  completed: boolean;
  expired: boolean;
  username: string | null;
  discoveredServers: PlexDiscoveredServer[];
}

export interface CompletePlexPinServerInput {
  pinId: number;
  existingUid?: string | null;
  name: string;
  baseUrl: string;
  machineIdentifier?: string | null;
  syncProgressTwoWay?: boolean;
}

export interface MediaServerTestResult {
  connected: boolean;
  serverName: string | null;
  serverVersion: string | null;
  userName: string | null;
  error: string | null;
}

export interface MediaServerLibrary {
  id: string;
  name: string;
  collectionType: string;
  itemCount: number | null;
}

export interface MediaServerSeries {
  id: string;
  serverUid: string;
  title: string;
  originalTitle: string | null;
  year: number | null;
  overview: string;
  episodeCount: number | null;
  hasPoster: boolean;
  providerIds: Record<string, string>;
  alreadyImportedWorkUid: string | null;
}

export interface MediaServerSeason {
  id: string;
  seasonNumber: number;
  title: string;
  episodeCount: number;
}

export interface MediaServerEpisode {
  id: string;
  serverUid: string;
  seriesId: string;
  seasonNumber: number;
  episodeNumber: number;
  numberLabel: string;
  title: string;
  overview: string;
  durationSeconds: number;
  watched: boolean;
  resumePositionSeconds: number;
  hasJapaneseTextSubs: boolean;
  alreadyImportedUnitUid: string | null;
}

export interface MediaServerSeriesDetail {
  series: MediaServerSeries;
  seasons: MediaServerSeason[];
  episodes: MediaServerEpisode[];
}

export interface ImportMediaServerSeriesInput {
  serverUid: string;
  seriesId: string;
  episodeIds?: string[];
  targetWorkUid?: string | null;
  subcategory?: string | null;
}

export interface ImportMediaServerSeriesResult {
  workUid: string;
  title: string;
  importedCount: number;
  updatedCount: number;
  firstUnitUid: string | null;
}

export interface RefreshMediaServerWorkResult {
  workUid: string;
  addedCount: number;
  updatedCount: number;
  totalEpisodes: number;
}

export interface MediaServerSubtitleTrackInfo {
  trackId: string;
  streamIndex: number;
  language: string | null;
  title: string | null;
  codec: string;
  isText: boolean;
  isExternal: boolean;
  isJapanese: boolean;
  downloadable: boolean;
}

export interface MediaServerPlaybackContext {
  unitUid: string;
  serverUid: string;
  serverKind: MediaServerKind;
  itemId: string;
  syncProgressTwoWay: boolean;
  remotePositionSeconds: number;
  remoteDurationSeconds: number;
  remoteWatched: boolean;
  remoteLastPlayedMs: number | null;
  subtitleTracks: MediaServerSubtitleTrackInfo[];
  autoFetchedSubtitles: VideoSubtitleTrack | null;
  subtitleNotice: string | null;
}

export interface ReportMediaServerProgressInput {
  unitUid: string;
  state: "playing" | "paused" | "stopped";
  positionSeconds: number;
  durationSeconds: number;
}

export interface FetchMediaServerSubtitleInput {
  unitUid: string;
  trackId: string;
}

export interface JimakuConfigSummary {
  hasApiKey: boolean;
  apiKeyHint: string | null;
  updatedAt: number | null;
}

export interface SaveJimakuConfigInput {
  apiKey?: string | null;
  clearApiKey?: boolean;
}

export interface TestJimakuConnectionInput {
  apiKey?: string | null;
}

export interface JimakuTestResult {
  ok: boolean;
  message: string;
}

export interface JimakuSearchInput {
  query?: string | null;
  anilistId?: number | null;
  anime?: boolean;
  movies?: boolean;
  tv?: boolean;
}

export interface JimakuEntryFlags {
  anime: boolean;
  movie: boolean;
  unverified: boolean;
  external: boolean;
  adult: boolean;
}

export interface JimakuEntry {
  id: number;
  name: string;
  englishName: string | null;
  japaneseName: string | null;
  anilistId: number | null;
  flags: JimakuEntryFlags;
  lastModified: string | null;
}

export interface JimakuFile {
  url: string;
  name: string;
  size: number;
  lastModified: string | null;
  extension: string;
  isArchive: boolean;
}

export interface JimakuArchiveEntry {
  memberPath: string;
  displayName: string;
  extension: string;
  size: number;
}

export interface JimakuArchivePreview {
  archiveName: string;
  entries: JimakuArchiveEntry[];
}

export interface JimakuInspectArchiveInput {
  fileUrl: string;
  fileName: string;
}

export interface JimakuDownloadSubtitleInput {
  unitUid: string;
  fileUrl: string;
  fileName: string;
  archiveMember?: string | null;
}

export interface MpvPluginsConfig {
  enabled: boolean;
  allowMpvOsd: boolean;
  forwardUnboundKeys: boolean;
  disabledPlugins: string[];
}

export interface UpdateMpvPluginsConfigInput {
  enabled?: boolean;
  allowMpvOsd?: boolean;
  forwardUnboundKeys?: boolean;
}

export interface MpvHostToolStatus {
  name: string;
  available: boolean;
  version: string | null;
}

export interface MpvPluginInfo {
  id: string;
  name: string;
  curated: boolean;
  installed: boolean;
  enabled: boolean;
  description: string;
  repo: string | null;
  homepageUrl: string | null;
  entryPath: string | null;
  scriptOptName: string;
  hasScriptOpt: boolean;
  requiredTool: string | null;
  requiredToolAvailable: boolean | null;
  defaultKeybinding: string | null;
}

export interface MpvPluginsOverview {
  config: MpvPluginsConfig;
  mpvConfigDir: string;
  scriptsDir: string;
  scriptOptsDir: string;
  hostTools: MpvHostToolStatus[];
  plugins: MpvPluginInfo[];
}

export interface MpvScriptOptFile {
  name: string;
  path: string;
  exists: boolean;
  content: string;
}

export interface SaveMpvScriptOptInput {
  name: string;
  content: string;
}

// ---------------------------------------------------------------------------
// Kyaru Connect (Direct Device-to-Device Sync, Streaming & Dictionary Bridge)
// ---------------------------------------------------------------------------

export type ConnectRole = "off" | "host" | "client";
export type ConnectRouteTier = "lan" | "overlay" | "public";
export type ConnectDictionaryMode = "auto_fallback" | "prefer_host" | "off";
export type ConnectVideoQuality = "original" | "720p" | "480p";
export type ConnectPairRequestStatus =
  | "pending"
  | "approved"
  | "pin_required"
  | "denied"
  | "completed"
  | "expired";

export interface ConnectAddressCandidate {
  url: string;
  tier: ConnectRouteTier;
  label: string;
}

export interface PairedClientSummary {
  deviceId: string;
  deviceName: string;
  platform: string;
  pairedAtMs: number;
  lastSeenAtMs: number | null;
  lastIp: string | null;
}

export interface PairedHostSummary {
  hostId: string;
  deviceName: string;
  certFingerprint: string;
  addresses: ConnectAddressCandidate[];
  activeRouteUrl: string | null;
  activeRouteTier: ConnectRouteTier | null;
  pairedAtMs: number;
  lastSyncedAtMs: number | null;
  ffmpegAvailable: boolean;
}

export interface DiscoveredLanHost {
  hostId: string;
  deviceName: string;
  shortFingerprint: string;
  url: string;
  port: number;
  discoveredAtMs: number;
}

export interface PairingTicketInfo {
  ticketId: string;
  pairingUri: string;
  expiresAtMs: number;
  hostId: string;
  deviceName: string;
  certFingerprint: string;
  addresses: ConnectAddressCandidate[];
}

export interface PendingPairingRequest {
  requestId: string;
  clientDeviceId: string;
  clientDeviceName: string;
  clientPlatform: string;
  remoteIp: string;
  isLan: boolean;
  requiresPin: boolean;
  pinCode: string | null;
  status: ConnectPairRequestStatus;
  createdAtMs: number;
  expiresAtMs: number;
}

export interface ConnectConfig {
  role: ConnectRole;
  deviceName: string;
  hostPort: number;
  publicUrls: string[];
  activeHostId: string | null;
  mediaPolicy: SyncMediaPolicy;
  dictionaryMode: ConnectDictionaryMode;
  videoQuality: ConnectVideoQuality;
  heartbeatSeconds: number;
  syncPreferences: boolean;
  syncMediaServers: boolean;
  syncJimaku: boolean;
}

export type ConnectConfigUpdate = Partial<ConnectConfig>;

export interface ConnectStatus {
  config: ConnectConfig;
  deviceId: string;
  hostRunning: boolean;
  hostId: string;
  hostCertFingerprint: string;
  hostBindAddr: string | null;
  hostAddresses: ConnectAddressCandidate[];
  ffmpegAvailable: boolean;
  pairedClients: PairedClientSummary[];
  pendingPairingRequests: PendingPairingRequest[];
  savedHosts: PairedHostSummary[];
  activeHost: PairedHostSummary | null;
  activeRouteUrl: string | null;
  activeRouteTier: ConnectRouteTier | null;
  hostReachable: boolean;
  syncInProgress: boolean;
  lastSyncAtMs: number | null;
  lastError: string | null;
}

export interface ConnectPairRequestInput {
  hostUrl: string;
}

export interface ConnectPairRequestResult {
  requestId: string;
  hostId: string;
  hostName: string;
  certFingerprint: string;
  certChanged: boolean;
  status: ConnectPairRequestStatus;
  requiresPin: boolean;
  host?: PairedHostSummary | null;
}

export interface ConnectCompletePinInput {
  hostUrl: string;
  requestId: string;
  pin: string;
}

export interface ConnectPairingUriInput {
  pairingUri: string;
}

export interface ConnectApprovePairingInput {
  requestId: string;
  approve: boolean;
}

export interface ConnectDictLookupRequestEvent {
  requestId: string;
  text: string;
  scanLength: number;
}

export interface ConnectDictLookupResponseInput {
  requestId: string;
  response: DictionaryLookupResponse | null;
  error: string | null;
}

export interface DownloadConnectVideoResult {
  unitUid: string;
  mediaAssetUri: string;
  subtitleAssetUri: string | null;
  bytesDownloaded: number;
}

