import type {
  AppServices,
  ApplyMetadataImportInput,
  BookshelfWork,
  BreakEventInput,
  ContinueImmersionEntry,
  CreateTagInput,
  CreateWorkInput,
  DashboardRangeRequest,
  DashboardRangeResponse,
  DashboardSnapshot,
  EpubBookManifest,
  EpubChapterContent,
  EpubImportPreview,
  EpubSearchMatch,
  HeartbeatEventInput,
  ImportedEpubResult,
  ImportedMangaResult,
  ImportEpubTargetInput,
  ImportMangaTargetInput,
  ImportScannedVideoShowsResult,
  LibrarySnapshot,
  LibrarySnapshotRequest,
  LibraryUiPreferences,
  LiveStatsSnapshot,
  LookupEventInput,
  MangaImportPreview,
  MangaSearchMatch,
  MangaVolumeManifest,
  ManualSessionInput,
  MediaAssetInfo,
  MergeWorksInput,
  MergeWorksResult,
  MiningEventInput,
  ReadingEventInput,
  RelinkWorkAssetsResult,
  SaveUnitReaderProgressInput,
  ScannedVideoFolderResult,
  SessionSummary,
  Tag,
  TelemetryConfig,
  TelemetryConfigResponse,
  Unit,
  UpdateWorkInput,
  UpsertUnitInput,
  WebnovelProgressEvent,
  WorkDetail,
  WorkTelemetrySummary,
} from "./types";
import { formatWindowTitle } from "./windowTitle";

async function requestJson<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, {
    ...init,
    headers: {
      "content-type": "application/json",
      "x-kyaru-api": "1",
      ...(init?.headers ?? {}),
    },
  });

  if (!res.ok) {
    let message = `HTTP ${res.status}`;
    try {
      const body = (await res.json()) as { error?: string };
      if (body?.error) {
        message = body.error;
      }
    } catch {
      // ignore non-json error bodies
    }
    throw new Error(message);
  }

  if (res.status === 204) {
    return undefined as T;
  }
  const contentType = (res.headers.get("content-type") ?? "").toLowerCase();
  if (!contentType.includes("application/json")) {
    throw new Error(
      `Expected JSON from ${url}, received ${contentType || "non-JSON"} (backend API not running)`,
    );
  }
  return (await res.json()) as T;
}

export function createWebServices(baseUrl = ""): AppServices {
  const api = (path: string) => `${baseUrl}/api/v1${path}`;

  return {
    getLibrarySnapshot(req?: LibrarySnapshotRequest): Promise<LibrarySnapshot> {
      const params = new URLSearchParams();
      if (req?.includeArchived !== undefined) {
        params.set("includeArchived", String(req.includeArchived));
      }
      const qs = params.toString();
      return requestJson<LibrarySnapshot>(api(`/library/snapshot${qs ? `?${qs}` : ""}`));
    },
    getLibraryPreferences(): Promise<LibraryUiPreferences> {
      return requestJson<LibraryUiPreferences>(api("/library/preferences"));
    },
    saveLibraryPreferences(prefs: LibraryUiPreferences): Promise<LibraryUiPreferences> {
      return requestJson<LibraryUiPreferences>(api("/library/preferences"), {
        method: "PUT",
        body: JSON.stringify(prefs),
      });
    },
    getWorkDetail(workUid: string): Promise<WorkDetail> {
      return requestJson<WorkDetail>(api(`/works/${encodeURIComponent(workUid)}`));
    },
    createWork(input: CreateWorkInput): Promise<WorkDetail> {
      return requestJson<WorkDetail>(api("/works"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    updateWork(input: UpdateWorkInput): Promise<WorkDetail> {
      return requestJson<WorkDetail>(api(`/works/${encodeURIComponent(input.uid)}`), {
        method: "PUT",
        body: JSON.stringify(input),
      });
    },
    applyMetadataImport(input: ApplyMetadataImportInput): Promise<WorkDetail> {
      return requestJson<WorkDetail>(api("/works/import"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    deleteWork(workUid: string): Promise<void> {
      return requestJson<void>(api(`/works/${encodeURIComponent(workUid)}`), {
        method: "DELETE",
      });
    },
    mergeWorks(input: MergeWorksInput): Promise<MergeWorksResult> {
      return requestJson<MergeWorksResult>(api("/works/merge"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    upsertUnit(input: UpsertUnitInput): Promise<Unit> {
      return requestJson<Unit>(api(`/works/${encodeURIComponent(input.workUid)}/units`), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    deleteUnit(unitUid: string): Promise<void> {
      return requestJson<void>(api(`/units/${encodeURIComponent(unitUid)}`), {
        method: "DELETE",
      });
    },
    listTags(): Promise<Tag[]> {
      return requestJson<Tag[]>(api("/tags"));
    },
    createTag(input: CreateTagInput): Promise<Tag> {
      return requestJson<Tag>(api("/tags"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    deleteTag(tagUid: string): Promise<void> {
      return requestJson<void>(api(`/tags/${encodeURIComponent(tagUid)}`), {
        method: "DELETE",
      });
    },
    setWorkTags(workUid: string, tagUids: string[]): Promise<void> {
      return requestJson<void>(api(`/works/${encodeURIComponent(workUid)}/tags`), {
        method: "PUT",
        body: JSON.stringify({ tagUids }),
      });
    },
    getDashboardSnapshot(filter): Promise<DashboardSnapshot> {
      const params = new URLSearchParams();
      if (filter?.category) params.set("category", filter.category);
      if (filter?.subcategory) params.set("subcategory", filter.subcategory);
      const qs = params.toString();
      return requestJson<DashboardSnapshot>(
        api(qs ? `/dashboard/snapshot?${qs}` : "/dashboard/snapshot"),
      );
    },
    getDashboardRange(req: DashboardRangeRequest): Promise<DashboardRangeResponse> {
      return requestJson<DashboardRangeResponse>(api("/dashboard/range"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    getWorkTelemetry(workUid: string): Promise<WorkTelemetrySummary> {
      return requestJson<WorkTelemetrySummary>(
        api(`/works/${encodeURIComponent(workUid)}/telemetry`),
      );
    },
    listWorkSessions(workUid: string, limit?: number): Promise<SessionSummary[]> {
      const qs = limit !== undefined ? `?limit=${encodeURIComponent(String(limit))}` : "";
      return requestJson<SessionSummary[]>(
        api(`/works/${encodeURIComponent(workUid)}/sessions${qs}`),
      );
    },
    getLiveStats(): Promise<LiveStatsSnapshot> {
      return requestJson<LiveStatsSnapshot>(api("/stats/live"));
    },
    async subscribeLiveStats(
      cb: (snap: LiveStatsSnapshot) => void,
    ): Promise<() => void> {
      const origin = baseUrl || window.location.origin;
      const wsUrl = `${origin.replace(/^http/i, "ws")}/api/v1/ws/live`;
      const ws = new WebSocket(wsUrl);
      ws.onmessage = (ev) => {
        try {
          cb(JSON.parse(String(ev.data)) as LiveStatsSnapshot);
        } catch {
          // ignore malformed frames
        }
      };
      return () => {
        ws.close();
      };
    },
    logManualSession(input: ManualSessionInput): Promise<SessionSummary> {
      return requestJson<SessionSummary>(api("/sessions"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    deleteSession(sessionUid: string): Promise<void> {
      return requestJson<void>(api(`/sessions/${encodeURIComponent(sessionUid)}`), {
        method: "DELETE",
      });
    },
    getTelemetryConfig(): Promise<TelemetryConfigResponse> {
      return requestJson<TelemetryConfigResponse>(api("/telemetry/config"));
    },
    updateTelemetryConfig(
      input: TelemetryConfig,
    ): Promise<TelemetryConfigResponse> {
      return requestJson<TelemetryConfigResponse>(api("/telemetry/config"), {
        method: "PUT",
        body: JSON.stringify(input),
      });
    },
    getPortableUiPrefs(): Promise<Record<string, unknown>> {
      return requestJson<Record<string, unknown>>(api("/settings/portable-ui"));
    },
    savePortableUiPrefs(
      prefs: Record<string, unknown>,
    ): Promise<Record<string, unknown>> {
      return requestJson<Record<string, unknown>>(api("/settings/portable-ui"), {
        method: "PUT",
        body: JSON.stringify(prefs),
      });
    },
    subscribeDataChanged(): Promise<() => void> {
      return Promise.resolve(() => {});
    },
    async fetchExternalText(
      url: string,
      method: "GET" | "POST",
      body?: string,
      headers?: Record<string, string>,
    ): Promise<string> {
      const res = await requestJson<{ text: string }>(api("/proxy/fetch"), {
        method: "POST",
        body: JSON.stringify({ url, method, body, headers }),
      });
      return res.text;
    },
    async downloadAndStoreCover(
      url: string,
      headers?: Record<string, string>,
    ): Promise<string> {
      const res = await requestJson<{ sha256: string }>(api("/covers/download"), {
        method: "POST",
        body: JSON.stringify({ url, headers }),
      });
      return res.sha256;
    },
    async uploadCoverBytes(bytes: Uint8Array): Promise<string> {
      const res = await requestJson<{ sha256: string }>(api("/covers/upload"), {
        method: "POST",
        headers: {
          "content-type": "application/octet-stream",
        },
        body: new Blob([bytes as BlobPart]),
      });
      return res.sha256;
    },
    async previewCover(
      url: string,
      headers?: Record<string, string>,
    ): Promise<string> {
      const res = await requestJson<{ dataUrl: string }>(api("/covers/preview"), {
        method: "POST",
        body: JSON.stringify({ url, headers }),
      });
      return res.dataUrl;
    },
    async loadCoverUrl(sha256: string): Promise<string | null> {
      return api(`/covers/${encodeURIComponent(sha256)}`);
    },
    async setWindowTitle(viewLabel?: string): Promise<void> {
      document.title = formatWindowTitle(viewLabel);
    },
    async isWindowFullscreen(): Promise<boolean> {
      return typeof document !== "undefined" && Boolean(document.fullscreenElement);
    },
    async setWindowFullscreen(fullscreen: boolean): Promise<boolean> {
      if (typeof document !== "undefined") {
        try {
          if (fullscreen && !document.fullscreenElement) {
            await document.documentElement.requestFullscreen?.();
          } else if (!fullscreen && document.fullscreenElement) {
            await document.exitFullscreen?.();
          }
        } catch {
          // Graceful fallback when iframe/browser blocks DOM Fullscreen API
        }
      }
      return fullscreen;
    },
    getLinguisticsSnapshot(req) {
      return requestJson(api("/linguistics/snapshot"), {
        method: "POST",
        body: JSON.stringify(req ?? {}),
      });
    },
    getKanjiDetail(character, workUid) {
      const qs = workUid ? `?workUid=${encodeURIComponent(workUid)}` : "";
      return requestJson(
        api(`/linguistics/kanji/${encodeURIComponent(character)}${qs}`),
      );
    },
    runNlpBackfill() {
      return requestJson(api("/nlp/backfill"), { method: "POST" });
    },
    getAnkiConfig() {
      return requestJson(api("/anki/config"));
    },
    updateAnkiConfig(input) {
      return requestJson(api("/anki/config"), {
        method: "PUT",
        body: JSON.stringify(input),
      });
    },
    syncAnkiMirror() {
      return requestJson(api("/anki/sync"), { method: "POST" });
    },
    listGoals() {
      return requestJson(api("/goals"));
    },
    createGoal(input) {
      return requestJson(api("/goals"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    updateGoal(uid, input) {
      return requestJson(api(`/goals/${encodeURIComponent(uid)}`), {
        method: "PUT",
        body: JSON.stringify(input),
      });
    },
    async deleteGoal(uid) {
      await requestJson(api(`/goals/${encodeURIComponent(uid)}`), {
        method: "DELETE",
      });
    },
    getSystemThemePalette() {
      return requestJson(api("/theme/system"));
    },
    searchSentences(req) {
      return requestJson(api("/sentences/search"), {
        method: "POST",
        body: JSON.stringify(req ?? {}),
      });
    },
    getSentenceContext(uid, radius, familiarityMinOccurrences) {
      const qs = new URLSearchParams();
      if (radius !== undefined) qs.set("radius", String(radius));
      if (familiarityMinOccurrences) {
        qs.set("familiarityMinOccurrences", String(familiarityMinOccurrences));
      }
      const suffix = qs.toString() ? `?${qs.toString()}` : "";
      return requestJson(api(`/sentences/${encodeURIComponent(uid)}/context${suffix}`));
    },
    getComprehensionSummary(req) {
      return requestJson(api("/sentences/comprehension"), {
        method: "POST",
        body: JSON.stringify(req ?? {}),
      });
    },
    previewSentenceCleanup(req) {
      return requestJson(api("/sentences/cleanup/preview"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    bulkModifySentences(req) {
      return requestJson(api("/sentences/bulk"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    exportSentences(req) {
      return requestJson(api("/sentences/export"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    previewGsmImport(input) {
      return requestJson(api("/sentences/gsm/preview"), {
        method: "POST",
        body: JSON.stringify({
          dbPath: input.dbPath ?? null,
          dbBase64: input.dbBase64 ?? null,
        }),
      });
    },
    applyGsmImport(req) {
      return requestJson(api("/sentences/gsm/import"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    exportFullBackup() {
      return requestJson(api("/backup/export"), {
        method: "POST",
        body: "{}",
      });
    },
    importFullBackup(zipBase64) {
      return requestJson(api("/backup/import"), {
        method: "POST",
        body: JSON.stringify({ zipBase64 }),
      });
    },
    exportMediaCsv() {
      return requestJson(api("/csv/media/export"));
    },
    analyzeMediaCsv(csvContent) {
      return requestJson(api("/csv/media/analyze"), {
        method: "POST",
        body: JSON.stringify({ csvContent }),
      });
    },
    applyMediaCsv(req) {
      return requestJson(api("/csv/media/apply"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    analyzeActivityCsv(csvContent) {
      return requestJson(api("/csv/activity/analyze"), {
        method: "POST",
        body: JSON.stringify({ csvContent }),
      });
    },
    applyActivityCsv(req) {
      return requestJson(api("/csv/activity/apply"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    getSyncStatus() {
      return requestJson(api("/sync/status"));
    },
    updateSyncConfig(config) {
      return requestJson(api("/sync/config"), {
        method: "PUT",
        body: JSON.stringify(config),
      });
    },
    testSyncConnection(config) {
      return requestJson(api("/sync/test"), {
        method: "POST",
        body: JSON.stringify(config ?? null),
      });
    },
    runSync() {
      return requestJson(api("/sync/run"), {
        method: "POST",
        body: "{}",
      });
    },
    replaceLocalFromRemote() {
      return requestJson(api("/sync/recover/replace-local"), {
        method: "POST",
        body: "{}",
      });
    },
    forcePublishLocal() {
      return requestJson(api("/sync/recover/force-publish"), {
        method: "POST",
        body: "{}",
      });
    },
    updateGoogleDriveOAuthConfig(config) {
      return requestJson(api("/sync/gdrive/oauth-config"), {
        method: "POST",
        body: JSON.stringify(config),
      });
    },
    startGoogleDriveAuth() {
      return requestJson(api("/sync/gdrive/auth/start"), {
        method: "POST",
        body: "{}",
      });
    },
    cancelGoogleDriveAuth() {
      return requestJson(api("/sync/gdrive/auth/cancel"), {
        method: "POST",
        body: "{}",
      });
    },
    disconnectGoogleDrive() {
      return requestJson(api("/sync/gdrive/disconnect"), {
        method: "POST",
        body: "{}",
      });
    },
    downloadSyncedUnitMedia(unitUid) {
      return requestJson(
        api(`/sync/units/${encodeURIComponent(unitUid)}/download-media`),
        {
          method: "POST",
        },
      );
    },
    async subscribeMediaDownloadProgress() {
      return () => {};
    },
    inspectUnitMediaAsset(unitUid: string): Promise<MediaAssetInfo> {
      return requestJson<MediaAssetInfo>(
        api(`/units/${encodeURIComponent(unitUid)}/media/info`),
      );
    },
    bindUnitLocalMedia(
      unitUid: string,
      localPath: string,
    ): Promise<MediaAssetInfo> {
      return requestJson<MediaAssetInfo>(
        api(`/units/${encodeURIComponent(unitUid)}/media/bind-path`),
        {
          method: "POST",
          body: JSON.stringify({ localPath }),
        },
      );
    },
    bindUnitStreamMedia(
      unitUid: string,
      streamUrl: string,
    ): Promise<MediaAssetInfo> {
      return requestJson<MediaAssetInfo>(
        api(`/units/${encodeURIComponent(unitUid)}/media/bind-url`),
        {
          method: "POST",
          body: JSON.stringify({ streamUrl }),
        },
      );
    },
    uploadUnitMediaFile(
      unitUid: string,
      fileName: string,
      bytes: Uint8Array,
    ): Promise<MediaAssetInfo> {
      const encodedName = encodeURIComponent(fileName);
      return requestJson<MediaAssetInfo>(
        api(
          `/units/${encodeURIComponent(unitUid)}/media/upload?fileName=${encodedName}`,
        ),
        {
          method: "POST",
          headers: {
            "content-type": "application/octet-stream",
            "x-file-name": encodedName,
          },
          body: new Blob([bytes as BlobPart]),
        },
      );
    },
    unbindUnitMedia(unitUid: string): Promise<Unit> {
      return requestJson<Unit>(
        api(`/units/${encodeURIComponent(unitUid)}/media`),
        {
          method: "DELETE",
        },
      );
    },
    relinkWorkMediaFolder(
      workUid: string,
      folderPath: string,
    ): Promise<RelinkWorkAssetsResult> {
      return requestJson<RelinkWorkAssetsResult>(
        api(`/works/${encodeURIComponent(workUid)}/media/relink-folder`),
        {
          method: "POST",
          body: JSON.stringify({ folderPath }),
        },
      );
    },
    saveUnitReaderProgress(input: SaveUnitReaderProgressInput): Promise<Unit> {
      return requestJson<Unit>(
        api(`/units/${encodeURIComponent(input.unitUid)}/progress`),
        {
          method: "PUT",
          body: JSON.stringify({
            progress: input.progress,
            markOpened: input.markOpened ?? false,
            autoSetOngoing: input.autoSetOngoing ?? false,
          }),
        },
      );
    },
    listContinueImmersion(limit?: number): Promise<ContinueImmersionEntry[]> {
      const qs = limit !== undefined ? `?limit=${encodeURIComponent(String(limit))}` : "";
      return requestJson<ContinueImmersionEntry[]>(api(`/reader/continue${qs}`));
    },
    getReadingBookshelf(): Promise<BookshelfWork[]> {
      return requestJson<BookshelfWork[]>(api("/bookshelf"));
    },
    resolveUnitMediaStreamUrl(
      unitUid: string,
      mediaAssetUri: string | null,
    ): string | null {
      const trimmed = mediaAssetUri?.trim();
      if (!trimmed) return null;
      if (/^https?:\/\//i.test(trimmed)) {
        return trimmed;
      }
      return api(`/units/${encodeURIComponent(unitUid)}/media`);
    },
    async subscribeFileDrop(): Promise<() => void> {
      return () => {};
    },
    ingestReadingEvents(
      events: ReadingEventInput[],
    ): Promise<LiveStatsSnapshot> {
      return requestJson<LiveStatsSnapshot>(api("/events/reading"), {
        method: "POST",
        body: JSON.stringify({ events }),
      });
    },
    ingestHeartbeat(
      heartbeat: HeartbeatEventInput,
    ): Promise<LiveStatsSnapshot> {
      return requestJson<LiveStatsSnapshot>(api("/events/heartbeat"), {
        method: "POST",
        body: JSON.stringify(heartbeat),
      });
    },
    ingestBreakEvent(event: BreakEventInput): Promise<LiveStatsSnapshot> {
      return requestJson<LiveStatsSnapshot>(api("/events/break"), {
        method: "POST",
        body: JSON.stringify(event),
      });
    },
    ingestLookupEvent(event: LookupEventInput): Promise<LiveStatsSnapshot> {
      return requestJson<LiveStatsSnapshot>(api("/events/lookup"), {
        method: "POST",
        body: JSON.stringify(event),
      });
    },
    ingestMiningEvent(event: MiningEventInput): Promise<LiveStatsSnapshot> {
      return requestJson<LiveStatsSnapshot>(api("/events/mining"), {
        method: "POST",
        body: JSON.stringify(event),
      });
    },
    async openUnitEpub(unitUid: string): Promise<EpubBookManifest> {
      const manifest = await requestJson<EpubBookManifest>(
        api(`/units/${encodeURIComponent(unitUid)}/epub`),
      );
      if (baseUrl && manifest.coverHref?.startsWith("/api/v1/")) {
        return {
          ...manifest,
          coverHref: `${baseUrl}${manifest.coverHref}`,
        };
      }
      return manifest;
    },
    async loadUnitEpubChapter(
      unitUid: string,
      chapterIndex: number,
    ): Promise<EpubChapterContent> {
      const chapter = await requestJson<EpubChapterContent>(
        api(`/units/${encodeURIComponent(unitUid)}/epub/chapters/${chapterIndex}`),
      );
      if (!baseUrl) {
        return chapter;
      }
      const prefix = `/api/v1/units/${encodeURIComponent(unitUid)}/epub/assets/`;
      return {
        ...chapter,
        bodyHtml: chapter.bodyHtml.split(prefix).join(`${baseUrl}${prefix}`),
        scopedStyles: chapter.scopedStyles.split(prefix).join(`${baseUrl}${prefix}`),
      };
    },
    searchUnitEpub(
      unitUid: string,
      query: string,
      limit?: number,
    ): Promise<EpubSearchMatch[]> {
      const params = new URLSearchParams({ q: query });
      if (typeof limit === "number") {
        params.set("limit", String(limit));
      }
      return requestJson<EpubSearchMatch[]>(
        api(`/units/${encodeURIComponent(unitUid)}/epub/search?${params.toString()}`),
      );
    },
    getUnitEpubResourceUrl(unitUid: string, epubPath: string): string {
      const encodedPath = epubPath
        .split("/")
        .filter((s) => s.length > 0)
        .map((s) => encodeURIComponent(s))
        .join("/");
      return api(`/units/${encodeURIComponent(unitUid)}/epub/assets/${encodedPath}`);
    },
    async inspectUploadedEpubFile(file: File): Promise<EpubImportPreview> {
      const buffer = await file.arrayBuffer();
      const params = new URLSearchParams({ fileName: file.name });
      return requestJson<EpubImportPreview>(
        api(`/epub/import/inspect-upload?${params.toString()}`),
        {
          method: "POST",
          headers: {
            "content-type": "application/octet-stream",
            "x-file-name": encodeURIComponent(file.name),
          },
          body: buffer,
        },
      );
    },
    inspectLocalEpubPath(localPath: string): Promise<EpubImportPreview> {
      return requestJson<EpubImportPreview>(api("/epub/import/inspect-path"), {
        method: "POST",
        body: JSON.stringify({ localPath }),
      });
    },
    async importUploadedEpubFile(
      file: File,
      target?: ImportEpubTargetInput,
    ): Promise<ImportedEpubResult> {
      const buffer = await file.arrayBuffer();
      const params = new URLSearchParams({ fileName: file.name });
      const headers: Record<string, string> = {
        "content-type": "application/octet-stream",
        "x-file-name": encodeURIComponent(file.name),
      };
      if (target) {
        headers["x-import-target"] = encodeURIComponent(JSON.stringify(target));
      }
      return requestJson<ImportedEpubResult>(
        api(`/epub/import/upload?${params.toString()}`),
        {
          method: "POST",
          headers,
          body: buffer,
        },
      );
    },
    importLocalEpubPath(
      localPath: string,
      target?: ImportEpubTargetInput,
    ): Promise<ImportedEpubResult> {
      return requestJson<ImportedEpubResult>(api("/epub/import/path"), {
        method: "POST",
        body: JSON.stringify({ localPath, target }),
      });
    },
    async openUnitManga(unitUid: string): Promise<MangaVolumeManifest> {
      const manifest = await requestJson<MangaVolumeManifest>(
        api(`/units/${encodeURIComponent(unitUid)}/manga`),
      );
      if (baseUrl) {
        return {
          ...manifest,
          pages: manifest.pages.map((p) =>
            p.imageUrl.startsWith("/api/v1/")
              ? { ...p, imageUrl: `${baseUrl}${p.imageUrl}` }
              : p,
          ),
        };
      }
      return manifest;
    },
    getUnitMangaPageUrl(unitUid: string, pageIndex: number): string {
      return api(`/units/${encodeURIComponent(unitUid)}/manga/pages/${pageIndex}`);
    },
    searchUnitManga(
      unitUid: string,
      query: string,
      limit?: number,
    ): Promise<MangaSearchMatch[]> {
      const params = new URLSearchParams({ q: query });
      if (limit !== undefined) {
        params.set("limit", String(limit));
      }
      return requestJson<MangaSearchMatch[]>(
        api(`/units/${encodeURIComponent(unitUid)}/manga/search?${params.toString()}`),
      );
    },
    async attachUnitUploadedMokuro(
      unitUid: string,
      file: File,
    ): Promise<MangaVolumeManifest> {
      const buffer = await file.arrayBuffer();
      const params = new URLSearchParams({ fileName: file.name });
      const manifest = await requestJson<MangaVolumeManifest>(
        api(
          `/units/${encodeURIComponent(unitUid)}/manga/mokuro/upload?${params.toString()}`,
        ),
        {
          method: "POST",
          headers: {
            "content-type": "application/octet-stream",
            "x-file-name": encodeURIComponent(file.name),
          },
          body: buffer,
        },
      );
      if (baseUrl) {
        return {
          ...manifest,
          pages: manifest.pages.map((p) =>
            p.imageUrl.startsWith("/api/v1/")
              ? { ...p, imageUrl: `${baseUrl}${p.imageUrl}` }
              : p,
          ),
        };
      }
      return manifest;
    },
    async attachUnitLocalMokuro(
      unitUid: string,
      localPath: string,
    ): Promise<MangaVolumeManifest> {
      const manifest = await requestJson<MangaVolumeManifest>(
        api(`/units/${encodeURIComponent(unitUid)}/manga/mokuro/path`),
        {
          method: "POST",
          body: JSON.stringify({ localPath }),
        },
      );
      if (baseUrl) {
        return {
          ...manifest,
          pages: manifest.pages.map((p) =>
            p.imageUrl.startsWith("/api/v1/")
              ? { ...p, imageUrl: `${baseUrl}${p.imageUrl}` }
              : p,
          ),
        };
      }
      return manifest;
    },
    async detachUnitMokuro(unitUid: string): Promise<MangaVolumeManifest> {
      const manifest = await requestJson<MangaVolumeManifest>(
        api(`/units/${encodeURIComponent(unitUid)}/manga/mokuro`),
        { method: "DELETE" },
      );
      if (baseUrl) {
        return {
          ...manifest,
          pages: manifest.pages.map((p) =>
            p.imageUrl.startsWith("/api/v1/")
              ? { ...p, imageUrl: `${baseUrl}${p.imageUrl}` }
              : p,
          ),
        };
      }
      return manifest;
    },
    async inspectUploadedMangaFile(file: File): Promise<MangaImportPreview> {
      const buffer = await file.arrayBuffer();
      const params = new URLSearchParams({ fileName: file.name });
      return requestJson<MangaImportPreview>(
        api(`/manga/import/inspect-upload?${params.toString()}`),
        {
          method: "POST",
          headers: {
            "content-type": "application/octet-stream",
            "x-file-name": encodeURIComponent(file.name),
          },
          body: buffer,
        },
      );
    },
    inspectLocalMangaPath(localPath: string): Promise<MangaImportPreview> {
      return requestJson<MangaImportPreview>(api("/manga/import/inspect-path"), {
        method: "POST",
        body: JSON.stringify({ localPath }),
      });
    },
    async importUploadedMangaFile(
      file: File,
      target?: ImportMangaTargetInput,
    ): Promise<ImportedMangaResult> {
      const buffer = await file.arrayBuffer();
      const params = new URLSearchParams({ fileName: file.name });
      const headers: Record<string, string> = {
        "content-type": "application/octet-stream",
        "x-file-name": encodeURIComponent(file.name),
      };
      if (target) {
        headers["x-import-target"] = encodeURIComponent(JSON.stringify(target));
      }
      const res = await requestJson<ImportedMangaResult>(
        api(`/manga/import/upload?${params.toString()}`),
        {
          method: "POST",
          headers,
          body: buffer,
        },
      );
      if (baseUrl) {
        return {
          ...res,
          manifest: {
            ...res.manifest,
            pages: res.manifest.pages.map((p) =>
              p.imageUrl.startsWith("/api/v1/")
                ? { ...p, imageUrl: `${baseUrl}${p.imageUrl}` }
                : p,
            ),
          },
        };
      }
      return res;
    },
    async importLocalMangaPath(
      localPath: string,
      target?: ImportMangaTargetInput,
    ): Promise<ImportedMangaResult> {
      const res = await requestJson<ImportedMangaResult>(
        api("/manga/import/path"),
        {
          method: "POST",
          body: JSON.stringify({ localPath, target }),
        },
      );
      if (baseUrl) {
        return {
          ...res,
          manifest: {
            ...res.manifest,
            pages: res.manifest.pages.map((p) =>
              p.imageUrl.startsWith("/api/v1/")
                ? { ...p, imageUrl: `${baseUrl}${p.imageUrl}` }
                : p,
            ),
          },
        };
      }
      return res;
    },
    fetchMokuroCatalog(baseUrlArg?: string) {
      const params = new URLSearchParams();
      if (baseUrlArg && baseUrlArg.trim()) {
        params.set("baseUrl", baseUrlArg.trim());
      }
      const qs = params.toString();
      return requestJson(api(`/manga/catalog${qs ? `?${qs}` : ""}`));
    },
    fetchMokuroSeriesDetail(seriesTitle: string, baseUrlArg?: string) {
      const params = new URLSearchParams({ seriesTitle });
      if (baseUrlArg && baseUrlArg.trim()) {
        params.set("baseUrl", baseUrlArg.trim());
      }
      return requestJson(api(`/manga/catalog/series?${params.toString()}`));
    },
    resolveMokuroCatalogUrl(url: string, baseUrlArg?: string) {
      return requestJson(api("/manga/catalog/resolve-url"), {
        method: "POST",
        body: JSON.stringify({ url, baseUrl: baseUrlArg ?? null }),
      });
    },
    async importMokuroCatalogVolume(input) {
      const res = await requestJson<ImportedMangaResult>(
        api("/manga/catalog/import-volume"),
        {
          method: "POST",
          body: JSON.stringify(input),
        },
      );
      if (baseUrl) {
        return {
          ...res,
          manifest: {
            ...res.manifest,
            pages: res.manifest.pages.map((p) =>
              p.imageUrl.startsWith("/api/v1/")
                ? { ...p, imageUrl: `${baseUrl}${p.imageUrl}` }
                : p,
            ),
          },
        };
      }
      return res;
    },
    getDictionaryConfig() {
      return requestJson(api("/dictionary/config"));
    },
    updateDictionaryConfig(config) {
      return requestJson(api("/dictionary/config"), {
        method: "PUT",
        body: JSON.stringify(config),
      });
    },
    testDictionaryConnection(endpoint?: string) {
      return requestJson(api("/dictionary/test"), {
        method: "POST",
        body: JSON.stringify({ endpoint: endpoint ?? null }),
      });
    },
    lookupDictionaryTerms(req) {
      return requestJson(api("/dictionary/lookup"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    mineDictionaryEntry(input) {
      return requestJson(api("/dictionary/mine"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    listWatchShelf() {
      return requestJson(api("/watch/shelf"));
    },
    getUnitSubtitles(unitUid) {
      return requestJson(
        api(`/units/${encodeURIComponent(unitUid)}/subtitles`),
      );
    },
    attachUnitSubtitleBytes(unitUid, fileName, bytes) {
      return requestJson(
        api(`/units/${encodeURIComponent(unitUid)}/subtitles`),
        {
          method: "POST",
          body: JSON.stringify({ fileName, bytes }),
        },
      );
    },
    importLocalVideo(req) {
      return requestJson(api("/video/import/local"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    openExternalUrl(url) {
      const parsed = new URL(url.trim());
      if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
        return Promise.reject(
          new Error(`Unsupported external URL protocol: ${parsed.protocol}`),
        );
      }
      if (typeof window !== "undefined") {
        window.open(parsed.toString(), "_blank", "noopener,noreferrer");
      }
      return Promise.resolve();
    },
    pickLocalFolder() {
      return Promise.resolve(null);
    },
    async pickLocalFile() {
      return null;
    },
    scanLocalVideoFolder(input) {
      return requestJson<ScannedVideoFolderResult>(api("/video/folder/scan"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    importScannedVideoShows(input) {
      return requestJson<ImportScannedVideoShowsResult>(
        api("/video/folder/import"),
        {
          method: "POST",
          body: JSON.stringify(input),
        },
      );
    },
    checkYtdlpStatus() {
      return requestJson(api("/video/ytdlp/status"));
    },
    inspectYoutubeUrl(url) {
      return requestJson(api("/video/youtube/inspect"), {
        method: "POST",
        body: JSON.stringify({ url }),
      });
    },
    importYoutubeVideo(req) {
      return requestJson(api("/video/youtube/import"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    async resolveUnitVideoStream(unitUid, quality, startSeconds) {
      const params = new URLSearchParams();
      if (quality) params.set("quality", quality);
      if (startSeconds !== undefined && startSeconds !== null && startSeconds > 0) {
        params.set("start", String(startSeconds));
      }
      const qs = params.toString();
      const res = await requestJson<import("./types").ResolvedVideoStream>(
        api(`/units/${encodeURIComponent(unitUid)}/video-stream${qs ? `?${qs}` : ""}`),
      );
      if (baseUrl && res.streamUrl.startsWith("/api/v1/")) {
        return { ...res, streamUrl: `${baseUrl}${res.streamUrl}` };
      }
      return res;
    },
    kind: "web",
    torrentsSupported: false,
    searchNyaa: () => Promise.reject(new Error(TORRENTS_DESKTOP_ONLY)),
    inspectTorrent: () => Promise.reject(new Error(TORRENTS_DESKTOP_ONLY)),
    importTorrent: () => Promise.reject(new Error(TORRENTS_DESKTOP_ONLY)),
    listTorrents: () => Promise.resolve([]),
    pauseTorrent: () => Promise.reject(new Error(TORRENTS_DESKTOP_ONLY)),
    resumeTorrent: () => Promise.reject(new Error(TORRENTS_DESKTOP_ONLY)),
    removeTorrent: () => Promise.reject(new Error(TORRENTS_DESKTOP_ONLY)),
    getTorrentSettings: () => Promise.reject(new Error(TORRENTS_DESKTOP_ONLY)),
    updateTorrentSettings: () =>
      Promise.reject(new Error(TORRENTS_DESKTOP_ONLY)),
    subscribeTorrents: () => Promise.resolve(() => {}),
    getVideoBackendCapabilities() {
      return requestJson(api("/video/capabilities"));
    },
    nativeVideoMount: () => Promise.reject(new Error(NATIVE_VIDEO_DESKTOP_ONLY)),
    nativeVideoSetRect: () => Promise.resolve(),
    nativeVideoLoad: () => Promise.reject(new Error(NATIVE_VIDEO_DESKTOP_ONLY)),
    nativeVideoCommand: () =>
      Promise.reject(new Error(NATIVE_VIDEO_DESKTOP_ONLY)),
    nativeVideoUnmount: () => Promise.resolve(),
    subscribeNativeVideoState: () => Promise.resolve(() => {}),
    extractEmbeddedUnitSubtitle(unitUid, trackIndex) {
      return requestJson(
        api(`/units/${encodeURIComponent(unitUid)}/subtitles/embedded`),
        {
          method: "POST",
          body: JSON.stringify({ trackIndex }),
        },
      );
    },
    captureNativeVideoFrame: () =>
      Promise.reject(new Error(NATIVE_VIDEO_DESKTOP_ONLY)),
    annotateSubtitleCues(req) {
      return requestJson(api("/watch/annotate-cues"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    getWatchMiningSettings() {
      return requestJson(api("/watch/mining-settings"));
    },
    updateWatchMiningSettings(settings) {
      return requestJson(api("/watch/mining-settings"), {
        method: "PUT",
        body: JSON.stringify(settings),
      });
    },
    extractCueAudio(req) {
      return requestJson(api("/watch/cue-audio"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    captureCueAvif(req) {
      return requestJson(api("/watch/cue-avif"), {
        method: "POST",
        body: JSON.stringify(req),
      });
    },
    updateLastAnkiCard(input) {
      return requestJson(api("/dictionary/update-last-card"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    async browseAnkiNote(noteId) {
      await requestJson(api("/anki-proxy"), {
        method: "POST",
        body: JSON.stringify({
          action: "guiBrowse",
          version: 6,
          params: { query: `nid:${noteId}` },
        }),
      });
    },
    async getEmbeddedHachidoriStatus() {
      const s = await requestJson<import("./types").EmbeddedHachidoriStatus>(
        api("/dictionary/embedded/status"),
      );
      return resolveWebHachidoriUrls(s, baseUrl);
    },
    async installEmbeddedHachidori() {
      const s = await requestJson<import("./types").EmbeddedHachidoriStatus>(
        api("/dictionary/embedded/install"),
        { method: "POST" },
      );
      return resolveWebHachidoriUrls(s, baseUrl);
    },
    async importEmbeddedHachidoriZip(fileName, bytes) {
      const s = await requestJson<import("./types").EmbeddedHachidoriStatus>(
        api("/dictionary/embedded/import-zip"),
        {
          method: "POST",
          body: JSON.stringify({ fileName, bytes }),
        },
      );
      return resolveWebHachidoriUrls(s, baseUrl);
    },
    async uninstallEmbeddedHachidori() {
      const s = await requestJson<import("./types").EmbeddedHachidoriStatus>(
        api("/dictionary/embedded"),
        { method: "DELETE" },
      );
      return resolveWebHachidoriUrls(s, baseUrl);
    },
    getHoshiAndroidConfig() {
      return requestJson(api("/hoshi-android/config"));
    },
    updateHoshiAndroidConfig(update) {
      return requestJson(api("/hoshi-android/config"), {
        method: "PUT",
        body: JSON.stringify(update),
      });
    },
    previewHoshiAndroidSync(request = {}) {
      return requestJson(api("/hoshi-android/preview"), {
        method: "POST",
        body: JSON.stringify({ ...request, dryRun: true }),
      });
    },
    runHoshiAndroidSync(request = {}) {
      return requestJson(api("/hoshi-android/sync"), {
        method: "POST",
        body: JSON.stringify({ ...request, dryRun: false }),
      });
    },
    importHoshiAndroidArchive(input) {
      return requestJson(api("/hoshi-android/import-archive"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    exportHoshiAndroidArchive(input = {}) {
      return requestJson(api("/hoshi-android/export-archive"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    inspectWebnovelUrl(url) {
      return requestJson(api("/webnovel/inspect"), {
        method: "POST",
        body: JSON.stringify({ url }),
      });
    },
    downloadWebnovel(request) {
      return requestJson(api("/webnovel/download"), {
        method: "POST",
        body: JSON.stringify(request),
      });
    },
    checkWebnovelUpdates(workUid) {
      return requestJson(api("/webnovel/check-updates"), {
        method: "POST",
        body: JSON.stringify({ workUid }),
      });
    },
    updateWebnovel(request) {
      return requestJson(api("/webnovel/update"), {
        method: "POST",
        body: JSON.stringify(request),
      });
    },
    async cancelWebnovelJob(jobId) {
      const res = await requestJson<{ cancelled: boolean }>(api("/webnovel/cancel"), {
        method: "POST",
        body: JSON.stringify({ jobId }),
      });
      return Boolean(res?.cancelled);
    },
    async subscribeWebnovelProgress(cb) {
      const origin = baseUrl || window.location.origin;
      const wsUrl = `${origin.replace(/^http/i, "ws")}/api/v1/ws/webnovel`;
      const ws = new WebSocket(wsUrl);
      ws.onmessage = (ev) => {
        try {
          cb(JSON.parse(String(ev.data)) as WebnovelProgressEvent);
        } catch {
          // ignore malformed frames
        }
      };
      return () => {
        ws.close();
      };
    },
    listMediaServers() {
      return requestJson(api("/media-servers"));
    },
    saveMediaServer(input) {
      return requestJson(api("/media-servers"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    async deleteMediaServer(serverUid) {
      await requestJson(api(`/media-servers/${encodeURIComponent(serverUid)}`), {
        method: "DELETE",
      });
    },
    testMediaServer(serverUid) {
      return requestJson(
        api(`/media-servers/${encodeURIComponent(serverUid)}/test`),
        { method: "POST" },
      );
    },
    signInJellyfinServer(input) {
      return requestJson(api("/media-servers/jellyfin/sign-in"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    listJellyfinUsers(input) {
      return requestJson(api("/media-servers/jellyfin/users"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    startPlexPinAuth() {
      return requestJson(api("/media-servers/plex/pin"), { method: "POST" });
    },
    pollPlexPinAuth(pinId) {
      return requestJson(
        api(`/media-servers/plex/pin/${encodeURIComponent(String(pinId))}`),
      );
    },
    completePlexPinServer(input) {
      return requestJson(api("/media-servers/plex/complete"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    listMediaServerLibraries(serverUid) {
      return requestJson(
        api(`/media-servers/${encodeURIComponent(serverUid)}/libraries`),
      );
    },
    listMediaServerSeries(serverUid, libraryId, searchQuery) {
      const params = new URLSearchParams();
      if (searchQuery && searchQuery.trim()) {
        params.set("q", searchQuery.trim());
      }
      const qs = params.toString();
      return requestJson(
        api(
          `/media-servers/${encodeURIComponent(serverUid)}/libraries/${encodeURIComponent(libraryId)}/series${qs ? `?${qs}` : ""}`,
        ),
      );
    },
    getMediaServerSeriesDetail(serverUid, seriesId) {
      return requestJson(
        api(
          `/media-servers/${encodeURIComponent(serverUid)}/series/${encodeURIComponent(seriesId)}`,
        ),
      );
    },
    getMediaServerPosterUrl(serverUid, itemId) {
      return Promise.resolve(
        api(
          `/media-servers/${encodeURIComponent(serverUid)}/poster/${encodeURIComponent(itemId)}`,
        ),
      );
    },
    importMediaServerSeries(input) {
      return requestJson(api("/media-servers/import"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    refreshMediaServerWork(workUid) {
      return requestJson(
        api(`/media-servers/works/${encodeURIComponent(workUid)}/refresh`),
        { method: "POST" },
      );
    },
    prepareMediaServerPlayback(unitUid) {
      return requestJson(
        api(`/media-servers/units/${encodeURIComponent(unitUid)}/playback`),
        { method: "POST" },
      );
    },
    fetchMediaServerSubtitle(input) {
      return requestJson(
        api(
          `/media-servers/units/${encodeURIComponent(input.unitUid)}/subtitles/fetch`,
        ),
        {
          method: "POST",
          body: JSON.stringify({ trackId: input.trackId }),
        },
      );
    },
    async reportMediaServerProgress(input) {
      await requestJson(
        api(
          `/media-servers/units/${encodeURIComponent(input.unitUid)}/progress`,
        ),
        {
          method: "POST",
          body: JSON.stringify({
            state: input.state,
            positionSeconds: input.positionSeconds,
            durationSeconds: input.durationSeconds,
          }),
        },
      );
    },
    getJimakuConfig() {
      return requestJson(api("/jimaku/config"));
    },
    saveJimakuConfig(input) {
      return requestJson(api("/jimaku/config"), {
        method: "PUT",
        body: JSON.stringify(input),
      });
    },
    testJimakuConnection(input) {
      return requestJson(api("/jimaku/test"), {
        method: "POST",
        body: JSON.stringify(input ?? {}),
      });
    },
    searchJimakuEntries(input) {
      return requestJson(api("/jimaku/search"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    listJimakuEntryFiles(entryId, episode, nameFilter) {
      const params = new URLSearchParams();
      if (episode !== undefined && episode !== null) {
        params.set("episode", String(episode));
      }
      if (nameFilter && nameFilter.trim()) {
        params.set("name", nameFilter.trim());
      }
      const qs = params.toString();
      return requestJson(
        api(
          `/jimaku/entries/${encodeURIComponent(String(entryId))}/files${qs ? `?${qs}` : ""}`,
        ),
      );
    },
    inspectJimakuArchive(input) {
      return requestJson(api("/jimaku/inspect-archive"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    downloadJimakuSubtitle(input) {
      return requestJson(api("/jimaku/download"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    getMpvPluginsOverview() {
      return requestJson(api("/mpv/plugins"));
    },
    updateMpvPluginsConfig(input) {
      return requestJson(api("/mpv/plugins/config"), {
        method: "PUT",
        body: JSON.stringify(input),
      });
    },
    installMpvPlugin(pluginId) {
      return requestJson(api("/mpv/plugins/install"), {
        method: "POST",
        body: JSON.stringify({ pluginId }),
      });
    },
    setMpvPluginEnabled(pluginId, enabled) {
      return requestJson(
        api(`/mpv/plugins/${encodeURIComponent(pluginId)}/enabled`),
        {
          method: "PUT",
          body: JSON.stringify({ enabled }),
        },
      );
    },
    uninstallMpvPlugin(pluginId) {
      return requestJson(api(`/mpv/plugins/${encodeURIComponent(pluginId)}`), {
        method: "DELETE",
      });
    },
    getMpvScriptOpt(name) {
      return requestJson(api(`/mpv/script-opts/${encodeURIComponent(name)}`));
    },
    saveMpvScriptOpt(input) {
      return requestJson(
        api(`/mpv/script-opts/${encodeURIComponent(input.name)}`),
        {
          method: "PUT",
          body: JSON.stringify({ content: input.content }),
        },
      );
    },
    getConnectStatus() {
      return requestJson(api("/connect/status"));
    },
    updateConnectConfig(input) {
      return requestJson(api("/connect/config"), {
        method: "PUT",
        body: JSON.stringify(input),
      });
    },
    createConnectPairingTicket() {
      return requestJson(api("/connect/host/ticket"), { method: "POST" });
    },
    respondConnectPairingRequest(input) {
      return requestJson(api("/connect/host/approve"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    revokeConnectClient(deviceId) {
      return requestJson(
        api(`/connect/host/clients/${encodeURIComponent(deviceId)}`),
        { method: "DELETE" },
      );
    },
    regenerateConnectHostCert() {
      return requestJson(api("/connect/host/regenerate-cert"), {
        method: "POST",
      });
    },
    discoverConnectLanHosts() {
      return requestJson(api("/connect/client/discover"));
    },
    pairConnectWithUri(input) {
      return requestJson(api("/connect/client/pair-uri"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    requestConnectPairing(input) {
      return requestJson(api("/connect/client/pair-request"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    pollConnectPairing(hostUrl, requestId) {
      return requestJson(api("/connect/client/pair-poll"), {
        method: "POST",
        body: JSON.stringify({ hostUrl, requestId }),
      });
    },
    completeConnectPinPairing(input) {
      return requestJson(api("/connect/client/pair-pin"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    switchConnectHost(hostId) {
      return requestJson(api("/connect/client/select-host"), {
        method: "POST",
        body: JSON.stringify({ hostId }),
      });
    },
    removeConnectHost(hostId) {
      return requestJson(
        api(`/connect/client/hosts/${encodeURIComponent(hostId)}`),
        { method: "DELETE" },
      );
    },
    runConnectSyncNow(reason) {
      return requestJson(api("/connect/client/sync-now"), {
        method: "POST",
        body: JSON.stringify({ reason: reason ?? null }),
      });
    },
    refreshConnectWatchShelf() {
      return requestJson(api("/connect/client/refresh-watch"), {
        method: "POST",
      });
    },
    downloadConnectVideo(unitUid) {
      return requestJson(
        api(`/connect/client/video/${encodeURIComponent(unitUid)}/download`),
        { method: "POST" },
      );
    },
    lookupConnectHostDictionary(text, scanLength) {
      return requestJson(api("/connect/client/dictionary/lookup"), {
        method: "POST",
        body: JSON.stringify({ text, scanLength: scanLength ?? null }),
      });
    },
    respondConnectDictionaryLookup(input) {
      return requestJson(api("/connect/host/dictionary/respond"), {
        method: "POST",
        body: JSON.stringify(input),
      });
    },
    subscribeConnectPairingRequests() {
      return () => {};
    },
    subscribeConnectStatus() {
      return () => {};
    },
    subscribeConnectDictLookupRequests() {
      return () => {};
    },
  };
}

function resolveWebHachidoriUrls(
  status: import("./types").EmbeddedHachidoriStatus,
  baseUrl: string,
): import("./types").EmbeddedHachidoriStatus {
  const prefix = baseUrl.replace(/\/+$/, "");
  const resolveRel = (u: string | null) => {
    if (!u) return null;
    if (/^https?:\/\//i.test(u)) return u;
    return `${prefix}${u.startsWith("/") ? u : `/${u}`}`;
  };
  return {
    ...status,
    hostUrl: resolveRel(status.hostUrl),
    settingsUrl: resolveRel(status.settingsUrl),
  };
}

const TORRENTS_DESKTOP_ONLY =
  "Torrent downloads are only available in the desktop app";

const NATIVE_VIDEO_DESKTOP_ONLY =
  "Native libmpv underlay is only available in the desktop app";
