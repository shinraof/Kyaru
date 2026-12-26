import {
  isClockPacedCategory,
  isMangaSubcategory,
  shiftIsoDate,
  todayIsoDate,
} from "../dashboard/formatters";
import { parseSubtitleText } from "../watch/subtitleParser";
import { parseUnitReaderProgress } from "../reader/progress";
import type {
  AnkiSyncConfig,
  AnkiSyncResult,
  AppServices,
  ApplyMetadataImportInput,
  BookshelfSurface,
  BookshelfUnit,
  BookshelfWork,
  BulkSentenceActionRequest,
  BulkSentenceActionResult,
  ComprehensionQueryRequest,
  ComprehensionSummary,
  ContinueImmersionEntry,
  CreateTagInput,
  CreateWorkInput,
  DailyLookupDensityPoint,
  DashboardFilterRequest,
  DashboardRangeBucket,
  DashboardRangeRequest,
  DashboardRangeResponse,
  DashboardSnapshot,
  DownloadSyncedMediaResult,
  GoalInput,
  GoalWithProgress,
  GsmImportApplyRequest,
  GsmImportPreview,
  GsmImportResult,
  HeatmapCell,
  HeartbeatEventInput,
  HourlyRhythmBin,
  KanjiDetailResponse,
  KanjiGridCell,
  KanjiSortPreset,
  LibrarySnapshot,
  LibrarySnapshotRequest,
  LibraryUiPreferences,
  LinguisticsQueryRequest,
  LinguisticsSnapshot,
  LiveStatsSnapshot,
  LookupEventInput,
  ManualSessionInput,
  MediaAssetInfo,
  MediaAssetKind,
  MediaAssetSourceKind,
  MediaCategory,
  MergeWorksInput,
  MergeWorksResult,
  MiningEventInput,
  NlpBackfillResult,
  NoveltyBucketPoint,
  RangeBucketSeriesPoint,
  ReadingEventInput,
  RelinkWorkAssetsResult,
  SaveUnitReaderProgressInput,
  SentenceCleanupPreviewRequest,
  SentenceCleanupPreviewResponse,
  SentenceContextResponse,
  SentenceExportRequest,
  SentenceExportResponse,
  SentenceReadabilityBucket,
  SentenceRecord,
  SentenceSearchRequest,
  SentenceSearchResponse,
  SessionSummary,
  StreakSummary,
  SyncTransferProgress,
  SystemThemePalette,
  Tag,
  TelemetryConfig,
  TelemetryConfigResponse,
  TodaySummary,
  Unit,
  UnitReaderProgress,
  UpdateWorkInput,
  UpsertUnitInput,
  WeekdayRhythmBin,
  EpubBookManifest,
  EpubChapterContent,
  EpubImportPreview,
  EpubSearchMatch,
  ImportedEpubResult,
  ImportedMangaResult,
  ImportEpubTargetInput,
  ImportMangaTargetInput,
  MangaImportPreview,
  MangaSearchMatch,
  MangaVolumeManifest,
  UnitKind,
  Work,
  WorkDetail,
  WorkSummary,
  WorkTelemetrySummary,
} from "./types";
import {
  cleanEpubTitle,
  deriveWorkAndUnitFromTitle,
  type EpubStripOptions,
} from "../reader/epub/publisherTagStripper";
import {
  buildSeededBookwormEpub,
  extractMockChapterSlice,
  parseUploadedEpubInBrowser,
  searchMockParsedEpub,
  type MockParsedEpub,
} from "./mockEpub";
import {
  applyMokuroJsonToMockManga,
  buildSeededYotsubaManga,
  clearMokuroFromMockManga,
  parseMockMangaZipBytes,
  searchMockManga,
  type MockParsedManga,
} from "./mockManga";
import { formatWindowTitle } from "./windowTitle";

function makeUid(prefix: string, seq: number): string {
  return `${prefix}-${seq.toString(36)}-${Math.random().toString(36).slice(2, 7)}`;
}

function buildCoverSvg(label: string, c1: string, c2: string, accent: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="240" height="340" viewBox="0 0 240 340"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="${c1}"/><stop offset="100%" stop-color="${c2}"/></linearGradient></defs><rect width="240" height="340" rx="22" fill="url(#g)"/><circle cx="190" cy="70" r="46" fill="${accent}" opacity="0.28"/><rect x="22" y="24" width="64" height="22" rx="11" fill="#ffffff" opacity="0.2"/><text x="24" y="275" font-family="sans-serif" font-size="24" font-weight="700" fill="#ffffff">${label}</text></svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

function matchesFilter(
  category: MediaCategory,
  subcategory: string,
  filter?: DashboardFilterRequest,
): boolean {
  if (filter?.category && category !== filter.category) {
    return false;
  }
  if (
    filter?.subcategory &&
    subcategory.trim().toLowerCase() !== filter.subcategory.trim().toLowerCase()
  ) {
    return false;
  }
  return true;
}

function bucketKeyForDate(isoDate: string, bucket: DashboardRangeRequest["bucket"]): {
  key: string;
  label: string;
} {
  if (bucket === "year") {
    const yr = isoDate.slice(0, 4);
    return { key: yr, label: yr };
  }
  if (bucket === "month") {
    const ym = isoDate.slice(0, 7);
    return { key: ym, label: ym };
  }
  if (bucket === "week") {
    const [y, m, d] = isoDate.split("-").map(Number);
    const dt = new Date(Date.UTC(y, (m || 1) - 1, d || 1));
    const day = dt.getUTCDay();
    const diff = day === 0 ? -6 : 1 - day;
    dt.setUTCDate(dt.getUTCDate() + diff);
    const monday = dt.toISOString().slice(0, 10);
    return { key: monday, label: monday.slice(5) };
  }
  return { key: isoDate, label: isoDate.slice(5) };
}

function computeStreaks(cells: HeatmapCell[], today: string): StreakSummary {
  const activeDates = new Set(
    cells.filter((c) => c.immersionSeconds > 0).map((c) => c.logicalDate),
  );
  let currentStreakDays = 0;
  let cursor = activeDates.has(today) ? today : shiftIsoDate(today, -1);
  while (activeDates.has(cursor)) {
    currentStreakDays += 1;
    cursor = shiftIsoDate(cursor, -1);
  }

  const sorted = Array.from(activeDates).sort();
  let longestStreakDays = 0;
  let run = 0;
  let prev = "";
  for (const d of sorted) {
    if (prev && shiftIsoDate(prev, 1) === d) {
      run += 1;
    } else {
      run = 1;
    }
    if (run > longestStreakDays) {
      longestStreakDays = run;
    }
    prev = d;
  }

  return {
    currentStreakDays,
    longestStreakDays,
    activeDaysTotal: activeDates.size,
  };
}

export function createMockServices(): AppServices {
  const today = todayIsoDate();
  const nowMs = Date.now();
  let uidSeq = 100;
  let mockWindowFullscreen = false;
  const nextUid = (prefix: string) => makeUid(prefix, ++uidSeq);

  // Per-instance Kyaru Connect mock state
  const mockConnectDeviceId = "mock-device-kyaru";
  const mockConnectHostId = "host-mock-desktop-01";
  let mockConnectCertFp =
    "a1b2c3d4e5f60718293a4b5c6d7e8f90112233445566778899aabbccddeeff00";
  let mockConnectConfig: import("./types").ConnectConfig = {
    role: "off",
    deviceName: "Kyaru Desktop",
    hostPort: 19640,
    publicUrls: [],
    activeHostId: null,
    mediaPolicy: "auto_novels_ondemand_manga",
    dictionaryMode: "auto_fallback",
    videoQuality: "original",
    heartbeatSeconds: 120,
    syncPreferences: true,
    syncMediaServers: false,
    syncJimaku: false,
  };
  let mockPairedClients: import("./types").PairedClientSummary[] = [];
  const mockPendingPairRequests: import("./types").PendingPairingRequest[] = [];
  let mockSavedHosts: import("./types").PairedHostSummary[] = [];
  let mockConnectLastSyncAtMs: number | null = null;
  let mockConnectLastError: string | null = null;
  const mockClientPendingPairs = new Map<
    string,
    {
      hostUrl: string;
      hostId: string;
      hostName: string;
      certFingerprint: string;
      requiresPin: boolean;
      pin: string;
      status: import("./types").ConnectPairRequestStatus;
    }
  >();
  const mockConnectPairListeners = new Set<
    (req: import("./types").PendingPairingRequest) => void
  >();
  const mockConnectStatusListeners = new Set<
    (status: import("./types").ConnectStatus) => void
  >();
  const mockConnectDictListeners = new Set<
    (req: import("./types").ConnectDictLookupRequestEvent) => void
  >();

  const buildMockConnectStatus = (): import("./types").ConnectStatus => {
    const activeHost =
      mockConnectConfig.activeHostId
        ? mockSavedHosts.find((h) => h.hostId === mockConnectConfig.activeHostId) ??
          null
        : null;
    const hostAddresses: import("./types").ConnectAddressCandidate[] = [
      {
        url: `https://192.168.1.42:${mockConnectConfig.hostPort}`,
        tier: "lan",
        label: "LAN · eth0",
      },
      {
        url: `https://100.64.0.10:${mockConnectConfig.hostPort}`,
        tier: "overlay",
        label: "Tailscale",
      },
      ...mockConnectConfig.publicUrls
        .filter((u) => u.trim().length > 0)
        .map((url) => ({
          url: url.trim(),
          tier: "public" as const,
          label: "Public URL",
        })),
    ];
    return {
      config: { ...mockConnectConfig, publicUrls: [...mockConnectConfig.publicUrls] },
      deviceId: mockConnectDeviceId,
      hostRunning: mockConnectConfig.role === "host",
      hostId: mockConnectHostId,
      hostCertFingerprint: mockConnectCertFp,
      hostBindAddr:
        mockConnectConfig.role === "host"
          ? `[::]:${mockConnectConfig.hostPort}`
          : null,
      hostAddresses,
      ffmpegAvailable: true,
      pairedClients: mockPairedClients.map((c) => ({ ...c })),
      pendingPairingRequests: mockPendingPairRequests.map((r) => ({ ...r })),
      savedHosts: mockSavedHosts.map((h) => ({
        ...h,
        addresses: h.addresses.map((a) => ({ ...a })),
      })),
      activeHost: activeHost
        ? {
            ...activeHost,
            addresses: activeHost.addresses.map((a) => ({ ...a })),
          }
        : null,
      activeRouteUrl: activeHost?.activeRouteUrl ?? null,
      activeRouteTier: activeHost?.activeRouteTier ?? null,
      hostReachable: Boolean(mockConnectConfig.role === "client" && activeHost),
      syncInProgress: false,
      lastSyncAtMs: mockConnectLastSyncAtMs,
      lastError: mockConnectLastError,
    };
  };

  const emitConnectStatus = () => {
    const snap = buildMockConnectStatus();
    for (const cb of mockConnectStatusListeners) {
      cb(snap);
    }
  };

  const coverMap = new Map<string, string>([
    ["cov-bookworm", buildCoverSvg("本好き", "#4f46e5", "#1e1b4b", "#f59e0b")],
    ["cov-yotsuba", buildCoverSvg("よつば", "#16a34a", "#064e3b", "#fde047")],
    ["cov-frieren", buildCoverSvg("フリーレン", "#0284c7", "#0f172a", "#a5f3fc")],
    ["cov-yurugengo", buildCoverSvg("ゆる言語", "#ea580c", "#431407", "#fed7aa")],
    ["cov-steinsgate", buildCoverSvg("S;G", "#b91c1c", "#1f2937", "#fca5a5")],
    ["cov-p5r", buildCoverSvg("P5R", "#dc2626", "#111827", "#facc15")],
  ]);

  const tags = new Map<string, Tag>([
    [
      "tag-fantasy",
      {
        uid: "tag-fantasy",
        namespace: "genre",
        name: "Fantasy",
        color: "#6366f1",
        updatedAt: nowMs,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "tag-sol",
      {
        uid: "tag-sol",
        namespace: "genre",
        name: "Slice of Life",
        color: "#22c55e",
        updatedAt: nowMs,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "tag-scifi",
      {
        uid: "tag-scifi",
        namespace: "genre",
        name: "Sci-Fi",
        color: "#ef4444",
        updatedAt: nowMs,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "tag-bookworm",
      {
        uid: "tag-bookworm",
        namespace: "tag",
        name: "Bookworm",
        color: "#a855f7",
        updatedAt: nowMs,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "tag-immersion",
      {
        uid: "tag-immersion",
        namespace: "custom",
        name: "Core Immersion",
        color: "#0ea5e9",
        updatedAt: nowMs,
        updatedByDeviceId: "mock-device",
      },
    ],
  ]);

  const works = new Map<string, Work>([
    [
      "work-bookworm",
      {
        uid: "work-bookworm",
        title: "本好きの下剋上",
        variant: "第一部",
        category: "Reading",
        subcategory: "Light Novel",
        status: "Active",
        trackingStatus: "Ongoing",
        language: "Japanese",
        description:
          "本を愛する女子大生が異世界の兵士の娘マインとして転生し、本作りを目指すビブリア・ファンタジー。",
        coverBlobSha256: "cov-bookworm",
        characterCountTarget: 315000,
        unitCountTarget: 3,
        extraData: { Author: "香月美夜", Difficulty: "6/10", Publisher: "TOブックス" },
        createdAt: nowMs - 86_400_000 * 40,
        updatedAt: nowMs - 3_600_000,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "work-yotsuba",
      {
        uid: "work-yotsuba",
        title: "よつばと!",
        variant: "",
        category: "Reading",
        subcategory: "Manga",
        status: "Active",
        trackingStatus: "Ongoing",
        language: "Japanese",
        description: "元気いっぱいの女の子「よつば」とまわりの人たちとの何気ない日常を描くコメディ漫画。",
        coverBlobSha256: "cov-yotsuba",
        characterCountTarget: 0,
        unitCountTarget: 15,
        extraData: { Author: "あずまきよひこ", Difficulty: "3/10", Cozy: "" },
        createdAt: nowMs - 86_400_000 * 35,
        updatedAt: nowMs - 86_400_000,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "work-frieren",
      {
        uid: "work-frieren",
        title: "葬送のフリーレン",
        variant: "Season 1",
        category: "Watching",
        subcategory: "Anime",
        status: "Active",
        trackingStatus: "Ongoing",
        language: "Japanese",
        description: "魔王を倒した勇者一行のその後を描く、千年以上生きるエルフの魔法使いフリーレンの旅路。",
        coverBlobSha256: "cov-frieren",
        characterCountTarget: 0,
        unitCountTarget: 28,
        extraData: { Studio: "Madhouse", Difficulty: "5/10" },
        createdAt: nowMs - 86_400_000 * 28,
        updatedAt: nowMs - 7_200_000,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "work-yurugengo",
      {
        uid: "work-yurugengo",
        title: "ゆる言語学ラジオ",
        variant: "",
        category: "Listening",
        subcategory: "Podcast",
        status: "Active",
        trackingStatus: "Ongoing",
        language: "Japanese",
        description: "言語学の面白さをゆるく楽しく語り合う人気ポッドキャスト番組。",
        coverBlobSha256: "cov-yurugengo",
        characterCountTarget: 0,
        unitCountTarget: 0,
        extraData: { Host: "堀元見・水野太貴", Difficulty: "7/10" },
        createdAt: nowMs - 86_400_000 * 20,
        updatedAt: nowMs - 14_400_000,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "work-steinsgate",
      {
        uid: "work-steinsgate",
        title: "STEINS;GATE",
        variant: "HD",
        category: "Playing",
        subcategory: "Visual Novel",
        status: "Active",
        trackingStatus: "Paused",
        language: "Japanese",
        description: "秋葉原を舞台に偶然タイムマシンを生み出してしまった大学生たちの想定科学アドベンチャー。",
        coverBlobSha256: "cov-steinsgate",
        characterCountTarget: 620000,
        unitCountTarget: 3,
        extraData: { Developer: "5pb. / Nitroplus", Difficulty: "7/10" },
        createdAt: nowMs - 86_400_000 * 50,
        updatedAt: nowMs - 86_400_000 * 3,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "work-p5r",
      {
        uid: "work-p5r",
        title: "ペルソナ5 ザ・ロイヤル",
        variant: "",
        category: "Playing",
        subcategory: "Game",
        status: "Active",
        trackingStatus: "Ongoing",
        language: "Japanese",
        description: "昼は高校生、夜は心の怪盗団として暗躍するジュブナイルRPG。",
        coverBlobSha256: "cov-p5r",
        characterCountTarget: 0,
        unitCountTarget: 2,
        extraData: { Developer: "Atlus", Difficulty: "6/10" },
        createdAt: nowMs - 86_400_000 * 15,
        updatedAt: nowMs - 86_400_000 * 2,
        updatedByDeviceId: "mock-device",
      },
    ],
  ]);

  const workTags = new Map<string, string[]>([
    ["work-bookworm", ["tag-fantasy", "tag-bookworm", "tag-immersion"]],
    ["work-yotsuba", ["tag-sol"]],
    ["work-frieren", ["tag-fantasy", "tag-immersion"]],
    ["work-yurugengo", ["tag-immersion"]],
    ["work-steinsgate", ["tag-scifi"]],
    ["work-p5r", ["tag-immersion"]],
  ]);

  const units = new Map<string, Unit>([
    [
      "unit-bw-1",
      {
        uid: "unit-bw-1",
        workUid: "work-bookworm",
        unitKind: "volume",
        sortIndex: 1,
        numberLabel: "1",
        title: "兵士の娘 1",
        characterCount: 102000,
        pageCount: 310,
        durationSeconds: 0,
        coverBlobSha256: "cov-bookworm",
        trackingStatus: "Complete",
        mediaAssetUri: null,
        mediaAssetSha256: null,
        readerProgressJson: "{}",
        createdAt: nowMs - 86_400_000 * 35,
        updatedAt: nowMs - 86_400_000 * 15,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "unit-bw-2",
      {
        uid: "unit-bw-2",
        workUid: "work-bookworm",
        unitKind: "volume",
        sortIndex: 2,
        numberLabel: "2",
        title: "兵士の娘 2",
        characterCount: 105000,
        pageCount: 320,
        durationSeconds: 0,
        coverBlobSha256: "cov-bookworm",
        trackingStatus: "Complete",
        mediaAssetUri: null,
        mediaAssetSha256: null,
        readerProgressJson: "{}",
        createdAt: nowMs - 86_400_000 * 20,
        updatedAt: nowMs - 86_400_000 * 5,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "unit-bw-3",
      {
        uid: "unit-bw-3",
        workUid: "work-bookworm",
        unitKind: "volume",
        sortIndex: 3,
        numberLabel: "3",
        title: "兵士の娘 3",
        characterCount: 108000,
        pageCount: 332,
        durationSeconds: 0,
        coverBlobSha256: "cov-bookworm",
        trackingStatus: "Ongoing",
        mediaAssetUri:
          "managed://1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b.epub",
        mediaAssetSha256:
          "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b",
        readerProgressJson: (() => {
          const seededBw =
            typeof DOMParser !== "undefined"
              ? buildSeededBookwormEpub("unit-bw-3")
              : null;
          const ch4 = seededBw?.parsed.chapters[4];
          const ch4Mid = ch4
            ? ch4.cumulativeCharStart + Math.round(ch4.charCount * 0.42)
            : 45360;
          return JSON.stringify({
            schemaVersion: 1,
            activeSurface: "epub",
            percentComplete: 42,
            epub: {
              bookmark: {
                chapterIndex: 4,
                progress: 0.42,
                characterCount: ch4Mid,
              },
              highlights: [
                {
                  id: "hl-demo-1",
                  character: seededBw?.plantPaperGlobalOffset ?? 62,
                  offset: 3,
                  text: "植物紙",
                  textFurigana: "植物紙[しょくぶつし]",
                  note: "First test batch with Lutz using plant bark fibers",
                  color: "yellow",
                  createdAt: nowMs - 7_200_000,
                },
                {
                  id: "hl-demo-2",
                  character: seededBw?.baptismGlobalOffset ?? 420,
                  offset: 3,
                  text: "洗礼式",
                  textFurigana: "洗礼式[せんれいしき]",
                  color: "purple",
                  createdAt: nowMs - 3_600_000,
                },
              ],
              sasayaki: {
                lastPosition: 184.5,
                delay: 0,
                rate: 1.0,
                volume: 0.9,
                audioPath: "bookworm_vol3.m4b",
              },
              fontSize: 20,
              layoutMode: "vertical",
              flowMode: "paginated",
              furiganaMode: "visible",
              fontFamily: "mincho",
            },
            updatedAt: nowMs - 1_800_000,
            lastOpenedAt: nowMs - 1_800_000,
          });
        })(),
        createdAt: nowMs - 86_400_000 * 7,
        updatedAt: nowMs - 1_800_000,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "unit-yt-1",
      {
        uid: "unit-yt-1",
        workUid: "work-yotsuba",
        unitKind: "volume",
        sortIndex: 1,
        numberLabel: "1",
        title: "よつばと! 1",
        characterCount: 18500,
        pageCount: 224,
        durationSeconds: 0,
        coverBlobSha256: "cov-yotsuba",
        trackingStatus: "Complete",
        mediaAssetUri: null,
        mediaAssetSha256: null,
        readerProgressJson: "{}",
        createdAt: nowMs - 86_400_000 * 30,
        updatedAt: nowMs - 86_400_000 * 20,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "unit-yt-2",
      {
        uid: "unit-yt-2",
        workUid: "work-yotsuba",
        unitKind: "volume",
        sortIndex: 2,
        numberLabel: "2",
        title: "よつばと! 2",
        characterCount: 19200,
        pageCount: 6,
        durationSeconds: 0,
        coverBlobSha256: "cov-yotsuba",
        trackingStatus: "Ongoing",
        mediaAssetUri:
          "managed://2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c.cbz",
        mediaAssetSha256:
          "2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c",
        readerProgressJson: JSON.stringify({
          schemaVersion: 1,
          activeSurface: "manga",
          percentComplete: 33.3,
          manga: {
            currentPage: 2,
            totalPages: 6,
            pageMode: "spread",
            readingDirection: "rtl",
            zoomMode: "fit_screen",
            firstPageSingle: true,
            mokuroVisible: true,
            mokuroDisplayMode: "hover",
          },
          updatedAt: nowMs - 5_400_000,
          lastOpenedAt: nowMs - 5_400_000,
        }),
        createdAt: nowMs - 86_400_000 * 12,
        updatedAt: nowMs - 5_400_000,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "unit-fr-1",
      {
        uid: "unit-fr-1",
        workUid: "work-frieren",
        unitKind: "episode",
        sortIndex: 1,
        numberLabel: "01",
        title: "冒険の終わり",
        characterCount: 3200,
        pageCount: 0,
        durationSeconds: 1440,
        coverBlobSha256: "cov-frieren",
        trackingStatus: "Complete",
        mediaAssetUri: null,
        mediaAssetSha256: null,
        readerProgressJson: "{}",
        createdAt: nowMs - 86_400_000 * 25,
        updatedAt: nowMs - 86_400_000 * 24,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "unit-fr-2",
      {
        uid: "unit-fr-2",
        workUid: "work-frieren",
        unitKind: "episode",
        sortIndex: 2,
        numberLabel: "02",
        title: "別に魔法じゃなくたって…",
        characterCount: 3450,
        pageCount: 0,
        durationSeconds: 1440,
        coverBlobSha256: "cov-frieren",
        trackingStatus: "Ongoing",
        mediaAssetUri:
          "managed://3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d.mkv",
        mediaAssetSha256:
          "3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d",
        readerProgressJson: JSON.stringify({
          schemaVersion: 1,
          activeSurface: "video",
          percentComplete: 42.7,
          playback: {
            positionSeconds: 615,
            durationSeconds: 1440,
            playbackRate: 1.0,
            subtitleTrack: "Japanese (UTF-8)",
            audioTrack: "Japanese 2.0",
            subtitleOffsetSeconds: 0,
          },
          updatedAt: nowMs - 7_200_000,
          lastOpenedAt: nowMs - 7_200_000,
        }),
        createdAt: nowMs - 86_400_000 * 24,
        updatedAt: nowMs - 7_200_000,
        updatedByDeviceId: "mock-device",
      },
    ],
    [
      "unit-sg-1",
      {
        uid: "unit-sg-1",
        workUid: "work-steinsgate",
        unitKind: "route",
        sortIndex: 1,
        numberLabel: "Ch.1",
        title: "プロローグ",
        characterCount: 74000,
        pageCount: 0,
        durationSeconds: 0,
        coverBlobSha256: "cov-steinsgate",
        trackingStatus: "Complete",
        mediaAssetUri: null,
        mediaAssetSha256: null,
        readerProgressJson: "{}",
        createdAt: nowMs - 86_400_000 * 40,
        updatedAt: nowMs - 86_400_000 * 10,
        updatedByDeviceId: "mock-device",
      },
    ],
  ]);

  const sessions: SessionSummary[] = [];
  const seedSession = (
    uid: string,
    workUid: string,
    unitUid: string | null,
    unitLabel: string | null,
    source: string,
    categoryOverride: MediaCategory | null,
    daysAgo: number,
    activeReadingSeconds: number,
    lookupSeconds: number,
    mediaDurationSeconds: number,
    charactersRead: number,
    pagesRead: number,
    lookupsCount: number,
    cardsMined: number,
    notes: string,
  ) => {
    const w = works.get(workUid);
    if (!w) return;
    sessions.push({
      uid,
      workUid,
      workTitle: w.title,
      workVariant: w.variant,
      unitUid,
      unitLabel,
      source,
      category: categoryOverride ?? w.category,
      workCategory: w.category,
      subcategory: w.subcategory,
      anchorDate: shiftIsoDate(today, -daysAgo),
      datePrecision: "day",
      activeReadingSeconds,
      lookupSeconds,
      mediaDurationSeconds,
      charactersRead,
      pagesRead,
      lookupsCount,
      cardsMined,
      notes,
      isEventBacked: source === "live",
      updatedAt: nowMs - daysAgo * 86_400_000,
    });
  };

  // Today's rich telemetry across all 4 categories + a per-session Listening override on a Reading work
  seedSession("sess-t1", "work-bookworm", "unit-bw-3", "#3", "live", null, 0, 2700, 420, 0, 11400, 0, 24, 5, "Live reader session");
  seedSession("sess-t2", "work-yotsuba", "unit-yt-1", "#1", "manual", null, 0, 1200, 180, 0, 2850, 18, 9, 2, "Evening manga chapters");
  seedSession("sess-t3", "work-frieren", "unit-fr-2", "#02", "live", null, 0, 1860, 240, 1440, 3450, 0, 14, 3, "Subtitled episode playback");
  seedSession("sess-t4", "work-yurugengo", null, null, "manual", null, 0, 1500, 60, 1440, 0, 0, 3, 1, "Morning walk podcast");
  seedSession("sess-t5", "work-steinsgate", "unit-sg-1", "#Ch.1", "http:kechimochi", null, 0, 1800, 300, 0, 6400, 0, 18, 4, "GSM texthooker sync");
  seedSession("sess-t6", "work-p5r", null, null, "manual", null, 0, 2400, 0, 0, 0, 0, 0, 0, "Palace exploration (unhooked)");
  seedSession("sess-t7", "work-bookworm", "unit-bw-2", "#2", "manual", "Listening", 0, 1320, 0, 1320, 0, 0, 0, 0, "Audible re-listen of Vol. 2");

  // Historical sessions over the past 40 days
  for (let d = 1; d <= 40; d += 1) {
    if (d % 6 === 0) continue;
    seedSession(
      `sess-h-bw-${d}`,
      "work-bookworm",
      d > 14 ? "unit-bw-2" : "unit-bw-3",
      d > 14 ? "#2" : "#3",
      d % 3 === 0 ? "live" : "manual",
      null,
      d,
      1800 + (d % 4) * 450,
      240 + (d % 3) * 90,
      0,
      7200 + (d % 5) * 1400,
      0,
      14 + (d % 10),
      2 + (d % 4),
      "",
    );
    if (d % 2 === 0) {
      seedSession(
        `sess-h-fr-${d}`,
        "work-frieren",
        "unit-fr-1",
        "#01",
        "live",
        null,
        d,
        1620,
        180,
        1440,
        3100,
        0,
        11,
        2,
        "",
      );
    }
    if (d % 3 === 0) {
      seedSession(
        `sess-h-yt-${d}`,
        "work-yotsuba",
        "unit-yt-1",
        "#1",
        "manual",
        null,
        d,
        1350,
        120,
        0,
        3100,
        20,
        8,
        1,
        "",
      );
    }
    if (d % 4 === 0) {
      seedSession(
        `sess-h-yg-${d}`,
        "work-yurugengo",
        null,
        null,
        "manual",
        null,
        d,
        1800,
        60,
        1750,
        0,
        0,
        2,
        0,
        "",
      );
    }
    if (d % 5 === 0) {
      seedSession(
        `sess-h-sg-${d}`,
        "work-steinsgate",
        "unit-sg-1",
        "#Ch.1",
        "http:kechimochi",
        null,
        d,
        2700,
        360,
        0,
        9800,
        0,
        21,
        5,
        "",
      );
    }
  }

  let telemetryConfig: TelemetryConfig = {
    dayRolloverHour: 4,
    timezoneId: "America/Chicago",
    sessionGapSeconds: 1800,
    adaptiveTolerance: 2.5,
    maxLookupCreditSeconds: 120,
    clampRepetitions: true,
    extraPunctuationRegex: "",
    httpApiEnabled: false,
    httpApiPort: 48721,
    httpApiAllowLan: false,
    httpApiScope: "automation",
    epubStripPublisherTags: true,
    epubCustomStripPatterns: [],
  };

  let portableUiPrefs: Record<string, unknown> = {};

  let ankiConfig: AnkiSyncConfig = {
    enabled: false,
    endpoint: "http://127.0.0.1:8765",
    deckFilter: "Japanese::Mining",
    wordFields: ["Expression", "Word"],
    sentenceFields: ["Sentence", "Example"],
    lastSyncedAtMs: nowMs - 3_600_000,
  };

  const goals = new Map<string, GoalInput>([
    [
      "goal-immersion",
      {
        name: "Daily Immersion Habit",
        metricType: "immersion_hours",
        targetValue: 200,
        startDate: shiftIsoDate(today, -30),
        endDate: shiftIsoDate(today, 60),
        easyDays: { mon: 1, tue: 1, wed: 1, thu: 1, fri: 1, sat: 0.75, sun: 0.75 },
      },
    ],
    [
      "goal-chars",
      {
        name: "1M Characters Read",
        metricType: "characters",
        targetValue: 1_000_000,
        startDate: shiftIsoDate(today, -30),
        endDate: shiftIsoDate(today, 90),
        easyDays: { mon: 1, tue: 1, wed: 1, thu: 1, fri: 1, sat: 1, sun: 0.5 },
      },
    ],
    [
      "goal-cards",
      {
        name: "500 Mined Cards",
        metricType: "cards_mined",
        targetValue: 500,
        startDate: shiftIsoDate(today, -30),
        endDate: null,
        easyDays: { mon: 1, tue: 1, wed: 1, thu: 1, fri: 1, sat: 1, sun: 1 },
      },
    ],
  ]);

  const inferMockAssetMeta = (
    nameOrUri: string,
  ): { ext: string; mimeType: string; assetKind: MediaAssetKind } | null => {
    const cleaned = nameOrUri.split("?")[0]?.split("#")[0] ?? "";
    const dot = cleaned.lastIndexOf(".");
    if (dot < 0) return null;
    const ext = cleaned.slice(dot + 1).trim().toLowerCase();
    const table: Record<
      string,
      { mimeType: string; assetKind: MediaAssetKind }
    > = {
      epub: { mimeType: "application/epub+zip", assetKind: "epub" },
      cbz: { mimeType: "application/vnd.comicbook+zip", assetKind: "manga" },
      cbr: { mimeType: "application/vnd.comicbook-rar", assetKind: "manga" },
      zip: { mimeType: "application/zip", assetKind: "manga" },
      pdf: { mimeType: "application/pdf", assetKind: "manga" },
      mokuro: { mimeType: "application/json", assetKind: "manga" },
      mp4: { mimeType: "video/mp4", assetKind: "video" },
      m4v: { mimeType: "video/mp4", assetKind: "video" },
      mkv: { mimeType: "video/x-matroska", assetKind: "video" },
      webm: { mimeType: "video/webm", assetKind: "video" },
      avi: { mimeType: "video/x-msvideo", assetKind: "video" },
      mov: { mimeType: "video/quicktime", assetKind: "video" },
      mp3: { mimeType: "audio/mpeg", assetKind: "audio" },
      m4a: { mimeType: "audio/mp4", assetKind: "audio" },
      m4b: { mimeType: "audio/mp4", assetKind: "audio" },
      flac: { mimeType: "audio/flac", assetKind: "audio" },
      ogg: { mimeType: "audio/ogg", assetKind: "audio" },
      opus: { mimeType: "audio/opus", assetKind: "audio" },
      wav: { mimeType: "audio/wav", assetKind: "audio" },
      aac: { mimeType: "audio/aac", assetKind: "audio" },
    };
    const match = table[ext];
    return match ? { ext, ...match } : null;
  };

  const computeMockSha256Hex = (bytes: Uint8Array): string => {
    const words = new Uint32Array(8).fill(0x6a09e667);
    for (let i = 0; i < bytes.length; i += 1) {
      const idx = i % 8;
      words[idx] =
        (Math.imul(words[idx] ^ bytes[i] ^ (i + 1), 0x01000193) + 0x9e3779b9) >>>
        0;
      words[(idx + 3) % 8] =
        ((words[(idx + 3) % 8] << 5) | (words[(idx + 3) % 8] >>> 27) ^ words[idx]) >>>
        0;
    }
    return Array.from(words)
      .map((w) => w.toString(16).padStart(8, "0"))
      .join("");
  };

  const mockMediaBlobs = new Map<
    string,
    {
      objectUrl: string;
      sizeBytes: number;
      fileName: string;
      mimeType: string;
      assetKind: MediaAssetKind;
      bytes?: Uint8Array;
    }
  >();

  const mediaDownloadProgressListeners = new Set<
    (progress: SyncTransferProgress) => void
  >();

  const mockCloudMedia = new Map<
    string,
    {
      sha256: string;
      sizeBytes: number;
      mokuroSha256: string | null;
    }
  >();

  const mockParsedEpubCache = new Map<string, MockParsedEpub>();

  const invalidateMockEpub = (unitUid: string): void => {
    const existing = mockParsedEpubCache.get(unitUid);
    if (existing && typeof URL.revokeObjectURL === "function") {
      for (const u of existing.objectUrlsToRevoke) {
        URL.revokeObjectURL(u);
      }
    }
    mockParsedEpubCache.delete(unitUid);
  };

  const getMockEpubStripOptions = (): EpubStripOptions => ({
    enabled: telemetryConfig.epubStripPublisherTags,
    customPatterns: telemetryConfig.epubCustomStripPatterns ?? [],
  });

  const resolveMockParsedEpub = async (unitUid: string): Promise<MockParsedEpub> => {
    const cached = mockParsedEpubCache.get(unitUid);
    if (cached) return cached;
    const unit = units.get(unitUid);
    if (!unit) {
      throw new Error(`Unit not found: ${unitUid}`);
    }
    const stripOptions = getMockEpubStripOptions();
    const blob = mockMediaBlobs.get(unitUid);
    let parsed: MockParsedEpub;
    if (blob?.bytes && (blob.fileName.toLowerCase().endsWith(".epub") || blob.assetKind === "epub")) {
      parsed = await parseUploadedEpubInBrowser(unitUid, blob.bytes, blob.fileName, stripOptions);
    } else if (unit.mediaAssetUri && /\.epub(?:$|[?#])/i.test(unit.mediaAssetUri)) {
      parsed = buildSeededBookwormEpub(unitUid, stripOptions).parsed;
    } else {
      throw new Error(`Unit '${unitUid}' does not have an EPUB asset bound`);
    }
    mockParsedEpubCache.set(unitUid, parsed);
    return parsed;
  };

  const mockParsedMangaCache = new Map<string, MockParsedManga>();

  const invalidateMockManga = (unitUid: string): void => {
    const existing = mockParsedMangaCache.get(unitUid);
    if (existing && typeof URL.revokeObjectURL === "function") {
      for (const u of existing.objectUrlsToRevoke) {
        URL.revokeObjectURL(u);
      }
    }
    mockParsedMangaCache.delete(unitUid);
  };

  const readMockFileBytes = async (f: File): Promise<Uint8Array> => {
    if (typeof f.arrayBuffer === "function") {
      return new Uint8Array(await f.arrayBuffer());
    }
    if (typeof FileReader !== "undefined") {
      const ab = await new Promise<ArrayBuffer>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(reader.result as ArrayBuffer);
        reader.onerror = () =>
          reject(reader.error ?? new Error("Failed reading uploaded file"));
        reader.readAsArrayBuffer(f);
      });
      return new Uint8Array(ab);
    }
    throw new Error("Unable to read uploaded file bytes in this environment");
  };

  const resolveMockParsedManga = async (unitUid: string): Promise<MockParsedManga> => {
    const cached = mockParsedMangaCache.get(unitUid);
    if (cached) return cached;
    const unit = units.get(unitUid);
    if (!unit) {
      throw new Error(`Unit not found: ${unitUid}`);
    }
    const stripOptions = getMockEpubStripOptions();
    const blob = mockMediaBlobs.get(unitUid);
    let parsed: MockParsedManga;
    if (
      blob?.bytes &&
      (/\.(cbz|zip)$/i.test(blob.fileName) || blob.assetKind === "manga")
    ) {
      parsed = await parseMockMangaZipBytes(unitUid, blob.fileName, blob.bytes, stripOptions);
    } else if (unit.mediaAssetUri && /\.(cbz|zip|mokuro)(?:$|[?#])/i.test(unit.mediaAssetUri)) {
      parsed = buildSeededYotsubaManga(unitUid);
    } else {
      throw new Error(`Unit '${unitUid}' does not have a Manga archive bound`);
    }
    mockParsedMangaCache.set(unitUid, parsed);
    return parsed;
  };

  const buildMockAssetInfo = (unit: Unit): MediaAssetInfo => {
    const uri = unit.mediaAssetUri?.trim() || null;
    if (!uri) {
      return {
        unitUid: unit.uid,
        workUid: unit.workUid,
        sourceKind: "none",
        mediaAssetUri: null,
        mediaAssetSha256: unit.mediaAssetSha256,
        assetKind: null,
        mimeType: null,
        fileName: null,
        sizeBytes: null,
        exists: false,
      };
    }
    const blobEntry = mockMediaBlobs.get(unit.uid);
    const meta = inferMockAssetMeta(blobEntry?.fileName ?? uri);
    const fileName =
      blobEntry?.fileName ??
      uri.split("?")[0]?.split("#")[0]?.replace(/\\/g, "/").split("/").pop() ??
      null;
    const sourceKind: MediaAssetSourceKind = /^https?:\/\//i.test(uri)
      ? "remote_stream"
      : uri.startsWith("managed://")
        ? "managed"
        : "local_path";
    return {
      unitUid: unit.uid,
      workUid: unit.workUid,
      sourceKind,
      mediaAssetUri: uri,
      mediaAssetSha256: unit.mediaAssetSha256,
      assetKind: blobEntry?.assetKind ?? meta?.assetKind ?? null,
      mimeType:
        blobEntry?.mimeType ??
        meta?.mimeType ??
        (sourceKind === "remote_stream" ? "application/octet-stream" : null),
      fileName,
      sizeBytes:
        blobEntry?.sizeBytes ??
        (sourceKind === "managed" ? 2_450_000 : null),
      exists: true,
    };
  };

  const liveListeners = new Set<(snap: LiveStatsSnapshot) => void>();

  const computeEffectiveEndDate = (
    anchorDate: string,
    precision: SessionSummary["datePrecision"],
  ): string => {
    if (precision === "day") return anchorDate;
    const [yStr, mStr] = anchorDate.split("-");
    const y = Number.parseInt(yStr, 10) || 2026;
    const m = Number.parseInt(mStr, 10) || 1;
    if (precision === "year") {
      return `${String(y).padStart(4, "0")}-12-31`;
    }
    const lastDay = new Date(Date.UTC(y, m, 0)).getUTCDate();
    return `${String(y).padStart(4, "0")}-${String(m).padStart(2, "0")}-${String(lastDay).padStart(2, "0")}`;
  };

  const LIBRARY_PREFS_STORAGE_KEY = "kyaru.libraryPrefs.v1";
  const normalizeMockLibraryPrefs = (
    raw: Partial<LibraryUiPreferences> | null | undefined,
  ): LibraryUiPreferences => ({
    viewMode:
      raw?.viewMode === "poster" || raw?.viewMode === "list"
        ? raw.viewMode
        : "grid",
    gridZoom: Math.min(
      150,
      Math.max(75, Math.round(typeof raw?.gridZoom === "number" ? raw.gridZoom : 100)),
    ),
    includeArchived: Boolean(raw?.includeArchived),
    groupByCategory: Boolean(raw?.groupByCategory),
    sortConfig: raw?.sortConfig ?? null,
  });
  let libraryUiPrefs: LibraryUiPreferences = (() => {
    try {
      if (typeof localStorage !== "undefined") {
        const raw = localStorage.getItem(LIBRARY_PREFS_STORAGE_KEY);
        if (raw) {
          return normalizeMockLibraryPrefs(JSON.parse(raw) as Partial<LibraryUiPreferences>);
        }
      }
    } catch {
      // ignore storage errors
    }
    return normalizeMockLibraryPrefs(null);
  })();

  const buildWorkSummary = (w: Work): WorkSummary => {
    const wUnits = Array.from(units.values()).filter((u) => u.workUid === w.uid);
    const totalUnitChars = wUnits.reduce((acc, u) => acc + u.characterCount, 0);
    const completedUnitCount = wUnits.filter(
      (u) => u.trackingStatus === "Complete",
    ).length;

    let firstActivityDate: string | null = null;
    let lastActivityDate: string | null = null;
    let loggedSeconds = 0;
    let loggedCharacters = 0;
    let sessionCount = 0;
    for (const s of sessions) {
      if (s.workUid !== w.uid) continue;
      sessionCount += 1;
      loggedSeconds += s.activeReadingSeconds + s.lookupSeconds;
      loggedCharacters += s.charactersRead;
      if (firstActivityDate === null || s.anchorDate < firstActivityDate) {
        firstActivityDate = s.anchorDate;
      }
      const effEnd = computeEffectiveEndDate(s.anchorDate, s.datePrecision);
      if (lastActivityDate === null || effEnd > lastActivityDate) {
        lastActivityDate = effEnd;
      }
    }

    return {
      uid: w.uid,
      title: w.title,
      variant: w.variant,
      category: w.category,
      subcategory: w.subcategory,
      status: w.status,
      trackingStatus: w.trackingStatus,
      language: w.language,
      coverBlobSha256: w.coverBlobSha256,
      characterCountTarget: w.characterCountTarget,
      unitCountTarget: w.unitCountTarget,
      extraData: w.extraData,
      createdAt: w.createdAt,
      updatedAt: w.updatedAt,
      updatedByDeviceId: w.updatedByDeviceId,
      tagUids: [...(workTags.get(w.uid) ?? [])],
      unitCount: wUnits.length,
      completedUnitCount,
      totalUnitChars,
      firstActivityDate,
      lastActivityDate,
      loggedSeconds,
      loggedCharacters,
      sessionCount,
    };
  };

  const buildWorkDetail = (workUid: string): WorkDetail => {
    const work = works.get(workUid);
    if (!work) {
      throw new Error(`Work not found: ${workUid}`);
    }
    const tagList = (workTags.get(workUid) ?? [])
      .map((tUid) => tags.get(tUid))
      .filter((t): t is Tag => Boolean(t));
    const unitList = Array.from(units.values())
      .filter((u) => u.workUid === workUid)
      .sort((a, b) => a.sortIndex - b.sortIndex);
    return { work: { ...work }, tags: tagList, units: unitList };
  };

  const buildLiveStats = (): LiveStatsSnapshot => {
    const todaySessions = sessions.filter((s) => s.anchorDate === today);
    const active = todaySessions.find((s) => s.source === "live") ?? todaySessions[0] ?? null;
    const todayTotalImmersionSeconds = todaySessions.reduce(
      (acc, s) => acc + s.activeReadingSeconds + s.lookupSeconds,
      0,
    );
    const todayTotalCharacters = todaySessions.reduce((acc, s) => acc + s.charactersRead, 0);
    const todayCardsMined = todaySessions.reduce((acc, s) => acc + s.cardsMined, 0);
    const todayLookupsCount = todaySessions.reduce((acc, s) => acc + s.lookupsCount, 0);
    const liveCph =
      active && active.activeReadingSeconds > 0
        ? Math.round((active.charactersRead / active.activeReadingSeconds) * 3600)
        : 0;
    const livePph =
      active && active.activeReadingSeconds > 0 && active.pagesRead > 0
        ? Math.round((active.pagesRead / active.activeReadingSeconds) * 3600)
        : 0;

    return {
      logicalDate: today,
      activeSessionUid: active?.uid ?? null,
      activeWorkUid: active?.workUid ?? null,
      activeWorkTitle: active?.workTitle ?? null,
      activeUnitUid: active?.unitUid ?? null,
      activeUnitLabel: active?.unitLabel ?? null,
      activeCategory: active?.category ?? null,
      activeWorkCategory: active?.workCategory ?? null,
      activeSubcategory: active?.subcategory ?? null,
      activeReadingSeconds: active?.activeReadingSeconds ?? 0,
      lookupSeconds: active?.lookupSeconds ?? 0,
      mediaDurationSeconds: active?.mediaDurationSeconds ?? 0,
      charactersRead: active?.charactersRead ?? 0,
      pagesRead: active?.pagesRead ?? 0,
      lookupsCount: active?.lookupsCount ?? 0,
      cardsMined: active?.cardsMined ?? 0,
      liveCph,
      livePph,
      todayTotalImmersionSeconds,
      todayTotalCharacters,
      todayCardsMined,
      todayLookupsCount,
      updatedAtMs: Date.now(),
    };
  };

  const notifyLiveListeners = () => {
    const snap = buildLiveStats();
    for (const cb of liveListeners) {
      cb(snap);
    }
  };

  const computeTodaySummary = (filteredSessions: SessionSummary[]): TodaySummary => {
    const daySessions = filteredSessions.filter((s) => s.anchorDate === today);

    let watchingImmersionSeconds = 0;
    let watchingActiveSeconds = 0;
    let watchingMediaSeconds = 0;
    let watchingChars = 0;

    let listeningImmersionSeconds = 0;
    let listeningActiveSeconds = 0;
    let listeningMediaSeconds = 0;
    let listeningChars = 0;

    let readingImmersionSeconds = 0;
    let readingProseChars = 0;
    let readingProseActiveSeconds = 0;
    let readingMangaChars = 0;
    let readingMangaPages = 0;
    let readingMangaActiveSeconds = 0;

    let playingImmersionSeconds = 0;
    let playingVnChars = 0;
    let playingVnActiveSeconds = 0;
    let playingGameImmersionSeconds = 0;

    let activeReadingSeconds = 0;
    let lookupSeconds = 0;
    let totalCharacters = 0;
    let totalPages = 0;
    let lookupsCount = 0;
    let cardsMined = 0;

    for (const s of daySessions) {
      const imm = s.activeReadingSeconds + s.lookupSeconds;
      activeReadingSeconds += s.activeReadingSeconds;
      lookupSeconds += s.lookupSeconds;
      totalCharacters += s.charactersRead;
      totalPages += s.pagesRead;
      lookupsCount += s.lookupsCount;
      cardsMined += s.cardsMined;

      if (s.category === "Watching") {
        watchingImmersionSeconds += imm;
        watchingActiveSeconds += s.activeReadingSeconds;
        watchingMediaSeconds += s.mediaDurationSeconds;
        watchingChars += s.charactersRead;
      } else if (s.category === "Listening") {
        listeningImmersionSeconds += imm;
        listeningActiveSeconds += s.activeReadingSeconds;
        listeningMediaSeconds += s.mediaDurationSeconds;
        listeningChars += s.charactersRead;
      } else if (s.category === "Reading") {
        readingImmersionSeconds += imm;
        if (isMangaSubcategory(s.subcategory)) {
          readingMangaChars += s.charactersRead;
          readingMangaPages += s.pagesRead;
          readingMangaActiveSeconds += s.activeReadingSeconds;
        } else {
          readingProseChars += s.charactersRead;
          readingProseActiveSeconds += s.activeReadingSeconds;
        }
      } else if (s.category === "Playing") {
        playingImmersionSeconds += imm;
        if (s.subcategory.trim().toLowerCase().includes("visual novel")) {
          playingVnChars += s.charactersRead;
          playingVnActiveSeconds += s.activeReadingSeconds;
        } else {
          playingGameImmersionSeconds += imm;
        }
      }
    }

    return {
      logicalDate: today,
      watchingImmersionSeconds,
      watchingActiveSeconds,
      watchingMediaSeconds,
      watchingChars,
      watchingStudyRatio:
        watchingMediaSeconds > 0 ? watchingImmersionSeconds / watchingMediaSeconds : 0,
      listeningImmersionSeconds,
      listeningActiveSeconds,
      listeningMediaSeconds,
      listeningChars,
      listeningStudyRatio:
        listeningMediaSeconds > 0 ? listeningImmersionSeconds / listeningMediaSeconds : 0,
      readingImmersionSeconds,
      readingProseChars,
      readingProseActiveSeconds,
      readingProseCph:
        readingProseActiveSeconds > 0
          ? (readingProseChars / readingProseActiveSeconds) * 3600
          : 0,
      readingMangaChars,
      readingMangaPages,
      readingMangaActiveSeconds,
      readingMangaPph:
        readingMangaActiveSeconds > 0
          ? (readingMangaPages / readingMangaActiveSeconds) * 3600
          : 0,
      readingMangaCph:
        readingMangaActiveSeconds > 0
          ? (readingMangaChars / readingMangaActiveSeconds) * 3600
          : 0,
      playingImmersionSeconds,
      playingVnChars,
      playingVnActiveSeconds,
      playingVnCph:
        playingVnActiveSeconds > 0 ? (playingVnChars / playingVnActiveSeconds) * 3600 : 0,
      playingGameImmersionSeconds,
      activeReadingSeconds,
      lookupSeconds,
      totalImmersionSeconds: activeReadingSeconds + lookupSeconds,
      totalCharacters,
      totalPages,
      lookupsCount,
      cardsMined,
      sessionsCount: daySessions.length,
    };
  };

  const computeGoalsWithProgress = (): GoalWithProgress[] => {
    const todaySum = computeTodaySummary(sessions);
    const totalImmersionHours =
      sessions.reduce((acc, s) => acc + s.activeReadingSeconds + s.lookupSeconds, 0) / 3600;
    const totalChars = sessions.reduce((acc, s) => acc + s.charactersRead, 0);
    const totalCards = sessions.reduce((acc, s) => acc + s.cardsMined, 0);
    const worksDone = Array.from(works.values()).filter(
      (w) => w.trackingStatus === "Complete",
    ).length;
    const unitsDone = Array.from(units.values()).filter(
      (u) => u.trackingStatus === "Complete",
    ).length;

    return Array.from(goals.entries()).map(([uid, g]) => {
      let achievedTotal = 0;
      let achievedToday = 0;
      switch (g.metricType) {
        case "immersion_hours":
          achievedTotal = Number(totalImmersionHours.toFixed(2));
          achievedToday = Number((todaySum.totalImmersionSeconds / 3600).toFixed(2));
          break;
        case "characters":
          achievedTotal = totalChars;
          achievedToday = todaySum.totalCharacters;
          break;
        case "cards_mined":
          achievedTotal = totalCards;
          achievedToday = todaySum.cardsMined;
          break;
        case "works_completed":
          achievedTotal = worksDone;
          break;
        case "units_completed":
          achievedTotal = unitsDone;
          break;
        case "custom":
          achievedTotal = Math.round(g.targetValue * 0.45);
          break;
      }

      const remaining = Math.max(0, g.targetValue - achievedTotal);
      const percentComplete =
        g.targetValue > 0 ? Math.min(100, (achievedTotal / g.targetValue) * 100) : 100;
      const pace30dPerDay = Number(Math.max(0.1, achievedTotal / 30).toFixed(2));
      const daysLeft = pace30dPerDay > 0 ? Math.ceil(remaining / pace30dPerDay) : 0;
      const projectedCompletionDate =
        remaining === 0 ? today : shiftIsoDate(today, daysLeft);

      return {
        uid,
        ...g,
        achievedTotal,
        achievedToday,
        remaining,
        percentComplete,
        requiredToday: Number(Math.max(0, remaining / 30).toFixed(2)),
        pace30dPerDay,
        projectedCompletionDate,
        daysAheadOrBehind: 3,
        updatedAt: nowMs,
      };
    });
  };

  const kanjiSeed: KanjiGridCell[] = [
    { character: "本", frequency: 142, zipfIntensity: 0.96, ankiMaturity: "mature", linkedWordsCount: 14, jlptLevel: 5, joyoGrade: 1, globalRank: 10 },
    { character: "語", frequency: 118, zipfIntensity: 0.92, ankiMaturity: "mature", linkedWordsCount: 11, jlptLevel: 5, joyoGrade: 2, globalRank: 301 },
    { character: "魔", frequency: 95, zipfIntensity: 0.87, ankiMaturity: "mature", linkedWordsCount: 9, jlptLevel: 2, joyoGrade: 8, globalRank: 1420 },
    { character: "法", frequency: 88, zipfIntensity: 0.85, ankiMaturity: "mature", linkedWordsCount: 10, jlptLevel: 3, joyoGrade: 4, globalRank: 83 },
    { character: "読", frequency: 84, zipfIntensity: 0.83, ankiMaturity: "mature", linkedWordsCount: 8, jlptLevel: 5, joyoGrade: 2, globalRank: 618 },
    { character: "時", frequency: 79, zipfIntensity: 0.81, ankiMaturity: "mature", linkedWordsCount: 12, jlptLevel: 5, joyoGrade: 2, globalRank: 16 },
    { character: "界", frequency: 71, zipfIntensity: 0.78, ankiMaturity: "mature", linkedWordsCount: 7, jlptLevel: 4, joyoGrade: 3, globalRank: 158 },
    { character: "言", frequency: 68, zipfIntensity: 0.76, ankiMaturity: "mature", linkedWordsCount: 13, jlptLevel: 5, joyoGrade: 2, globalRank: 83 },
    { character: "思", frequency: 63, zipfIntensity: 0.74, ankiMaturity: "learning", linkedWordsCount: 9, jlptLevel: 4, joyoGrade: 2, globalRank: 132 },
    { character: "見", frequency: 60, zipfIntensity: 0.72, ankiMaturity: "mature", linkedWordsCount: 15, jlptLevel: 5, joyoGrade: 1, globalRank: 22 },
    { character: "書", frequency: 54, zipfIntensity: 0.69, ankiMaturity: "mature", linkedWordsCount: 10, jlptLevel: 5, joyoGrade: 2, globalRank: 168 },
    { character: "知", frequency: 49, zipfIntensity: 0.66, ankiMaturity: "learning", linkedWordsCount: 8, jlptLevel: 4, joyoGrade: 2, globalRank: 205 },
    { character: "想", frequency: 44, zipfIntensity: 0.63, ankiMaturity: "learning", linkedWordsCount: 6, jlptLevel: 3, joyoGrade: 3, globalRank: 277 },
    { character: "旅", frequency: 41, zipfIntensity: 0.61, ankiMaturity: "mature", linkedWordsCount: 5, jlptLevel: 4, joyoGrade: 3, globalRank: 544 },
    { character: "命", frequency: 37, zipfIntensity: 0.58, ankiMaturity: "learning", linkedWordsCount: 7, jlptLevel: 3, joyoGrade: 3, globalRank: 244 },
    { character: "貴", frequency: 34, zipfIntensity: 0.55, ankiMaturity: "learning", linkedWordsCount: 4, jlptLevel: 2, joyoGrade: 6, globalRank: 912 },
    { character: "族", frequency: 32, zipfIntensity: 0.53, ankiMaturity: "mature", linkedWordsCount: 5, jlptLevel: 4, joyoGrade: 3, globalRank: 465 },
    { character: "兵", frequency: 28, zipfIntensity: 0.49, ankiMaturity: "none", linkedWordsCount: 4, jlptLevel: 2, joyoGrade: 4, globalRank: 780 },
    { character: "士", frequency: 26, zipfIntensity: 0.47, ankiMaturity: "none", linkedWordsCount: 5, jlptLevel: 2, joyoGrade: 4, globalRank: 526 },
    { character: "紙", frequency: 23, zipfIntensity: 0.44, ankiMaturity: "mature", linkedWordsCount: 4, jlptLevel: 4, joyoGrade: 2, globalRank: 560 },
    { character: "羊", frequency: 19, zipfIntensity: 0.40, ankiMaturity: "none", linkedWordsCount: 2, jlptLevel: 2, joyoGrade: 3, globalRank: 1640 },
    { character: "皮", frequency: 17, zipfIntensity: 0.37, ankiMaturity: "learning", linkedWordsCount: 3, jlptLevel: 3, joyoGrade: 3, globalRank: 1205 },
    { character: "契", frequency: 14, zipfIntensity: 0.33, ankiMaturity: "none", linkedWordsCount: 2, jlptLevel: 1, joyoGrade: 8 },
    { character: "約", frequency: 13, zipfIntensity: 0.31, ankiMaturity: "mature", linkedWordsCount: 4, jlptLevel: 3, joyoGrade: 4 },
    { character: "呪", frequency: 11, zipfIntensity: 0.28, ankiMaturity: "none", linkedWordsCount: 2, jlptLevel: 1, joyoGrade: 8 },
    { character: "葬", frequency: 9, zipfIntensity: 0.24, ankiMaturity: "learning", linkedWordsCount: 2, jlptLevel: 1, joyoGrade: 8 },
    { character: "瞑", frequency: 6, zipfIntensity: 0.18, ankiMaturity: "none", linkedWordsCount: 1, jlptLevel: null, joyoGrade: null },
    { character: "儚", frequency: 4, zipfIntensity: 0.14, ankiMaturity: "none", linkedWordsCount: 1, jlptLevel: null, joyoGrade: null },
  ];

  const classifyBucket = (
    tokenized: boolean,
    unknownCount: number,
  ): SentenceReadabilityBucket => {
    if (!tokenized) return "untokenized";
    if (unknownCount <= 0) return "i0";
    if (unknownCount === 1) return "i1";
    if (unknownCount <= 3) return "i2_3";
    return "i4_plus";
  };

  const seenExternalReadingKeys = new Set<string>();
  let mockSentences: SentenceRecord[] = [
    {
      uid: "sent-bk-1",
      sessionUid: "sess-today-bk",
      workUid: "work-bookworm",
      workTitle: "本好きの下剋上",
      unitUid: "unit-bk-1",
      unitLabel: "#1",
      timestampMs: nowMs - 3_900_000,
      logicalDate: today,
      rawText: "本を読むためには、まず紙を手に入れなければならない。",
      cleanedCharCount: 23,
      source: "live",
      tokenized: true,
      uniqueWordCount: 7,
      knownWordCount: 7,
      unknownWordCount: 0,
      readabilityBucket: "i0",
      isMined: false,
      ankiNoteIds: [],
      unknownWords: [],
    },
    {
      uid: "sent-bk-2",
      sessionUid: "sess-today-bk",
      workUid: "work-bookworm",
      workTitle: "本好きの下剋上",
      unitUid: "unit-bk-1",
      unitLabel: "#1",
      timestampMs: nowMs - 3_860_000,
      logicalDate: today,
      rawText: "羊皮紙はとても高価なので、粘土板で代用することにした。",
      cleanedCharCount: 24,
      source: "live",
      tokenized: true,
      uniqueWordCount: 7,
      knownWordCount: 6,
      unknownWordCount: 1,
      readabilityBucket: "i1",
      isMined: true,
      ankiNoteIds: [1734011200001],
      unknownWords: [
        { headword: "羊皮紙", reading: "ようひし", pos: "名詞", lookupCount: 8, occurrenceCount: 27 },
      ],
    },
    {
      uid: "sent-bk-3",
      sessionUid: "sess-today-bk",
      workUid: "work-bookworm",
      workTitle: "本好きの下剋上",
      unitUid: "unit-bk-1",
      unitLabel: "#1",
      timestampMs: nowMs - 3_820_000,
      logicalDate: today,
      rawText: "身食いの熱は体内の魔力が暴走することで引き起こされる。",
      cleanedCharCount: 25,
      source: "live",
      tokenized: true,
      uniqueWordCount: 8,
      knownWordCount: 7,
      unknownWordCount: 1,
      readabilityBucket: "i1",
      isMined: false,
      ankiNoteIds: [],
      unknownWords: [
        { headword: "魔力", reading: "まりょく", pos: "名詞", lookupCount: 5, occurrenceCount: 64 },
      ],
    },
    {
      uid: "sent-bk-4",
      sessionUid: "sess-today-bk",
      workUid: "work-bookworm",
      workTitle: "本好きの下剋上",
      unitUid: "unit-bk-1",
      unitLabel: "#1",
      timestampMs: nowMs - 3_780_000,
      logicalDate: today,
      rawText: "貴族街の図書館には数えきれないほどの蔵書が並んでいるらしい。",
      cleanedCharCount: 28,
      source: "live",
      tokenized: true,
      uniqueWordCount: 9,
      knownWordCount: 7,
      unknownWordCount: 2,
      readabilityBucket: "i2_3",
      isMined: false,
      ankiNoteIds: [],
      unknownWords: [
        { headword: "貴族街", reading: "きぞくがい", pos: "名詞", lookupCount: 2, occurrenceCount: 8 },
        { headword: "蔵書", reading: "ぞうしょ", pos: "名詞", lookupCount: 2, occurrenceCount: 5 },
      ],
    },
    {
      uid: "sent-bk-5",
      sessionUid: "sess-today-bk",
      workUid: "work-bookworm",
      workTitle: "本好きの下剋上",
      unitUid: "unit-bk-1",
      unitLabel: "#1",
      timestampMs: nowMs - 3_740_000,
      logicalDate: today,
      rawText: "主従の契りを交わした者は裏切ることを許されない。",
      cleanedCharCount: 22,
      source: "live",
      tokenized: true,
      uniqueWordCount: 7,
      knownWordCount: 6,
      unknownWordCount: 1,
      readabilityBucket: "i1",
      isMined: true,
      ankiNoteIds: [1734011200008],
      unknownWords: [
        { headword: "契り", reading: "ちぎり", pos: "名詞", lookupCount: 6, occurrenceCount: 11 },
      ],
    },
    {
      uid: "sent-fr-1",
      sessionUid: "sess-today-fr",
      workUid: "work-frieren",
      workTitle: "葬送のフリーレン",
      unitUid: "unit-fr-1",
      unitLabel: "#1",
      timestampMs: nowMs - 1_900_000,
      logicalDate: today,
      rawText: "たった十年の冒険だったのに、どうしてこんなに覚えているんだろう。",
      cleanedCharCount: 29,
      source: "live",
      tokenized: true,
      uniqueWordCount: 8,
      knownWordCount: 8,
      unknownWordCount: 0,
      readabilityBucket: "i0",
      isMined: false,
      ankiNoteIds: [],
      unknownWords: [],
    },
    {
      uid: "sent-fr-2",
      sessionUid: "sess-today-fr",
      workUid: "work-frieren",
      workTitle: "葬送のフリーレン",
      unitUid: "unit-fr-1",
      unitLabel: "#1",
      timestampMs: nowMs - 1_860_000,
      logicalDate: today,
      rawText: "魔族からは「葬送のフリーレン」と呼ばれ恐れられている。",
      cleanedCharCount: 23,
      source: "live",
      tokenized: true,
      uniqueWordCount: 7,
      knownWordCount: 6,
      unknownWordCount: 1,
      readabilityBucket: "i1",
      isMined: true,
      ankiNoteIds: [1734014800012],
      unknownWords: [
        { headword: "葬送", reading: "そうそう", pos: "名詞", lookupCount: 3, occurrenceCount: 15 },
      ],
    },
    {
      uid: "sent-fr-3",
      sessionUid: "sess-today-fr",
      workUid: "work-frieren",
      workTitle: "葬送のフリーレン",
      unitUid: "unit-fr-1",
      unitLabel: "#1",
      timestampMs: nowMs - 1_820_000,
      logicalDate: today,
      rawText: "人間を知るための旅が、ここから静かに始まる。",
      cleanedCharCount: 20,
      source: "live",
      tokenized: true,
      uniqueWordCount: 7,
      knownWordCount: 7,
      unknownWordCount: 0,
      readabilityBucket: "i0",
      isMined: false,
      ankiNoteIds: [],
      unknownWords: [],
    },
    {
      uid: "sent-sg-1",
      sessionUid: "sess-h-sg-5",
      workUid: "work-steinsgate",
      workTitle: "STEINS;GATE",
      unitUid: "unit-sg-1",
      unitLabel: "#Ch.1",
      timestampMs: nowMs - 86_400_000 * 2 - 40_000,
      logicalDate: shiftIsoDate(today, -2),
      rawText: "過去を改変すれば、未来の因果律が書き換わる。",
      cleanedCharCount: 20,
      source: "gsm_import",
      tokenized: true,
      uniqueWordCount: 7,
      knownWordCount: 5,
      unknownWordCount: 2,
      readabilityBucket: "i2_3",
      isMined: false,
      ankiNoteIds: [],
      unknownWords: [
        { headword: "改変", reading: "かいへん", pos: "名詞", lookupCount: 2, occurrenceCount: 9 },
        { headword: "因果律", reading: "いんがりつ", pos: "名詞", lookupCount: 3, occurrenceCount: 6 },
      ],
    },
    {
      uid: "sent-sg-2",
      sessionUid: "sess-h-sg-5",
      workUid: "work-steinsgate",
      workTitle: "STEINS;GATE",
      unitUid: "unit-sg-1",
      unitLabel: "#Ch.1",
      timestampMs: nowMs - 86_400_000 * 2 - 20_000,
      logicalDate: shiftIsoDate(today, -2),
      rawText: "ダイバージェンスメーターの数値が示す世界線の変動。",
      cleanedCharCount: 24,
      source: "gsm_import",
      tokenized: true,
      uniqueWordCount: 6,
      knownWordCount: 5,
      unknownWordCount: 1,
      readabilityBucket: "i1",
      isMined: true,
      ankiNoteIds: [1733920000441],
      unknownWords: [
        { headword: "世界線", reading: "せかいせん", pos: "名詞", lookupCount: 4, occurrenceCount: 39 },
      ],
    },
    {
      uid: "sent-sg-2-dup",
      sessionUid: "sess-h-sg-5",
      workUid: "work-steinsgate",
      workTitle: "STEINS;GATE",
      unitUid: "unit-sg-1",
      unitLabel: "#Ch.1",
      timestampMs: nowMs - 86_400_000 * 2 - 15_000,
      logicalDate: shiftIsoDate(today, -2),
      rawText: "ダイバージェンスメーターの数値が示す世界線の変動。",
      cleanedCharCount: 24,
      source: "gsm_import",
      tokenized: true,
      uniqueWordCount: 6,
      knownWordCount: 5,
      unknownWordCount: 1,
      readabilityBucket: "i1",
      isMined: false,
      ankiNoteIds: [],
      unknownWords: [
        { headword: "世界線", reading: "せかいせん", pos: "名詞", lookupCount: 4, occurrenceCount: 39 },
      ],
    },
    {
      uid: "sent-sg-3",
      sessionUid: "sess-h-sg-5",
      workUid: "work-steinsgate",
      workTitle: "STEINS;GATE",
      unitUid: "unit-sg-1",
      unitLabel: "#Ch.1",
      timestampMs: nowMs - 86_400_000 * 2 - 10_000,
      logicalDate: shiftIsoDate(today, -2),
      rawText: "……！？",
      cleanedCharCount: 0,
      source: "gsm_import",
      tokenized: true,
      uniqueWordCount: 0,
      knownWordCount: 0,
      unknownWordCount: 0,
      readabilityBucket: "i0",
      isMined: false,
      ankiNoteIds: [],
      unknownWords: [],
    },
    {
      uid: "sent-sg-4",
      sessionUid: "sess-h-sg-5",
      workUid: "work-steinsgate",
      workTitle: "STEINS;GATE",
      unitUid: "unit-sg-1",
      unitLabel: "#Ch.1",
      timestampMs: nowMs - 86_400_000 * 2,
      logicalDate: shiftIsoDate(today, -2),
      rawText: "量子力学的な観測問題と並行世界の収束点が交錯する瞬間を目撃した。",
      cleanedCharCount: 31,
      source: "gsm_import",
      tokenized: true,
      uniqueWordCount: 10,
      knownWordCount: 5,
      unknownWordCount: 5,
      readabilityBucket: "i4_plus",
      isMined: false,
      ankiNoteIds: [],
      unknownWords: [
        { headword: "量子力学", reading: "りょうしりきがく", pos: "名詞", lookupCount: 2, occurrenceCount: 4 },
        { headword: "並行世界", reading: "へいこうせかい", pos: "名詞", lookupCount: 2, occurrenceCount: 7 },
        { headword: "収束点", reading: "しゅうそくてん", pos: "名詞", lookupCount: 1, occurrenceCount: 3 },
        { headword: "交錯", reading: "こうさく", pos: "名詞", lookupCount: 1, occurrenceCount: 2 },
        { headword: "目撃", reading: "もくげき", pos: "名詞", lookupCount: 1, occurrenceCount: 5 },
      ],
    },
    {
      uid: "sent-yt-1",
      sessionUid: "sess-h-yt-3",
      workUid: "work-yotsuba",
      workTitle: "よつばと!",
      unitUid: "unit-yt-1",
      unitLabel: "#1",
      timestampMs: nowMs - 86_400_000 * 3 - 30_000,
      logicalDate: shiftIsoDate(today, -3),
      rawText: "きょうはいつでもたのしい日だ！",
      cleanedCharCount: 14,
      source: "live",
      tokenized: true,
      uniqueWordCount: 5,
      knownWordCount: 5,
      unknownWordCount: 0,
      readabilityBucket: "i0",
      isMined: false,
      ankiNoteIds: [],
      unknownWords: [],
    },
    {
      uid: "sent-yt-2",
      sessionUid: "sess-h-yt-3",
      workUid: "work-yotsuba",
      workTitle: "よつばと!",
      unitUid: "unit-yt-1",
      unitLabel: "#1",
      timestampMs: nowMs - 86_400_000 * 3,
      logicalDate: shiftIsoDate(today, -3),
      rawText: "とーちゃん、ぶらんこに乗ろうよ！",
      cleanedCharCount: 14,
      source: "live",
      tokenized: true,
      uniqueWordCount: 4,
      knownWordCount: 4,
      unknownWordCount: 0,
      readabilityBucket: "i0",
      isMined: false,
      ankiNoteIds: [],
      unknownWords: [],
    },
  ];

  const splitSearchTerms = (q: string): string[] =>
    q
      .split(/[\s\u3000]+/)
      .map((s) => s.trim())
      .filter(Boolean);

  const inferSearchMode = (
    q: string,
  ): "browse" | "fts5_trigram" | "kanji_index" | "substring_word" | "hybrid" => {
    const terms = splitSearchTerms(q);
    if (terms.length === 0) return "browse";
    let usedFts5 = false;
    let usedKanji = false;
    let usedSub = false;
    for (const t of terms) {
      const len = Array.from(t).length;
      if (len >= 3) usedFts5 = true;
      else if (len === 1 && /[\u4e00-\u9fff]/.test(t)) usedKanji = true;
      else usedSub = true;
    }
    if (usedFts5 && !usedKanji && !usedSub) return "fts5_trigram";
    if (!usedFts5 && usedKanji && !usedSub) return "kanji_index";
    if (!usedFts5 && !usedKanji && usedSub) return "substring_word";
    return "hybrid";
  };

  const enrichSentenceWorkMeta = (s: SentenceRecord): SentenceRecord => {
    const w = works.get(s.workUid);
    return {
      ...s,
      workCategory: s.workCategory ?? w?.category,
      workSubcategory: s.workSubcategory ?? w?.subcategory,
    };
  };

  const filterMockSentences = (req?: SentenceSearchRequest): SentenceRecord[] => {
    const terms = splitSearchTerms(req?.query?.trim() ?? "");
    const kch = req?.kanjiChar?.trim() ?? "";
    const wh = req?.wordHeadword?.trim() ?? "";
    const fam = req?.familiarityMinOccurrences ?? 0;
    const cat = req?.category && req.category !== "all" ? req.category : null;
    const sub = req?.subcategory && req.subcategory !== "all" ? req.subcategory.trim().toLowerCase() : null;
    const src = req?.source && req.source !== "all" ? req.source : null;

    return mockSentences
      .map(enrichSentenceWorkMeta)
      .map((s) => {
        if (fam > 0 && s.tokenized) {
          const remainingUnknown = s.unknownWords.filter(
            (w) => !(w.occurrenceCount >= fam && w.lookupCount === 0),
          );
          const unk = remainingUnknown.length;
          return {
            ...s,
            unknownWordCount: unk,
            knownWordCount: Math.max(0, s.uniqueWordCount - unk),
            readabilityBucket: classifyBucket(true, unk),
            unknownWords: remainingUnknown,
          };
        }
        return s;
      })
      .filter((s) => {
        if (cat && s.workCategory !== cat) return false;
        if (sub && (s.workSubcategory ?? "").toLowerCase() !== sub) return false;
        if (req?.workUid && s.workUid !== req.workUid) return false;
        if (req?.unitUid && s.unitUid !== req.unitUid) return false;
        if (src && s.source !== src) return false;
        if (req?.dateFrom && s.logicalDate < req.dateFrom) return false;
        if (req?.dateTo && s.logicalDate > req.dateTo) return false;
        if (req?.minedFilter === "mined" && !s.isMined) return false;
        if (req?.minedFilter === "unmined" && s.isMined) return false;
        if (
          req?.readabilityBucket &&
          req.readabilityBucket !== "all" &&
          s.readabilityBucket !== req.readabilityBucket
        ) {
          return false;
        }
        for (const term of terms) {
          const hitText = s.rawText.includes(term);
          const hitWord = s.unknownWords.some(
            (w) => w.headword.includes(term) || w.reading.includes(term),
          );
          if (!hitText && !hitWord) return false;
        }
        if (kch && !s.rawText.includes(kch)) return false;
        if (wh && !s.rawText.includes(wh) && !s.unknownWords.some((w) => w.headword === wh)) {
          return false;
        }
        return true;
      });
  };

  // --- Mock BitTorrent state (desktop-only feature simulated for UI testing) ---
  const mockTorrentJobs = new Map<string, import("./types").TorrentJobSnapshot>();
  const mockTorrentInspected = new Map<string, import("./types").TorrentInspectResult>();
  const mockTorrentListeners = new Set<
    (jobs: import("./types").TorrentJobSnapshot[]) => void
  >();
  let mockTorrentTimer: ReturnType<typeof setInterval> | null = null;
  let mockTorrentSettings: import("./types").TorrentSettings = {
    downloadDir: null,
    downloadLimitKbps: 0,
    maxPeers: 128,
    listenPort: 4240,
    dhtEnabled: true,
  };
  const mockTorrentSnapshot = () =>
    [...mockTorrentJobs.values()]
      .sort((a, b) => b.addedAt - a.addedAt)
      .map((j) => ({ ...j, files: j.files.map((f) => ({ ...f })) }));
  const emitMockTorrents = () => {
    const snap = mockTorrentSnapshot();
    for (const cb of mockTorrentListeners) cb(snap);
  };
  const tickMockTorrents = () => {
    let active = false;
    for (const job of mockTorrentJobs.values()) {
      if (job.state !== "downloading") continue;
      active = true;
      const speed = 6 * 1024 * 1024;
      let remainingBudget = speed;
      for (const f of job.files) {
        if (f.complete || remainingBudget <= 0) continue;
        const take = Math.min(f.size - f.downloaded, remainingBudget);
        f.downloaded += take;
        remainingBudget -= take;
        f.complete = f.downloaded >= f.size;
      }
      job.downloadedBytes = job.files.reduce((n, f) => n + f.downloaded, 0);
      job.progress = job.totalBytes > 0 ? job.downloadedBytes / job.totalBytes : 1;
      job.downloadSpeedBps = speed;
      job.etaSeconds = Math.ceil((job.totalBytes - job.downloadedBytes) / speed);
      if (job.downloadedBytes >= job.totalBytes) {
        job.state = "completed";
        job.progress = 1;
        job.downloadSpeedBps = 0;
        job.etaSeconds = null;
        job.completedAt = Date.now();
      }
    }
    if (!active && mockTorrentTimer) {
      clearInterval(mockTorrentTimer);
      mockTorrentTimer = null;
    }
    emitMockTorrents();
  };
  const ensureMockTorrentTimer = () => {
    if (!mockTorrentTimer) mockTorrentTimer = setInterval(tickMockTorrents, 1000);
  };
  const mockTorrentFilesFor = (
    infoHash: string,
    name: string,
  ): import("./types").TorrentInspectFile[] => {
    const files: import("./types").TorrentInspectFile[] = [];
    const show = name.replace(/\[[^\]]*\]/g, "").trim() || "Show";
    for (let ep = 1; ep <= 4; ep++) {
      const epLabel = String(ep).padStart(2, "0");
      const videoIndex = files.length;
      files.push({
        index: videoIndex,
        path: `${name}/${show} - ${epLabel} (1080p).mkv`,
        size: 380 * 1024 * 1024 + ep * 7 * 1024 * 1024,
        kind: "video",
        episode: ep,
        pairedSubtitleIndex: ep <= 3 ? videoIndex + 1 : null,
      });
      if (ep <= 3) {
        files.push({
          index: files.length,
          path: `${name}/${show} - ${epLabel} (1080p).ja.srt`,
          size: 42 * 1024,
          kind: "subtitle",
          episode: ep,
          pairedSubtitleIndex: null,
        });
      }
    }
    files.push({
      index: files.length,
      path: `${name}/NCOP.txt`,
      size: 1024,
      kind: "other",
      episode: null,
      pairedSubtitleIndex: null,
    });
    void infoHash;
    return files;
  };

  return {
    async getLibrarySnapshot(req?: LibrarySnapshotRequest): Promise<LibrarySnapshot> {
      const includeArchived = req?.includeArchived ?? false;
      const list = Array.from(works.values())
        .filter((w) => includeArchived || w.status !== "Archived")
        .sort((a, b) => a.title.localeCompare(b.title) || a.variant.localeCompare(b.variant))
        .map(buildWorkSummary);
      return {
        works: list,
        tags: Array.from(tags.values()).sort((a, b) => a.name.localeCompare(b.name)),
      };
    },

    async getLibraryPreferences(): Promise<LibraryUiPreferences> {
      return { ...libraryUiPrefs };
    },

    async saveLibraryPreferences(
      prefs: LibraryUiPreferences,
    ): Promise<LibraryUiPreferences> {
      libraryUiPrefs = normalizeMockLibraryPrefs(prefs);
      try {
        if (typeof localStorage !== "undefined") {
          localStorage.setItem(
            LIBRARY_PREFS_STORAGE_KEY,
            JSON.stringify(libraryUiPrefs),
          );
        }
      } catch {
        // ignore storage errors
      }
      return { ...libraryUiPrefs };
    },

    async getWorkDetail(workUid: string): Promise<WorkDetail> {
      return buildWorkDetail(workUid);
    },

    async createWork(input: CreateWorkInput): Promise<WorkDetail> {
      const uid = nextUid("work");
      const ts = Date.now();
      const work: Work = {
        uid,
        title: input.title.trim(),
        variant: input.variant.trim(),
        category: input.category,
        subcategory: input.subcategory.trim() || "Unknown",
        status: input.status,
        trackingStatus: input.trackingStatus,
        language: input.language.trim() || "Japanese",
        description: input.description,
        coverBlobSha256: input.coverBlobSha256 ?? null,
        characterCountTarget: input.characterCountTarget,
        unitCountTarget: input.unitCountTarget,
        extraData: { ...input.extraData },
        createdAt: ts,
        updatedAt: ts,
        updatedByDeviceId: "mock-device",
      };
      works.set(uid, work);
      workTags.set(uid, [...input.tagUids]);
      return buildWorkDetail(uid);
    },

    async updateWork(input: UpdateWorkInput): Promise<WorkDetail> {
      const existing = works.get(input.uid);
      if (!existing) {
        throw new Error(`Work not found: ${input.uid}`);
      }
      const updated: Work = {
        ...existing,
        title: input.title.trim(),
        variant: input.variant.trim(),
        category: input.category,
        subcategory: input.subcategory.trim() || "Unknown",
        status: input.status,
        trackingStatus: input.trackingStatus,
        language: input.language.trim() || "Japanese",
        description: input.description,
        coverBlobSha256:
          input.coverBlobSha256 !== undefined
            ? input.coverBlobSha256
            : existing.coverBlobSha256,
        characterCountTarget: input.characterCountTarget,
        unitCountTarget: input.unitCountTarget,
        extraData: { ...input.extraData },
        updatedAt: Date.now(),
      };
      works.set(input.uid, updated);
      if (input.tagUids) {
        workTags.set(input.uid, [...input.tagUids]);
      }
      return buildWorkDetail(input.uid);
    },

    async applyMetadataImport(input: ApplyMetadataImportInput): Promise<WorkDetail> {
      const ts = Date.now();
      let uid = input.workUid ?? null;
      if (!uid || !works.has(uid)) {
        uid = nextUid("work");
        works.set(uid, {
          uid,
          title: input.title?.trim() || "Imported Work",
          variant: input.variant?.trim() || "",
          category: input.category ?? "Reading",
          subcategory: input.subcategory?.trim() || "Novel",
          status: "Active",
          trackingStatus: "Ongoing",
          language: input.language?.trim() || "Japanese",
          description: input.description ?? "",
          coverBlobSha256: input.coverBlobSha256 ?? null,
          characterCountTarget: input.characterCountTarget ?? 0,
          unitCountTarget: input.unitCountTarget ?? input.scaffoldUnits.length,
          extraData: { ...input.extraDataPatch },
          createdAt: ts,
          updatedAt: ts,
          updatedByDeviceId: "mock-device",
        });
        workTags.set(uid, []);
      } else {
        const cur = works.get(uid)!;
        works.set(uid, {
          ...cur,
          title: input.title?.trim() || cur.title,
          variant: input.variant !== undefined ? input.variant.trim() : cur.variant,
          category: input.category ?? cur.category,
          subcategory: input.subcategory?.trim() || cur.subcategory,
          language: input.language?.trim() || cur.language,
          description: input.description ?? cur.description,
          coverBlobSha256:
            input.coverBlobSha256 !== undefined
              ? input.coverBlobSha256
              : cur.coverBlobSha256,
          characterCountTarget:
            input.characterCountTarget ?? cur.characterCountTarget,
          unitCountTarget: input.unitCountTarget ?? cur.unitCountTarget,
          extraData: { ...cur.extraData, ...input.extraDataPatch },
          updatedAt: ts,
        });
      }

      const assignedTags = new Set(workTags.get(uid) ?? []);
      for (const t of input.addTags) {
        const found = Array.from(tags.values()).find(
          (x) => x.namespace === t.namespace && x.name.toLowerCase() === t.name.toLowerCase(),
        );
        if (found) {
          assignedTags.add(found.uid);
        } else {
          const newTagUid = nextUid("tag");
          tags.set(newTagUid, {
            uid: newTagUid,
            namespace: t.namespace,
            name: t.name,
            color: t.color || "#6366f1",
            updatedAt: ts,
            updatedByDeviceId: "mock-device",
          });
          assignedTags.add(newTagUid);
        }
      }
      workTags.set(uid, Array.from(assignedTags));

      for (const u of input.scaffoldUnits) {
        const uUid = nextUid("unit");
        units.set(uUid, {
          uid: uUid,
          workUid: uid,
          unitKind: u.unitKind,
          sortIndex: u.sortIndex,
          numberLabel: u.numberLabel,
          title: u.title,
          characterCount: u.characterCount,
          pageCount: u.pageCount,
          durationSeconds: u.durationSeconds,
          coverBlobSha256: u.coverBlobSha256 ?? null,
          trackingStatus: "Not Started",
          mediaAssetUri: null,
          mediaAssetSha256: null,
          readerProgressJson: "{}",
          createdAt: ts,
          updatedAt: ts,
          updatedByDeviceId: "mock-device",
        });
      }
      return buildWorkDetail(uid);
    },

    async deleteWork(workUid: string): Promise<void> {
      works.delete(workUid);
      workTags.delete(workUid);
      for (const [uUid, u] of units.entries()) {
        if (u.workUid === workUid) units.delete(uUid);
      }
    },

    async mergeWorks(input: MergeWorksInput): Promise<MergeWorksResult> {
      const { sourceWorkUid, targetWorkUid } = input;
      if (!sourceWorkUid || !targetWorkUid) {
        throw new Error("Both sourceWorkUid and targetWorkUid are required.");
      }
      if (sourceWorkUid === targetWorkUid) {
        throw new Error("Cannot merge a work into itself.");
      }
      const source = works.get(sourceWorkUid);
      const target = works.get(targetWorkUid);
      if (!source) {
        throw new Error(`Source work not found: ${sourceWorkUid}`);
      }
      if (!target) {
        throw new Error(`Target work not found: ${targetWorkUid}`);
      }

      const ts = Date.now();
      const mergedExtraData: Record<string, string> = { ...target.extraData };
      const existingLowerKeys = new Set(
        Object.keys(mergedExtraData).map((k) => k.trim().toLowerCase()),
      );
      for (const [k, v] of Object.entries(source.extraData)) {
        const lower = k.trim().toLowerCase();
        if (!existingLowerKeys.has(lower)) {
          mergedExtraData[k] = v;
          existingLowerKeys.add(lower);
        }
      }

      const targetSubTrimmed = target.subcategory.trim();
      const updatedTarget: Work = {
        ...target,
        subcategory:
          (!targetSubTrimmed || targetSubTrimmed.toLowerCase() === "unknown") &&
          source.subcategory.trim()
            ? source.subcategory
            : target.subcategory,
        language: target.language.trim() ? target.language : source.language,
        description: target.description.trim()
          ? target.description
          : source.description,
        coverBlobSha256: target.coverBlobSha256 ?? source.coverBlobSha256,
        characterCountTarget:
          target.characterCountTarget > 0
            ? target.characterCountTarget
            : source.characterCountTarget,
        unitCountTarget:
          target.unitCountTarget > 0
            ? target.unitCountTarget
            : source.unitCountTarget,
        extraData: mergedExtraData,
        updatedAt: ts,
      };
      works.set(targetWorkUid, updatedTarget);

      // Merge tags (union)
      const targetTagSet = new Set(workTags.get(targetWorkUid) ?? []);
      const sourceTagList = workTags.get(sourceWorkUid) ?? [];
      let addedTags = 0;
      for (const tagUid of sourceTagList) {
        if (!targetTagSet.has(tagUid)) {
          targetTagSet.add(tagUid);
          addedTags += 1;
        }
      }
      workTags.set(targetWorkUid, Array.from(targetTagSet));

      // Merge / re-parent units
      const unitHasBoundMedia = (u: Unit): boolean =>
        Boolean(u.mediaAssetSha256?.trim() || u.mediaAssetUri?.trim());
      const unitsHaveDistinctBoundMedia = (tgt: Unit, src: Unit): boolean => {
        const tgtSha = tgt.mediaAssetSha256?.trim() || null;
        const srcSha = src.mediaAssetSha256?.trim() || null;
        const tgtUri = tgt.mediaAssetUri?.trim() || null;
        const srcUri = src.mediaAssetUri?.trim() || null;
        if (!(tgtSha || tgtUri) || !(srcSha || srcUri)) return false;
        if (tgtSha && srcSha) return tgtSha.toLowerCase() !== srcSha.toLowerCase();
        if (tgtUri && srcUri) return tgtUri !== srcUri;
        return true;
      };
      const nextNonCollidingNumberLabel = (
        existingLabels: Set<string>,
        srcLabel: string,
      ): string => {
        const trimmed = srcLabel.trim();
        const lower = trimmed.toLowerCase();
        if (trimmed && !existingLabels.has(lower)) return trimmed;
        const usesVolPrefix = lower.startsWith("vol.") || lower.startsWith("vol ");
        let n = 1;
        while (true) {
          const candidate = usesVolPrefix ? `Vol. ${n}` : String(n);
          const key = candidate.toLowerCase();
          if (
            !existingLabels.has(key) &&
            !existingLabels.has(`vol. ${n}`) &&
            !existingLabels.has(`vol ${n}`) &&
            !existingLabels.has(String(n))
          ) {
            return candidate;
          }
          n += 1;
        }
      };

      const targetUnits = Array.from(units.values()).filter(
        (u) => u.workUid === targetWorkUid,
      );
      const targetInitialCount = targetUnits.length;
      let targetSingleUnitTitleFilled = false;
      const labelsByKind = new Map<Unit["unitKind"], Set<string>>();
      for (const tu of targetUnits) {
        const lbl = tu.numberLabel.trim().toLowerCase();
        if (!lbl) continue;
        let set = labelsByKind.get(tu.unitKind);
        if (!set) {
          set = new Set<string>();
          labelsByKind.set(tu.unitKind, set);
        }
        set.add(lbl);
      }

      const sourceUnits = Array.from(units.values())
        .filter((u) => u.workUid === sourceWorkUid)
        .sort((a, b) => a.sortIndex - b.sortIndex || a.uid.localeCompare(b.uid));
      const sourceUnitCount = sourceUnits.length;
      let maxSortIndex = targetUnits.reduce(
        (max, u) => Math.max(max, u.sortIndex),
        0,
      );
      const unitUidRemap = new Map<string, string>();
      const statusRank = (status: Unit["trackingStatus"]): number => {
        switch (status) {
          case "Complete":
            return 4;
          case "Ongoing":
            return 3;
          case "Paused":
            return 2;
          case "Dropped":
            return 1;
          default:
            return 0;
        }
      };

      let movedUnits = 0;
      let mergedUnits = 0;
      for (const srcUnit of sourceUnits) {
        const srcNum = srcUnit.numberLabel.trim().toLowerCase();
        const srcTitle = srcUnit.title.trim().toLowerCase();
        const matched = targetUnits.find((tu) => {
          if (tu.unitKind !== srcUnit.unitKind) return false;
          const tuNum = tu.numberLabel.trim().toLowerCase();
          const tuTitle = tu.title.trim().toLowerCase();
          return tuNum === srcNum && tuTitle === srcTitle;
        });

        const canCoalesce = Boolean(
          matched && !unitsHaveDistinctBoundMedia(matched, srcUnit),
        );

        if (canCoalesce && matched) {
          const targetHasProgress =
            matched.readerProgressJson.trim().length > 2 &&
            matched.readerProgressJson.trim() !== "{}";
          const nextUnit: Unit = {
            ...matched,
            title: matched.title.trim() ? matched.title : srcUnit.title,
            characterCount:
              matched.characterCount > 0
                ? matched.characterCount
                : srcUnit.characterCount,
            pageCount:
              matched.pageCount > 0 ? matched.pageCount : srcUnit.pageCount,
            durationSeconds:
              matched.durationSeconds > 0
                ? matched.durationSeconds
                : srcUnit.durationSeconds,
            coverBlobSha256: matched.coverBlobSha256 ?? srcUnit.coverBlobSha256,
            mediaAssetUri: matched.mediaAssetUri ?? srcUnit.mediaAssetUri,
            mediaAssetSha256:
              matched.mediaAssetSha256 ?? srcUnit.mediaAssetSha256,
            readerProgressJson: targetHasProgress
              ? matched.readerProgressJson
              : srcUnit.readerProgressJson,
            trackingStatus:
              statusRank(srcUnit.trackingStatus) >
              statusRank(matched.trackingStatus)
                ? srcUnit.trackingStatus
                : matched.trackingStatus,
            updatedAt: ts,
          };
          units.set(matched.uid, nextUnit);
          const idx = targetUnits.findIndex((tu) => tu.uid === matched.uid);
          if (idx >= 0) targetUnits[idx] = nextUnit;
          units.delete(srcUnit.uid);
          unitUidRemap.set(srcUnit.uid, matched.uid);
          mergedUnits += 1;
        } else {
          if (
            !targetSingleUnitTitleFilled &&
            targetInitialCount === 1 &&
            target.title.trim() &&
            (matched || unitHasBoundMedia(srcUnit))
          ) {
            const onlyTarget = targetUnits[0];
            if (onlyTarget && !onlyTarget.title.trim()) {
              const titledTarget: Unit = {
                ...onlyTarget,
                title: target.title.trim(),
                updatedAt: ts,
              };
              units.set(onlyTarget.uid, titledTarget);
              targetUnits[0] = titledTarget;
              targetSingleUnitTitleFilled = true;
            }
          }

          const movedTitle =
            !srcUnit.title.trim() &&
            source.title.trim() &&
            source.title.trim() !== target.title.trim()
              ? source.title.trim()
              : srcUnit.title;

          let kindLabels = labelsByKind.get(srcUnit.unitKind);
          if (!kindLabels) {
            kindLabels = new Set<string>();
            labelsByKind.set(srcUnit.unitKind, kindLabels);
          }
          const labelCollides = Boolean(srcNum && kindLabels.has(srcNum));
          const tupleExists = targetUnits.some(
            (tu) =>
              tu.unitKind === srcUnit.unitKind &&
              tu.numberLabel.trim().toLowerCase() === srcNum &&
              tu.title.trim().toLowerCase() === movedTitle.trim().toLowerCase(),
          );
          const movedNumberLabel =
            (labelCollides && (matched || unitHasBoundMedia(srcUnit))) ||
            tupleExists
              ? nextNonCollidingNumberLabel(kindLabels, srcUnit.numberLabel)
              : srcUnit.numberLabel;
          if (movedNumberLabel.trim()) {
            kindLabels.add(movedNumberLabel.trim().toLowerCase());
          }

          const movedCover =
            srcUnit.coverBlobSha256?.trim()
              ? srcUnit.coverBlobSha256
              : sourceUnitCount === 1
                ? source.coverBlobSha256
                : null;

          maxSortIndex += 1;
          const movedUnit: Unit = {
            ...srcUnit,
            workUid: targetWorkUid,
            sortIndex: maxSortIndex,
            numberLabel: movedNumberLabel,
            title: movedTitle,
            coverBlobSha256: movedCover,
            updatedAt: ts,
          };
          units.set(srcUnit.uid, movedUnit);
          targetUnits.push(movedUnit);
          movedUnits += 1;
        }
      }

      // Move sessions
      let movedSessions = 0;
      for (const s of sessions) {
        if (s.workUid === sourceWorkUid) {
          s.workUid = targetWorkUid;
          s.workTitle = updatedTarget.title;
          s.workVariant = updatedTarget.variant;
          if (s.unitUid && unitUidRemap.has(s.unitUid)) {
            const mappedUid = unitUidRemap.get(s.unitUid)!;
            s.unitUid = mappedUid;
            const mappedUnit = units.get(mappedUid);
            if (mappedUnit) {
              s.unitLabel = mappedUnit.numberLabel
                ? `#${mappedUnit.numberLabel}`
                : mappedUnit.title || s.unitLabel;
            }
          }
          movedSessions += 1;
        }
      }

      // Move sentences / reading events
      let movedEvents = 0;
      for (const sent of mockSentences) {
        if (sent.workUid === sourceWorkUid) {
          sent.workUid = targetWorkUid;
          sent.workTitle = updatedTarget.title;
          if (sent.unitUid && unitUidRemap.has(sent.unitUid)) {
            sent.unitUid = unitUidRemap.get(sent.unitUid)!;
          }
          movedEvents += 1;
        }
      }

      works.delete(sourceWorkUid);
      workTags.delete(sourceWorkUid);

      return {
        targetWork: buildWorkDetail(targetWorkUid),
        mergedSourceWorkUid: sourceWorkUid,
        movedUnits,
        mergedUnits,
        movedSessions,
        movedMilestones: 0,
        movedEvents,
        addedTags,
      };
    },

    async upsertUnit(input: UpsertUnitInput): Promise<Unit> {
      const ts = Date.now();
      const uid = input.uid && units.has(input.uid) ? input.uid : nextUid("unit");
      const prev = units.get(uid);
      const unit: Unit = {
        uid,
        workUid: input.workUid,
        unitKind: input.unitKind,
        sortIndex: input.sortIndex,
        numberLabel: input.numberLabel,
        title: input.title,
        characterCount: input.characterCount,
        pageCount: input.pageCount,
        durationSeconds: input.durationSeconds,
        coverBlobSha256: input.coverBlobSha256 ?? prev?.coverBlobSha256 ?? null,
        trackingStatus: input.trackingStatus,
        mediaAssetUri: prev?.mediaAssetUri ?? null,
        mediaAssetSha256: prev?.mediaAssetSha256 ?? null,
        readerProgressJson: prev?.readerProgressJson ?? "{}",
        createdAt: prev?.createdAt ?? ts,
        updatedAt: ts,
        updatedByDeviceId: "mock-device",
      };
      units.set(uid, unit);
      return unit;
    },

    async deleteUnit(unitUid: string): Promise<void> {
      units.delete(unitUid);
    },

    async listTags(): Promise<Tag[]> {
      return Array.from(tags.values()).sort((a, b) => a.name.localeCompare(b.name));
    },

    async createTag(input: CreateTagInput): Promise<Tag> {
      const uid = nextUid("tag");
      const tag: Tag = {
        uid,
        namespace: input.namespace,
        name: input.name.trim(),
        color: input.color,
        updatedAt: Date.now(),
        updatedByDeviceId: "mock-device",
      };
      tags.set(uid, tag);
      return tag;
    },

    async deleteTag(tagUid: string): Promise<void> {
      tags.delete(tagUid);
      for (const [wUid, list] of workTags.entries()) {
        workTags.set(
          wUid,
          list.filter((id) => id !== tagUid),
        );
      }
    },

    async setWorkTags(workUid: string, tagUids: string[]): Promise<void> {
      workTags.set(workUid, [...tagUids]);
    },

    async getDashboardSnapshot(
      filter?: DashboardFilterRequest,
    ): Promise<DashboardSnapshot> {
      const filtered = sessions.filter((s) =>
        matchesFilter(s.category, s.subcategory, filter),
      );
      const todaySummary = computeTodaySummary(filtered);
      const allTimeImmersionSeconds = filtered.reduce(
        (acc, s) => acc + s.activeReadingSeconds + s.lookupSeconds,
        0,
      );
      const allTimeCharacters = filtered.reduce(
        (acc, s) => acc + s.charactersRead,
        0,
      );
      const allTimeCardsMined = filtered.reduce(
        (acc, s) => acc + s.cardsMined,
        0,
      );

      const cellMap = new Map<string, HeatmapCell>();
      for (let i = 89; i >= 0; i -= 1) {
        const d = shiftIsoDate(today, -i);
        cellMap.set(d, {
          logicalDate: d,
          immersionSeconds: 0,
          characters: 0,
          cardsMined: 0,
          lookupsCount: 0,
        });
      }
      for (const s of filtered) {
        const cell = cellMap.get(s.anchorDate);
        if (cell) {
          cell.immersionSeconds += s.activeReadingSeconds + s.lookupSeconds;
          cell.characters += s.charactersRead;
          cell.cardsMined += s.cardsMined;
          cell.lookupsCount += s.lookupsCount;
        }
      }
      const heatmap = Array.from(cellMap.values());

      const hourlyRhythm: HourlyRhythmBin[] = Array.from({ length: 24 }, (_, hour) => {
        const active =
          hour >= 7 && hour <= 23
            ? Math.round(
                (allTimeImmersionSeconds / 24) *
                  (hour >= 19 && hour <= 22 ? 1.8 : hour >= 8 && hour <= 10 ? 1.2 : 0.7),
              )
            : 0;
        const weightedCph = active > 0 ? 11200 + ((hour * 410) % 3400) : 0;
        return { hour, immersionSeconds: active, weightedCph };
      });

      const weekdayLabels = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
      const weekdayAgg = weekdayLabels.map((label, weekdayIndex) => ({
        weekdayIndex,
        label,
        immersionSeconds: 0,
        characters: 0,
        days: new Set<string>(),
      }));
      for (const s of filtered) {
        const [y, m, d] = s.anchorDate.split("-").map(Number);
        const jsDay = new Date(Date.UTC(y, (m || 1) - 1, d || 1)).getUTCDay();
        const idx = jsDay === 0 ? 6 : jsDay - 1;
        weekdayAgg[idx].immersionSeconds += s.activeReadingSeconds + s.lookupSeconds;
        weekdayAgg[idx].characters += s.charactersRead;
        weekdayAgg[idx].days.add(s.anchorDate);
      }
      const weekdayRhythm: WeekdayRhythmBin[] = weekdayAgg.map((w) => ({
        weekdayIndex: w.weekdayIndex,
        label: w.label,
        immersionSeconds: w.immersionSeconds,
        characters: w.characters,
        activeDays: w.days.size,
      }));

      const recentSessions = [...filtered]
        .sort((a, b) => b.updatedAt - a.updatedAt)
        .slice(0, 30);

      return {
        today: todaySummary,
        allTimeImmersionSeconds,
        allTimeCharacters,
        allTimeCardsMined,
        streaks: computeStreaks(heatmap, today),
        heatmap,
        hourlyRhythm,
        weekdayRhythm,
        recentSessions,
      };
    },

    async getDashboardRange(
      req: DashboardRangeRequest,
    ): Promise<DashboardRangeResponse> {
      const filtered = sessions.filter(
        (s) =>
          s.anchorDate >= req.startDate &&
          s.anchorDate <= req.endDate &&
          matchesFilter(s.category, s.subcategory, {
            category: req.category,
            subcategory: req.subcategory,
          }),
      );

      const bucketMap = new Map<
        string,
        { label: string; series: Map<string, RangeBucketSeriesPoint> }
      >();
      const seriesKeysSet = new Set<string>();

      for (const s of filtered) {
        const { key: bKey, label: bLabel } = bucketKeyForDate(
          s.anchorDate,
          req.bucket,
        );
        if (!bucketMap.has(bKey)) {
          bucketMap.set(bKey, { label: bLabel, series: new Map() });
        }
        const b = bucketMap.get(bKey)!;
        const imm = s.activeReadingSeconds + s.lookupSeconds;

        const targets: Array<{ key: string; label: string }> = [];
        if (req.groupBy === "category") {
          targets.push({ key: s.category, label: s.category });
        } else if (req.groupBy === "subcategory") {
          targets.push({ key: s.subcategory, label: s.subcategory });
        } else if (req.groupBy === "work") {
          targets.push({ key: s.workUid, label: s.workTitle });
        } else {
          const tUids = workTags.get(s.workUid) ?? [];
          if (tUids.length === 0) {
            targets.push({ key: "untagged", label: "Untagged" });
          } else {
            for (const tUid of tUids) {
              const t = tags.get(tUid);
              if (t) targets.push({ key: t.uid, label: t.name });
            }
          }
        }

        const share = targets.length > 0 ? 1 / targets.length : 1;
        for (const target of targets) {
          seriesKeysSet.add(target.key);
          const cur = b.series.get(target.key) ?? {
            key: target.key,
            label: target.label,
            immersionSeconds: 0,
            characters: 0,
          };
          cur.immersionSeconds += Math.round(imm * share);
          cur.characters += Math.round(s.charactersRead * share);
          b.series.set(target.key, cur);
        }
      }

      const buckets: DashboardRangeBucket[] = Array.from(bucketMap.entries())
        .sort(([a], [b]) => a.localeCompare(b))
        .map(([bucketKey, val]) => {
          const series = Array.from(val.series.values());
          return {
            bucketKey,
            label: val.label,
            totalImmersionSeconds: series.reduce((a, p) => a + p.immersionSeconds, 0),
            totalCharacters: series.reduce((a, p) => a + p.characters, 0),
            series,
          };
        });

      return {
        buckets,
        seriesKeys: Array.from(seriesKeysSet),
      };
    },

    async getWorkTelemetry(workUid: string): Promise<WorkTelemetrySummary> {
      const work = works.get(workUid);
      if (!work) {
        throw new Error(`Work not found: ${workUid}`);
      }
      const wSessions = sessions.filter((s) => s.workUid === workUid);
      const wUnits = Array.from(units.values())
        .filter((u) => u.workUid === workUid)
        .sort((a, b) => a.sortIndex - b.sortIndex);

      const totalCharsRead = wSessions.reduce((a, s) => a + s.charactersRead, 0);
      const totalPagesRead = wSessions.reduce((a, s) => a + s.pagesRead, 0);
      const totalActiveSeconds = wSessions.reduce(
        (a, s) => a + s.activeReadingSeconds,
        0,
      );
      const totalLookupSeconds = wSessions.reduce((a, s) => a + s.lookupSeconds, 0);
      const totalMediaDurationSeconds = wSessions.reduce(
        (a, s) => a + s.mediaDurationSeconds,
        0,
      );
      const totalLookups = wSessions.reduce((a, s) => a + s.lookupsCount, 0);
      const totalCardsMined = wSessions.reduce((a, s) => a + s.cardsMined, 0);

      const effectiveSpeedCph =
        totalActiveSeconds > 0 ? (totalCharsRead / totalActiveSeconds) * 3600 : 0;
      const effectiveSpeedPph =
        totalActiveSeconds > 0 ? (totalPagesRead / totalActiveSeconds) * 3600 : 0;
      const studyToRuntimeRatio =
        totalMediaDurationSeconds > 0
          ? (totalActiveSeconds + totalLookupSeconds) / totalMediaDurationSeconds
          : 0;
      const sumUnitChars = wUnits.reduce((a, u) => a + u.characterCount, 0);
      const effectiveCharacterTarget =
        sumUnitChars > 0 ? sumUnitChars : work.characterCountTarget;
      const estimatedHoursRemaining =
        !isClockPacedCategory(work.category) &&
        effectiveCharacterTarget > totalCharsRead &&
        effectiveSpeedCph > 0
          ? (effectiveCharacterTarget - totalCharsRead) / effectiveSpeedCph
          : null;

      const perUnit = wUnits.map((u) => {
        const uSessions = wSessions.filter((s) => s.unitUid === u.uid);
        const charsRead = uSessions.reduce((a, s) => a + s.charactersRead, 0);
        const pagesRead = uSessions.reduce((a, s) => a + s.pagesRead, 0);
        const activeSeconds = uSessions.reduce(
          (a, s) => a + s.activeReadingSeconds,
          0,
        );
        const lookupSecs = uSessions.reduce((a, s) => a + s.lookupSeconds, 0);
        const mediaSecs = uSessions.reduce(
          (a, s) => a + s.mediaDurationSeconds,
          0,
        );
        const lookups = uSessions.reduce((a, s) => a + s.lookupsCount, 0);
        const mined = uSessions.reduce((a, s) => a + s.cardsMined, 0);
        return {
          unitUid: u.uid,
          charsRead,
          pagesRead,
          activeSeconds,
          lookupSeconds: lookupSecs,
          mediaDurationSeconds: mediaSecs,
          lookupsCount: lookups,
          cardsMined: mined,
          cph: activeSeconds > 0 ? (charsRead / activeSeconds) * 3600 : 0,
          lookupsPer1kChars: charsRead > 0 ? (lookups / charsRead) * 1000 : 0,
          lookupsPerActiveHour: activeSeconds > 0 ? (lookups / activeSeconds) * 3600 : 0,
        };
      });

      return {
        workUid,
        category: work.category,
        subcategory: work.subcategory,
        totalCharsRead,
        totalPagesRead,
        totalActiveSeconds,
        totalLookupSeconds,
        totalMediaDurationSeconds,
        totalLookups,
        totalCardsMined,
        effectiveSpeedCph,
        effectiveSpeedPph,
        studyToRuntimeRatio,
        effectiveCharacterTarget,
        estimatedHoursRemaining,
        perUnit,
      };
    },

    async listWorkSessions(workUid: string, limit = 50): Promise<SessionSummary[]> {
      const clamped = Math.max(1, Math.min(500, limit));
      return sessions
        .filter((s) => s.workUid === workUid)
        .sort((a, b) => {
          const endA = computeEffectiveEndDate(a.anchorDate, a.datePrecision);
          const endB = computeEffectiveEndDate(b.anchorDate, b.datePrecision);
          if (endA !== endB) return endB.localeCompare(endA);
          return b.updatedAt - a.updatedAt;
        })
        .slice(0, clamped)
        .map((s) => ({ ...s }));
    },

    async getLiveStats(): Promise<LiveStatsSnapshot> {
      return buildLiveStats();
    },

    async subscribeLiveStats(
      cb: (snap: LiveStatsSnapshot) => void,
    ): Promise<() => void> {
      liveListeners.add(cb);
      return () => {
        liveListeners.delete(cb);
      };
    },

    async logManualSession(input: ManualSessionInput): Promise<SessionSummary> {
      const work = works.get(input.workUid);
      if (!work) {
        throw new Error(`Work not found: ${input.workUid}`);
      }
      const unit = input.unitUid ? units.get(input.unitUid) ?? null : null;
      const normalizedAnchor =
        input.datePrecision === "year"
          ? `${input.date.slice(0, 4)}-01-01`
          : input.datePrecision === "month"
            ? `${input.date.slice(0, 7)}-01`
            : input.date;
      const category = input.category ?? work.category;
      const activeSecs = Math.max(0, Math.round(input.durationMinutes * 60));
      const summary: SessionSummary = {
        uid: nextUid("sess"),
        workUid: work.uid,
        workTitle: work.title,
        workVariant: work.variant,
        unitUid: unit?.uid ?? null,
        unitLabel: unit ? `#${unit.numberLabel}` : null,
        source: "manual",
        category,
        workCategory: work.category,
        subcategory: work.subcategory,
        anchorDate: normalizedAnchor,
        datePrecision: input.datePrecision,
        activeReadingSeconds: activeSecs,
        lookupSeconds: 0,
        mediaDurationSeconds: isClockPacedCategory(category) ? activeSecs : 0,
        charactersRead: input.charactersRead,
        pagesRead: input.pagesRead,
        lookupsCount: 0,
        cardsMined: input.cardsMined,
        notes: input.notes,
        isEventBacked: false,
        updatedAt: Date.now(),
      };
      sessions.unshift(summary);
      notifyLiveListeners();
      return summary;
    },

    async deleteSession(sessionUid: string): Promise<void> {
      const idx = sessions.findIndex((s) => s.uid === sessionUid);
      if (idx >= 0) {
        sessions.splice(idx, 1);
        notifyLiveListeners();
      }
    },

    async getTelemetryConfig(): Promise<TelemetryConfigResponse> {
      return {
        config: { ...telemetryConfig },
        httpServerStatus: {
          running: false,
          bindAddr: null,
          scope: telemetryConfig.httpApiScope,
          lastError: null,
        },
      };
    },

    async updateTelemetryConfig(
      input: TelemetryConfig,
    ): Promise<TelemetryConfigResponse> {
      const patterns = (input.epubCustomStripPatterns ?? [])
        .map((s) => s.trim())
        .filter(Boolean);
      for (const pat of patterns) {
        if (pat.length > 2 && pat.startsWith("/") && pat.endsWith("/")) {
          new RegExp(pat.slice(1, -1));
        }
      }
      telemetryConfig = {
        ...input,
        epubStripPublisherTags: input.epubStripPublisherTags ?? true,
        epubCustomStripPatterns: Array.from(new Set(patterns)).slice(0, 64),
      };
      for (const uid of Array.from(mockParsedEpubCache.keys())) {
        invalidateMockEpub(uid);
      }
      for (const uid of Array.from(mockParsedMangaCache.keys())) {
        invalidateMockManga(uid);
      }
      return {
        config: { ...telemetryConfig },
        httpServerStatus: {
          running: false,
          bindAddr: null,
          scope: telemetryConfig.httpApiScope,
          lastError: null,
        },
      };
    },

    async getPortableUiPrefs(): Promise<Record<string, unknown>> {
      return { ...portableUiPrefs };
    },

    async savePortableUiPrefs(
      prefs: Record<string, unknown>,
    ): Promise<Record<string, unknown>> {
      const merged: Record<string, unknown> = { ...portableUiPrefs };
      for (const [key, value] of Object.entries(prefs)) {
        const trimmed = key.trim();
        if (trimmed) {
          merged[trimmed] = value;
        }
      }
      portableUiPrefs = merged;
      return { ...portableUiPrefs };
    },

    async subscribeDataChanged(): Promise<() => void> {
      return () => {};
    },

    async fetchExternalText(
      url: string,
      method: "GET" | "POST",
      body?: string,
      headers?: Record<string, string>,
    ): Promise<string> {
      try {
        const res = await fetch(url, { method, body, headers });
        if (!res.ok) {
          throw new Error(`HTTP ${res.status}`);
        }
        return await res.text();
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        throw new Error(
          `External metadata fetch is blocked by browser CORS in standalone UI preview (${msg}). Use Kyaru desktop or web_server for live scraping.`,
        );
      }
    },

    async downloadAndStoreCover(url: string): Promise<string> {
      const sha = nextUid("cov");
      coverMap.set(sha, url);
      return sha;
    },

    async uploadCoverBytes(bytes: Uint8Array): Promise<string> {
      if (!bytes || bytes.length === 0) {
        throw new Error("Empty image payload");
      }
      if (bytes.length > 20 * 1024 * 1024) {
        throw new Error("Cover image exceeds 20 MB limit");
      }
      let mime = "";
      if (
        bytes.length >= 8 &&
        bytes[0] === 0x89 &&
        bytes[1] === 0x50 &&
        bytes[2] === 0x4e &&
        bytes[3] === 0x47
      ) {
        mime = "image/png";
      } else if (
        bytes.length >= 3 &&
        bytes[0] === 0xff &&
        bytes[1] === 0xd8 &&
        bytes[2] === 0xff
      ) {
        mime = "image/jpeg";
      } else if (
        bytes.length >= 6 &&
        bytes[0] === 0x47 &&
        bytes[1] === 0x49 &&
        bytes[2] === 0x46 &&
        bytes[3] === 0x38
      ) {
        mime = "image/gif";
      } else if (
        bytes.length >= 12 &&
        bytes[0] === 0x52 &&
        bytes[1] === 0x49 &&
        bytes[2] === 0x46 &&
        bytes[3] === 0x46 &&
        bytes[8] === 0x57 &&
        bytes[9] === 0x45 &&
        bytes[10] === 0x42 &&
        bytes[11] === 0x50
      ) {
        mime = "image/webp";
      } else {
        throw new Error("Unsupported or invalid image format (use PNG, JPEG, WebP, or GIF)");
      }

      let binary = "";
      const chunk = 0x8000;
      for (let i = 0; i < bytes.length; i += chunk) {
        binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
      }
      const dataUrl = `data:${mime};base64,${btoa(binary)}`;
      const sha = nextUid("cov");
      coverMap.set(sha, dataUrl);
      return sha;
    },

    async previewCover(url: string): Promise<string> {
      return url;
    },

    async loadCoverUrl(sha256: string): Promise<string | null> {
      return coverMap.get(sha256) ?? null;
    },

    async setWindowTitle(viewLabel?: string): Promise<void> {
      if (typeof document !== "undefined") {
        document.title = formatWindowTitle(viewLabel);
      }
    },

    async isWindowFullscreen(): Promise<boolean> {
      return mockWindowFullscreen;
    },

    async setWindowFullscreen(fullscreen: boolean): Promise<boolean> {
      mockWindowFullscreen = fullscreen;
      if (typeof document !== "undefined") {
        try {
          if (fullscreen && !document.fullscreenElement) {
            await document.documentElement.requestFullscreen?.();
          } else if (!fullscreen && document.fullscreenElement) {
            await document.exitFullscreen?.();
          }
        } catch {
          // Ignore jsdom / iframe restrictions
        }
      }
      return mockWindowFullscreen;
    },

    async getLinguisticsSnapshot(
      req?: LinguisticsQueryRequest,
    ): Promise<LinguisticsSnapshot> {
      const minLookups = req?.minLookups ?? 2;
      const kanjiSort: KanjiSortPreset = req?.kanjiSort ?? "frequency";
      const bucketChars = req?.noveltyBucketChars ?? 25000;
      const workFilter = req?.workUid ? works.get(req.workUid) ?? null : null;
      const includeKanji = req?.includeKanji ?? true;
      const includeNovelty = req?.includeNovelty ?? true;
      const includeMining = req?.includeMining ?? true;
      const includeAnki = req?.includeAnki ?? true;
      const includeLookupDensity = req?.includeLookupDensity ?? true;

      const sortedKanji = includeKanji
        ? [...kanjiSeed].sort((a, b) => {
            switch (kanjiSort) {
              case "global_frequency":
                return (a.globalRank ?? 99999) - (b.globalRank ?? 99999) || b.frequency - a.frequency;
              case "jlpt":
                return (b.jlptLevel ?? 0) - (a.jlptLevel ?? 0) || (a.globalRank ?? 99999) - (b.globalRank ?? 99999) || b.frequency - a.frequency;
              case "joyo":
                return (a.joyoGrade ?? 99) - (b.joyoGrade ?? 99) || b.frequency - a.frequency;
              case "anki_maturity": {
                const rank = (m: KanjiGridCell["ankiMaturity"]) =>
                  m === "mature" ? 2 : m === "learning" ? 1 : 0;
                return rank(b.ankiMaturity) - rank(a.ankiMaturity) || b.frequency - a.frequency;
              }
              case "codepoint":
                return a.character.codePointAt(0)! - b.character.codePointAt(0)!;
              default:
                return b.frequency - a.frequency;
            }
          })
        : [];

      const miningCandidates = includeMining
        ? [
            {
              headword: "羊皮紙",
              reading: "ようひし",
              pos: "名詞",
              lookupCount: 8,
              occurrenceCount: 27,
              activeGlobalRank: 18420,
              compositeScore: 92.4,
              contextSentence: "羊皮紙はとても高価なので、粘土板で代用することにした。",
              latestWorkTitle: "本好きの下剋上",
              latestLookupMs: nowMs - 3_600_000,
            },
            {
              headword: "魔力",
              reading: "まりょく",
              pos: "名詞",
              lookupCount: 5,
              occurrenceCount: 64,
              activeGlobalRank: 4920,
              compositeScore: 76.1,
              contextSentence: "身食いの熱は体内の魔力が暴走することで引き起こされる。",
              latestWorkTitle: "本好きの下剋上",
              latestLookupMs: nowMs - 7_200_000,
            },
            {
              headword: "世界線",
              reading: "せかいせん",
              pos: "名詞",
              lookupCount: 4,
              occurrenceCount: 39,
              activeGlobalRank: 12100,
              compositeScore: 68.5,
              contextSentence: "ダイバージェンスメーターの数値が示す世界線の変動。",
              latestWorkTitle: "STEINS;GATE",
              latestLookupMs: nowMs - 86_400_000,
            },
            {
              headword: "葬送",
              reading: "そうそう",
              pos: "名詞",
              lookupCount: 3,
              occurrenceCount: 15,
              activeGlobalRank: 16300,
              compositeScore: 54.0,
              contextSentence: "魔族からは「葬送のフリーレン」と呼ばれ恐れられている。",
              latestWorkTitle: "葬送のフリーレン",
              latestLookupMs: nowMs - 18_000_000,
            },
          ].filter(
            (c) =>
              c.lookupCount >= minLookups &&
              (!workFilter || c.latestWorkTitle === workFilter.title),
          )
        : [];

      const noveltyCurve: NoveltyBucketPoint[] = includeNovelty
        ? Array.from({ length: 8 }, (_, idx) => {
            const charStart = idx * bucketChars;
            const charEnd = (idx + 1) * bucketChars;
            const rate = Math.max(48, Math.round(290 * Math.pow(0.84, idx)));
            return {
              bucketIndex: idx,
              charStart,
              charEnd,
              label: `${Math.round(charEnd / 1000)}k`,
              newWordsCount: Math.round((rate * bucketChars) / 10000),
              newWordsPer10kChars: rate,
            };
          })
        : [];

      const lookupDensity: DailyLookupDensityPoint[] = includeLookupDensity
        ? Array.from(
            { length: 14 },
            (_, idx) => {
              const d = shiftIsoDate(today, -(13 - idx));
              const charsRead = 6500 + ((idx * 1100) % 5200);
              const textLookupsCount = 12 + ((idx * 3) % 14);
              const avLookupsCount = idx % 2 === 0 ? 9 : 4;
              const avActiveSeconds = 1800;
              return {
                date: d,
                lookupsCount: textLookupsCount + avLookupsCount,
                textLookupsCount,
                avLookupsCount,
                charsRead,
                avActiveSeconds,
                lookupsPer1kChars: Number(((textLookupsCount / charsRead) * 1000).toFixed(2)),
                lookupsPerActiveHour: Number(
                  ((avLookupsCount / avActiveSeconds) * 3600).toFixed(1),
                ),
              };
            },
          )
        : [];

      return {
        totalUniqueWords: 3840,
        totalUniqueKanji: kanjiSeed.length,
        wordsInAnki: 612,
        totalLookups: 498,
        totalMined: 134,
        lookupToMinedConversionPct: 26.9,
        postMiningRelookupRatePct: 8.4,
        untokenizedEventsCount: 0,
        ankiSyncedNotesCount: 612,
        ankiLastSyncedAtMs: ankiConfig.lastSyncedAtMs ?? null,
        miningCandidates,
        relookupLeeches: includeAnki
          ? [
              {
                headword: "契り",
                reading: "ちぎり",
                relookupCount: 3,
                totalLookups: 6,
                maxIntervalDays: 21,
                totalLapses: 2,
                contextSentence: "主従の契りを交わした者は裏切ることを許されない。",
              },
            ]
          : [],
        kanjiGrid: sortedKanji,
        noveltyCurve,
        lookupDensity,
        ankiTotalRetention: includeAnki
          ? {
              cardsCount: 612,
              matureCardsCount: 398,
              youngCardsCount: 214,
              reviewsCount: 2180,
              passedReviewsCount: 1992,
              retentionPct: 91.4,
              matureReviewsCount: 1410,
              maturePassedReviewsCount: 1313,
              matureRetentionPct: 93.1,
              youngReviewsCount: 770,
              youngPassedReviewsCount: 679,
              youngRetentionPct: 88.2,
              avgIntervalDays: 29.6,
            }
          : {
              cardsCount: 0,
              matureCardsCount: 0,
              youngCardsCount: 0,
              reviewsCount: 0,
              passedReviewsCount: 0,
              retentionPct: 0,
              matureReviewsCount: 0,
              maturePassedReviewsCount: 0,
              matureRetentionPct: 0,
              youngReviewsCount: 0,
              youngPassedReviewsCount: 0,
              youngRetentionPct: 0,
              avgIntervalDays: 0,
            },
        ankiRetentionByWork: includeAnki
          ? [
              {
                workUid: "work-bookworm",
                workTitle: "本好きの下剋上",
                cardsCount: 245,
                matureCardsCount: 162,
                reviewsCount: 920,
                passedReviewsCount: 846,
                retentionPct: 92.0,
                avgIntervalDays: 28.4,
                postMiningRelookups: 12,
              },
              {
                workUid: "work-frieren",
                workTitle: "葬送のフリーレン",
                cardsCount: 118,
                matureCardsCount: 74,
                reviewsCount: 410,
                passedReviewsCount: 371,
                retentionPct: 90.5,
                avgIntervalDays: 22.1,
                postMiningRelookups: 7,
              },
            ]
          : [],
        ankiRetentionByTag: includeAnki
          ? [
              {
                tagUid: "tag-fantasy",
                tagLabel: "genre:Fantasy",
                cardsCount: 363,
                matureCardsCount: 236,
                reviewsCount: 1330,
                passedReviewsCount: 1217,
                retentionPct: 91.5,
                avgIntervalDays: 25.8,
                postMiningRelookups: 19,
              },
            ]
          : [],
      };
    },

    async getKanjiDetail(character: string): Promise<KanjiDetailResponse> {
      const cell = kanjiSeed.find((k) => k.character === character);
      return {
        character,
        totalFrequency: cell?.frequency ?? 12,
        jlptLevel: cell?.jlptLevel ?? 3,
        joyoGrade: cell?.joyoGrade ?? 4,
        globalRank: cell?.globalRank ?? null,
        words: [
          {
            headword: `${character}語`,
            reading: "sample",
            pos: "名詞",
            occurrenceCount: 14,
            lookupCount: 3,
            inAnki: true,
          },
          {
            headword: `${character}力`,
            reading: "sample",
            pos: "名詞",
            occurrenceCount: 9,
            lookupCount: 1,
            inAnki: false,
          },
        ],
        samples: [
          {
            workUid: "work-bookworm",
            workTitle: "本好きの下剋上",
            logicalDate: today,
            sentence: `「${character}」を含む例文のプレビュー表示です。`,
          },
        ],
      };
    },

    async runNlpBackfill(): Promise<NlpBackfillResult> {
      return { processedEvents: 0, remainingUntokenized: 0 };
    },

    async getAnkiConfig(): Promise<AnkiSyncConfig> {
      return { ...ankiConfig };
    },

    async updateAnkiConfig(input: AnkiSyncConfig): Promise<AnkiSyncConfig> {
      ankiConfig = { ...input };
      return { ...ankiConfig };
    },

    async syncAnkiMirror(): Promise<AnkiSyncResult> {
      const syncedAtMs = Date.now();
      ankiConfig = { ...ankiConfig, lastSyncedAtMs: syncedAtMs };
      return {
        notesSynced: 612,
        cardsSynced: 612,
        reviewsSynced: 1330,
        wordsLinked: 612,
        syncedAtMs,
      };
    },

    async listGoals(): Promise<GoalWithProgress[]> {
      return computeGoalsWithProgress();
    },

    async createGoal(input: GoalInput): Promise<GoalWithProgress[]> {
      goals.set(nextUid("goal"), { ...input });
      return computeGoalsWithProgress();
    },

    async updateGoal(uid: string, input: GoalInput): Promise<GoalWithProgress[]> {
      goals.set(uid, { ...input });
      return computeGoalsWithProgress();
    },

    async deleteGoal(uid: string): Promise<void> {
      goals.delete(uid);
    },

    async getSystemThemePalette(): Promise<SystemThemePalette> {
      return {
        source: "fallback",
        mode: "dark",
        primary: "#7C83FD",
        secondary: "#94A3B8",
        surface: null,
        onSurface: null,
        error: null,
      };
    },

    async searchSentences(
      req?: SentenceSearchRequest,
    ): Promise<SentenceSearchResponse> {
      const matched = filterMockSentences(req);
      const sortBy = req?.sortBy ?? "newest";
      const sorted = [...matched].sort((a, b) => {
        switch (sortBy) {
          case "oldest":
            return a.timestampMs - b.timestampMs;
          case "easiest":
            return a.unknownWordCount - b.unknownWordCount || b.timestampMs - a.timestampMs;
          case "i1_first": {
            const rank = (s: SentenceRecord) =>
              !s.tokenized ? 3 : s.unknownWordCount === 1 ? 0 : s.unknownWordCount === 0 ? 1 : 2;
            return (
              rank(a) - rank(b) ||
              a.unknownWordCount - b.unknownWordCount ||
              b.timestampMs - a.timestampMs
            );
          }
          case "longest":
            return b.cleanedCharCount - a.cleanedCharCount;
          default:
            return b.timestampMs - a.timestampMs;
        }
      });

      const offset = req?.offset ?? 0;
      const limit = req?.limit ?? 100;
      const includeSummary = req?.includeSummary ?? true;
      return {
        totalCount: includeSummary ? sorted.length : 0,
        totalChars: includeSummary
          ? sorted.reduce((acc, s) => acc + s.cleanedCharCount, 0)
          : 0,
        minedCount: includeSummary ? sorted.filter((s) => s.isMined).length : 0,
        i1Count: includeSummary
          ? sorted.filter((s) => s.readabilityBucket === "i1").length
          : 0,
        searchMode: inferSearchMode(req?.query?.trim() ?? ""),
        items: sorted.slice(offset, offset + limit),
      };
    },

    async getSentenceContext(
      uid: string,
      radius = 2,
    ): Promise<SentenceContextResponse> {
      const target = mockSentences.find((s) => s.uid === uid);
      if (!target) {
        throw new Error(`Sentence not found: ${uid}`);
      }
      const sameSession = mockSentences
        .filter((s) => s.sessionUid === target.sessionUid)
        .sort((a, b) => a.timestampMs - b.timestampMs);
      const idx = sameSession.findIndex((s) => s.uid === uid);
      const toCtx = (s: SentenceRecord) => ({
        uid: s.uid,
        timestampMs: s.timestampMs,
        logicalDate: s.logicalDate,
        rawText: s.rawText,
        cleanedCharCount: s.cleanedCharCount,
        isMined: s.isMined,
      });
      return {
        target,
        before: sameSession.slice(Math.max(0, idx - radius), idx).map(toCtx),
        after: sameSession.slice(idx + 1, idx + 1 + radius).map(toCtx),
      };
    },

    async getComprehensionSummary(
      req?: ComprehensionQueryRequest,
    ): Promise<ComprehensionSummary> {
      const rows = filterMockSentences({
        workUid: req?.workUid,
        familiarityMinOccurrences: req?.familiarityMinOccurrences,
      });
      const tokenized = rows.filter((s) => s.tokenized);
      const i0 = tokenized.filter((s) => s.readabilityBucket === "i0").length;
      const i1 = tokenized.filter((s) => s.readabilityBucket === "i1").length;
      const i23 = tokenized.filter((s) => s.readabilityBucket === "i2_3").length;
      const i4p = tokenized.filter((s) => s.readabilityBucket === "i4_plus").length;
      const tokLen = tokenized.length;
      const pct = (n: number, d: number) => (d > 0 ? (n / d) * 100 : 0);

      const workMap = new Map<string, SentenceRecord[]>();
      const dayMap = new Map<string, SentenceRecord[]>();
      for (const s of tokenized) {
        const wList = workMap.get(s.workUid) ?? [];
        wList.push(s);
        workMap.set(s.workUid, wList);
        const dList = dayMap.get(s.logicalDate) ?? [];
        dList.push(s);
        dayMap.set(s.logicalDate, dList);
      }

      const byWork = Array.from(workMap.entries()).map(([wuid, list]) => {
        const w = works.get(wuid);
        const wi0 = list.filter((s) => s.readabilityBucket === "i0").length;
        const wi1 = list.filter((s) => s.readabilityBucket === "i1").length;
        const wi23 = list.filter((s) => s.readabilityBucket === "i2_3").length;
        const wi4p = list.filter((s) => s.readabilityBucket === "i4_plus").length;
        const avgU = list.reduce((a, s) => a + s.unknownWordCount, 0) / list.length;
        return {
          workUid: wuid,
          workTitle: w?.title ?? list[0].workTitle,
          subcategory: w?.subcategory ?? "Unknown",
          tokenizedSentences: list.length,
          i0Count: wi0,
          i1Count: wi1,
          i23Count: wi23,
          i4PlusCount: wi4p,
          comprehensiblePct: pct(wi0 + wi1, list.length),
          avgUnknownWords: avgU,
        };
      });

      const dailyTrend = Array.from(dayMap.entries())
        .sort(([a], [b]) => a.localeCompare(b))
        .map(([logicalDate, list]) => {
          const di0 = list.filter((s) => s.readabilityBucket === "i0").length;
          const di1 = list.filter((s) => s.readabilityBucket === "i1").length;
          return {
            logicalDate,
            tokenizedSentences: list.length,
            i0Count: di0,
            i1Count: di1,
            comprehensiblePct: pct(di0 + di1, list.length),
          };
        });

      return {
        totalSentences: rows.length,
        tokenizedSentences: tokLen,
        untokenizedSentences: rows.length - tokLen,
        i0Count: i0,
        i1Count: i1,
        i23Count: i23,
        i4PlusCount: i4p,
        i0Pct: pct(i0, tokLen),
        i1Pct: pct(i1, tokLen),
        comprehensiblePct: pct(i0 + i1, tokLen),
        avgUnknownWords:
          tokLen > 0
            ? tokenized.reduce((a, s) => a + s.unknownWordCount, 0) / tokLen
            : 0,
        byWork,
        dailyTrend,
      };
    },

    async previewSentenceCleanup(
      req: SentenceCleanupPreviewRequest,
    ): Promise<SentenceCleanupPreviewResponse> {
      const scoped = [...mockSentences]
        .filter((s) => !req.workUid || s.workUid === req.workUid)
        .sort((a, b) => a.timestampMs - b.timestampMs);
      const maxChars = req.maxChars ?? 2;
      const winMs = (req.windowSeconds ?? 60) * 1000;
      const seen = new Set<string>();
      let prev: SentenceRecord | null = null;
      const matching: SentenceRecord[] = [];
      const reasons = new Map<string, string>();

      for (const s of scoped) {
        const norm = s.rawText.trim().replace(/\s+/g, " ");
        let hit: string | null = null;
        if (req.preset === "consecutive_duplicates") {
          if (
            prev &&
            prev.sessionUid === s.sessionUid &&
            prev.rawText.trim().replace(/\s+/g, " ") === norm &&
            Math.abs(s.timestampMs - prev.timestampMs) <= winMs
          ) {
            hit = "Consecutive duplicate within window";
          }
          prev = s;
        } else if (req.preset === "exact_duplicates") {
          if (seen.has(norm)) hit = "Duplicate sentence text";
          else seen.add(norm);
        } else if (req.preset === "short_noise") {
          if (s.cleanedCharCount <= maxChars) hit = "Ultra-short line";
        } else if (req.preset === "punctuation_only") {
          if (s.cleanedCharCount === 0) hit = "Punctuation / symbols only";
        }
        if (hit) {
          matching.push(s);
          reasons.set(s.uid, hit);
        }
      }

      return {
        preset: req.preset,
        matchingCount: matching.length,
        totalCharsRemoved: matching.reduce((a, s) => a + s.cleanedCharCount, 0),
        affectedSessions: new Set(matching.map((s) => s.sessionUid)).size,
        matchingUids: matching.map((s) => s.uid),
        samples: matching.slice(0, 25).map((s) => ({
          uid: s.uid,
          workTitle: s.workTitle,
          logicalDate: s.logicalDate,
          rawText: s.rawText,
          cleanedCharCount: s.cleanedCharCount,
          reason: reasons.get(s.uid) ?? "",
        })),
      };
    },

    async bulkModifySentences(
      req: BulkSentenceActionRequest,
    ): Promise<BulkSentenceActionResult> {
      const uidSet = new Set(req.sentenceUids);
      const affectedSess = new Set<string>();
      const dates = new Set<string>();
      let affected = 0;

      if (req.action === "delete") {
        mockSentences = mockSentences.filter((s) => {
          if (uidSet.has(s.uid)) {
            affected += 1;
            affectedSess.add(s.sessionUid);
            dates.add(s.logicalDate);
            return false;
          }
          return true;
        });
      } else if (req.action === "reassign_work" && req.targetWorkUid) {
        const target = works.get(req.targetWorkUid);
        const unit = req.targetUnitUid ? units.get(req.targetUnitUid) ?? null : null;
        if (target) {
          mockSentences = mockSentences.map((s) => {
            if (!uidSet.has(s.uid)) return s;
            affected += 1;
            affectedSess.add(s.sessionUid);
            dates.add(s.logicalDate);
            return {
              ...s,
              workUid: target.uid,
              workTitle: target.title,
              unitUid: unit?.uid ?? null,
              unitLabel: unit ? `#${unit.numberLabel}` : null,
            };
          });
        }
      }

      return {
        affectedSentences: affected,
        affectedSessions: affectedSess.size,
        invalidatedDates: Array.from(dates).sort(),
      };
    },

    async exportSentences(
      req: SentenceExportRequest,
    ): Promise<SentenceExportResponse> {
      const rows =
        req.selectedUids && req.selectedUids.length > 0
          ? mockSentences.filter((s) => req.selectedUids!.includes(s.uid))
          : filterMockSentences(req.filter);
      const stamp = today.replace(/-/g, "");
      if (req.format === "jsonl") {
        return {
          filename: `kyaru-sentences-${stamp}.jsonl`,
          mimeType: "application/x-ndjson",
          rowCount: rows.length,
          content: rows.map((r) => JSON.stringify(r)).join("\n"),
        };
      }
      if (req.format === "anki_tsv") {
        const lines = [
          "Sentence\tTargetWord\tWorkTitle\tDate\tReadability",
          ...rows.map(
            (r) =>
              `${r.rawText.replace(/\t/g, " ")}\t${r.unknownWords[0]?.headword ?? ""}\t${r.workTitle}\t${r.logicalDate}\t${r.readabilityBucket}`,
          ),
        ];
        return {
          filename: `kyaru-anki-sentences-${stamp}.tsv`,
          mimeType: "text/tab-separated-values",
          rowCount: rows.length,
          content: lines.join("\n"),
        };
      }
      const esc = (v: string) =>
        /[",\n]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v;
      const csvLines = [
        "uid,logical_date,timestamp_ms,work_title,unit_label,chars,readability,unknown_words,is_mined,anki_note_ids,source,sentence",
        ...rows.map((r) =>
          [
            esc(r.uid),
            esc(r.logicalDate),
            r.timestampMs,
            esc(r.workTitle),
            esc(r.unitLabel ?? ""),
            r.cleanedCharCount,
            r.readabilityBucket,
            r.unknownWordCount,
            r.isMined ? "true" : "false",
            esc(r.ankiNoteIds.join(";")),
            esc(r.source),
            esc(r.rawText),
          ].join(","),
        ),
      ];
      return {
        filename: `kyaru-sentences-${stamp}.csv`,
        mimeType: "text/csv;charset=utf-8",
        rowCount: rows.length,
        content: csvLines.join("\n"),
      };
    },

    async previewGsmImport(): Promise<GsmImportPreview> {
      return {
        totalLines: 3,
        newLines: 3,
        alreadyImportedLines: 0,
        minedLines: 1,
        firstDate: shiftIsoDate(today, -1),
        lastDate: today,
        works: [
          {
            gameName: "STEINS;GATE",
            lineCount: 2,
            alreadyImportedCount: 0,
            minedLineCount: 1,
            totalChars: 42,
            firstDate: shiftIsoDate(today, -1),
            lastDate: today,
            matchedWorkUid: "work-steinsgate",
            matchedWorkTitle: "STEINS;GATE",
            suggestedCategory: "Playing",
            suggestedSubcategory: "Visual Novel",
          },
          {
            gameName: "Persona 5 Royal",
            lineCount: 1,
            alreadyImportedCount: 0,
            minedLineCount: 0,
            totalChars: 18,
            firstDate: today,
            lastDate: today,
            matchedWorkUid: null,
            matchedWorkTitle: null,
            suggestedCategory: "Playing",
            suggestedSubcategory: "Game",
          },
        ],
      };
    },

    async applyGsmImport(req: GsmImportApplyRequest): Promise<GsmImportResult> {
      let worksCreated = 0;
      let sentencesImported = 0;
      for (const m of req.mappings) {
        if (m.skip) continue;
        let wUid = m.targetWorkUid ?? null;
        let wTitle = m.createTitle || m.gameName;
        if (!wUid || !works.has(wUid)) {
          wUid = nextUid("work");
          works.set(wUid, {
            uid: wUid,
            title: wTitle,
            variant: "",
            category: m.category ?? "Playing",
            subcategory: m.subcategory ?? "Game",
            status: "Active",
            trackingStatus: "Ongoing",
            language: "Japanese",
            description: "",
            coverBlobSha256: null,
            characterCountTarget: 0,
            unitCountTarget: 0,
            extraData: {},
            createdAt: Date.now(),
            updatedAt: Date.now(),
            updatedByDeviceId: "mock-device",
          });
          workTags.set(wUid, []);
          worksCreated += 1;
        } else {
          wTitle = works.get(wUid)!.title;
        }
        const uid = nextUid("sent-gsm");
        mockSentences.unshift({
          uid,
          sessionUid: "sess-gsm-mock",
          workUid: wUid,
          workTitle: wTitle,
          unitUid: null,
          unitLabel: null,
          timestampMs: Date.now(),
          logicalDate: today,
          rawText:
            m.gameName === "Persona 5 Royal"
              ? "怪盗団の予告状が今夜ついに届いた。"
              : "ラボメン全員でタイムリープマシンの実験を再開した。",
          cleanedCharCount: 18,
          source: "gsm_import",
          tokenized: true,
          uniqueWordCount: 6,
          knownWordCount: 5,
          unknownWordCount: 1,
          readabilityBucket: "i1",
          isMined: m.gameName !== "Persona 5 Royal",
          ankiNoteIds: m.gameName !== "Persona 5 Royal" ? [1734099900001] : [],
          unknownWords: [
            {
              headword: m.gameName === "Persona 5 Royal" ? "予告状" : "実験",
              reading: m.gameName === "Persona 5 Royal" ? "よこくじょう" : "じっけん",
              pos: "名詞",
              lookupCount: 1,
              occurrenceCount: 2,
            },
          ],
        });
        sentencesImported += 1;
      }
      return {
        worksCreated,
        sessionsCreated: sentencesImported > 0 ? 1 : 0,
        sentencesImported,
        duplicatesSkipped: 0,
        miningLinksCreated: sentencesImported > 0 ? 1 : 0,
        invalidatedDates: sentencesImported > 0 ? [today] : [],
      };
    },

    async exportFullBackup() {
      const snapshot = {
        kyaruMockBackup: 1,
        works: Array.from(works.values()),
        units: Array.from(units.values()),
        tags: Array.from(tags.values()),
        workTags: Array.from(workTags.entries()),
        sessions: [...sessions],
        goals: Array.from(goals.entries()),
      };
      const json = JSON.stringify(snapshot);
      const bytes = new TextEncoder().encode(json);
      let bin = "";
      for (const b of bytes) bin += String.fromCharCode(b);
      const zipBase64 = btoa(bin);
      const stamp = today.replace(/-/g, "");
      return {
        filename: `kyaru-backup-${stamp}.zip`,
        mimeType: "application/zip",
        zipBase64,
        byteLength: bytes.length,
        worksCount: works.size,
        sessionsCount: sessions.length,
        coversCount: coverMap.size,
      };
    },

    async importFullBackup(zipBase64: string) {
      const cleaned = zipBase64.replace(/^data:[^;]+;base64,/, "").replace(/\s+/g, "");
      if (!cleaned) {
        throw new Error("Backup archive is empty");
      }
      let parsed: {
        kyaruMockBackup?: number;
        works?: Work[];
        units?: Unit[];
        tags?: Tag[];
        workTags?: [string, string[]][];
        sessions?: Array<(typeof sessions)[number]>;
        goals?: [string, GoalInput][];
      };
      try {
        const bin = atob(cleaned);
        const bytes = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i += 1) {
          bytes[i] = bin.charCodeAt(i);
        }
        parsed = JSON.parse(new TextDecoder().decode(bytes));
      } catch {
        throw new Error("Corrupt backup payload");
      }
      if (parsed.kyaruMockBackup !== 1 || !Array.isArray(parsed.works)) {
        throw new Error("Invalid backup manifest");
      }
      works.clear();
      for (const w of parsed.works) works.set(w.uid, w);
      units.clear();
      for (const u of parsed.units ?? []) units.set(u.uid, u);
      tags.clear();
      for (const t of parsed.tags ?? []) tags.set(t.uid, t);
      workTags.clear();
      for (const [k, v] of parsed.workTags ?? []) workTags.set(k, v);
      sessions.splice(0, sessions.length, ...(parsed.sessions ?? []));
      if (Array.isArray(parsed.goals)) {
        goals.clear();
        for (const [k, v] of parsed.goals) goals.set(k, v);
      }
      return {
        worksCount: works.size,
        unitsCount: units.size,
        sessionsCount: sessions.length,
        readingEventsCount: mockSentences.length,
        coversRestored: coverMap.size,
        emergencyBackupFilename: `kyaru-emergency-pre-restore-${today.replace(/-/g, "")}.zip`,
      };
    },

    async exportMediaCsv() {
      const header =
        "title,variant,category,subcategory,status,tracking_status,language,description,character_count_target,unit_count_target,tags,extra_data";
      const esc = (v: string) =>
        /[",\r\n]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v;
      const ordered = Array.from(works.values()).sort(
        (a, b) => a.title.localeCompare(b.title) || a.variant.localeCompare(b.variant),
      );
      const lines = [header];
      for (const w of ordered) {
        const tagTokens = (workTags.get(w.uid) ?? [])
          .map((id) => tags.get(id))
          .filter((t): t is Tag => Boolean(t))
          .map((t) => `${t.namespace}:${t.name}`)
          .sort();
        const extraSorted: Record<string, string> = {};
        for (const k of Object.keys(w.extraData).sort()) {
          extraSorted[k] = w.extraData[k];
        }
        lines.push(
          [
            esc(w.title),
            esc(w.variant),
            esc(w.category),
            esc(w.subcategory),
            esc(w.status),
            esc(w.trackingStatus),
            esc(w.language),
            esc(w.description),
            String(w.characterCountTarget),
            String(w.unitCountTarget),
            esc(tagTokens.join("; ")),
            esc(JSON.stringify(extraSorted)),
          ].join(","),
        );
      }
      return {
        filename: `kyaru-library-${today.replace(/-/g, "")}.csv`,
        mimeType: "text/csv;charset=utf-8",
        rowCount: ordered.length,
        content: `${lines.join("\n")}\n`,
      };
    },

    async analyzeActivityCsv(csvContent: string) {
      const lines = csvContent
        .replace(/^\uFEFF/, "")
        .split(/\r?\n/)
        .filter((l) => l.trim().length > 0);
      if (lines.length === 0) {
        throw new Error("Activity log CSV is empty");
      }
      const headers = lines[0].split(",").map((h) => h.trim().toLowerCase());
      const dateIdx = headers.indexOf("date");
      const nameIdx = headers.indexOf("log name");
      if (dateIdx < 0 || nameIdx < 0) {
        throw new Error(
          "Activity log CSV must include 'Date' and 'Log Name' columns",
        );
      }
      const durIdx = headers.indexOf("duration");
      const charsIdx = headers.indexOf("characters");
      const actIdx = headers.indexOf("activity type");
      const defActIdx = headers.indexOf("default activity type");
      const langIdx = headers.indexOf("language");
      const notesIdx = headers.indexOf("notes");
      const varIdx = headers.indexOf("media variant");
      const rows = lines.slice(1).map((line, i) => {
        const cols = line.split(",");
        const title = (cols[nameIdx] ?? "").trim();
        const variant = varIdx >= 0 ? (cols[varIdx] ?? "").trim() : "";
        const notes = notesIdx >= 0 ? (cols[notesIdx] ?? "").trim() : "";
        const rawCat = (
          (actIdx >= 0 ? cols[actIdx] : "") ||
          (defActIdx >= 0 ? cols[defActIdx] : "") ||
          "Reading"
        ).trim();
        const category = (
          ["Watching", "Listening", "Reading", "Playing"].includes(rawCat)
            ? rawCat
            : "Reading"
        ) as MediaCategory;
        const workExists = Boolean(findWorkByIdentity(works, title, variant));
        return {
          rowIndex: i + 1,
          date: (cols[dateIdx] ?? "").trim(),
          title,
          variant,
          category,
          durationMinutes: Number((durIdx >= 0 ? cols[durIdx] : "0") || 0),
          characters: Number((charsIdx >= 0 ? cols[charsIdx] : "0") || 0),
          language: (langIdx >= 0 ? cols[langIdx] : "Japanese").trim() || "Japanese",
          notes,
          workExists,
          isDuplicate: false,
          hasGsmSyncMarker: notes.includes("[GSM sync:"),
        };
      });
      const missingWorks = Array.from(
        new Set(
          rows
            .filter((r) => !r.workExists)
            .map((r) => (r.variant ? `${r.title} (${r.variant})` : r.title)),
        ),
      );
      return {
        totalRows: rows.length,
        importableCount: rows.length,
        duplicateCount: 0,
        missingWorksCount: missingWorks.length,
        missingWorks,
        rows,
      };
    },

    async applyActivityCsv(req) {
      const analysis = await this.analyzeActivityCsv(req.csvContent);
      let createdWorksCount = 0;
      let importedCount = 0;
      let skippedMissingWorks = 0;
      for (const row of analysis.rows) {
        let w = findWorkByIdentity(works, row.title, row.variant);
        if (!w) {
          if (!req.createMissingWorks) {
            skippedMissingWorks += 1;
            continue;
          }
          const created = await this.createWork({
            title: row.title,
            variant: row.variant,
            category: row.category,
            subcategory: "Unknown",
            status: "Active",
            trackingStatus: "Ongoing",
            language: row.language,
            description: "",
            characterCountTarget: 0,
            unitCountTarget: 0,
            tagUids: [],
            extraData: {},
          });
          w = created.work;
          createdWorksCount += 1;
        }
        const secs = row.durationMinutes * 60;
        sessions.push({
          uid: nextUid("sess"),
          workUid: w.uid,
          workTitle: w.title,
          workVariant: w.variant,
          unitUid: null,
          unitLabel: null,
          source: "csv:kechimochi",
          category: row.category,
          workCategory: w.category,
          subcategory: w.subcategory,
          anchorDate: row.date,
          datePrecision: "day",
          activeReadingSeconds: secs,
          lookupSeconds: 0,
          mediaDurationSeconds:
            row.category === "Watching" || row.category === "Listening" ? secs : 0,
          charactersRead: row.characters,
          pagesRead: 0,
          lookupsCount: 0,
          cardsMined: 0,
          notes: row.notes,
          isEventBacked: false,
          updatedAt: Date.now(),
        });
        importedCount += 1;
      }
      return {
        importedCount,
        skippedDuplicates: 0,
        skippedMissingWorks,
        createdWorksCount,
      };
    },

    async analyzeMediaCsv(csvContent: string) {
      return analyzeMockCsvRows(csvContent, works, tags, workTags).analysis;
    },

    async applyMediaCsv(req) {
      const { parsed } = analyzeMockCsvRows(req.csvContent, works, tags, workTags);
      const rowMap = new Map(
        parsed.map((r) => [csvIdentityKey(r.title, r.variant), r]),
      );

      // Phase 1: Validate every OCC reviewToken strictly before mutating any state.
      for (const sel of req.selections) {
        const title = sel.title.trim();
        const variant = sel.variant.trim();
        const key = csvIdentityKey(title, variant);
        const csvRow = rowMap.get(key);
        if (!csvRow) {
          throw new Error(`Row ('${title}', '${variant}') not found in CSV payload`);
        }
        const existing = findWorkByIdentity(works, title, variant);
        if (sel.action === "create") {
          if (existing) {
            throw new Error(`Work ('${title}', '${variant}') already exists (OCC conflict)`);
          }
          const expected = computeMockCsvReviewToken(csvRow.title, csvRow.variant, null);
          if (sel.reviewToken !== expected) {
            throw new Error(`Stale reviewToken for new work ('${title}', '${variant}')`);
          }
        } else {
          if (!existing) {
            throw new Error(`Work ('${title}', '${variant}') no longer exists`);
          }
          const existingFields = buildMockCsvFields(existing, tags, workTags);
          const expected = computeMockCsvReviewToken(csvRow.title, csvRow.variant, {
            fields: existingFields,
            updatedAt: existing.updatedAt,
          });
          if (sel.reviewToken !== expected) {
            throw new Error(
              `Concurrent edit detected on ('${title}', '${variant}'); please re-analyze CSV`,
            );
          }
        }
      }

      // Phase 2: Apply mutations cleanly.
      const ts = Date.now();
      let createdCount = 0;
      let overwrittenCount = 0;
      let mergedCount = 0;
      let keptCount = 0;

      const ensureTagIds = (tokens: string[]): string[] => {
        const ids: string[] = [];
        for (const tok of tokens) {
          const idx = tok.indexOf(":");
          const ns = (
            idx > 0 && ["genre", "tag", "custom"].includes(tok.slice(0, idx).trim())
              ? tok.slice(0, idx).trim()
              : "tag"
          ) as Tag["namespace"];
          const name = (idx > 0 ? tok.slice(idx + 1) : tok).trim();
          if (!name) continue;
          let found = Array.from(tags.values()).find(
            (t) => t.namespace === ns && t.name.toLowerCase() === name.toLowerCase(),
          );
          if (!found) {
            const uid = nextUid("tag");
            found = {
              uid,
              namespace: ns,
              name,
              color: "#6366f1",
              updatedAt: ts,
              updatedByDeviceId: "mock-device",
            };
            tags.set(uid, found);
          }
          if (!ids.includes(found.uid)) ids.push(found.uid);
        }
        return ids;
      };

      for (const sel of req.selections) {
        const title = sel.title.trim();
        const variant = sel.variant.trim();
        const row = rowMap.get(csvIdentityKey(title, variant))!;
        const existing = findWorkByIdentity(works, title, variant);

        if (sel.action === "create") {
          const uid = nextUid("work");
          works.set(uid, {
            uid,
            title: row.title,
            variant: row.variant,
            category: row.fields.category,
            subcategory: row.fields.subcategory,
            status: row.fields.status,
            trackingStatus: row.fields.trackingStatus,
            language: row.fields.language,
            description: row.fields.description,
            coverBlobSha256: null,
            characterCountTarget: row.fields.characterCountTarget,
            unitCountTarget: row.fields.unitCountTarget,
            extraData: { ...row.fields.extraData },
            createdAt: ts,
            updatedAt: ts,
            updatedByDeviceId: "mock-device",
          });
          workTags.set(uid, ensureTagIds(row.fields.tags));
          createdCount += 1;
        } else if (sel.action === "keep_existing") {
          keptCount += 1;
        } else if (sel.action === "overwrite" && existing) {
          const nextExtra = { ...row.fields.extraData };
          if (existing.extraData.gsm_sync !== undefined && nextExtra.gsm_sync === undefined) {
            nextExtra.gsm_sync = existing.extraData.gsm_sync;
          }
          works.set(existing.uid, {
            ...existing,
            category: row.fields.category,
            subcategory: row.fields.subcategory,
            status: row.fields.status,
            trackingStatus: row.fields.trackingStatus,
            language: row.fields.language,
            description: row.fields.description,
            characterCountTarget: row.fields.characterCountTarget,
            unitCountTarget: row.fields.unitCountTarget,
            extraData: nextExtra,
            updatedAt: ts,
          });
          workTags.set(existing.uid, ensureTagIds(row.fields.tags));
          overwrittenCount += 1;
        } else if (sel.action === "merge_non_empty" && existing) {
          const nextExtra = { ...existing.extraData };
          for (const [k, v] of Object.entries(row.fields.extraData)) {
            if (!(k in nextExtra) || (nextExtra[k] === "" && v !== "")) {
              nextExtra[k] = v;
            }
          }
          works.set(existing.uid, {
            ...existing,
            subcategory:
              existing.subcategory === "Unknown" && row.fields.subcategory !== "Unknown"
                ? row.fields.subcategory
                : existing.subcategory,
            description:
              !existing.description.trim() && row.fields.description.trim()
                ? row.fields.description
                : existing.description,
            characterCountTarget:
              existing.characterCountTarget === 0
                ? row.fields.characterCountTarget
                : existing.characterCountTarget,
            unitCountTarget:
              existing.unitCountTarget === 0
                ? row.fields.unitCountTarget
                : existing.unitCountTarget,
            extraData: nextExtra,
            updatedAt: ts,
          });
          const mergedTagSet = new Set([
            ...(workTags.get(existing.uid) ?? []),
            ...ensureTagIds(row.fields.tags),
          ]);
          workTags.set(existing.uid, Array.from(mergedTagSet));
          mergedCount += 1;
        }
      }

      return { createdCount, overwrittenCount, mergedCount, keptCount };
    },

    async getSyncStatus() {
      return buildMockSyncStatus();
    },

    async updateSyncConfig(config) {
      mockSyncConfig = {
        enabled: config.enabled,
        transportKind: config.transportKind,
        profileId: config.profileId.trim() || "default",
        localFolderPath: config.localFolderPath.trim(),
        syncCovers: config.syncCovers,
        syncMediaPolicy: config.syncMediaPolicy ?? "auto_novels_ondemand_manga",
        syncPreferences: config.syncPreferences ?? true,
        syncMediaServers: config.syncMediaServers ?? false,
        syncJimaku: config.syncJimaku ?? false,
        autoSyncIntervalMinutes: config.autoSyncIntervalMinutes,
      };
      return buildMockSyncStatus();
    },

    async testSyncConnection(config) {
      const target = config ?? mockSyncConfig;
      if (!target.enabled || target.transportKind === "disabled") {
        throw new Error("Sync transport is disabled");
      }
      if (target.transportKind === "local_folder" && !target.localFolderPath.trim()) {
        throw new Error("Local folder path is required");
      }
      if (target.transportKind === "google_drive" && !mockGoogleDriveAuth.connected) {
        throw new Error("Google Drive is not connected");
      }
      return {
        ok: true,
        message: `Connected cleanly to mock ${target.transportKind} target for profile '${target.profileId || "default"}'.`,
        remoteManifestFound: mockRemoteGeneration !== null,
        remoteGeneration: mockRemoteGeneration,
        remoteFilesCount: mockRemoteGeneration !== null ? 4 : 0,
      };
    },

    async runSync() {
      if (!mockSyncConfig.enabled || mockSyncConfig.transportKind === "disabled") {
        throw new Error("Multi-device sync is disabled");
      }
      if (mockSyncConfig.transportKind === "google_drive" && !mockGoogleDriveAuth.connected) {
        throw new Error("Google Drive is not connected");
      }
      mockRemoteGeneration = (mockRemoteGeneration ?? 0) + 1;
      mockLastSyncAtMs = Date.now();
      mockRemoteBackupState = Array.from(works.values()).map((w) => ({ ...w }));
      return {
        status: buildMockSyncStatus(),
        pushedGeneration: mockRemoteGeneration,
        pulledChunks: 0,
        pushedChunks: 1,
        invalidatedDates: [today],
        localChanged: false,
        pulledWorks: 0,
        pulledSessions: 0,
        autoMergedDuplicates: 0,
        uploadedMediaBlobs: 0,
        downloadedMediaBlobs: 0,
      };
    },

    async replaceLocalFromRemote() {
      if (mockRemoteBackupState) {
        works.clear();
        for (const w of mockRemoteBackupState) works.set(w.uid, { ...w });
      }
      mockLastSyncAtMs = Date.now();
      return {
        status: buildMockSyncStatus(),
        pushedGeneration: null,
        pulledChunks: 1,
        pushedChunks: 0,
        invalidatedDates: [today],
        localChanged: true,
        pulledWorks: works.size,
        pulledSessions: 0,
        autoMergedDuplicates: 0,
        uploadedMediaBlobs: 0,
        downloadedMediaBlobs: 0,
      };
    },

    async forcePublishLocal() {
      mockRemoteGeneration = (mockRemoteGeneration ?? 0) + 1;
      mockLastSyncAtMs = Date.now();
      mockRemoteBackupState = Array.from(works.values()).map((w) => ({ ...w }));
      return {
        status: buildMockSyncStatus(),
        pushedGeneration: mockRemoteGeneration,
        pulledChunks: 0,
        pushedChunks: 1,
        invalidatedDates: [],
        localChanged: false,
        pulledWorks: 0,
        pulledSessions: 0,
        autoMergedDuplicates: 0,
        uploadedMediaBlobs: 0,
        downloadedMediaBlobs: 0,
      };
    },

    async updateGoogleDriveOAuthConfig(config) {
      const trimmedClientId = config.clientId.trim();
      mockGoogleDriveAuth = {
        ...mockGoogleDriveAuth,
        customClientId: trimmedClientId,
        hasCustomClientSecret:
          config.clientSecret !== undefined && config.clientSecret !== null
            ? config.clientSecret.trim().length > 0
            : mockGoogleDriveAuth.hasCustomClientSecret,
        oauthProjectId:
          extractMockOauthProjectId(trimmedClientId) ??
          (trimmedClientId.length > 0 ? null : "123456789012"),
      };
      mockGoogleDriveAuth.oauthConfigured = true;
      mockGoogleDriveAuth.credentialSource =
        mockGoogleDriveAuth.customClientId.length > 0 ? "custom" : "env";
      return buildMockSyncStatus();
    },

    async startGoogleDriveAuth() {
      const expiresAtMs = Date.now() + 300_000;
      mockGoogleDriveAuth = {
        ...mockGoogleDriveAuth,
        connected: true,
        accountEmail: "demo@gmail.com",
        accountName: "Kyaru Demo",
        tokenExpiresAtMs: Date.now() + 3_600_000,
        oauthConfigured: true,
        hoshiDriveScopeGranted: true,
        authFlowState: "succeeded",
        authFlowError: null,
      };
      return {
        authUrl: "https://accounts.google.com/o/oauth2/v2/auth?mock=1",
        redirectUri: "http://127.0.0.1:41234/oauth2/callback",
        expiresAtMs,
        openedBrowser: true,
      };
    },

    async cancelGoogleDriveAuth() {
      mockGoogleDriveAuth = {
        ...mockGoogleDriveAuth,
        authFlowState: "idle",
        authFlowError: null,
      };
      return buildMockSyncStatus();
    },

    async disconnectGoogleDrive() {
      mockGoogleDriveAuth = {
        ...mockGoogleDriveAuth,
        connected: false,
        accountEmail: null,
        accountName: null,
        tokenExpiresAtMs: null,
        hoshiDriveScopeGranted: false,
        authFlowState: "idle",
        authFlowError: null,
      };
      return buildMockSyncStatus();
    },

    async downloadSyncedUnitMedia(unitUid: string): Promise<DownloadSyncedMediaResult> {
      const unit = units.get(unitUid);
      if (!unit) {
        throw new Error(`Unit not found: ${unitUid}`);
      }
      const work = works.get(unit.workUid);
      const parsedProgress = parseUnitReaderProgress(unit.readerProgressJson);
      const isManga =
        parsedProgress.activeSurface === "manga" ||
        Boolean(parsedProgress.manga) ||
        (work ? isMangaSubcategory(work.subcategory) : false);
      const cloudEntry = mockCloudMedia.get(unitUid);
      const sha =
        unit.mediaAssetSha256?.trim() ||
        cloudEntry?.sha256 ||
        computeMockSha256Hex(new TextEncoder().encode(`cloud:${unitUid}`));
      const ext = isManga ? "cbz" : "epub";
      const totalBytes = cloudEntry?.sizeBytes ?? (isManga ? 4_400_000 : 1_250_000);
      const mokuroSha =
        cloudEntry?.mokuroSha256 ?? (isManga ? `mokuro-${sha.slice(0, 16)}` : null);

      const emit = (bytesTransferred: number) => {
        const evt: SyncTransferProgress = {
          unitUid,
          sha256: sha,
          bytesTransferred,
          totalBytes,
        };
        for (const listener of mediaDownloadProgressListeners) {
          listener(evt);
        }
      };

      emit(Math.round(totalBytes * 0.35));
      emit(Math.round(totalBytes * 0.75));
      emit(totalBytes);

      const mediaAssetUri = `managed://${sha}.${ext}`;
      const mokuroAssetUri = mokuroSha ? `managed://${mokuroSha}.mokuro` : null;

      let nextProgressJson = unit.readerProgressJson;
      if (mokuroAssetUri) {
        const nextProgress: UnitReaderProgress = {
          ...parsedProgress,
          schemaVersion: 1,
          activeSurface: "manga",
          manga: {
            currentPage: parsedProgress.manga?.currentPage ?? 1,
            totalPages: parsedProgress.manga?.totalPages ?? Math.max(1, unit.pageCount),
            pageMode: parsedProgress.manga?.pageMode ?? "single",
            readingDirection: parsedProgress.manga?.readingDirection ?? "rtl",
            zoomMode: parsedProgress.manga?.zoomMode ?? "fit_screen",
            firstPageSingle: parsedProgress.manga?.firstPageSingle ?? true,
            mokuroVisible: parsedProgress.manga?.mokuroVisible ?? true,
            mokuroDisplayMode: parsedProgress.manga?.mokuroDisplayMode ?? "hover",
            mokuroAssetUri,
          },
          updatedAt: Date.now(),
        };
        nextProgressJson = JSON.stringify(nextProgress);
      }

      invalidateMockEpub(unitUid);
      invalidateMockManga(unitUid);
      units.set(unitUid, {
        ...unit,
        mediaAssetUri,
        mediaAssetSha256: sha,
        readerProgressJson: nextProgressJson,
        updatedAt: Date.now(),
      });
      mockCloudMedia.delete(unitUid);

      return {
        unitUid,
        mediaAssetUri,
        mediaAssetSha256: sha,
        mokuroAssetUri,
        bytesDownloaded: totalBytes,
      };
    },

    async subscribeMediaDownloadProgress(cb) {
      mediaDownloadProgressListeners.add(cb);
      return () => {
        mediaDownloadProgressListeners.delete(cb);
      };
    },

    async inspectUnitMediaAsset(unitUid: string): Promise<MediaAssetInfo> {
      const unit = units.get(unitUid);
      if (!unit) {
        throw new Error(`Unit not found: ${unitUid}`);
      }
      return buildMockAssetInfo(unit);
    },

    async bindUnitLocalMedia(
      unitUid: string,
      localPath: string,
    ): Promise<MediaAssetInfo> {
      const unit = units.get(unitUid);
      if (!unit) {
        throw new Error(`Unit not found: ${unitUid}`);
      }
      const trimmed = localPath.trim();
      if (!trimmed) {
        throw new Error("Local media file path cannot be empty");
      }
      const meta = inferMockAssetMeta(trimmed);
      if (!meta) {
        throw new Error(`Unsupported media file extension for '${trimmed}'`);
      }
      mockMediaBlobs.delete(unitUid);
      invalidateMockManga(unitUid);
      let backfilledTitle = unit.title;
      if (meta.assetKind === "epub" && !backfilledTitle.trim()) {
        const stem = trimmed.replace(/^.*[\\/]/, "").replace(/\.[^.]+$/, "");
        backfilledTitle = cleanEpubTitle(
          stem,
          null,
          getMockEpubStripOptions(),
        ).cleaned;
      }
      const updated: Unit = {
        ...unit,
        title: backfilledTitle,
        mediaAssetUri: trimmed,
        mediaAssetSha256: computeMockSha256Hex(new TextEncoder().encode(trimmed)),
        updatedAt: Date.now(),
      };
      units.set(unitUid, updated);
      return buildMockAssetInfo(updated);
    },

    async bindUnitStreamMedia(
      unitUid: string,
      streamUrl: string,
    ): Promise<MediaAssetInfo> {
      const unit = units.get(unitUid);
      if (!unit) {
        throw new Error(`Unit not found: ${unitUid}`);
      }
      const trimmed = streamUrl.trim();
      let parsedUrl: URL;
      try {
        parsedUrl = new URL(trimmed);
      } catch {
        throw new Error("Invalid stream URL");
      }
      if (parsedUrl.protocol !== "http:" && parsedUrl.protocol !== "https:") {
        throw new Error("Stream URL must use http:// or https://");
      }
      mockMediaBlobs.delete(unitUid);
      invalidateMockManga(unitUid);
      const updated: Unit = {
        ...unit,
        mediaAssetUri: parsedUrl.toString(),
        mediaAssetSha256: null,
        updatedAt: Date.now(),
      };
      units.set(unitUid, updated);
      return buildMockAssetInfo(updated);
    },

    async uploadUnitMediaFile(
      unitUid: string,
      fileName: string,
      bytes: Uint8Array,
    ): Promise<MediaAssetInfo> {
      const unit = units.get(unitUid);
      if (!unit) {
        throw new Error(`Unit not found: ${unitUid}`);
      }
      if (bytes.length === 0) {
        throw new Error("Uploaded media file cannot be empty");
      }
      const meta = inferMockAssetMeta(fileName);
      if (!meta) {
        throw new Error(`Unsupported media file type for '${fileName}'`);
      }
      const sha = computeMockSha256Hex(bytes);
      const managedUri = `managed://${sha}.${meta.ext}`;
      const copyBytes = new Uint8Array(bytes);
      const objectUrl =
        typeof URL.createObjectURL === "function"
          ? URL.createObjectURL(new Blob([copyBytes as BlobPart], { type: meta.mimeType }))
          : `mock://blob/${sha}.${meta.ext}`;
      invalidateMockEpub(unitUid);
      invalidateMockManga(unitUid);
      mockMediaBlobs.set(unitUid, {
        objectUrl,
        sizeBytes: copyBytes.length,
        fileName,
        mimeType: meta.mimeType,
        assetKind: meta.assetKind,
        bytes: copyBytes,
      });

      let backfilledTitle = unit.title;
      let backfilledChars = unit.characterCount;
      let backfilledPages = unit.pageCount;
      if (meta.assetKind === "epub" && (!backfilledTitle.trim() || backfilledChars <= 0)) {
        try {
          const parsed = await parseUploadedEpubInBrowser(
            unitUid,
            copyBytes,
            fileName,
            getMockEpubStripOptions(),
          );
          if (!backfilledTitle.trim() && parsed.manifest.title.trim()) {
            backfilledTitle = parsed.manifest.title.trim();
          }
          if (backfilledChars <= 0 && parsed.manifest.totalChars > 0) {
            backfilledChars = parsed.manifest.totalChars;
          }
        } catch {
          // Leave existing metadata untouched on malformed EPUB upload
        }
      } else if (
        meta.assetKind === "manga" &&
        /\.(cbz|zip)$/i.test(fileName) &&
        (!backfilledTitle.trim() || backfilledPages <= 0 || backfilledChars <= 0)
      ) {
        try {
          const parsed = await parseMockMangaZipBytes(
            unitUid,
            fileName,
            copyBytes,
            getMockEpubStripOptions(),
          );
          if (!backfilledTitle.trim() && parsed.manifest.title.trim()) {
            backfilledTitle = parsed.manifest.title.trim();
          }
          if (backfilledPages <= 0 && parsed.manifest.pageCount > 0) {
            backfilledPages = parsed.manifest.pageCount;
          }
          if (backfilledChars <= 0 && parsed.manifest.totalChars > 0) {
            backfilledChars = parsed.manifest.totalChars;
          }
        } catch {
          // Leave existing metadata untouched on malformed CBZ upload
        }
      }

      const updated: Unit = {
        ...unit,
        title: backfilledTitle,
        characterCount: backfilledChars,
        pageCount: backfilledPages,
        mediaAssetUri: managedUri,
        mediaAssetSha256: sha,
        updatedAt: Date.now(),
      };
      units.set(unitUid, updated);
      return buildMockAssetInfo(updated);
    },

    async unbindUnitMedia(unitUid: string): Promise<Unit> {
      const unit = units.get(unitUid);
      if (!unit) {
        throw new Error(`Unit not found: ${unitUid}`);
      }
      invalidateMockEpub(unitUid);
      invalidateMockManga(unitUid);
      mockMediaBlobs.delete(unitUid);
      const updated: Unit = {
        ...unit,
        mediaAssetUri: null,
        mediaAssetSha256: null,
        updatedAt: Date.now(),
      };
      units.set(unitUid, updated);
      return { ...updated };
    },

    async relinkWorkMediaFolder(
      workUid: string,
      folderPath: string,
    ): Promise<RelinkWorkAssetsResult> {
      const work = works.get(workUid);
      if (!work) {
        throw new Error(`Work not found: ${workUid}`);
      }
      const cleanFolder = folderPath.trim().replace(/[\\/]+$/, "");
      if (!cleanFolder) {
        throw new Error("Folder path cannot be empty");
      }
      const workUnits = Array.from(units.values())
        .filter((u) => u.workUid === workUid)
        .sort((a, b) => a.sortIndex - b.sortIndex);
      const ext =
        work.category === "Watching"
          ? "mkv"
          : work.category === "Listening"
            ? "mp3"
            : work.subcategory.toLowerCase().includes("manga")
              ? "cbz"
              : "epub";

      const matches: RelinkWorkAssetsResult["matches"] = [];
      const unmatchedUnitUids: string[] = [];
      let skippedCount = 0;

      for (const u of workUnits) {
        if (
          u.mediaAssetUri &&
          (u.mediaAssetUri.startsWith("managed://") ||
            /^https?:\/\//i.test(u.mediaAssetUri))
        ) {
          skippedCount += 1;
          continue;
        }
        const label = u.numberLabel || String(u.sortIndex);
        const fileName = `${work.title}_${label}.${ext}`;
        const fullPath = `${cleanFolder}/${fileName}`;
        const sha =
          u.mediaAssetSha256 ??
          computeMockSha256Hex(new TextEncoder().encode(fullPath));
        const updated: Unit = {
          ...u,
          mediaAssetUri: fullPath,
          mediaAssetSha256: sha,
          updatedAt: Date.now(),
        };
        units.set(u.uid, updated);
        matches.push({
          unitUid: u.uid,
          matchedBy: u.mediaAssetSha256 ? "sha256" : "number_label",
          fileName,
          mediaAssetUri: fullPath,
          mediaAssetSha256: sha,
        });
      }

      return {
        workUid,
        folderPath: cleanFolder,
        matchedCount: matches.length,
        skippedCount,
        unmatchedUnitUids,
        matches,
      };
    },

    async saveUnitReaderProgress(
      input: SaveUnitReaderProgressInput,
    ): Promise<Unit> {
      const unit = units.get(input.unitUid);
      if (!unit) {
        throw new Error(`Unit not found: ${input.unitUid}`);
      }
      let existingLastOpened: number | null = null;
      try {
        const parsedPrev = JSON.parse(unit.readerProgressJson || "{}") as Partial<UnitReaderProgress>;
        if (typeof parsedPrev.lastOpenedAt === "number") {
          existingLastOpened = parsedPrev.lastOpenedAt;
        }
      } catch {
        // ignore invalid existing json
      }
      const now = Date.now();
      let pct =
        typeof input.progress.percentComplete === "number" &&
        Number.isFinite(input.progress.percentComplete)
          ? input.progress.percentComplete
          : 0;
      if (pct <= 0) {
        if (input.progress.epub?.bookmark) {
          pct = input.progress.epub.bookmark.progress * 100;
        } else if (
          input.progress.manga &&
          input.progress.manga.totalPages > 0
        ) {
          pct =
            (input.progress.manga.currentPage / input.progress.manga.totalPages) *
            100;
        } else if (
          input.progress.playback &&
          input.progress.playback.durationSeconds > 0
        ) {
          pct =
            (input.progress.playback.positionSeconds /
              input.progress.playback.durationSeconds) *
            100;
        }
      }
      pct = Math.max(0, Math.min(100, pct));

      const normalizedProgress: UnitReaderProgress = {
        ...input.progress,
        schemaVersion: 1,
        percentComplete: pct,
        updatedAt: now,
        lastOpenedAt: input.markOpened
          ? now
          : (input.progress.lastOpenedAt ?? existingLastOpened),
      };

      const nextStatus =
        input.autoSetOngoing &&
        unit.trackingStatus === "Not Started" &&
        (pct > 0 || Boolean(input.markOpened))
          ? "Ongoing"
          : unit.trackingStatus;

      const updated: Unit = {
        ...unit,
        readerProgressJson: JSON.stringify(normalizedProgress),
        trackingStatus: nextStatus,
        updatedAt: now,
      };
      units.set(unit.uid, updated);
      return { ...updated };
    },

    async listContinueImmersion(
      limit = 8,
    ): Promise<ContinueImmersionEntry[]> {
      const entries: ContinueImmersionEntry[] = [];
      for (const u of units.values()) {
        const work = works.get(u.workUid);
        if (!work || work.status !== "Active") continue;
        if (u.trackingStatus === "Complete" || u.trackingStatus === "Dropped") {
          continue;
        }
        const hasAsset = Boolean(u.mediaAssetUri && u.mediaAssetUri.trim() !== "");
        const trimmedJson = (u.readerProgressJson || "").trim();
        const hasProgress = trimmedJson !== "" && trimmedJson !== "{}";
        if (!hasAsset && !hasProgress) continue;

        let progress: UnitReaderProgress = {
          schemaVersion: 1,
          percentComplete: 0,
          updatedAt: u.updatedAt,
          lastOpenedAt: null,
        };
        if (hasProgress) {
          try {
            progress = {
              ...progress,
              ...(JSON.parse(trimmedJson) as Partial<UnitReaderProgress>),
            };
          } catch {
            // fallback to default progress
          }
        }
        const lastActivityAt = Math.max(
          progress.lastOpenedAt ?? 0,
          progress.updatedAt ?? 0,
          u.updatedAt,
        );
        entries.push({
          workUid: work.uid,
          workTitle: work.title,
          workVariant: work.variant,
          category: work.category,
          subcategory: work.subcategory,
          coverBlobSha256: work.coverBlobSha256,
          unit: { ...u },
          progress,
          lastActivityAt,
        });
      }
      entries.sort((a, b) => b.lastActivityAt - a.lastActivityAt);
      return entries.slice(0, Math.max(1, Math.min(32, limit)));
    },

    async getReadingBookshelf(): Promise<BookshelfWork[]> {
      const avExtRe = /\.(mp4|m4v|mkv|webm|avi|mov|mp3|m4a|m4b|flac|ogg|opus|wav|aac)(?:[?#]|$)/i;
      const mangaExtRe = /\.(cbz|cbr|zip|pdf|mokuro)(?:[?#]|$)/i;
      const formatUnitLabel = (u: Unit): string => {
        const prefixMap: Record<Unit["unitKind"], string> = {
          volume: "Vol.",
          chapter: "Ch.",
          episode: "Ep.",
          route: "Route",
          part: "Part",
        };
        const prefix = prefixMap[u.unitKind];
        const num = u.numberLabel.trim();
        if (num) return `${prefix} ${num}`;
        if (u.title.trim()) return u.title.trim();
        return prefix;
      };
      const formatAssetBadge = (uri: string, surface: BookshelfSurface): string => {
        const cleaned = uri.split("?")[0].split("#")[0];
        const extMatch = /\.([a-z0-9]+)$/i.exec(cleaned);
        const fmt = extMatch
          ? extMatch[1].toUpperCase()
          : surface === "manga"
            ? "MANGA"
            : "EPUB";
        const src = uri.startsWith("managed://")
          ? "Managed"
          : /^https?:\/\//i.test(uri)
            ? "Stream"
            : "In-Place";
        return `${fmt} · ${src}`;
      };

      const result: BookshelfWork[] = [];
      for (const work of works.values()) {
        if (work.status !== "Active" || work.category !== "Reading") continue;
        const wUnits = Array.from(units.values())
          .filter((u) => u.workUid === work.uid)
          .sort((a, b) => a.sortIndex - b.sortIndex || a.uid.localeCompare(b.uid));

        const acc: Array<{
          unit: BookshelfUnit;
          recency: number;
          shortLabel: string;
          isSyncedUnbound: boolean;
        }> = [];
        for (const u of wUnits) {
          const trimmedUri = u.mediaAssetUri?.trim() || null;
          if (trimmedUri && avExtRe.test(trimmedUri)) {
            continue;
          }
          const isBound = Boolean(trimmedUri);
          let progress: UnitReaderProgress = {
            schemaVersion: 1,
            percentComplete: 0,
            updatedAt: 0,
            lastOpenedAt: null,
          };
          const trimmedJson = (u.readerProgressJson || "").trim();
          if (trimmedJson && trimmedJson !== "{}") {
            try {
              progress = {
                ...progress,
                ...(JSON.parse(trimmedJson) as Partial<UnitReaderProgress>),
              };
            } catch {
              // ignore malformed progress JSON
            }
          }

          const hasSyncedSha = Boolean(u.mediaAssetSha256?.trim());
          const cloudEntry = mockCloudMedia.get(u.uid);
          const cloudAvailable = !isBound && (Boolean(cloudEntry) || hasSyncedSha);
          const hasReaderProgress = Boolean(
            progress.epub ||
              progress.manga ||
              progress.activeSurface === "epub" ||
              progress.activeSurface === "manga",
          );
          const isSyncedUnbound =
            !isBound && (cloudAvailable || hasSyncedSha || hasReaderProgress);

          const surface: BookshelfSurface =
            (trimmedUri && mangaExtRe.test(trimmedUri)) ||
            progress.activeSurface === "manga" ||
            Boolean(progress.manga) ||
            isMangaSubcategory(work.subcategory)
              ? "manga"
              : "epub";

          const cloudSizeBytes = cloudAvailable
            ? (cloudEntry?.sizeBytes ?? (surface === "manga" ? 4_400_000 : 1_250_000))
            : null;
          const cloudMokuroSha256 = cloudAvailable
            ? (cloudEntry?.mokuroSha256 ??
                (surface === "manga"
                  ? `mokuro-${(u.mediaAssetSha256 ?? u.uid).slice(0, 16)}`
                  : null))
            : null;

          let pct = progress.percentComplete ?? 0;
          if (pct <= 0) {
            if (progress.epub?.bookmark) {
              pct = Math.max(0, Math.min(100, progress.epub.bookmark.progress * 100));
            } else if (
              progress.manga &&
              progress.manga.totalPages > 0 &&
              progress.manga.currentPage > 0
            ) {
              pct = Math.max(
                0,
                Math.min(100, (progress.manga.currentPage / progress.manga.totalPages) * 100),
              );
            }
          }
          const isFinished = u.trackingStatus === "Complete" || pct >= 99.9;
          const percentComplete = isFinished ? 100 : Math.max(0, Math.min(100, pct));
          const roundedPct = Math.round(percentComplete);

          let progressLabel: string;
          if (isFinished) {
            progressLabel = "Finished";
          } else if (!isBound && !cloudAvailable && percentComplete <= 0) {
            progressLabel = "No file";
          } else if (percentComplete > 0 || roundedPct > 0) {
            progressLabel = `${roundedPct}%`;
          } else {
            progressLabel = "Unread";
          }

          const recency = Math.max(progress.lastOpenedAt ?? 0, progress.updatedAt ?? 0);
          acc.push({
            unit: {
              uid: u.uid,
              workUid: u.workUid,
              unitKind: u.unitKind,
              sortIndex: u.sortIndex,
              numberLabel: u.numberLabel,
              title: u.title,
              coverBlobSha256: u.coverBlobSha256,
              mediaAssetUri: trimmedUri,
              mediaAssetSha256: u.mediaAssetSha256,
              surface,
              assetBadge: trimmedUri
                ? formatAssetBadge(trimmedUri, surface)
                : isSyncedUnbound && !cloudAvailable
                  ? "Bind file"
                  : null,
              percentComplete,
              progressLabel,
              lastOpenedAt: progress.lastOpenedAt ?? null,
              isBound,
              isFinished,
              cloudAvailable,
              cloudSizeBytes,
              cloudMokuroSha256,
            },
            recency,
            shortLabel: formatUnitLabel(u),
            isSyncedUnbound,
          });
        }

        const bound = acc.filter((item) => item.unit.isBound);
        const syncedUnbound = acc.filter((item) => item.isSyncedUnbound);
        if (bound.length === 0 && syncedUnbound.length === 0) continue;

        const resumePool = bound.length > 0 ? bound : syncedUnbound;
        const unfinishedPool = resumePool.filter((item) => !item.unit.isFinished);
        const candidates = unfinishedPool.length > 0 ? unfinishedPool : resumePool;
        candidates.sort((a, b) => {
          if (b.recency !== a.recency) return b.recency - a.recency;
          return unfinishedPool.length > 0
            ? a.unit.sortIndex - b.unit.sortIndex
            : b.unit.sortIndex - a.unit.sortIndex;
        });
        const resume = candidates[0];
        const allFinished = acc.every((item) => item.unit.isFinished);
        const overallPercentComplete =
          acc.length <= 1
            ? resume.unit.percentComplete
            : Math.max(
                0,
                Math.min(
                  100,
                  acc.reduce((sum, item) => sum + item.unit.percentComplete, 0) / acc.length,
                ),
              );

        let bookmarkSummary: string;
        if (allFinished) {
          bookmarkSummary = "Finished";
        } else if (acc.length <= 1) {
          bookmarkSummary =
            resume.unit.progressLabel !== "Unread" &&
            resume.unit.progressLabel !== "No file"
              ? resume.unit.progressLabel
              : "Unread";
        } else {
          bookmarkSummary = `${resume.shortLabel} · ${resume.unit.progressLabel}`;
        }

        result.push({
          uid: work.uid,
          title: work.title,
          variant: work.variant,
          subcategory: work.subcategory,
          description: work.description,
          coverBlobSha256: work.coverBlobSha256,
          updatedAt: work.updatedAt,
          lastReadAt: resumePool.reduce((max, item) => Math.max(max, item.recency), 0),
          resumeUnitUid: resume.unit.uid,
          resumeUnitLabel: resume.shortLabel,
          overallPercentComplete,
          bookmarkSummary,
          isFinished: allFinished,
          boundUnitCount: bound.length,
          units: acc.map((item) => item.unit),
          webnovelProvider: work.extraData?.webnovel_provider?.trim() || null,
          webnovelUrl: work.extraData?.webnovel_url?.trim() || null,
          webnovelChaptersCount: work.extraData?.webnovel_chapters_count
            ? Number.parseInt(work.extraData.webnovel_chapters_count, 10) || null
            : null,
          webnovelIncludeNotes:
            work.extraData?.webnovel_include_notes !== undefined
              ? work.extraData.webnovel_include_notes !== "false"
              : null,
        });
      }

      result.sort(
        (a, b) =>
          b.lastReadAt - a.lastReadAt ||
          b.updatedAt - a.updatedAt ||
          a.title.localeCompare(b.title),
      );
      return result;
    },

    resolveUnitMediaStreamUrl(
      unitUid: string,
      mediaAssetUri: string | null,
    ): string | null {
      const trimmed = mediaAssetUri?.trim();
      if (!trimmed) return null;
      if (/^(https?|blob|data):/i.test(trimmed)) {
        return trimmed;
      }
      return mockMediaBlobs.get(unitUid)?.objectUrl ?? null;
    },

    async subscribeFileDrop(): Promise<() => void> {
      return () => {};
    },

    async ingestReadingEvents(
      events: ReadingEventInput[],
    ): Promise<LiveStatsSnapshot> {
      const batchCharsBySession = new Map<(typeof sessions)[number], number>();
      for (const ev of events) {
        const work =
          (ev.workUid ? works.get(ev.workUid) : undefined) ??
          Array.from(works.values()).find((w) => w.title === ev.title) ??
          Array.from(works.values())[0];
        if (!work) continue;

        const source = ev.source?.trim() || "live";
        const extId = ev.externalLineId?.trim();
        if (extId) {
          const dedupeKey = `${source}::${extId}`;
          if (seenExternalReadingKeys.has(dedupeKey)) {
            continue;
          }
          seenExternalReadingKeys.add(dedupeKey);
        }

        const unit = ev.unitUid ? units.get(ev.unitUid) : undefined;
        let session = sessions.find(
          (s) =>
            s.anchorDate === today &&
            s.workUid === work.uid &&
            s.source === "live",
        );
        if (!session) {
          session = {
            uid: nextUid("sess"),
            workUid: work.uid,
            workTitle: work.title,
            workVariant: work.variant,
            unitUid: unit?.uid ?? null,
            unitLabel: unit ? `#${unit.numberLabel}` : null,
            source: "live",
            category: ev.category ?? work.category,
            workCategory: work.category,
            subcategory: ev.subcategory ?? work.subcategory,
            anchorDate: today,
            datePrecision: "day",
            activeReadingSeconds: 15,
            lookupSeconds: 0,
            mediaDurationSeconds: 0,
            charactersRead: 0,
            pagesRead: 0,
            lookupsCount: 0,
            cardsMined: 0,
            notes: "",
            isEventBacked: true,
            updatedAt: Date.now(),
          };
          sessions.unshift(session);
        }
        const cleanChars = ev.rawText.replace(/[\s\u3000]+/g, "").length;
        const tsMs = ev.timestampMs ?? Date.now();
        session.charactersRead += cleanChars;
        session.pagesRead += Math.max(0, ev.pagesDelta ?? 0);
        session.updatedAt = Date.now();
        batchCharsBySession.set(
          session,
          (batchCharsBySession.get(session) ?? 0) + cleanChars,
        );
        if (cleanChars > 0) {
          mockSentences.unshift({
            uid: nextUid("sent"),
            sessionUid: session.uid,
            workUid: work.uid,
            workTitle: work.title,
            unitUid: unit?.uid ?? null,
            unitLabel: unit ? `#${unit.numberLabel}` : null,
            timestampMs: tsMs,
            logicalDate: today,
            rawText: ev.rawText,
            cleanedCharCount: cleanChars,
            source,
            tokenized: false,
            uniqueWordCount: 0,
            knownWordCount: 0,
            unknownWordCount: 0,
            readabilityBucket: "untokenized",
            isMined: false,
            ankiNoteIds: [],
            unknownWords: [],
          });
        }
      }
      for (const [session, batchChars] of batchCharsBySession) {
        if (batchChars > 0) {
          session.activeReadingSeconds += Math.min(
            120,
            Math.max(1, Math.round(batchChars / 10)),
          );
        }
      }
      notifyLiveListeners();
      return buildLiveStats();
    },

    async ingestHeartbeat(
      heartbeat: HeartbeatEventInput,
    ): Promise<LiveStatsSnapshot> {
      const work =
        (heartbeat.workUid ? works.get(heartbeat.workUid) : undefined) ??
        Array.from(works.values())[0];
      if (work) {
        let session = sessions.find(
          (s) =>
            s.anchorDate === today &&
            s.workUid === work.uid &&
            s.source === "live",
        );
        if (!session) {
          const unit = heartbeat.unitUid ? units.get(heartbeat.unitUid) : undefined;
          session = {
            uid: nextUid("sess"),
            workUid: work.uid,
            workTitle: work.title,
            workVariant: work.variant,
            unitUid: unit?.uid ?? null,
            unitLabel: unit ? `#${unit.numberLabel}` : null,
            source: "live",
            category: heartbeat.category ?? work.category,
            workCategory: work.category,
            subcategory: work.subcategory,
            anchorDate: today,
            datePrecision: "day",
            activeReadingSeconds: 0,
            lookupSeconds: 0,
            mediaDurationSeconds: 0,
            charactersRead: 0,
            pagesRead: 0,
            lookupsCount: 0,
            cardsMined: 0,
            notes: "",
            isEventBacked: true,
            updatedAt: Date.now(),
          };
          sessions.unshift(session);
        }
        if (!heartbeat.paused && (heartbeat.focused ?? true)) {
          session.activeReadingSeconds += Math.max(
            0,
            Math.round(heartbeat.wallDeltaMs / 1000),
          );
          session.mediaDurationSeconds += Math.max(
            0,
            Math.round((heartbeat.mediaDurationDeltaMs ?? heartbeat.wallDeltaMs) / 1000),
          );
        }
        session.updatedAt = Date.now();
      }
      notifyLiveListeners();
      return buildLiveStats();
    },

    async ingestBreakEvent(): Promise<LiveStatsSnapshot> {
      notifyLiveListeners();
      return buildLiveStats();
    },

    async ingestLookupEvent(
      event: LookupEventInput,
    ): Promise<LiveStatsSnapshot> {
      const work =
        (event.workUid ? works.get(event.workUid) : undefined) ??
        Array.from(works.values())[0];
      if (work) {
        const session = sessions.find(
          (s) => s.anchorDate === today && s.workUid === work.uid && s.source === "live",
        );
        if (session) {
          session.lookupsCount += 1;
          session.lookupSeconds += Math.max(0, Math.round((event.dwellMs ?? 2000) / 1000));
          session.updatedAt = Date.now();
        }
      }
      notifyLiveListeners();
      return buildLiveStats();
    },

    async ingestMiningEvent(
      event: MiningEventInput,
    ): Promise<LiveStatsSnapshot> {
      const work =
        (event.workUid ? works.get(event.workUid) : undefined) ??
        Array.from(works.values())[0];
      if (work) {
        const session = sessions.find(
          (s) => s.anchorDate === today && s.workUid === work.uid && s.source === "live",
        );
        if (session) {
          session.cardsMined += 1;
          session.updatedAt = Date.now();
        }
      }
      notifyLiveListeners();
      return buildLiveStats();
    },

    async openUnitEpub(unitUid: string): Promise<EpubBookManifest> {
      const parsed = await resolveMockParsedEpub(unitUid);
      return {
        ...parsed.manifest,
        spine: parsed.manifest.spine.map((s) => ({ ...s })),
        toc: parsed.manifest.toc.map((t) => ({ ...t })),
      };
    },

    async loadUnitEpubChapter(
      unitUid: string,
      chapterIndex: number,
    ): Promise<EpubChapterContent> {
      const parsed = await resolveMockParsedEpub(unitUid);
      const ch = parsed.chapters[chapterIndex];
      if (!ch) {
        throw new Error(`EPUB chapter index ${chapterIndex} out of range`);
      }
      return {
        ...extractMockChapterSlice(ch),
        unitUid,
      };
    },

    async searchUnitEpub(
      unitUid: string,
      query: string,
      limit?: number,
    ): Promise<EpubSearchMatch[]> {
      const parsed = await resolveMockParsedEpub(unitUid);
      return searchMockParsedEpub(parsed, query, limit);
    },

    getUnitEpubResourceUrl(unitUid: string, epubPath: string): string {
      const cached = mockParsedEpubCache.get(unitUid);
      const cleaned = epubPath.replace(/^\/+/, "");
      return (
        cached?.resourceUrls.get(cleaned) ??
        `mock://epub/${encodeURIComponent(unitUid)}/${cleaned}`
      );
    },

    async inspectUploadedEpubFile(file: File): Promise<EpubImportPreview> {
      const readFileBytes = async (f: File): Promise<Uint8Array> => {
        if (typeof f.arrayBuffer === "function") {
          return new Uint8Array(await f.arrayBuffer());
        }
        if (typeof FileReader !== "undefined") {
          const ab = await new Promise<ArrayBuffer>((resolve, reject) => {
            const reader = new FileReader();
            reader.onload = () => resolve(reader.result as ArrayBuffer);
            reader.onerror = () =>
              reject(reader.error ?? new Error("Failed reading EPUB file"));
            reader.readAsArrayBuffer(f);
          });
          return new Uint8Array(ab);
        }
        return new Uint8Array(await new Response(f).arrayBuffer());
      };
      const bytes = await readFileBytes(file);
      if (bytes.length === 0) {
        throw new Error("Uploaded EPUB file cannot be empty");
      }
      if (!/\.epub$/i.test(file.name.trim())) {
        throw new Error(`Unsupported file type '${file.name}'; expected .epub`);
      }
      const sha256 = computeMockSha256Hex(bytes);
      const stripOpts = getMockEpubStripOptions();
      const parsed = await parseUploadedEpubInBrowser(
        "preview",
        bytes,
        file.name,
        stripOpts,
      );
      if (typeof URL.revokeObjectURL === "function") {
        for (const u of parsed.objectUrlsToRevoke) {
          URL.revokeObjectURL(u);
        }
      }
      const derived = deriveWorkAndUnitFromTitle(
        parsed.manifest.title,
        parsed.series,
        parsed.seriesIndex,
        file.name,
        stripOpts,
      );
      const matched = Array.from(works.values())
        .filter((w) => w.category === "Reading")
        .sort((a, b) => {
          const va = a.variant.trim() === "" ? 0 : 1;
          const vb = b.variant.trim() === "" ? 0 : 1;
          return va - vb || b.updatedAt - a.updatedAt;
        })
        .find(
          (w) =>
            w.title.trim().toLowerCase() ===
              derived.suggestedWorkTitle.toLowerCase() ||
            cleanEpubTitle(w.title, null, stripOpts)
              .cleaned.trim()
              .toLowerCase() === derived.suggestedWorkTitle.toLowerCase(),
        );
      return {
        fileName: file.name,
        sizeBytes: bytes.length,
        sha256,
        rawTitle: parsed.manifest.rawTitle,
        cleanedTitle: parsed.manifest.title,
        strippedTags: parsed.manifest.strippedTags,
        author: parsed.manifest.author ?? null,
        publisher: parsed.manifest.publisher ?? null,
        language: parsed.manifest.language ?? null,
        bookId: parsed.manifest.bookId,
        totalChars: parsed.manifest.totalChars,
        chapterCount: parsed.manifest.spine.length,
        direction: parsed.manifest.direction,
        suggestedWorkTitle: derived.suggestedWorkTitle,
        suggestedUnitTitle: derived.suggestedUnitTitle,
        suggestedNumberLabel: derived.suggestedNumberLabel,
        suggestedUnitKind: derived.suggestedUnitKind,
        matchedWorkUid: matched?.uid ?? null,
        matchedWorkTitle: matched?.title ?? null,
        coverPreviewDataUrl: parsed.coverDataUrl ?? null,
      };
    },

    async inspectLocalEpubPath(localPath: string): Promise<EpubImportPreview> {
      const trimmed = localPath.trim();
      if (!trimmed) {
        throw new Error("Local EPUB path cannot be empty");
      }
      if (!/\.epub$/i.test(trimmed)) {
        throw new Error(`File '${trimmed}' is not an .epub archive`);
      }
      const fileName = trimmed.replace(/^.*[\\/]/, "") || "local.epub";
      const stem = fileName.replace(/\.[^.]+$/, "") || "Untitled EPUB";
      const stripOpts = getMockEpubStripOptions();
      const cleaned = cleanEpubTitle(stem, null, stripOpts);
      const derived = deriveWorkAndUnitFromTitle(
        cleaned.cleaned,
        null,
        null,
        fileName,
        stripOpts,
      );
      const matched = Array.from(works.values()).find(
        (w) =>
          w.category === "Reading" &&
          cleanEpubTitle(w.title, null, stripOpts)
            .cleaned.trim()
            .toLowerCase() === derived.suggestedWorkTitle.toLowerCase(),
      );
      return {
        fileName,
        sizeBytes: 1_024_000,
        sha256: computeMockSha256Hex(new TextEncoder().encode(trimmed)),
        rawTitle: cleaned.raw,
        cleanedTitle: cleaned.cleaned,
        strippedTags: cleaned.strippedTags,
        author: null,
        publisher: null,
        language: "ja",
        bookId: `kyaru-epub-local-${fileName}`,
        totalChars: 42_000,
        chapterCount: 5,
        direction: "rtl",
        suggestedWorkTitle: derived.suggestedWorkTitle,
        suggestedUnitTitle: derived.suggestedUnitTitle,
        suggestedNumberLabel: derived.suggestedNumberLabel,
        suggestedUnitKind: derived.suggestedUnitKind,
        matchedWorkUid: matched?.uid ?? null,
        matchedWorkTitle: matched?.title ?? null,
        coverPreviewDataUrl: null,
      };
    },

    async importUploadedEpubFile(
      file: File,
      target?: ImportEpubTargetInput,
    ): Promise<ImportedEpubResult> {
      const copyBytes =
        typeof file.arrayBuffer === "function"
          ? new Uint8Array(await file.arrayBuffer())
          : typeof FileReader !== "undefined"
            ? await new Promise<Uint8Array>((resolve, reject) => {
                const reader = new FileReader();
                reader.onload = () =>
                  resolve(new Uint8Array(reader.result as ArrayBuffer));
                reader.onerror = () =>
                  reject(reader.error ?? new Error("Failed reading EPUB file"));
                reader.readAsArrayBuffer(file);
              })
            : new Uint8Array(await new Response(file).arrayBuffer());
      if (copyBytes.length === 0) {
        throw new Error("Uploaded EPUB file cannot be empty");
      }
      if (!/\.epub$/i.test(file.name.trim())) {
        throw new Error(`Unsupported file type '${file.name}'; expected .epub`);
      }
      const sha256 = computeMockSha256Hex(copyBytes);
      const stripOpts = getMockEpubStripOptions();
      const parsed = await parseUploadedEpubInBrowser(
        "import",
        copyBytes,
        file.name,
        stripOpts,
      );
      const derived = deriveWorkAndUnitFromTitle(
        parsed.manifest.title,
        parsed.series,
        parsed.seriesIndex,
        file.name,
        stripOpts,
      );
      const finalWorkTitle = target?.workTitle?.trim() || derived.suggestedWorkTitle;
      const finalSubcategory = target?.subcategory?.trim() || "Light Novel";
      const rawLang = (parsed.manifest.language ?? "").trim().toLowerCase();
      const inferredLang =
        rawLang === "ja" || rawLang.startsWith("ja-") || rawLang === "japanese"
          ? "Japanese"
          : rawLang === "en" || rawLang.startsWith("en-") || rawLang === "english"
            ? "English"
            : parsed.manifest.language?.trim() || "Japanese";
      const finalLanguage = target?.language?.trim() || inferredLang;
      const finalUnitKind: UnitKind = target?.unitKind ?? derived.suggestedUnitKind;
      const finalNumberLabel =
        target?.numberLabel?.trim() || derived.suggestedNumberLabel;
      const finalUnitTitle = target?.unitTitle?.trim() || derived.suggestedUnitTitle;

      let coverSha: string | null = null;
      if (parsed.coverDataUrl) {
        coverSha = nextUid("cov");
        coverMap.set(coverSha, parsed.coverDataUrl);
      }

      const now = Date.now();
      let work = target?.workUid?.trim()
        ? works.get(target.workUid.trim())
        : undefined;
      if (!work) {
        work = Array.from(works.values())
          .filter((w) => w.category === "Reading")
          .sort((a, b) => {
            const va = a.variant.trim() === "" ? 0 : 1;
            const vb = b.variant.trim() === "" ? 0 : 1;
            return va - vb || b.updatedAt - a.updatedAt;
          })
          .find(
            (w) =>
              w.title.trim().toLowerCase() === finalWorkTitle.toLowerCase() ||
              cleanEpubTitle(w.title, null, stripOpts)
                .cleaned.trim()
                .toLowerCase() === finalWorkTitle.toLowerCase(),
          );
      }
      let createdWork = false;
      if (!work) {
        createdWork = true;
        work = {
          uid: nextUid("work"),
          title: finalWorkTitle,
          variant: "",
          category: "Reading",
          subcategory: finalSubcategory,
          status: "Active",
          trackingStatus: "Ongoing",
          language: finalLanguage,
          description: "",
          coverBlobSha256: coverSha,
          characterCountTarget: 0,
          unitCountTarget: 0,
          extraData: {},
          createdAt: now,
          updatedAt: now,
          updatedByDeviceId: "mock-device",
        };
        works.set(work.uid, work);
        workTags.set(work.uid, []);
      } else if (!work.coverBlobSha256 && coverSha) {
        work = { ...work, coverBlobSha256: coverSha, updatedAt: now };
        works.set(work.uid, work);
      }

      const workUnits = Array.from(units.values()).filter(
        (u) => u.workUid === work.uid,
      );
      const existingUnit =
        workUnits.find((u) => u.mediaAssetSha256 === sha256) ??
        workUnits.find(
          (u) =>
            !u.mediaAssetUri &&
            finalNumberLabel !== "" &&
            u.numberLabel.trim() === finalNumberLabel,
        );
      const nextSort =
        workUnits.reduce((max, u) => Math.max(max, u.sortIndex), 0) + 1;

      const createdUnit = !existingUnit;
      const managedUri = `managed://${sha256}.epub`;
      const unitUid = existingUnit?.uid ?? nextUid("unit");
      const unit: Unit = {
        uid: unitUid,
        workUid: work.uid,
        unitKind: existingUnit && !target?.unitKind ? existingUnit.unitKind : finalUnitKind,
        sortIndex: target?.sortIndex ?? existingUnit?.sortIndex ?? nextSort,
        numberLabel: finalNumberLabel,
        title: finalUnitTitle,
        characterCount: parsed.manifest.totalChars,
        pageCount: existingUnit?.pageCount ?? 0,
        durationSeconds: existingUnit?.durationSeconds ?? 0,
        coverBlobSha256: existingUnit?.coverBlobSha256 ?? coverSha,
        trackingStatus: existingUnit?.trackingStatus ?? "Ongoing",
        mediaAssetUri: managedUri,
        mediaAssetSha256: sha256,
        readerProgressJson: existingUnit?.readerProgressJson ?? "{}",
        createdAt: existingUnit?.createdAt ?? now,
        updatedAt: now,
        updatedByDeviceId: "mock-device",
      };
      units.set(unit.uid, unit);

      const objectUrl =
        typeof URL.createObjectURL === "function"
          ? URL.createObjectURL(
              new Blob([copyBytes as BlobPart], { type: "application/epub+zip" }),
            )
          : `mock://blob/${sha256}.epub`;
      invalidateMockEpub(unit.uid);
      mockMediaBlobs.set(unit.uid, {
        objectUrl,
        sizeBytes: copyBytes.length,
        fileName: file.name,
        mimeType: "application/epub+zip",
        assetKind: "epub",
        bytes: copyBytes,
      });
      const manifest = { ...parsed.manifest, unitUid: unit.uid };
      mockParsedEpubCache.set(unit.uid, { ...parsed, manifest });

      return {
        work: buildWorkDetail(work.uid),
        unit,
        mediaAsset: buildMockAssetInfo(unit),
        manifest,
        createdWork,
        createdUnit,
      };
    },

    async importLocalEpubPath(
      localPath: string,
      target?: ImportEpubTargetInput,
    ): Promise<ImportedEpubResult> {
      const preview = await this.inspectLocalEpubPath(localPath);
      const stripOpts = getMockEpubStripOptions();
      const finalWorkTitle =
        target?.workTitle?.trim() || preview.suggestedWorkTitle;
      const finalSubcategory = target?.subcategory?.trim() || "Light Novel";
      const finalLanguage = target?.language?.trim() || "Japanese";
      const finalUnitKind: UnitKind =
        target?.unitKind ?? preview.suggestedUnitKind;
      const finalNumberLabel =
        target?.numberLabel?.trim() || preview.suggestedNumberLabel;
      const finalUnitTitle =
        target?.unitTitle?.trim() || preview.suggestedUnitTitle;
      const now = Date.now();

      let work = target?.workUid?.trim()
        ? works.get(target.workUid.trim())
        : undefined;
      if (!work) {
        work = Array.from(works.values()).find(
          (w) =>
            w.category === "Reading" &&
            cleanEpubTitle(w.title, null, stripOpts)
              .cleaned.trim()
              .toLowerCase() === finalWorkTitle.toLowerCase(),
        );
      }
      let createdWork = false;
      if (!work) {
        createdWork = true;
        work = {
          uid: nextUid("work"),
          title: finalWorkTitle,
          variant: "",
          category: "Reading",
          subcategory: finalSubcategory,
          status: "Active",
          trackingStatus: "Ongoing",
          language: finalLanguage,
          description: "",
          coverBlobSha256: null,
          characterCountTarget: 0,
          unitCountTarget: 0,
          extraData: {},
          createdAt: now,
          updatedAt: now,
          updatedByDeviceId: "mock-device",
        };
        works.set(work.uid, work);
        workTags.set(work.uid, []);
      }

      const workUnits = Array.from(units.values()).filter(
        (u) => u.workUid === work.uid,
      );
      const nextSort =
        workUnits.reduce((max, u) => Math.max(max, u.sortIndex), 0) + 1;
      const unitUid = nextUid("unit");
      const seeded = buildSeededBookwormEpub(unitUid, stripOpts);
      const unit: Unit = {
        uid: unitUid,
        workUid: work.uid,
        unitKind: finalUnitKind,
        sortIndex: target?.sortIndex ?? nextSort,
        numberLabel: finalNumberLabel,
        title: finalUnitTitle,
        characterCount: seeded.parsed.manifest.totalChars,
        pageCount: 0,
        durationSeconds: 0,
        coverBlobSha256: null,
        trackingStatus: "Ongoing",
        mediaAssetUri: localPath.trim(),
        mediaAssetSha256: preview.sha256,
        readerProgressJson: "{}",
        createdAt: now,
        updatedAt: now,
        updatedByDeviceId: "mock-device",
      };
      units.set(unit.uid, unit);
      const manifest: typeof seeded.parsed.manifest = {
        ...seeded.parsed.manifest,
        title: preview.cleanedTitle,
        rawTitle: preview.rawTitle,
        strippedTags: preview.strippedTags,
      };
      return {
        work: buildWorkDetail(work.uid),
        unit,
        mediaAsset: buildMockAssetInfo(unit),
        manifest,
        createdWork,
        createdUnit: true,
      };
    },

    async openUnitManga(unitUid: string): Promise<MangaVolumeManifest> {
      const parsed = await resolveMockParsedManga(unitUid);
      return {
        ...parsed.manifest,
        pages: parsed.manifest.pages.map((p) => ({
          ...p,
          imageUrl: parsed.pageUrls.get(p.index) ?? p.imageUrl,
        })),
      };
    },

    getUnitMangaPageUrl(unitUid: string, pageIndex: number): string {
      const cached = mockParsedMangaCache.get(unitUid);
      const hit = cached?.pageUrls.get(pageIndex);
      if (hit) return hit;
      return `/api/v1/units/${encodeURIComponent(unitUid)}/manga/pages/${pageIndex}`;
    },

    async searchUnitManga(
      unitUid: string,
      query: string,
      limit?: number,
    ): Promise<MangaSearchMatch[]> {
      const parsed = await resolveMockParsedManga(unitUid);
      return searchMockManga(parsed, query, limit);
    },

    async attachUnitUploadedMokuro(
      unitUid: string,
      file: File,
    ): Promise<MangaVolumeManifest> {
      const unit = units.get(unitUid);
      if (!unit) {
        throw new Error(`Unit not found: ${unitUid}`);
      }
      const existing = await resolveMockParsedManga(unitUid);
      const bytes = await readMockFileBytes(file);
      const text = new TextDecoder("utf-8").decode(bytes);
      const nextParsed = applyMokuroJsonToMockManga(existing, file.name, text);
      mockParsedMangaCache.set(unitUid, nextParsed);

      const sha = computeMockSha256Hex(bytes);
      let prog: Record<string, unknown> = {};
      try {
        prog = JSON.parse(unit.readerProgressJson || "{}") as Record<string, unknown>;
      } catch {
        prog = {};
      }
      const prevManga =
        prog.manga && typeof prog.manga === "object"
          ? (prog.manga as Record<string, unknown>)
          : { currentPage: 1, totalPages: nextParsed.manifest.pageCount };
      prog.manga = { ...prevManga, mokuroAssetUri: `managed://${sha}.mokuro` };
      prog.updatedAt = Date.now();
      units.set(unitUid, {
        ...unit,
        readerProgressJson: JSON.stringify(prog),
        characterCount:
          unit.characterCount > 0 ? unit.characterCount : nextParsed.manifest.totalChars,
        updatedAt: Date.now(),
      });
      return nextParsed.manifest;
    },

    async attachUnitLocalMokuro(
      unitUid: string,
      localPath: string,
    ): Promise<MangaVolumeManifest> {
      const unit = units.get(unitUid);
      if (!unit) {
        throw new Error(`Unit not found: ${unitUid}`);
      }
      const trimmed = localPath.trim();
      if (!trimmed.toLowerCase().endsWith(".mokuro")) {
        throw new Error("Mokuro sidecar file must have a .mokuro extension");
      }
      const existing = await resolveMockParsedManga(unitUid);
      const nextParsed: MockParsedManga = {
        ...existing,
        manifest: {
          ...existing.manifest,
          hasMokuro: true,
          mokuroSource: "attached",
          mokuroFileName: trimmed.split(/[/\\]/).pop() ?? "sidecar.mokuro",
        },
      };
      mockParsedMangaCache.set(unitUid, nextParsed);
      let prog: Record<string, unknown> = {};
      try {
        prog = JSON.parse(unit.readerProgressJson || "{}") as Record<string, unknown>;
      } catch {
        prog = {};
      }
      const prevManga =
        prog.manga && typeof prog.manga === "object"
          ? (prog.manga as Record<string, unknown>)
          : { currentPage: 1, totalPages: nextParsed.manifest.pageCount };
      prog.manga = { ...prevManga, mokuroAssetUri: trimmed };
      prog.updatedAt = Date.now();
      units.set(unitUid, {
        ...unit,
        readerProgressJson: JSON.stringify(prog),
        updatedAt: Date.now(),
      });
      return nextParsed.manifest;
    },

    async detachUnitMokuro(unitUid: string): Promise<MangaVolumeManifest> {
      const unit = units.get(unitUid);
      if (!unit) {
        throw new Error(`Unit not found: ${unitUid}`);
      }
      const existing = await resolveMockParsedManga(unitUid);
      const nextParsed = clearMokuroFromMockManga(existing);
      mockParsedMangaCache.set(unitUid, nextParsed);
      let prog: Record<string, unknown> = {};
      try {
        prog = JSON.parse(unit.readerProgressJson || "{}") as Record<string, unknown>;
      } catch {
        prog = {};
      }
      if (prog.manga && typeof prog.manga === "object") {
        const nextManga = { ...(prog.manga as Record<string, unknown>) };
        delete nextManga.mokuroAssetUri;
        prog.manga = nextManga;
        prog.updatedAt = Date.now();
        units.set(unitUid, {
          ...unit,
          readerProgressJson: JSON.stringify(prog),
          updatedAt: Date.now(),
        });
      }
      return nextParsed.manifest;
    },

    async inspectUploadedMangaFile(file: File): Promise<MangaImportPreview> {
      const bytes = await readMockFileBytes(file);
      const stripOpts = getMockEpubStripOptions();
      const parsed = await parseMockMangaZipBytes("preview", file.name, bytes, stripOpts);
      const derived = deriveWorkAndUnitFromTitle(
        parsed.manifest.rawTitle,
        null,
        null,
        file.name,
        stripOpts,
      );
      const matched = Array.from(works.values()).find(
        (w) =>
          w.category === "Reading" &&
          cleanEpubTitle(w.title, null, stripOpts)
            .cleaned.trim()
            .toLowerCase() === derived.suggestedWorkTitle.toLowerCase(),
      );
      return {
        fileName: file.name,
        sizeBytes: bytes.length,
        sha256: computeMockSha256Hex(bytes),
        rawTitle: parsed.manifest.rawTitle,
        cleanedTitle: parsed.manifest.title,
        strippedTags: parsed.manifest.strippedTags,
        volumeName: parsed.manifest.volumeName ?? null,
        pageCount: parsed.manifest.pageCount,
        hasMokuro: parsed.manifest.hasMokuro,
        mokuroSource: parsed.manifest.mokuroSource,
        totalChars: parsed.manifest.totalChars,
        suggestedWorkTitle: derived.suggestedWorkTitle,
        suggestedUnitTitle: derived.suggestedUnitTitle,
        suggestedNumberLabel: derived.suggestedNumberLabel,
        suggestedUnitKind: derived.suggestedUnitKind,
        matchedWorkUid: matched?.uid ?? null,
        matchedWorkTitle: matched?.title ?? null,
        coverPreviewDataUrl: parsed.coverDataUrl ?? null,
      };
    },

    async inspectLocalMangaPath(localPath: string): Promise<MangaImportPreview> {
      const trimmed = localPath.trim();
      const fileName = trimmed.split(/[/\\]/).pop() ?? "manga.cbz";
      const stripOpts = getMockEpubStripOptions();
      const seeded = buildSeededYotsubaManga("preview");
      const rawTitle = fileName.replace(/\.(cbz|zip|mokuro)$/i, "");
      const cleaned = cleanEpubTitle(rawTitle, null, stripOpts);
      const derived = deriveWorkAndUnitFromTitle(rawTitle, null, null, fileName, stripOpts);
      const matched = Array.from(works.values()).find(
        (w) =>
          w.category === "Reading" &&
          cleanEpubTitle(w.title, null, stripOpts)
            .cleaned.trim()
            .toLowerCase() === derived.suggestedWorkTitle.toLowerCase(),
      );
      return {
        fileName,
        sizeBytes: 0,
        sha256: computeMockSha256Hex(new TextEncoder().encode(trimmed)),
        rawTitle: cleaned.raw,
        cleanedTitle: cleaned.cleaned,
        strippedTags: cleaned.strippedTags,
        volumeName: cleaned.cleaned,
        pageCount: seeded.manifest.pageCount,
        hasMokuro: true,
        mokuroSource: fileName.toLowerCase().endsWith(".mokuro") ? "direct" : "embedded",
        totalChars: seeded.manifest.totalChars,
        suggestedWorkTitle: derived.suggestedWorkTitle,
        suggestedUnitTitle: derived.suggestedUnitTitle,
        suggestedNumberLabel: derived.suggestedNumberLabel,
        suggestedUnitKind: derived.suggestedUnitKind,
        matchedWorkUid: matched?.uid ?? null,
        matchedWorkTitle: matched?.title ?? null,
        coverPreviewDataUrl: seeded.coverDataUrl ?? null,
      };
    },

    async importUploadedMangaFile(
      file: File,
      target?: ImportMangaTargetInput,
    ): Promise<ImportedMangaResult> {
      const bytes = await readMockFileBytes(file);
      const stripOpts = getMockEpubStripOptions();
      const sha = computeMockSha256Hex(bytes);
      const parsed = await parseMockMangaZipBytes("importing", file.name, bytes, stripOpts);
      const derived = deriveWorkAndUnitFromTitle(
        parsed.manifest.rawTitle,
        null,
        null,
        file.name,
        stripOpts,
      );
      const finalWorkTitle = target?.workTitle?.trim() || derived.suggestedWorkTitle;
      const finalSubcategory = target?.subcategory?.trim() || "Manga";
      const finalLanguage = target?.language?.trim() || "Japanese";
      const finalUnitKind: UnitKind = target?.unitKind ?? derived.suggestedUnitKind;
      const finalNumberLabel = target?.numberLabel?.trim() || derived.suggestedNumberLabel;
      const finalUnitTitle = target?.unitTitle?.trim() || derived.suggestedUnitTitle;
      const now = Date.now();

      let work = target?.workUid?.trim() ? works.get(target.workUid.trim()) : undefined;
      if (!work) {
        work = Array.from(works.values()).find(
          (w) =>
            w.category === "Reading" &&
            cleanEpubTitle(w.title, null, stripOpts)
              .cleaned.trim()
              .toLowerCase() === finalWorkTitle.toLowerCase(),
        );
      }
      let createdWork = false;
      if (!work) {
        createdWork = true;
        work = {
          uid: nextUid("work"),
          title: finalWorkTitle,
          variant: "",
          category: "Reading",
          subcategory: finalSubcategory,
          status: "Active",
          trackingStatus: "Ongoing",
          language: finalLanguage,
          description: "",
          coverBlobSha256: null,
          characterCountTarget: 0,
          unitCountTarget: 0,
          extraData: {},
          createdAt: now,
          updatedAt: now,
          updatedByDeviceId: "mock-device",
        };
        works.set(work.uid, work);
      }
      const workUnits = Array.from(units.values()).filter((u) => u.workUid === work.uid);
      const nextSort = workUnits.reduce((max, u) => Math.max(max, u.sortIndex), 0) + 1;
      const existingUnit = workUnits.find(
        (u) =>
          u.mediaAssetSha256 === sha ||
          (!u.mediaAssetUri && finalNumberLabel && u.numberLabel.trim() === finalNumberLabel),
      );
      const createdUnit = !existingUnit;
      const unitUid = existingUnit?.uid ?? nextUid("unit");
      const ext = file.name.toLowerCase().endsWith(".zip") ? "zip" : "cbz";
      const managedUri = `managed://${sha}.${ext}`;
      const unit: Unit = {
        uid: unitUid,
        workUid: work.uid,
        unitKind: existingUnit?.unitKind ?? finalUnitKind,
        sortIndex: target?.sortIndex ?? existingUnit?.sortIndex ?? nextSort,
        numberLabel: finalNumberLabel,
        title: finalUnitTitle,
        characterCount: parsed.manifest.totalChars || existingUnit?.characterCount || 0,
        pageCount: parsed.manifest.pageCount,
        durationSeconds: existingUnit?.durationSeconds ?? 0,
        coverBlobSha256: existingUnit?.coverBlobSha256 ?? null,
        trackingStatus: existingUnit?.trackingStatus ?? "Ongoing",
        mediaAssetUri: managedUri,
        mediaAssetSha256: sha,
        readerProgressJson: existingUnit?.readerProgressJson ?? "{}",
        createdAt: existingUnit?.createdAt ?? now,
        updatedAt: now,
        updatedByDeviceId: "mock-device",
      };
      units.set(unit.uid, unit);
      invalidateMockManga(unit.uid);
      mockMediaBlobs.set(unit.uid, {
        objectUrl: parsed.coverDataUrl ?? `mock://blob/${sha}.${ext}`,
        sizeBytes: bytes.length,
        fileName: file.name,
        mimeType: ext === "zip" ? "application/zip" : "application/vnd.comicbook+zip",
        assetKind: "manga",
        bytes: new Uint8Array(bytes),
      });
      const manifest = { ...parsed.manifest, unitUid: unit.uid };
      mockParsedMangaCache.set(unit.uid, { ...parsed, manifest });

      return {
        work: buildWorkDetail(work.uid),
        unit,
        mediaAsset: buildMockAssetInfo(unit),
        manifest,
        createdWork,
        createdUnit,
      };
    },

    async importLocalMangaPath(
      localPath: string,
      target?: ImportMangaTargetInput,
    ): Promise<ImportedMangaResult> {
      const preview = await this.inspectLocalMangaPath(localPath);
      const stripOpts = getMockEpubStripOptions();
      const finalWorkTitle = target?.workTitle?.trim() || preview.suggestedWorkTitle;
      const finalSubcategory = target?.subcategory?.trim() || "Manga";
      const finalLanguage = target?.language?.trim() || "Japanese";
      const finalUnitKind: UnitKind = target?.unitKind ?? preview.suggestedUnitKind;
      const finalNumberLabel = target?.numberLabel?.trim() || preview.suggestedNumberLabel;
      const finalUnitTitle = target?.unitTitle?.trim() || preview.suggestedUnitTitle;
      const now = Date.now();

      let work = target?.workUid?.trim() ? works.get(target.workUid.trim()) : undefined;
      if (!work) {
        work = Array.from(works.values()).find(
          (w) =>
            w.category === "Reading" &&
            cleanEpubTitle(w.title, null, stripOpts)
              .cleaned.trim()
              .toLowerCase() === finalWorkTitle.toLowerCase(),
        );
      }
      let createdWork = false;
      if (!work) {
        createdWork = true;
        work = {
          uid: nextUid("work"),
          title: finalWorkTitle,
          variant: "",
          category: "Reading",
          subcategory: finalSubcategory,
          status: "Active",
          trackingStatus: "Ongoing",
          language: finalLanguage,
          description: "",
          coverBlobSha256: null,
          characterCountTarget: 0,
          unitCountTarget: 0,
          extraData: {},
          createdAt: now,
          updatedAt: now,
          updatedByDeviceId: "mock-device",
        };
        works.set(work.uid, work);
      }
      const workUnits = Array.from(units.values()).filter((u) => u.workUid === work.uid);
      const nextSort = workUnits.reduce((max, u) => Math.max(max, u.sortIndex), 0) + 1;
      const unitUid = nextUid("unit");
      const seeded = buildSeededYotsubaManga(unitUid);
      const unit: Unit = {
        uid: unitUid,
        workUid: work.uid,
        unitKind: finalUnitKind,
        sortIndex: target?.sortIndex ?? nextSort,
        numberLabel: finalNumberLabel,
        title: finalUnitTitle,
        characterCount: seeded.manifest.totalChars,
        pageCount: seeded.manifest.pageCount,
        durationSeconds: 0,
        coverBlobSha256: null,
        trackingStatus: "Ongoing",
        mediaAssetUri: localPath.trim(),
        mediaAssetSha256: preview.sha256,
        readerProgressJson: "{}",
        createdAt: now,
        updatedAt: now,
        updatedByDeviceId: "mock-device",
      };
      units.set(unit.uid, unit);
      const manifest: MangaVolumeManifest = {
        ...seeded.manifest,
        title: preview.cleanedTitle,
        rawTitle: preview.rawTitle,
        strippedTags: preview.strippedTags,
      };
      mockParsedMangaCache.set(unit.uid, { ...seeded, manifest });
      return {
        work: buildWorkDetail(work.uid),
        unit,
        mediaAsset: buildMockAssetInfo(unit),
        manifest,
        createdWork,
        createdUnit: true,
      };
    },
    async fetchMokuroCatalog(baseUrlArg?: string) {
      const normalized = (baseUrlArg?.trim() || "https://mokuro.moe").replace(/\/+$/, "").replace(/\/catalog$/, "");
      const series = [
        {
          seriesTitle: "Yotsubato!",
          nativeTitle: "よつばと!",
          romajiTitle: "Yotsuba to!",
          englishTitle: "Yotsuba&!",
          synonyms: ["よつばと", "Yotsuba"],
          tag: null,
          genres: ["Comedy", "Slice of Life"],
          anilistId: 30104,
          malId: 104,
          updatedAt: "2026-11-18T12:00:00Z",
          coverUrl: null,
        },
        {
          seriesTitle: "Sousou no Frieren",
          nativeTitle: "葬送のフリーレン",
          romajiTitle: "Sousou no Frieren",
          englishTitle: "Frieren: Beyond Journey's End",
          synonyms: ["フリーレン"],
          tag: "HD Scan",
          genres: ["Adventure", "Drama", "Fantasy"],
          anilistId: 118586,
          malId: 126287,
          updatedAt: "2026-12-01T08:30:00Z",
          coverUrl: null,
        },
        {
          seriesTitle: "Bocchi the Rock! (Colored)",
          nativeTitle: "ぼっち・ざ・ろっく!",
          romajiTitle: "Bocchi the Rock!",
          englishTitle: "Bocchi the Rock!",
          synonyms: ["ぼざろ"],
          tag: "Colored",
          genres: ["Comedy", "Music", "Slice of Life"],
          anilistId: 109003,
          malId: 118568,
          updatedAt: "2026-10-22T15:10:00Z",
          coverUrl: null,
        },
      ];
      const counts = new Map<string, number>();
      for (const s of series) {
        for (const g of s.genres) {
          counts.set(g, (counts.get(g) ?? 0) + 1);
        }
      }
      const genreCounts = Array.from(counts.entries())
        .map(([name, count]) => ({ name, count }))
        .sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));
      return {
        baseUrl: normalized,
        fetchedAtMs: Date.now(),
        totalSeries: series.length,
        tags: ["Colored", "HD Scan"],
        genreCounts,
        series,
      };
    },
    async fetchMokuroSeriesDetail(seriesTitle: string, baseUrlArg?: string) {
      const normalized = (baseUrlArg?.trim() || "https://mokuro.moe").replace(/\/+$/, "").replace(/\/catalog$/, "");
      const catalog = await this.fetchMokuroCatalog(normalized);
      const found = catalog.series.find(
        (s) => s.seriesTitle.toLowerCase() === seriesTitle.trim().toLowerCase(),
      );
      const effectiveSeries = found?.seriesTitle ?? seriesTitle.trim();
      const encSeries = encodeURIComponent(effectiveSeries);
      const volNumbers = [1, 2, 3];
      return {
        baseUrl: normalized,
        seriesTitle: effectiveSeries,
        displayTitle: found?.nativeTitle ?? found?.romajiTitle ?? effectiveSeries,
        nativeTitle: found?.nativeTitle ?? null,
        romajiTitle: found?.romajiTitle ?? null,
        englishTitle: found?.englishTitle ?? null,
        tag: found?.tag ?? null,
        anilistId: found?.anilistId ?? null,
        malId: found?.malId ?? null,
        volumes: volNumbers.map((n) => {
          const pad = String(n).padStart(2, "0");
          const volumeTitle = `${effectiveSeries} ${pad}`;
          const encVol = encodeURIComponent(volumeTitle);
          return {
            volumeTitle,
            numberLabel: String(n),
            mokuroModified: 1733000000 + n * 86400,
            cbzUrl: `${normalized}/mokuro-reader/${encSeries}/${encVol}.cbz`,
            mokuroUrl: `${normalized}/mokuro-reader/${encSeries}/${encVol}.mokuro`,
          };
        }),
      };
    },
    async resolveMokuroCatalogUrl(url: string, baseUrlArg?: string) {
      const trimmed = url.trim();
      let parsed: URL;
      try {
        parsed = new URL(trimmed);
      } catch {
        throw new Error("Invalid URL");
      }
      if (parsed.hostname.toLowerCase() === "reader.mokuro.app") {
        const fragQuery = parsed.hash.includes("?") ? parsed.hash.split("?")[1] : "";
        const cbz = new URLSearchParams(fragQuery).get("cbz") ?? parsed.searchParams.get("cbz");
        if (!cbz) throw new Error("reader.mokuro.app link missing ?cbz= parameter");
        return this.resolveMokuroCatalogUrl(decodeURIComponent(cbz), baseUrlArg);
      }
      const cleanPath = parsed.pathname.replace(/\/+$/, "");
      if (cleanPath.endsWith("/catalog") && parsed.hash.length > 1) {
        return {
          kind: "series",
          baseUrl: `${parsed.origin}${cleanPath.slice(0, -"/catalog".length)}`,
          seriesTitle: decodeURIComponent(parsed.hash.slice(1)),
        };
      }
      const segments = parsed.pathname.split("/").filter(Boolean).map((s) => decodeURIComponent(s));
      const last = segments[segments.length - 1] ?? "";
      if (/\.(cbz|zip)$/i.test(last)) {
        const stem = last.replace(/\.(cbz|zip)$/i, "");
        const numMatch = stem.match(/(\d+(?:\.\d+)?)$/);
        return {
          kind: "directCbz",
          cbzUrl: parsed.toString(),
          mokuroUrl: /\.cbz$/i.test(last)
            ? `${parsed.origin}${parsed.pathname.slice(0, -4)}.mokuro`
            : null,
          fileName: last,
          suggestedWorkTitle: numMatch ? stem.slice(0, numMatch.index).trim() || stem : stem,
          suggestedNumberLabel: numMatch ? String(Number(numMatch[1])) : "",
        };
      }
      const mrIdx = segments.indexOf("mokuro-reader");
      if (mrIdx >= 0 && segments[mrIdx + 1] && segments[mrIdx + 1] !== "catalog.json") {
        const prefix = mrIdx > 0 ? `/${segments.slice(0, mrIdx).join("/")}` : "";
        return {
          kind: "series",
          baseUrl: `${parsed.origin}${prefix}`,
          seriesTitle: segments[mrIdx + 1],
        };
      }
      throw new Error(
        "Unsupported URL. Paste a mokuro.moe/catalog#<series> link, reader.mokuro.app link, or direct .cbz URL.",
      );
    },
    async importMokuroCatalogVolume(input) {
      const workTitle = input.workTitle?.trim() || input.seriesTitle?.trim() || "Catalog Manga";
      const numberLabel = input.numberLabel?.trim() || "1";
      const unitTitle = input.unitTitle?.trim() || input.volumeTitle?.trim() || `${workTitle} ${numberLabel}`;
      return this.importLocalMangaPath(`/catalog/${unitTitle}.cbz`, {
        workUid: input.workUid ?? undefined,
        workTitle,
        subcategory: input.subcategory ?? "Manga",
        language: input.language ?? "Japanese",
        unitKind: "volume",
        numberLabel,
        unitTitle,
      });
    },
    async getDictionaryConfig() {
      return { ...mockDictionaryConfig };
    },
    async updateDictionaryConfig(config) {
      mockDictionaryConfig = {
        ...config,
        endpoint: config.endpoint.trim() || "http://127.0.0.1:19633",
        scanLength: Math.min(64, Math.max(4, Math.round(config.scanLength || 16))),
      };
      return { ...mockDictionaryConfig };
    },
    async testDictionaryConnection(endpoint?: string) {
      return {
        connected: true,
        endpoint: endpoint?.trim() || mockDictionaryConfig.endpoint,
        version: "0.6.0-hachidori",
        dictionaries: [
          { id: "jitendex", title: "Jitendex.org", revision: "2026-12" },
          { id: "jpdb-freq", title: "JPDB v2.2", revision: "2026-11" },
          { id: "kanjium", title: "Kanjium Pitch Accents", revision: "2024" },
        ],
        error: null,
      };
    },
    async lookupDictionaryTerms(req) {
      const q = req.text.trim();
      if (!q) {
        return { query: "", matchedLength: 0, entries: [] };
      }
      const seeded: Record<string, import("./types").DictionaryEntry> = {
        製紙: {
          headword: "製紙",
          reading: "せいし",
          deinflectionTrace: [],
          tags: ["n", "vs"],
          pitchAccents: [{ dictionary: "Kanjium", positions: [0] }],
          frequencies: [{ dictionary: "JPDB", displayValue: "14,200" }],
          definitions: [
            {
              dictionary: "Jitendex.org",
              tags: ["noun"],
              glosses: ["papermaking; paper manufacturing"],
            },
          ],
        },
        手加減: {
          headword: "手加減",
          reading: "てかげん",
          deinflectionTrace: [],
          tags: ["n", "vs"],
          pitchAccents: [{ dictionary: "Kanjium", positions: [2] }],
          frequencies: [{ dictionary: "JPDB", displayValue: "8,410" }],
          definitions: [
            {
              dictionary: "Jitendex.org",
              tags: ["noun", "suru verb"],
              glosses: [
                "making allowances; going easy on someone; holding back",
                "knack; skill; tact; discretion",
              ],
            },
          ],
        },
        羊皮紙: {
          headword: "羊皮紙",
          reading: "ようひし",
          deinflectionTrace: [],
          tags: ["n"],
          pitchAccents: [{ dictionary: "Kanjium", positions: [3] }],
          frequencies: [{ dictionary: "JPDB", displayValue: "18,950" }],
          definitions: [
            {
              dictionary: "Jitendex.org",
              tags: ["noun"],
              glosses: ["parchment; vellum"],
            },
          ],
        },
      };
      const matchedKey = Object.keys(seeded).find((k) => q.startsWith(k) || q.includes(k));
      const entry = matchedKey
        ? seeded[matchedKey]
        : {
            headword: q.slice(0, 6),
            reading: q.slice(0, 6),
            deinflectionTrace: [],
            tags: ["expr"],
            pitchAccents: [{ dictionary: "Kanjium", positions: [0] }],
            frequencies: [{ dictionary: "JPDB", displayValue: "6,500" }],
            definitions: [
              {
                dictionary: "Jitendex.org",
                tags: ["entry"],
                glosses: [`Hachidori dictionary entry for 「${q.slice(0, 12)}」`],
              },
            ],
          };
      return {
        query: q,
        matchedLength: entry.headword.length,
        entries: [entry],
      };
    },
    async mineDictionaryEntry(input) {
      const noteId = Date.now();
      await this.ingestMiningEvent({
        workUid: input.workUid ?? undefined,
        unitUid: input.unitUid ?? undefined,
        ankiNoteId: noteId,
        headword: input.headword,
        reading: input.reading ?? undefined,
        hasAudio: Boolean(input.audioDataUrl),
        hasScreenshot: Boolean(input.screenshotDataUrl),
      });
      return {
        ankiNoteId: noteId,
        deckName: input.deckName || mockDictionaryConfig.ankiDeck || "Japanese::Mining",
        modelName: input.modelName || mockDictionaryConfig.ankiModel || "Lapis",
        headword: input.headword,
        hasAudio: Boolean(input.audioDataUrl),
        hasScreenshot: Boolean(input.screenshotDataUrl),
      };
    },
    async listWatchShelf() {
      const out: import("./types").WatchShelfWork[] = [];
      for (const work of works.values()) {
        if (work.status !== "Active" || work.category !== "Watching") continue;
        const boundUnits = [...units.values()]
          .filter(
            (u) =>
              u.workUid === work.uid &&
              Boolean(u.mediaAssetUri && u.mediaAssetUri.trim().length > 0),
          )
          .sort((a, b) => a.sortIndex - b.sortIndex);
        if (boundUnits.length === 0) continue;
        const shelfUnits: import("./types").WatchShelfUnit[] = boundUnits.map((u) => {
          const prog = parseUnitReaderProgress(u.readerProgressJson);
          const pb = prog.playback;
          const uri = u.mediaAssetUri ?? "";
          const isMediaServerStream = uri.startsWith("kyaru-mediaserver://");
          const sourceKind: import("./types").MediaAssetSourceKind = uri.startsWith(
            "managed://",
          )
            ? "managed"
            : /^https?:\/\//i.test(uri) || isMediaServerStream
              ? "remote_stream"
              : "local_path";
          const isYoutubeStream =
            sourceKind === "remote_stream" &&
            /(youtube\.com|youtu\.be)/i.test(uri);
          const mockTrack = mockSubtitlesByUnit.get(u.uid);
          const hasSubtitles = Boolean(
            pb?.subtitleAssetUri || (mockTrack && mockTrack.cues.length > 0),
          );
          return {
            uid: u.uid,
            workUid: work.uid,
            numberLabel: u.numberLabel,
            title: u.title,
            sortIndex: u.sortIndex,
            durationSeconds: pb?.durationSeconds || u.durationSeconds || 1440,
            positionSeconds: pb?.positionSeconds || 0,
            percentComplete: prog.percentComplete,
            lastOpenedAt: prog.lastOpenedAt ?? null,
            hasSubtitles,
            subtitleFileName:
              pb?.subtitleTrack ?? mockTrack?.fileName ?? null,
            mediaAssetUri: u.mediaAssetUri,
            sourceKind,
            isYoutubeStream,
            isMediaServerStream,
          };
        });
        const resumeUnit =
          [...shelfUnits].sort(
            (a, b) =>
              (b.lastOpenedAt ?? 0) - (a.lastOpenedAt ?? 0) ||
              b.positionSeconds - a.positionSeconds,
          )[0] ?? null;
        const msKind = work.extraData?.media_server_kind;
        out.push({
          uid: work.uid,
          title: work.title,
          variant: work.variant,
          subcategory: work.subcategory,
          description: work.description,
          coverBlobSha256: work.coverBlobSha256,
          updatedAt: work.updatedAt,
          episodeCount: shelfUnits.length,
          subtitledCount: shelfUnits.filter((u) => u.hasSubtitles).length,
          resumeUnitUid: resumeUnit?.uid ?? null,
          units: shelfUnits,
          mediaServerUid: work.extraData?.media_server_uid ?? null,
          mediaServerKind:
            msKind === "jellyfin" || msKind === "plex" ? msKind : null,
        });
      }
      return out;
    },
    async getUnitSubtitles(unitUid) {
      const existing = mockSubtitlesByUnit.get(unitUid);
      if (existing) return existing;
      return {
        unitUid,
        subtitleAssetUri: "managed://mock-subtitles.ja.srt",
        fileName: "episode.ja.srt",
        format: "srt",
        cues: DEFAULT_MOCK_VIDEO_CUES,
      };
    },
    async attachUnitSubtitleBytes(unitUid, fileName, bytes) {
      const rawText = new TextDecoder("utf-8").decode(new Uint8Array(bytes));
      const ext = fileName.split(".").pop()?.toLowerCase() ?? "srt";
      const cues = parseSubtitleText(rawText, ext);
      const track: import("./types").VideoSubtitleTrack = {
        unitUid,
        subtitleAssetUri: `managed://mock-${Date.now()}.${ext}`,
        fileName,
        format: ext,
        cues,
      };
      mockSubtitlesByUnit.set(unitUid, track);
      const u = units.get(unitUid);
      if (u) {
        const prog = parseUnitReaderProgress(u.readerProgressJson);
        prog.playback = {
          positionSeconds: prog.playback?.positionSeconds ?? 0,
          durationSeconds: prog.playback?.durationSeconds ?? u.durationSeconds ?? 1440,
          playbackRate: prog.playback?.playbackRate ?? 1.0,
          subtitleTrack: fileName,
          subtitleAssetUri: track.subtitleAssetUri,
        };
        u.readerProgressJson = JSON.stringify(prog);
      }
      return track;
    },
    async importLocalVideo(req) {
      const fileName = req.videoPath.split(/[/\\]/).pop() ?? "episode.mp4";
      const stem = fileName.replace(/\.[^.]+$/, "");
      const title = req.workTitle?.trim() || stem;
      let workUid = req.workUid ?? "";
      if (!workUid || !works.has(workUid)) {
        const created = await this.createWork({
          title,
          variant: "",
          category: "Watching",
          subcategory: req.subcategory || "Anime",
          status: "Active",
          trackingStatus: "Ongoing",
          language: "ja",
          description: "",
          characterCountTarget: 0,
          unitCountTarget: 0,
          extraData: {},
          tagUids: [],
        });
        workUid = created.work.uid;
      }
      const existingCount = [...units.values()].filter(
        (u) => u.workUid === workUid,
      ).length;
      const unit = await this.upsertUnit({
        workUid,
        unitKind: "episode",
        sortIndex: existingCount,
        numberLabel: req.numberLabel || `Ep. ${existingCount + 1}`,
        title: req.unitTitle || stem,
        characterCount: 0,
        pageCount: 0,
        durationSeconds: 1440,
        trackingStatus: "Ongoing",
      });
      await this.bindUnitLocalMedia(unit.uid, req.videoPath);
      mockSubtitlesByUnit.set(unit.uid, {
        unitUid: unit.uid,
        subtitleAssetUri: "managed://mock-local.ja.srt",
        fileName: `${stem}.ja.srt`,
        format: "srt",
        cues: DEFAULT_MOCK_VIDEO_CUES,
      });
      return {
        workUid,
        unitUid: unit.uid,
        title: unit.title,
        mode: "local",
        subtitleCount: DEFAULT_MOCK_VIDEO_CUES.length,
        mediaAssetUri: req.videoPath,
        subtitleAssetUri: "managed://mock-local.ja.srt",
      };
    },
    async openExternalUrl(url) {
      const parsed = new URL(url.trim());
      if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
        throw new Error(`Unsupported external URL protocol: ${parsed.protocol}`);
      }
      if (typeof window !== "undefined" && typeof window.open === "function") {
        window.open(parsed.toString(), "_blank", "noopener,noreferrer");
      }
    },
    async pickLocalFolder() {
      return "/Users/demo/Videos/Anime";
    },
    async pickLocalFile() {
      return null;
    },
    async scanLocalVideoFolder(input) {
      const rootFolderPath = input.folderPath.trim().replace(/[\\/]+$/, "");
      if (!rootFolderPath) {
        throw new Error("Folder path cannot be empty.");
      }
      if (/(^|[\\/])empty$/i.test(rootFolderPath)) {
        return {
          rootFolderPath,
          shows: [],
          totalVideoCount: 0,
          totalSubtitleCount: 0,
          matchedSubtitleCount: 0,
          unmatchedSubtitles: [],
        };
      }

      const findMatchingWork = (suggestedTitle: string) => {
        const needle = suggestedTitle.trim().toLowerCase();
        for (const w of works.values()) {
          if (w.category === "Watching" && w.title.trim().toLowerCase() === needle) {
            return w;
          }
        }
        return null;
      };

      const findImportedUnitUid = (videoPath: string): string | null => {
        for (const u of units.values()) {
          if (u.mediaAssetUri === videoPath) return u.uid;
        }
        return null;
      };

      const rawShows: Array<{
        key: string;
        suggestedTitle: string;
        subcategory: string;
        subFolder: string;
        episodes: Array<{
          fileName: string;
          relativePath: string;
          fileSizeBytes: number;
          episodeNumber: number | null;
          seasonNumber: number | null;
          numberLabel: string;
          title: string;
          sortIndex: number;
          subtitleFileName: string | null;
        }>;
      }> = [
        {
          key: `${rootFolderPath}/葬送のフリーレン`,
          suggestedTitle: "葬送のフリーレン",
          subcategory: "Anime",
          subFolder: "葬送のフリーレン",
          episodes: [
            {
              fileName: "[SubsPlease] Frieren - 01 (1080p).mkv",
              relativePath: "葬送のフリーレン/[SubsPlease] Frieren - 01 (1080p).mkv",
              fileSizeBytes: 1_450_000_000,
              episodeNumber: 1,
              seasonNumber: 1,
              numberLabel: "Ep. 1",
              title: "Episode 1",
              sortIndex: 0,
              subtitleFileName: "[SubsPlease] Frieren - 01 (1080p).ja.ass",
            },
            {
              fileName: "[SubsPlease] Frieren - 02 (1080p).mkv",
              relativePath: "葬送のフリーレン/[SubsPlease] Frieren - 02 (1080p).mkv",
              fileSizeBytes: 1_380_000_000,
              episodeNumber: 2,
              seasonNumber: 1,
              numberLabel: "Ep. 2",
              title: "Episode 2",
              sortIndex: 1,
              subtitleFileName: "[SubsPlease] Frieren - 02 (1080p).ja.srt",
            },
            {
              fileName: "[SubsPlease] Frieren - 03 (1080p).mkv",
              relativePath: "葬送のフリーレン/[SubsPlease] Frieren - 03 (1080p).mkv",
              fileSizeBytes: 1_410_000_000,
              episodeNumber: 3,
              seasonNumber: 1,
              numberLabel: "Ep. 3",
              title: "Episode 3",
              sortIndex: 2,
              subtitleFileName: null,
            },
          ],
        },
        {
          key: `${rootFolderPath}/ぼっち・ざ・ろっく！`,
          suggestedTitle: "ぼっち・ざ・ろっく！",
          subcategory: "Anime",
          subFolder: "ぼっち・ざ・ろっく！",
          episodes: [
            {
              fileName: "Bocchi_the_Rock_S01E01.mp4",
              relativePath: "ぼっち・ざ・ろっく！/Bocchi_the_Rock_S01E01.mp4",
              fileSizeBytes: 620_000_000,
              episodeNumber: 1,
              seasonNumber: 1,
              numberLabel: "S01E01",
              title: "Episode 1",
              sortIndex: 0,
              subtitleFileName: "Bocchi_the_Rock_S01E01.ja.srt",
            },
            {
              fileName: "Bocchi_the_Rock_S01E02.mp4",
              relativePath: "ぼっち・ざ・ろっく！/Bocchi_the_Rock_S01E02.mp4",
              fileSizeBytes: 640_000_000,
              episodeNumber: 2,
              seasonNumber: 1,
              numberLabel: "S01E02",
              title: "Episode 2",
              sortIndex: 1,
              subtitleFileName: "Bocchi_the_Rock_S01E02.ja.srt",
            },
          ],
        },
      ];

      const shows: import("./types").ScannedVideoShow[] = rawShows.map((s) => {
        const matched = findMatchingWork(s.suggestedTitle);
        const showFolderPath = `${rootFolderPath}/${s.subFolder}`;
        const episodes: import("./types").ScannedVideoEpisode[] = s.episodes.map(
          (ep) => {
            const videoPath = `${showFolderPath}/${ep.fileName}`;
            const subtitlePath = ep.subtitleFileName
              ? `${showFolderPath}/${ep.subtitleFileName}`
              : null;
            return {
              videoPath,
              fileName: ep.fileName,
              relativePath: ep.relativePath,
              fileSizeBytes: ep.fileSizeBytes,
              episodeNumber: ep.episodeNumber,
              seasonNumber: ep.seasonNumber,
              numberLabel: ep.numberLabel,
              title: ep.title,
              sortIndex: ep.sortIndex,
              subtitlePath,
              subtitleFileName: ep.subtitleFileName,
              alreadyImportedUnitUid: findImportedUnitUid(videoPath),
            };
          },
        );
        return {
          key: s.key,
          suggestedTitle: s.suggestedTitle,
          subcategory: s.subcategory,
          folderPath: showFolderPath,
          matchedWorkUid: matched?.uid ?? null,
          matchedWorkTitle: matched?.title ?? null,
          episodes,
          subtitledCount: episodes.filter((e) => Boolean(e.subtitlePath)).length,
        };
      });

      const totalVideoCount = shows.reduce((sum, s) => sum + s.episodes.length, 0);
      const matchedSubtitleCount = shows.reduce(
        (sum, s) => sum + s.subtitledCount,
        0,
      );

      return {
        rootFolderPath,
        shows,
        totalVideoCount,
        totalSubtitleCount: matchedSubtitleCount,
        matchedSubtitleCount,
        unmatchedSubtitles: [],
      };
    },
    async importScannedVideoShows(input) {
      const summaries: import("./types").ImportedScannedShowSummary[] = [];
      let totalImportedEpisodes = 0;
      let totalUpdatedEpisodes = 0;
      let totalPairedSubtitles = 0;

      for (const showSpec of input.shows) {
        if (!showSpec.episodes || showSpec.episodes.length === 0) continue;
        let workUid = showSpec.workUid ?? "";
        let resolvedTitle = showSpec.title.trim() || "Untitled Show";

        if (workUid && works.has(workUid)) {
          const existingWork = works.get(workUid)!;
          resolvedTitle = existingWork.title;
        } else {
          const created = await this.createWork({
            title: resolvedTitle,
            variant: "",
            category: "Watching",
            subcategory: showSpec.subcategory.trim() || "Anime",
            status: "Active",
            trackingStatus: "Ongoing",
            language: "ja",
            description: "",
            characterCountTarget: 0,
            unitCountTarget: 0,
            extraData: {},
            tagUids: [],
          });
          workUid = created.work.uid;
          resolvedTitle = created.work.title;
        }

        let importedEpisodes = 0;
        let updatedEpisodes = 0;
        let pairedSubtitles = 0;
        let firstUnitUid: string | null = null;

        for (const ep of showSpec.episodes) {
          const existingUnit = [...units.values()].find(
            (u) => u.workUid === workUid && u.mediaAssetUri === ep.videoPath,
          );
          let unitUid: string;
          if (existingUnit) {
            existingUnit.numberLabel = ep.numberLabel;
            existingUnit.title = ep.title;
            existingUnit.sortIndex = ep.sortIndex;
            unitUid = existingUnit.uid;
            updatedEpisodes += 1;
          } else {
            const unit = await this.upsertUnit({
              workUid,
              unitKind: "episode",
              sortIndex: ep.sortIndex,
              numberLabel: ep.numberLabel,
              title: ep.title,
              characterCount: 0,
              pageCount: 0,
              durationSeconds: 1440,
              trackingStatus: "Ongoing",
            });
            await this.bindUnitLocalMedia(unit.uid, ep.videoPath);
            unitUid = unit.uid;
            importedEpisodes += 1;
          }

          if (!firstUnitUid) {
            firstUnitUid = unitUid;
          }

          if (ep.subtitlePath) {
            const subFileName =
              ep.subtitlePath.split(/[/\\]/).pop() ?? "subtitles.srt";
            const ext = subFileName.split(".").pop()?.toLowerCase() ?? "srt";
            const track: import("./types").VideoSubtitleTrack = {
              unitUid,
              subtitleAssetUri: ep.subtitlePath,
              fileName: subFileName,
              format: ext,
              cues: DEFAULT_MOCK_VIDEO_CUES,
            };
            mockSubtitlesByUnit.set(unitUid, track);
            const u = units.get(unitUid);
            if (u) {
              const prog = parseUnitReaderProgress(u.readerProgressJson);
              prog.playback = {
                positionSeconds: prog.playback?.positionSeconds ?? 0,
                durationSeconds:
                  prog.playback?.durationSeconds ?? u.durationSeconds ?? 1440,
                playbackRate: prog.playback?.playbackRate ?? 1.0,
                subtitleTrack: subFileName,
                subtitleAssetUri: ep.subtitlePath,
              };
              u.readerProgressJson = JSON.stringify(prog);
            }
            pairedSubtitles += 1;
          }
        }

        totalImportedEpisodes += importedEpisodes;
        totalUpdatedEpisodes += updatedEpisodes;
        totalPairedSubtitles += pairedSubtitles;
        summaries.push({
          workUid,
          title: resolvedTitle,
          importedEpisodes,
          updatedEpisodes,
          pairedSubtitles,
          firstUnitUid,
        });
      }

      return {
        shows: summaries,
        totalImportedEpisodes,
        totalUpdatedEpisodes,
        totalPairedSubtitles,
      };
    },
    async checkYtdlpStatus() {
      return {
        available: true,
        version: "2026.12.01 (mock)",
        error: null,
      };
    },
    async inspectYoutubeUrl(url) {
      const trimmed = url.trim();
      if (!/^https?:\/\//i.test(trimmed)) {
        throw new Error("Video URL must use http:// or https://");
      }
      const idMatch = trimmed.match(/(?:v=|youtu\.be\/)([A-Za-z0-9_-]{6,})/);
      const videoId = idMatch?.[1] ?? "kyaruDemo01";
      return {
        videoId,
        title: "【日本語】フリーレンの名シーンで学ぶ日常表現",
        channel: "Kyaru Immersion Channel",
        durationSeconds: 742,
        thumbnailUrl: null,
        webpageUrl: trimmed,
        manualJaSubs: true,
        autoJaSubs: true,
        availableJaLangs: ["ja (manual)", "ja (auto)"],
      };
    },
    async importYoutubeVideo(req) {
      const info = await this.inspectYoutubeUrl(req.url);
      let workUid = req.workUid ?? "";
      if (!workUid || !works.has(workUid)) {
        const created = await this.createWork({
          title: req.workTitle?.trim() || info.channel,
          variant: "",
          category: "Watching",
          subcategory: req.subcategory || "YouTube",
          status: "Active",
          trackingStatus: "Ongoing",
          language: "ja",
          description: "",
          characterCountTarget: 0,
          unitCountTarget: 0,
          extraData: {},
          tagUids: [],
        });
        workUid = created.work.uid;
      }
      const existingCount = [...units.values()].filter(
        (u) => u.workUid === workUid,
      ).length;
      const unit = await this.upsertUnit({
        workUid,
        unitKind: "episode",
        sortIndex: existingCount,
        numberLabel: `#${existingCount + 1}`,
        title: info.title,
        characterCount: 0,
        pageCount: 0,
        durationSeconds: Math.round(info.durationSeconds),
        trackingStatus: "Ongoing",
      });
      const mediaAssetUri =
        req.mode === "download"
          ? `managed://mock-yt-${info.videoId}.mp4`
          : info.webpageUrl;
      const u = units.get(unit.uid);
      if (u) {
        u.mediaAssetUri = mediaAssetUri;
        const prog = parseUnitReaderProgress(u.readerProgressJson);
        prog.activeSurface = "video";
        prog.playback = {
          positionSeconds: 0,
          durationSeconds: info.durationSeconds,
          playbackRate: 1.0,
          subtitleTrack: `${info.videoId}.ja.vtt`,
          subtitleAssetUri: `managed://mock-yt-${info.videoId}.vtt`,
        };
        u.readerProgressJson = JSON.stringify(prog);
      }
      mockSubtitlesByUnit.set(unit.uid, {
        unitUid: unit.uid,
        subtitleAssetUri: `managed://mock-yt-${info.videoId}.vtt`,
        fileName: `${info.videoId}.ja.vtt`,
        format: "vtt",
        cues: DEFAULT_MOCK_VIDEO_CUES,
      });
      return {
        workUid,
        unitUid: unit.uid,
        title: info.title,
        mode: req.mode,
        subtitleCount: DEFAULT_MOCK_VIDEO_CUES.length,
        mediaAssetUri,
        subtitleAssetUri: `managed://mock-yt-${info.videoId}.vtt`,
      };
    },
    async resolveUnitVideoStream(unitUid, quality, startSeconds) {
      const u = units.get(unitUid);
      const trimmed = u?.mediaAssetUri?.trim() ?? "";
      const isConnect = trimmed.startsWith("kyaru-connect://");
      let streamUrl =
        trimmed && !/^(https?|blob|data):/i.test(trimmed)
          ? (mockMediaBlobs.get(unitUid)?.objectUrl ?? trimmed)
          : trimmed;
      if (isConnect) {
        const q = quality ?? mockConnectConfig.videoQuality;
        const params = new URLSearchParams();
        params.set("quality", q);
        if (startSeconds && startSeconds > 0) {
          params.set("start", String(Math.floor(startSeconds)));
        }
        streamUrl = `http://127.0.0.1:19641/stream/mock/connect-video/${encodeURIComponent(unitUid)}?${params.toString()}`;
        return {
          unitUid,
          streamUrl,
          isExternal: false,
          isConnectHostStream: true,
          connectVideoQuality: q,
          supportsTranscode: true,
        };
      }
      return {
        unitUid,
        streamUrl,
        isExternal: /^https?:\/\//i.test(streamUrl),
      };
    },
    kind: "mock",
    torrentsSupported: true,
    async searchNyaa(input) {
      const q = input.query.trim();
      if (!q) return [];
      const groups = ["SubsPlease", "Erai-raws", "Ohys-Raws", "LoliHouse"];
      return groups.map((group, i) => {
        const infoHash = (
          Array.from(`${q}${group}`)
            .map((c) => c.charCodeAt(0).toString(16))
            .join("") + "0".repeat(40)
        ).slice(0, 40);
        const title = `[${group}] ${q} (01-04) [1080p]`;
        return {
          title,
          infoHash,
          magnet: `magnet:?xt=urn:btih:${infoHash}&dn=${encodeURIComponent(title)}`,
          torrentUrl: i % 2 === 0 ? `https://nyaa.si/download/${1900000 + i}.torrent` : null,
          viewUrl: `https://nyaa.si/view/${1900000 + i}`,
          size: `${(1.4 + i * 0.3).toFixed(1)} GiB`,
          sizeBytes: Math.round((1.4 + i * 0.3) * 1024 ** 3),
          seeders: 420 - i * 90,
          leechers: 12 + i,
          downloads: 8000 - i * 1200,
          category: "Anime - Raw",
          publishedAt: Date.now() - i * 86_400_000,
          trusted: i < 2,
          remake: false,
        };
      });
    },
    async inspectTorrent(input) {
      const source = input.magnet || input.torrentUrl || input.torrentBase64 || "";
      if (!source.trim()) throw new Error("Provide a magnet link or .torrent file");
      const hashMatch = source.match(/btih:([0-9a-fA-F]{40})/);
      const infoHash = (hashMatch?.[1] ?? "c0ffee".padEnd(40, "0")).toLowerCase();
      const dn = source.match(/[?&]dn=([^&]+)/);
      const name = dn
        ? decodeURIComponent(dn[1].replace(/\+/g, " ")).replace(/\s*\(\d+-\d+\).*$/, "")
        : "[Kyaru] Sousou no Frieren";
      const files = mockTorrentFilesFor(infoHash, name);
      const result = {
        infoHash,
        name,
        suggestedTitle: name.replace(/\[[^\]]*\]/g, "").trim() || name,
        totalBytes: files.reduce((n, f) => n + f.size, 0),
        files,
      };
      mockTorrentInspected.set(infoHash, result);
      return result;
    },
    async importTorrent(input) {
      const info = mockTorrentInspected.get(input.infoHash);
      if (!info) throw new Error("Inspect the torrent before importing it");
      const selected = info.files.filter(
        (f) => f.kind === "video" && input.selectedFileIndices.includes(f.index),
      );
      if (selected.length === 0) throw new Error("Select at least one video file");
      let workUid = input.workUid ?? "";
      if (!workUid || !works.has(workUid)) {
        const created = await this.createWork({
          title: input.workTitle?.trim() || info.suggestedTitle,
          variant: "",
          category: "Watching",
          subcategory: "Anime",
          status: "Active",
          trackingStatus: "Ongoing",
          language: "ja",
          description: "",
          characterCountTarget: 0,
          unitCountTarget: 0,
          extraData: {},
          tagUids: [],
        });
        workUid = created.work.uid;
      }
      const work = works.get(workUid);
      const jobFiles: import("./types").TorrentFileSnapshot[] = [];
      const unitUids: string[] = [];
      let sortIndex = [...units.values()].filter((u) => u.workUid === workUid).length;
      for (const f of selected.sort((a, b) => (a.episode ?? 0) - (b.episode ?? 0))) {
        const unit = await this.upsertUnit({
          workUid,
          unitKind: "episode",
          sortIndex: sortIndex++,
          numberLabel: f.episode != null ? `Ep. ${f.episode}` : `#${sortIndex}`,
          title: f.path.split("/").pop() ?? f.path,
          characterCount: 0,
          pageCount: 0,
          durationSeconds: 1440,
          trackingStatus: "Ongoing",
        });
        const u = units.get(unit.uid);
        if (u) {
          u.mediaAssetUri = `/mock/torrents/${info.infoHash}/${f.path}`;
          const prog = parseUnitReaderProgress(u.readerProgressJson);
          prog.activeSurface = "video";
          u.readerProgressJson = JSON.stringify(prog);
        }
        unitUids.push(unit.uid);
        jobFiles.push({
          fileIndex: f.index,
          relPath: f.path,
          kind: "video",
          unitUid: unit.uid,
          size: f.size,
          downloaded: 0,
          complete: false,
        });
        if (f.pairedSubtitleIndex != null) {
          const sub = info.files[f.pairedSubtitleIndex];
          jobFiles.push({
            fileIndex: sub.index,
            relPath: sub.path,
            kind: "subtitle",
            unitUid: unit.uid,
            size: sub.size,
            downloaded: 0,
            complete: false,
          });
          mockSubtitlesByUnit.set(unit.uid, {
            unitUid: unit.uid,
            subtitleAssetUri: `managed://mock-torrent-${unit.uid}.srt`,
            fileName: sub.path.split("/").pop() ?? "episode.ja.srt",
            format: "srt",
            cues: DEFAULT_MOCK_VIDEO_CUES,
          });
        }
      }
      const existing = mockTorrentJobs.get(info.infoHash);
      const totalBytes = jobFiles.reduce((n, f) => n + f.size, 0);
      const job: import("./types").TorrentJobSnapshot = {
        infoHash: info.infoHash,
        name: info.name,
        workUid,
        workTitle: work?.title ?? info.suggestedTitle,
        mode: input.mode,
        state: "downloading",
        progress: 0,
        downloadedBytes: 0,
        totalBytes: (existing?.totalBytes ?? 0) + totalBytes,
        downloadSpeedBps: 0,
        etaSeconds: null,
        error: null,
        addedAt: existing?.addedAt ?? Date.now(),
        completedAt: null,
        files: [...(existing?.files ?? []), ...jobFiles],
      };
      mockTorrentJobs.set(info.infoHash, job);
      ensureMockTorrentTimer();
      emitMockTorrents();
      return {
        infoHash: info.infoHash,
        workUid,
        unitUids,
        firstUnitUid: unitUids[0] ?? null,
        mode: input.mode,
      };
    },
    async listTorrents() {
      return mockTorrentSnapshot();
    },
    async pauseTorrent(infoHash) {
      const job = mockTorrentJobs.get(infoHash);
      if (!job) throw new Error("Unknown torrent");
      if (job.state !== "completed") {
        job.state = "paused";
        job.downloadSpeedBps = 0;
        job.etaSeconds = null;
      }
      emitMockTorrents();
    },
    async resumeTorrent(infoHash) {
      const job = mockTorrentJobs.get(infoHash);
      if (!job) throw new Error("Unknown torrent");
      if (job.state !== "completed") {
        job.state = "downloading";
        ensureMockTorrentTimer();
      }
      emitMockTorrents();
    },
    async removeTorrent(infoHash, deleteFiles) {
      const job = mockTorrentJobs.get(infoHash);
      if (!job) return;
      mockTorrentJobs.delete(infoHash);
      if (deleteFiles) {
        for (const f of job.files) {
          const u = f.unitUid ? units.get(f.unitUid) : undefined;
          if (u && f.kind === "video") u.mediaAssetUri = null;
        }
      }
      emitMockTorrents();
    },
    async getTorrentSettings() {
      return { ...mockTorrentSettings };
    },
    async updateTorrentSettings(settings) {
      if (settings.listenPort < 0 || settings.listenPort > 65535) {
        throw new Error("Listen port must be between 0 and 65535");
      }
      mockTorrentSettings = {
        ...settings,
        downloadDir: settings.downloadDir?.trim() || null,
        downloadLimitKbps: Math.max(0, Math.round(settings.downloadLimitKbps)),
        maxPeers: Math.max(0, Math.round(settings.maxPeers)),
      };
      return { ...mockTorrentSettings };
    },
    async subscribeTorrents(cb) {
      mockTorrentListeners.add(cb);
      return () => {
        mockTorrentListeners.delete(cb);
      };
    },
    async getVideoBackendCapabilities() {
      return {
        activeBackend: "html5",
        libmpvAvailable: false,
        libmpvVersion: null,
        loadedPath: null,
        surfaceBackend: "html5-mock",
        fallbackReason: "Simulated browser environment (no libmpv)",
      };
    },
    async nativeVideoMount() {
      return {
        unitUid: null,
        sourceUri: null,
        isTorrentStream: false,
        mounted: true,
        loaded: false,
        timePos: 0,
        duration: 0,
        paused: true,
        eofReached: false,
        pausedForCache: false,
        bufferingPercent: 0,
        speed: 1,
        volume: 100,
        muted: false,
        audioTrackId: null,
        subtitleTrackId: null,
        liveSubText: null,
        tracks: [],
        error: null,
      };
    },
    async nativeVideoSetRect() {
      // No-op in mock mode.
    },
    async nativeVideoLoad(unitUid) {
      return {
        unitUid,
        sourceUri: units.get(unitUid)?.mediaAssetUri ?? "",
        isTorrentStream: false,
        state: await this.nativeVideoMount({ x: 0, y: 0, width: 640, height: 360, dpr: 1 }),
      };
    },
    async nativeVideoCommand() {
      return this.nativeVideoMount({ x: 0, y: 0, width: 640, height: 360, dpr: 1 });
    },
    async nativeVideoUnmount() {
      // No-op in mock mode.
    },
    async subscribeNativeVideoState() {
      return () => {};
    },
    async extractEmbeddedUnitSubtitle(unitUid, trackIndex) {
      return {
        unitUid,
        subtitleAssetUri: null,
        fileName: `Track ${trackIndex + 1}.ass`,
        format: "ass",
        source: "embedded",
        cues: DEFAULT_MOCK_VIDEO_CUES,
      };
    },
    async captureNativeVideoFrame() {
      return "data:image/webp;base64,UklGRh4AAABXRUJQVlA4TBEAAAAvAAAAAAfQ//73v/+BiOh/AAA=";
    },
    async annotateSubtitleCues(req) {
      const cues: import("./types").AnnotatedSubtitleCue[] = [];
      for (const cue of req.cues) {
        const tokens: import("./types").SubtitleTokenAnnotation[] = [];
        const addIfFound = (
          word: string,
          reading: string,
          kind: import("./types").SubtitleAnnotationKind,
          stats: {
            lookupCount: number;
            occurrenceCount: number;
            inAnki: boolean;
            lapses: number;
            intervalDays: number;
            queue: number | null;
          },
        ) => {
          const idx = cue.text.indexOf(word);
          if (idx >= 0) {
            tokens.push({
              startUtf16: idx,
              endUtf16: idx + word.length,
              surface: word,
              headword: word,
              reading,
              pos: "名詞",
              kind,
              ...stats,
            });
          }
        };
        addIfFound("歳月", "さいげつ", "lapsed_anki", {
          lookupCount: 3,
          occurrenceCount: 12,
          inAnki: true,
          lapses: 2,
          intervalDays: 4,
          queue: 3,
        });
        addIfFound("魔王", "まおう", "lookup_leech", {
          lookupCount: 4,
          occurrenceCount: 7,
          inAnki: false,
          lapses: 0,
          intervalDays: 0,
          queue: null,
        });
        addIfFound("人間", "にんげん", "i1_target", {
          lookupCount: 1,
          occurrenceCount: 2,
          inAnki: false,
          lapses: 0,
          intervalDays: 0,
          queue: null,
        });
        if (tokens.length > 0) {
          tokens.sort((a, b) => a.startUtf16 - b.startUtf16);
          cues.push({ index: cue.index, tokens });
        }
      }
      return { cues };
    },
    async getWatchMiningSettings() {
      return { ...mockWatchMiningSettings };
    },
    async updateWatchMiningSettings(settings) {
      mockWatchMiningSettings = { ...settings };
      return { ...mockWatchMiningSettings };
    },
    async extractCueAudio(req) {
      const ext = req.format ?? mockWatchMiningSettings.audioFormat;
      const mimeType = ext === "opus" ? "audio/ogg" : "audio/mpeg";
      return {
        dataUrl: `data:${mimeType};base64,`,
        mimeType,
        ext,
        byteLen: 0,
      };
    },
    async captureCueAvif() {
      return {
        dataUrl:
          "data:image/avif;base64,AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZg==",
        mimeType: "image/avif",
        ext: "avif",
        byteLen: 24,
      };
    },
    async updateLastAnkiCard(input) {
      const noteId = 1_700_000_000_001;
      const updatedFields: string[] = [];
      if (input.sentence) {
        updatedFields.push(
          input.sentenceField || mockWatchMiningSettings.sentenceField || "Sentence",
        );
      }
      if (input.screenshotDataUrl) {
        updatedFields.push(
          input.pictureField || mockWatchMiningSettings.pictureField || "Picture",
        );
      }
      if (input.audioDataUrl) {
        updatedFields.push(
          input.sentenceAudioField ||
            mockWatchMiningSettings.sentenceAudioField ||
            "SentenceAudio",
        );
      }
      await this.ingestMiningEvent({
        workUid: input.workUid ?? undefined,
        unitUid: input.unitUid ?? undefined,
        ankiNoteId: noteId,
        headword: "Last Card",
        hasAudio: Boolean(input.audioDataUrl),
        hasScreenshot: Boolean(input.screenshotDataUrl),
      });
      return {
        ankiNoteId: noteId,
        headword: "Last Card",
        updatedFields,
        hasAudio: Boolean(input.audioDataUrl),
        hasScreenshot: Boolean(input.screenshotDataUrl),
      };
    },
    async browseAnkiNote() {
      // No-op in browser mock
    },
    async getEmbeddedHachidoriStatus() {
      return { ...mockEmbeddedHachidoriStatus, port: mockDictionaryConfig.embeddedPort };
    },
    async installEmbeddedHachidori() {
      mockEmbeddedHachidoriStatus = {
        installed: true,
        version: "0.6.0",
        pinnedVersion: "0.6.0",
        running: true,
        origin: `http://127.0.0.1:${mockDictionaryConfig.embeddedPort}`,
        hostUrl: `http://127.0.0.1:${mockDictionaryConfig.embeddedPort}/__kyaru_host.html`,
        settingsUrl: `http://127.0.0.1:${mockDictionaryConfig.embeddedPort}/settings.html`,
        port: mockDictionaryConfig.embeddedPort,
        extDir: "/mock/hachidori/ext",
        lastError: null,
      };
      return { ...mockEmbeddedHachidoriStatus };
    },
    async importEmbeddedHachidoriZip(_fileName, bytes) {
      if (!bytes || bytes.length === 0) {
        throw new Error("Hachidori ZIP archive is empty");
      }
      mockEmbeddedHachidoriStatus = {
        installed: true,
        version: "0.6.0",
        pinnedVersion: "0.6.0",
        running: true,
        origin: `http://127.0.0.1:${mockDictionaryConfig.embeddedPort}`,
        hostUrl: `http://127.0.0.1:${mockDictionaryConfig.embeddedPort}/__kyaru_host.html`,
        settingsUrl: `http://127.0.0.1:${mockDictionaryConfig.embeddedPort}/settings.html`,
        port: mockDictionaryConfig.embeddedPort,
        extDir: "/mock/hachidori/ext",
        lastError: null,
      };
      return { ...mockEmbeddedHachidoriStatus };
    },
    async uninstallEmbeddedHachidori() {
      mockEmbeddedHachidoriStatus = {
        installed: false,
        version: null,
        pinnedVersion: "0.6.0",
        running: false,
        origin: null,
        hostUrl: null,
        settingsUrl: null,
        port: mockDictionaryConfig.embeddedPort,
        extDir: null,
        lastError: null,
      };
      return { ...mockEmbeddedHachidoriStatus };
    },
    async getHoshiAndroidConfig() {
      return { ...mockHoshiAndroidConfig };
    },
    async updateHoshiAndroidConfig(update) {
      mockHoshiAndroidConfig = {
        ...mockHoshiAndroidConfig,
        ...(update.targetKind !== undefined ? { targetKind: update.targetKind } : {}),
        ...(update.direction !== undefined ? { direction: update.direction } : {}),
        ...(update.localFolderPath !== undefined
          ? { localFolderPath: update.localFolderPath.trim() }
          : {}),
        ...(update.importSessions !== undefined
          ? { importSessions: update.importSessions }
          : {}),
        ...(update.exportSessions !== undefined
          ? { exportSessions: update.exportSessions }
          : {}),
      };
      return { ...mockHoshiAndroidConfig };
    },
    async previewHoshiAndroidSync(request = {}) {
      return buildMockHoshiReport({ ...request, dryRun: true });
    },
    async runHoshiAndroidSync(request = {}) {
      const report = buildMockHoshiReport({ ...request, dryRun: false });
      mockHoshiAndroidConfig = {
        ...mockHoshiAndroidConfig,
        lastSyncAtMs: report.syncedAtMs,
      };
      return report;
    },
    async importHoshiAndroidArchive(input) {
      if (!input.base64Bytes || input.base64Bytes.trim().length === 0) {
        throw new Error("Backup archive payload is empty");
      }
      return buildMockHoshiReport({
        targetKind: "backup_archive",
        direction: "pull_from_hoshi",
        importSessions: input.importSessions ?? mockHoshiAndroidConfig.importSessions,
        exportSessions: false,
        dryRun: input.dryRun ?? false,
      });
    },
    async exportHoshiAndroidArchive() {
      // Minimal valid empty ZIP end-of-central-directory record ("PK\x05\x06" + 18 zero bytes)
      const base64Zip = "UEsFBgAAAAAAAAAAAAAAAAAAAAAAAA==";
      return {
        filename: "kyaru-hoshi-progress-mock.zip",
        sizeBytes: 22,
        bookCount: 1,
        base64Zip,
      };
    },

    async inspectWebnovelUrl(rawUrl) {
      const parsed = parseMockWebnovelUrl(rawUrl);
      let matchedWork: Work | undefined;
      for (const w of works.values()) {
        if (
          w.extraData?.webnovel_url === parsed.canonicalUrl ||
          (w.extraData?.webnovel_provider === parsed.provider &&
            w.extraData?.webnovel_id === parsed.novelId)
        ) {
          matchedWork = w;
          break;
        }
      }
      const existingCh = matchedWork?.extraData?.webnovel_chapters_count
        ? Number.parseInt(matchedWork.extraData.webnovel_chapters_count, 10) || null
        : null;
      const existingNotes =
        matchedWork?.extraData?.webnovel_include_notes !== undefined
          ? matchedWork.extraData.webnovel_include_notes !== "false"
          : null;
      const chapterCount = parsed.provider === "hameln" ? 24 : 36;
      const chapters = Array.from({ length: chapterCount }, (_, idx) => ({
        number: idx + 1,
        title: `第${idx + 1}話 ${idx === 0 ? "プロローグ" : `物語の続き ${idx + 1}`}`,
        url:
          parsed.provider === "hameln"
            ? `${parsed.canonicalUrl}${idx + 1}.html`
            : `${parsed.canonicalUrl}${idx + 1}/`,
        arc: idx < 12 ? "第一章" : "第二章",
        updatedAt: "2026-01-15",
      }));
      return {
        provider: parsed.provider,
        novelId: parsed.novelId,
        canonicalUrl: parsed.canonicalUrl,
        title:
          matchedWork?.title ??
          (parsed.provider === "hameln"
            ? `ハーメルン作品 #${parsed.novelId}`
            : parsed.provider === "narou18"
              ? `ノクターン作品 (${parsed.novelId})`
              : `なろう作品 (${parsed.novelId})`),
        author: parsed.provider === "hameln" ? "ハーメルン作者" : "なろう作者",
        description:
          "Web小説のあらすじプレビュー。EPUB 3 形式で縦書き対応・ルビ保持のままオフライン保存されます。",
        chapterCount,
        status: "Ongoing",
        isShortStory: false,
        chapters,
        matchedWorkUid: matchedWork?.uid ?? null,
        matchedWorkTitle: matchedWork?.title ?? null,
        existingChapterCount: existingCh,
        existingIncludeNotes: existingNotes,
      };
    },

    async downloadWebnovel(request) {
      const parsed = parseMockWebnovelUrl(request.url);
      const jobId = request.jobId?.trim() || `wn-${Date.now()}`;
      const totalChapters = parsed.provider === "hameln" ? 24 : 36;
      const emit = (ev: import("./types").WebnovelProgressEvent) => {
        for (const listener of mockWebnovelListeners) {
          listener(ev);
        }
      };

      emit({
        jobId,
        stage: "inspecting",
        current: 0,
        total: totalChapters,
        chapterTitle: null,
        message: "Fetching table of contents…",
        workUid: request.workUid ?? null,
        unitUid: null,
      });

      for (let i = 1; i <= totalChapters; i += 6) {
        if (mockWebnovelCancelled.has(jobId)) {
          mockWebnovelCancelled.delete(jobId);
          emit({
            jobId,
            stage: "cancelled",
            current: i - 1,
            total: totalChapters,
            chapterTitle: null,
            message: "Download cancelled.",
            workUid: request.workUid ?? null,
            unitUid: null,
          });
          throw new Error("Download cancelled.");
        }
        emit({
          jobId,
          stage: "downloading",
          current: Math.min(totalChapters, i + 5),
          total: totalChapters,
          chapterTitle: `第${Math.min(totalChapters, i + 5)}話`,
          message: null,
          workUid: request.workUid ?? null,
          unitUid: null,
        });
      }

      const now = Date.now();
      let targetWork: Work | undefined = request.workUid
        ? works.get(request.workUid)
        : undefined;
      if (!targetWork) {
        for (const w of works.values()) {
          if (w.extraData?.webnovel_url === parsed.canonicalUrl) {
            targetWork = w;
            break;
          }
        }
      }

      const createdWork = !targetWork;
      const prevChapters = targetWork?.extraData?.webnovel_chapters_count
        ? Number.parseInt(targetWork.extraData.webnovel_chapters_count, 10) || 0
        : 0;
      const finalTitle =
        request.workTitle?.trim() ||
        targetWork?.title ||
        (parsed.provider === "hameln"
          ? `ハーメルン作品 #${parsed.novelId}`
          : `なろう作品 (${parsed.novelId})`);
      const finalSubcategory = request.subcategory?.trim() || targetWork?.subcategory || "Web Novel";

      const nextExtra: Record<string, string> = {
        ...(targetWork?.extraData ?? {}),
        webnovel_provider: parsed.provider,
        webnovel_id: parsed.novelId,
        webnovel_url: parsed.canonicalUrl,
        webnovel_chapters_count: String(totalChapters),
        webnovel_include_notes: request.includeNotes ? "true" : "false",
        webnovel_last_updated_at: String(now),
      };

      let resolvedWork: Work;
      if (!targetWork) {
        const workUid = `work-wn-${parsed.provider}-${parsed.novelId}-${now}`;
        resolvedWork = {
          uid: workUid,
          title: finalTitle,
          variant: "",
          category: "Reading",
          subcategory: finalSubcategory,
          status: "Active",
          trackingStatus: "Ongoing",
          language: "ja",
          description: "Web小説からインポートされた作品です。",
          coverBlobSha256: null,
          characterCountTarget: totalChapters * 3200,
          unitCountTarget: 1,
          extraData: nextExtra,
          createdAt: now,
          updatedAt: now,
          updatedByDeviceId: "mock-device",
        };
      } else {
        resolvedWork = {
          ...targetWork,
          title: finalTitle,
          subcategory: finalSubcategory,
          extraData: nextExtra,
          updatedAt: now,
        };
      }
      works.set(resolvedWork.uid, resolvedWork);

      const existingUnit = Array.from(units.values()).find((u) => u.workUid === resolvedWork.uid);
      let resolvedUnit: Unit;
      if (!existingUnit) {
        const unitUid = `unit-wn-${parsed.provider}-${parsed.novelId}-${now}`;
        resolvedUnit = {
          uid: unitUid,
          workUid: resolvedWork.uid,
          unitKind: "volume",
          sortIndex: 1,
          numberLabel: "1",
          title: finalTitle,
          characterCount: totalChapters * 3200,
          pageCount: 0,
          durationSeconds: 0,
          coverBlobSha256: null,
          trackingStatus: "Ongoing",
          mediaAssetUri: `managed://${parsed.provider}_${parsed.novelId}.epub`,
          mediaAssetSha256: "0".repeat(64),
          readerProgressJson: "{}",
          createdAt: now,
          updatedAt: now,
          updatedByDeviceId: "mock-device",
        };
      } else {
        resolvedUnit = {
          ...existingUnit,
          characterCount: totalChapters * 3200,
          mediaAssetUri: `managed://${parsed.provider}_${parsed.novelId}.epub`,
          updatedAt: now,
        };
      }
      units.set(resolvedUnit.uid, resolvedUnit);

      emit({
        jobId,
        stage: "completed",
        current: totalChapters,
        total: totalChapters,
        chapterTitle: null,
        message: `Imported ${totalChapters} chapters`,
        workUid: resolvedWork.uid,
        unitUid: resolvedUnit.uid,
      });

      return {
        jobId,
        workUid: resolvedWork.uid,
        unitUid: resolvedUnit.uid,
        title: finalTitle,
        chaptersDownloaded: Math.max(0, totalChapters - prevChapters),
        totalChapters,
        newChaptersAdded: Math.max(0, totalChapters - prevChapters),
        createdWork,
      };
    },

    async checkWebnovelUpdates(workUid) {
      const work = works.get(workUid);
      const url = work?.extraData?.webnovel_url;
      if (!work || !url) {
        throw new Error("This work does not have a linked web novel source URL.");
      }
      const parsed = parseMockWebnovelUrl(url);
      const localChapters =
        Number.parseInt(work.extraData?.webnovel_chapters_count ?? "0", 10) || 0;
      const remoteChapters = localChapters + 3;
      return {
        workUid,
        provider: parsed.provider,
        novelId: parsed.novelId,
        canonicalUrl: parsed.canonicalUrl,
        localChapters,
        remoteChapters,
        newChaptersCount: Math.max(0, remoteChapters - localChapters),
        latestChapterTitle: `第${remoteChapters}話 最新話`,
        includeNotes: work.extraData?.webnovel_include_notes !== "false",
      };
    },

    async updateWebnovel(request) {
      const work = works.get(request.workUid);
      const url = work?.extraData?.webnovel_url;
      if (!work || !url) {
        throw new Error("This work does not have a linked web novel source URL.");
      }
      const localChapters =
        Number.parseInt(work.extraData?.webnovel_chapters_count ?? "0", 10) || 0;
      const nextChapters = localChapters + 3;
      const now = Date.now();
      const includeNotes =
        request.includeNotes ?? work.extraData?.webnovel_include_notes !== "false";
      works.set(work.uid, {
        ...work,
        extraData: {
          ...work.extraData,
          webnovel_chapters_count: String(nextChapters),
          webnovel_include_notes: includeNotes ? "true" : "false",
          webnovel_last_updated_at: String(now),
        },
        updatedAt: now,
      });
      const existingUnit = Array.from(units.values()).find((u) => u.workUid === work.uid);
      const unitUid = existingUnit?.uid ?? `unit-wn-${work.uid}`;
      if (existingUnit) {
        units.set(existingUnit.uid, {
          ...existingUnit,
          characterCount: nextChapters * 3200,
          updatedAt: now,
        });
      }
      return {
        jobId: request.jobId?.trim() || `wn-upd-${now}`,
        workUid: work.uid,
        unitUid,
        title: work.title,
        chaptersDownloaded: 3,
        totalChapters: nextChapters,
        newChaptersAdded: 3,
        createdWork: false,
      };
    },

    async cancelWebnovelJob(jobId) {
      mockWebnovelCancelled.add(jobId);
      return true;
    },

    async subscribeWebnovelProgress(cb) {
      mockWebnovelListeners.add(cb);
      return () => {
        mockWebnovelListeners.delete(cb);
      };
    },
    async listMediaServers() {
      return [...mockMediaServers.values()];
    },
    async saveMediaServer(input) {
      const now = Date.now();
      const uid = input.uid?.trim() || `ms-${input.kind}-${now}`;
      const existing = mockMediaServers.get(uid);
      const summary: import("./types").MediaServerSummary = {
        uid,
        kind: input.kind,
        name: input.name.trim() || (input.kind === "jellyfin" ? "Jellyfin" : "Plex"),
        baseUrl: input.baseUrl.trim().replace(/\/+$/, ""),
        userId: input.userId ?? existing?.userId ?? null,
        username: input.username ?? existing?.username ?? null,
        machineIdentifier:
          input.machineIdentifier ?? existing?.machineIdentifier ?? null,
        hasToken: Boolean(input.token?.trim() || existing?.hasToken),
        syncProgressTwoWay:
          input.syncProgressTwoWay ?? existing?.syncProgressTwoWay ?? true,
        createdAt: existing?.createdAt ?? now,
        updatedAt: now,
      };
      mockMediaServers.set(uid, summary);
      return summary;
    },
    async deleteMediaServer(serverUid) {
      mockMediaServers.delete(serverUid);
    },
    async testMediaServer(serverUid) {
      const s = mockMediaServers.get(serverUid);
      if (!s) {
        return {
          connected: false,
          serverName: null,
          serverVersion: null,
          userName: null,
          error: "Media server not found",
        };
      }
      return {
        connected: true,
        serverName: s.name,
        serverVersion: s.kind === "jellyfin" ? "10.10.6" : "1.41.3",
        userName: s.username ?? "immersion",
        error: null,
      };
    },
    async signInJellyfinServer(input) {
      return this.saveMediaServer({
        uid: input.existingUid ?? null,
        kind: "jellyfin",
        name: input.name || "Home Jellyfin",
        baseUrl: input.baseUrl,
        token: "mock-jf-token",
        userId: "jf-user-1",
        username: input.username || "immersion",
        syncProgressTwoWay: input.syncProgressTwoWay ?? true,
      });
    },
    async listJellyfinUsers() {
      return [
        { id: "jf-user-1", name: "immersion" },
        { id: "jf-user-2", name: "admin" },
      ];
    },
    async startPlexPinAuth() {
      return {
        pinId: 90421,
        code: "KYRU",
        authUrl: "https://app.plex.tv/auth#?clientID=kyaru-mock&code=KYRU",
        expiresAt: new Date(Date.now() + 900_000).toISOString(),
      };
    },
    async pollPlexPinAuth() {
      return {
        completed: true,
        expired: false,
        username: "plex-user",
        discoveredServers: [
          {
            name: "Home Plex",
            machineIdentifier: "plex-mock-machine-1",
            owned: true,
            connections: [
              { uri: "http://192.168.1.50:32400", local: true, relay: false },
            ],
          },
        ],
      };
    },
    async completePlexPinServer(input) {
      return this.saveMediaServer({
        uid: input.existingUid ?? null,
        kind: "plex",
        name: input.name || "Home Plex",
        baseUrl: input.baseUrl,
        token: "mock-plex-token",
        username: "plex-user",
        machineIdentifier: input.machineIdentifier ?? "plex-mock-machine-1",
        syncProgressTwoWay: input.syncProgressTwoWay ?? true,
      });
    },
    async listMediaServerLibraries() {
      return [
        { id: "lib-anime", name: "Anime", collectionType: "tvshows", itemCount: 2 },
      ];
    },
    async listMediaServerSeries(serverUid, _libraryId, searchQuery) {
      const items: import("./types").MediaServerSeries[] = [
        {
          id: "series-frieren",
          serverUid,
          title: "葬送のフリーレン",
          originalTitle: "葬送のフリーレン",
          year: 2023,
          overview: "魔王を倒した勇者一行の、その後を描くファンタジー。",
          episodeCount: 2,
          hasPoster: false,
          providerIds: { anilist: "154587" },
          alreadyImportedWorkUid: null,
        },
        {
          id: "series-kusuriya",
          serverUid,
          title: "薬屋のひとりごと",
          originalTitle: "薬屋のひとりごと",
          year: 2023,
          overview: "後宮を舞台に薬師の少女・猫猫が難事件を解く。",
          episodeCount: 2,
          hasPoster: false,
          providerIds: {},
          alreadyImportedWorkUid: null,
        },
      ];
      const q = (searchQuery ?? "").trim().toLowerCase();
      return q
        ? items.filter((s) => s.title.toLowerCase().includes(q))
        : items;
    },
    async getMediaServerSeriesDetail(serverUid, seriesId) {
      const list = await this.listMediaServerSeries(serverUid, "lib-anime");
      const series = list.find((s) => s.id === seriesId) ?? list[0];
      return {
        series,
        seasons: [{ id: "s1", seasonNumber: 1, title: "Season 1", episodeCount: 2 }],
        episodes: [
          {
            id: `${series.id}-ep1`,
            serverUid,
            seriesId: series.id,
            seasonNumber: 1,
            episodeNumber: 1,
            numberLabel: "S01E01",
            title: "冒険の終わり",
            overview: "",
            durationSeconds: 1440,
            watched: false,
            resumePositionSeconds: 0,
            hasJapaneseTextSubs: true,
            alreadyImportedUnitUid: null,
          },
          {
            id: `${series.id}-ep2`,
            serverUid,
            seriesId: series.id,
            seasonNumber: 1,
            episodeNumber: 2,
            numberLabel: "S01E02",
            title: "別に魔法じゃなくたって…",
            overview: "",
            durationSeconds: 1440,
            watched: false,
            resumePositionSeconds: 0,
            hasJapaneseTextSubs: true,
            alreadyImportedUnitUid: null,
          },
        ],
      };
    },
    async getMediaServerPosterUrl(serverUid, itemId) {
      return `/api/v1/media-servers/${encodeURIComponent(serverUid)}/poster/${encodeURIComponent(itemId)}`;
    },
    async importMediaServerSeries(input) {
      const detail = await this.getMediaServerSeriesDetail(
        input.serverUid,
        input.seriesId,
      );
      const server = mockMediaServers.get(input.serverUid);
      let workUid = input.targetWorkUid ?? "";
      if (!workUid || !works.has(workUid)) {
        const created = await this.createWork({
          title: detail.series.title,
          variant: "",
          category: "Watching",
          subcategory: input.subcategory || "Anime",
          status: "Active",
          trackingStatus: "Ongoing",
          language: "Japanese",
          description: detail.series.overview,
          characterCountTarget: 0,
          unitCountTarget: detail.episodes.length,
          extraData: {
            media_server_uid: input.serverUid,
            media_server_kind: server?.kind ?? "jellyfin",
            media_server_series_id: detail.series.id,
          },
          tagUids: [],
        });
        workUid = created.work.uid;
      }
      const chosen =
        input.episodeIds && input.episodeIds.length > 0
          ? detail.episodes.filter((e) => input.episodeIds!.includes(e.id))
          : detail.episodes;
      let firstUnitUid: string | null = null;
      for (const ep of chosen) {
        const unit = await this.upsertUnit({
          workUid,
          unitKind: "episode",
          sortIndex: ep.seasonNumber * 1000 + ep.episodeNumber,
          numberLabel: ep.numberLabel,
          title: ep.title,
          characterCount: 0,
          pageCount: 0,
          durationSeconds: Math.round(ep.durationSeconds),
          trackingStatus: ep.watched ? "Complete" : "Ongoing",
        });
        const stored = units.get(unit.uid);
        if (stored) {
          stored.mediaAssetUri = `kyaru-mediaserver://${input.serverUid}/${ep.id}`;
        }
        if (!firstUnitUid) firstUnitUid = unit.uid;
      }
      return {
        workUid,
        title: detail.series.title,
        importedCount: chosen.length,
        updatedCount: 0,
        firstUnitUid,
      };
    },
    async refreshMediaServerWork(workUid) {
      const count = [...units.values()].filter((u) => u.workUid === workUid).length;
      return {
        workUid,
        addedCount: 0,
        updatedCount: count,
        totalEpisodes: count,
      };
    },
    async prepareMediaServerPlayback(unitUid) {
      const track: import("./types").VideoSubtitleTrack = {
        unitUid,
        subtitleAssetUri: `managed://mock-ms-${unitUid}.srt`,
        fileName: "Japanese.srt",
        format: "srt",
        source: "media_server",
        cues: DEFAULT_MOCK_VIDEO_CUES,
      };
      mockSubtitlesByUnit.set(unitUid, track);
      return {
        unitUid,
        serverUid: "mock-server",
        serverKind: "jellyfin",
        itemId: "mock-ep-1",
        syncProgressTwoWay: true,
        remotePositionSeconds: 0,
        remoteDurationSeconds: 1440,
        remoteWatched: false,
        remoteLastPlayedMs: null,
        subtitleTracks: [
          {
            trackId: "0:2",
            streamIndex: 2,
            language: "jpn",
            title: "日本語 (ASS)",
            codec: "ass",
            isText: true,
            isExternal: false,
            isJapanese: true,
            downloadable: true,
          },
        ],
        autoFetchedSubtitles: track,
        subtitleNotice: null,
      };
    },
    async fetchMediaServerSubtitle(input) {
      const track: import("./types").VideoSubtitleTrack = {
        unitUid: input.unitUid,
        subtitleAssetUri: `managed://mock-ms-${input.unitUid}-${input.trackId}.srt`,
        fileName: `Track-${input.trackId}.srt`,
        format: "srt",
        source: "media_server",
        cues: DEFAULT_MOCK_VIDEO_CUES,
      };
      mockSubtitlesByUnit.set(input.unitUid, track);
      return track;
    },
    async reportMediaServerProgress() {
      // No-op in mock mode
    },
    async getJimakuConfig() {
      return buildMockJimakuSummary();
    },
    async saveJimakuConfig(input) {
      if (input.clearApiKey) {
        mockJimakuApiKey = "";
        mockJimakuUpdatedAt = Date.now();
      } else if (input.apiKey !== undefined) {
        mockJimakuApiKey = (input.apiKey ?? "").trim();
        mockJimakuUpdatedAt = Date.now();
      }
      return buildMockJimakuSummary();
    },
    async testJimakuConnection(input) {
      const candidate = input?.apiKey?.trim() || mockJimakuApiKey;
      if (!candidate) {
        return {
          ok: false,
          message:
            "Jimaku API key is not configured. Add your API key from jimaku.cc/account.",
        };
      }
      return {
        ok: true,
        message: "Connected to Jimaku API successfully.",
      };
    },
    async searchJimakuEntries(input) {
      if (!mockJimakuApiKey) {
        throw new Error(
          "Jimaku API key is not configured. Add your API key from jimaku.cc/account.",
        );
      }
      const q = (input.query ?? "").trim().toLowerCase();
      const catalog: import("./types").JimakuEntry[] = [
        {
          id: 42,
          name: "Sousou no Frieren",
          englishName: "Frieren: Beyond Journey's End",
          japaneseName: "葬送のフリーレン",
          anilistId: 154587,
          flags: {
            anime: true,
            movie: false,
            unverified: false,
            external: false,
            adult: false,
          },
          lastModified: "2026-01-12T08:00:00Z",
        },
        {
          id: 108,
          name: "Bocchi the Rock!",
          englishName: "BOCCHI THE ROCK!",
          japaneseName: "ぼっち・ざ・ろっく！",
          anilistId: 130003,
          flags: {
            anime: true,
            movie: false,
            unverified: false,
            external: false,
            adult: false,
          },
          lastModified: "2026-01-05T11:30:00Z",
        },
      ];
      return catalog.filter((entry) => {
        if (input.anilistId && entry.anilistId === input.anilistId) return true;
        if (!q) return true;
        return (
          entry.name.toLowerCase().includes(q) ||
          (entry.englishName ?? "").toLowerCase().includes(q) ||
          (entry.japaneseName ?? "").toLowerCase().includes(q)
        );
      });
    },
    async listJimakuEntryFiles(entryId, episode) {
      if (!mockJimakuApiKey) {
        throw new Error("Jimaku API key is not configured.");
      }
      const epNum = episode ?? 1;
      const epPad = String(epNum).padStart(2, "0");
      return [
        {
          url: `https://jimaku.cc/entry/${entryId}/download/ep${epPad}.ass`,
          name: `Episode_${epPad}_WEBRip.ja.ass`,
          size: 48210,
          lastModified: "2026-01-12T08:00:00Z",
          extension: "ass",
          isArchive: false,
        },
        {
          url: `https://jimaku.cc/entry/${entryId}/download/season_pack.zip`,
          name: `Season_01_Complete.ja.zip`,
          size: 312400,
          lastModified: "2026-01-10T08:00:00Z",
          extension: "zip",
          isArchive: true,
        },
      ];
    },
    async inspectJimakuArchive(input) {
      return {
        archiveName: input.fileName,
        entries: [
          {
            memberPath: "Ep01.ja.srt",
            displayName: "Ep01.ja.srt",
            extension: "srt",
            size: 32100,
          },
          {
            memberPath: "Ep02.ja.srt",
            displayName: "Ep02.ja.srt",
            extension: "srt",
            size: 34200,
          },
        ],
      };
    },
    async downloadJimakuSubtitle(input) {
      const resolvedName = input.archiveMember
        ? input.archiveMember.split("/").pop() || input.fileName
        : input.fileName;
      const ext = resolvedName.split(".").pop()?.toLowerCase() ?? "ass";
      const track: import("./types").VideoSubtitleTrack = {
        unitUid: input.unitUid,
        subtitleAssetUri: `managed://mock-jimaku-${input.unitUid}.${ext}`,
        fileName: resolvedName,
        format: ext,
        source: "jimaku",
        cues: DEFAULT_MOCK_VIDEO_CUES,
      };
      mockSubtitlesByUnit.set(input.unitUid, track);
      return track;
    },
    async getMpvPluginsOverview() {
      return buildMockMpvPluginsOverview();
    },
    async updateMpvPluginsConfig(input) {
      if (typeof input.enabled === "boolean") {
        mockMpvPluginsConfig.enabled = input.enabled;
      }
      if (typeof input.allowMpvOsd === "boolean") {
        mockMpvPluginsConfig.allowMpvOsd = input.allowMpvOsd;
      }
      if (typeof input.forwardUnboundKeys === "boolean") {
        mockMpvPluginsConfig.forwardUnboundKeys = input.forwardUnboundKeys;
      }
      return buildMockMpvPluginsOverview();
    },
    async installMpvPlugin(pluginId) {
      if (pluginId !== "videoclip" && pluginId !== "sponsorblock") {
        throw new Error(`Unknown curated MPV plugin: ${pluginId}`);
      }
      mockInstalledMpvPlugins.add(pluginId);
      mockMpvPluginsConfig.enabled = true;
      mockMpvPluginsConfig.disabledPlugins =
        mockMpvPluginsConfig.disabledPlugins.filter((id) => id !== pluginId);
      if (!mockMpvScriptOpts.has(pluginId)) {
        mockMpvScriptOpts.set(
          pluginId,
          pluginId === "videoclip"
            ? "video_folder_path=~/Videos\naudio_folder_path=~/Music\nvideo_height=480\nuse_ffmpeg=yes\n"
            : "server_address=https://sponsor.ajay.app\ncategories=sponsor,intro,outro,interaction,selfpromo,filler\nskip_categories=sponsor\nmake_chapters=yes\n",
        );
      }
      return buildMockMpvPluginsOverview();
    },
    async setMpvPluginEnabled(pluginId, enabled) {
      if (enabled) {
        mockMpvPluginsConfig.enabled = true;
        mockMpvPluginsConfig.disabledPlugins =
          mockMpvPluginsConfig.disabledPlugins.filter((id) => id !== pluginId);
      } else if (!mockMpvPluginsConfig.disabledPlugins.includes(pluginId)) {
        mockMpvPluginsConfig.disabledPlugins = [
          ...mockMpvPluginsConfig.disabledPlugins,
          pluginId,
        ];
      }
      return buildMockMpvPluginsOverview();
    },
    async uninstallMpvPlugin(pluginId) {
      mockInstalledMpvPlugins.delete(pluginId);
      mockMpvPluginsConfig.disabledPlugins =
        mockMpvPluginsConfig.disabledPlugins.filter((id) => id !== pluginId);
      return buildMockMpvPluginsOverview();
    },
    async getMpvScriptOpt(name) {
      const clean = name.replace(/\.conf$/i, "");
      const exists = mockMpvScriptOpts.has(clean);
      const content =
        mockMpvScriptOpts.get(clean) ??
        (clean === "videoclip"
          ? "video_folder_path=~/Videos\naudio_folder_path=~/Music\nvideo_height=480\nuse_ffmpeg=yes\n"
          : clean === "sponsorblock"
            ? "server_address=https://sponsor.ajay.app\ncategories=sponsor,intro,outro\nskip_categories=sponsor\nmake_chapters=yes\n"
            : "");
      return {
        name: clean,
        path: `~/.local/share/kyaru/mpv/script-opts/${clean}.conf`,
        exists,
        content,
      };
    },
    async saveMpvScriptOpt(input) {
      const clean = input.name.replace(/\.conf$/i, "");
      mockMpvScriptOpts.set(clean, input.content);
      return {
        name: clean,
        path: `~/.local/share/kyaru/mpv/script-opts/${clean}.conf`,
        exists: true,
        content: input.content,
      };
    },
    async getConnectStatus() {
      return buildMockConnectStatus();
    },
    async updateConnectConfig(input) {
      mockConnectConfig = {
        ...mockConnectConfig,
        ...input,
        publicUrls:
          input.publicUrls !== undefined
            ? [...input.publicUrls]
            : mockConnectConfig.publicUrls,
      };
      mockConnectLastError = null;
      emitConnectStatus();
      return buildMockConnectStatus();
    },
    async createConnectPairingTicket() {
      const ticketId = nextUid("tkt");
      const addresses = buildMockConnectStatus().hostAddresses;
      const params = new URLSearchParams();
      params.set("v", "1");
      params.set("h", mockConnectHostId);
      params.set("n", mockConnectConfig.deviceName || "Kyaru Desktop");
      params.set("fp", mockConnectCertFp);
      params.set("k", `${ticketId}.mockSecretBase64UrlToken192Bit`);
      for (const a of addresses) {
        params.append("a", a.url);
      }
      return {
        ticketId,
        pairingUri: `kyaru://pair?${params.toString()}`,
        expiresAtMs: Date.now() + 5 * 60 * 1000,
        hostId: mockConnectHostId,
        deviceName: mockConnectConfig.deviceName || "Kyaru Desktop",
        certFingerprint: mockConnectCertFp,
        addresses,
      };
    },
    async respondConnectPairingRequest(input) {
      const idx = mockPendingPairRequests.findIndex(
        (r) => r.requestId === input.requestId,
      );
      if (idx < 0) {
        throw new Error(`Pairing request '${input.requestId}' not found`);
      }
      const req = mockPendingPairRequests[idx];
      const nextStatus: import("./types").ConnectPairRequestStatus = input.approve
        ? req.requiresPin
          ? "pin_required"
          : "completed"
        : "denied";
      const updated: import("./types").PendingPairingRequest = {
        ...req,
        status: nextStatus,
        pinCode:
          input.approve && req.requiresPin ? req.pinCode || "482910" : null,
      };
      if (nextStatus === "completed") {
        mockPendingPairRequests.splice(idx, 1);
        mockPairedClients = [
          ...mockPairedClients.filter((c) => c.deviceId !== req.clientDeviceId),
          {
            deviceId: req.clientDeviceId,
            deviceName: req.clientDeviceName,
            platform: req.clientPlatform,
            pairedAtMs: Date.now(),
            lastSeenAtMs: Date.now(),
            lastIp: req.remoteIp,
          },
        ];
      } else if (nextStatus === "denied") {
        mockPendingPairRequests.splice(idx, 1);
      } else {
        mockPendingPairRequests[idx] = updated;
      }
      emitConnectStatus();
      return updated;
    },
    async revokeConnectClient(deviceId) {
      mockPairedClients = mockPairedClients.filter((c) => c.deviceId !== deviceId);
      emitConnectStatus();
      return buildMockConnectStatus();
    },
    async regenerateConnectHostCert() {
      const ts = Date.now().toString(16).padStart(12, "0");
      mockConnectCertFp = (ts + "9876543210fedcba".repeat(4)).slice(0, 64);
      emitConnectStatus();
      return buildMockConnectStatus();
    },
    async discoverConnectLanHosts() {
      return [
        {
          hostId: "host-lan-desktop-01",
          deviceName: "Meiya Desktop",
          shortFingerprint: "a1b2c3d4e5f6",
          url: "https://192.168.1.42:19640",
          port: 19640,
          discoveredAtMs: Date.now(),
        },
      ];
    },
    async pairConnectWithUri(input) {
      const raw = input.pairingUri.trim();
      if (!raw.startsWith("kyaru://pair?")) {
        throw new Error("Invalid pairing URI — expected kyaru://pair?...");
      }
      const query = raw.slice("kyaru://pair?".length);
      const params = new URLSearchParams(query);
      const hostId = params.get("h") || nextUid("host");
      const deviceName = params.get("n") || "Kyaru Host";
      const certFingerprint = params.get("fp") || mockConnectCertFp;
      const addrUrls = params.getAll("a").filter((u) => u.trim().length > 0);
      const addresses: import("./types").ConnectAddressCandidate[] =
        addrUrls.length > 0
          ? addrUrls.map((url, idx) => ({
              url,
              tier:
                url.includes("100.") || url.includes("fd7a:")
                  ? "overlay"
                  : idx === 0
                    ? "lan"
                    : "public",
              label:
                url.includes("100.") || url.includes("fd7a:")
                  ? "Tailscale"
                  : idx === 0
                    ? "LAN"
                    : "Public URL",
            }))
          : [
              {
                url: "https://192.168.1.42:19640",
                tier: "lan",
                label: "LAN",
              },
            ];
      const paired: import("./types").PairedHostSummary = {
        hostId,
        deviceName,
        certFingerprint,
        addresses,
        activeRouteUrl: addresses[0]?.url ?? null,
        activeRouteTier: addresses[0]?.tier ?? null,
        pairedAtMs: Date.now(),
        lastSyncedAtMs: null,
        ffmpegAvailable: true,
      };
      mockSavedHosts = [
        ...mockSavedHosts.filter((h) => h.hostId !== hostId),
        paired,
      ];
      mockConnectConfig = {
        ...mockConnectConfig,
        role: "client",
        activeHostId: hostId,
      };
      emitConnectStatus();
      return paired;
    },
    async requestConnectPairing(input) {
      const url = input.hostUrl.trim();
      if (!url) {
        throw new Error("Host URL is required");
      }
      const requestId = nextUid("pairreq");
      const isLan =
        /https?:\/\/(192\.168\.|10\.|172\.(1[6-9]|2\d|3[01])\.|127\.0\.0\.1|localhost)/i.test(
          url,
        );
      const hostId = `host-${url.replace(/[^a-z0-9]/gi, "").slice(0, 12) || "remote"}`;
      const hostName = isLan ? "Meiya Desktop" : "Remote Kyaru Host";
      const existing = mockSavedHosts.find((h) => h.hostId === hostId);
      const certFingerprint = mockConnectCertFp;
      const certChanged = Boolean(
        existing && existing.certFingerprint !== certFingerprint,
      );
      const requiresPin = !isLan;
      mockClientPendingPairs.set(requestId, {
        hostUrl: url,
        hostId,
        hostName,
        certFingerprint,
        requiresPin,
        pin: "482910",
        status: requiresPin ? "pin_required" : "pending",
      });
      return {
        requestId,
        hostId,
        hostName,
        certFingerprint,
        certChanged,
        status: requiresPin ? "pin_required" : "pending",
        requiresPin,
        host: null,
      };
    },
    async pollConnectPairing(hostUrl, requestId) {
      const entry = mockClientPendingPairs.get(requestId);
      if (!entry) {
        throw new Error(`Unknown pairing request '${requestId}'`);
      }
      if (!entry.requiresPin) {
        entry.status = "completed";
        const paired: import("./types").PairedHostSummary = {
          hostId: entry.hostId,
          deviceName: entry.hostName,
          certFingerprint: entry.certFingerprint,
          addresses: [{ url: hostUrl, tier: "lan", label: "LAN" }],
          activeRouteUrl: hostUrl,
          activeRouteTier: "lan",
          pairedAtMs: Date.now(),
          lastSyncedAtMs: null,
          ffmpegAvailable: true,
        };
        mockSavedHosts = [
          ...mockSavedHosts.filter((h) => h.hostId !== entry.hostId),
          paired,
        ];
        mockConnectConfig = {
          ...mockConnectConfig,
          role: "client",
          activeHostId: entry.hostId,
        };
        emitConnectStatus();
        return {
          requestId,
          hostId: entry.hostId,
          hostName: entry.hostName,
          certFingerprint: entry.certFingerprint,
          certChanged: false,
          status: "completed",
          requiresPin: false,
          host: paired,
        };
      }
      return {
        requestId,
        hostId: entry.hostId,
        hostName: entry.hostName,
        certFingerprint: entry.certFingerprint,
        certChanged: false,
        status: entry.status,
        requiresPin: entry.requiresPin,
        host: null,
      };
    },
    async completeConnectPinPairing(input) {
      const entry = mockClientPendingPairs.get(input.requestId);
      if (!entry) {
        throw new Error(`Unknown pairing request '${input.requestId}'`);
      }
      if (!/^\d{6}$/.test(input.pin.trim())) {
        throw new Error("Enter the 6-digit PIN shown on the Host");
      }
      entry.status = "completed";
      const tier: import("./types").ConnectRouteTier = input.hostUrl.includes("100.")
        ? "overlay"
        : "public";
      const paired: import("./types").PairedHostSummary = {
        hostId: entry.hostId,
        deviceName: entry.hostName,
        certFingerprint: entry.certFingerprint,
        addresses: [
          {
            url: input.hostUrl,
            tier,
            label: tier === "overlay" ? "Tailscale" : "Public URL",
          },
        ],
        activeRouteUrl: input.hostUrl,
        activeRouteTier: tier,
        pairedAtMs: Date.now(),
        lastSyncedAtMs: null,
        ffmpegAvailable: true,
      };
      mockSavedHosts = [
        ...mockSavedHosts.filter((h) => h.hostId !== entry.hostId),
        paired,
      ];
      mockConnectConfig = {
        ...mockConnectConfig,
        role: "client",
        activeHostId: entry.hostId,
      };
      emitConnectStatus();
      return paired;
    },
    async switchConnectHost(hostId) {
      if (hostId !== null && !mockSavedHosts.some((h) => h.hostId === hostId)) {
        throw new Error(`Host '${hostId}' not found`);
      }
      mockConnectConfig = {
        ...mockConnectConfig,
        activeHostId: hostId,
      };
      emitConnectStatus();
      return buildMockConnectStatus();
    },
    async removeConnectHost(hostId) {
      mockSavedHosts = mockSavedHosts.filter((h) => h.hostId !== hostId);
      if (mockConnectConfig.activeHostId === hostId) {
        mockConnectConfig = {
          ...mockConnectConfig,
          activeHostId: mockSavedHosts[0]?.hostId ?? null,
        };
      }
      emitConnectStatus();
      return buildMockConnectStatus();
    },
    async runConnectSyncNow() {
      if (mockConnectConfig.role !== "client" || !mockConnectConfig.activeHostId) {
        throw new Error("Kyaru Connect client is not paired with an active host");
      }
      mockConnectLastSyncAtMs = Date.now();
      mockSavedHosts = mockSavedHosts.map((h) =>
        h.hostId === mockConnectConfig.activeHostId
          ? { ...h, lastSyncedAtMs: mockConnectLastSyncAtMs }
          : h,
      );
      emitConnectStatus();
      return {
        status: buildMockSyncStatus(),
        pushedGeneration: (mockRemoteGeneration ?? 0) + 1,
        pulledChunks: 0,
        pushedChunks: 0,
        invalidatedDates: [today],
        localChanged: false,
        pulledWorks: 0,
        pulledSessions: 0,
        autoMergedDuplicates: 0,
        uploadedMediaBlobs: 0,
        downloadedMediaBlobs: 0,
      };
    },
    async refreshConnectWatchShelf() {
      return [];
    },
    async downloadConnectVideo(unitUid) {
      const u = units.get(unitUid);
      const totalBytes = 128 * 1024 * 1024;
      for (const listener of mediaDownloadProgressListeners) {
        listener({
          unitUid,
          sha256: u?.mediaAssetSha256 ?? "0".repeat(64),
          bytesTransferred: Math.floor(totalBytes / 2),
          totalBytes,
        });
        listener({
          unitUid,
          sha256: u?.mediaAssetSha256 ?? "0".repeat(64),
          bytesTransferred: totalBytes,
          totalBytes,
        });
      }
      const nextUri = `managed://connect-${unitUid}.mkv`;
      if (u) {
        units.set(unitUid, {
          ...u,
          mediaAssetUri: nextUri,
          updatedAt: Date.now(),
        });
      }
      return {
        unitUid,
        mediaAssetUri: nextUri,
        subtitleAssetUri: `managed://connect-${unitUid}.srt`,
        bytesDownloaded: totalBytes,
      };
    },
    async lookupConnectHostDictionary(text) {
      const q = text.trim();
      if (!q) {
        return { query: "", matchedLength: 0, entries: [] };
      }
      return {
        query: q,
        matchedLength: Math.min(q.length, 2),
        entries: [
          {
            headword: q.slice(0, 4),
            reading: "ほすと",
            deinflectionTrace: [],
            tags: ["n"],
            pitchAccents: [{ dictionary: "Host Kanjium", positions: [1] }],
            frequencies: [{ dictionary: "JPDB", displayValue: "1,200" }],
            definitions: [
              {
                dictionary: "Host Jitendex",
                tags: ["noun"],
                glosses: [`Remote definition from Kyaru Connect Host for ${q}`],
              },
            ],
          },
        ],
      };
    },
    async respondConnectDictionaryLookup() {
      return { ok: true };
    },
    subscribeConnectPairingRequests(cb) {
      mockConnectPairListeners.add(cb);
      return () => {
        mockConnectPairListeners.delete(cb);
      };
    },
    subscribeConnectStatus(cb) {
      mockConnectStatusListeners.add(cb);
      return () => {
        mockConnectStatusListeners.delete(cb);
      };
    },
    subscribeConnectDictLookupRequests(cb) {
      mockConnectDictListeners.add(cb);
      return () => {
        mockConnectDictListeners.delete(cb);
      };
    },
  };
}

const mockMpvPluginsConfig: import("./types").MpvPluginsConfig = {
  enabled: false,
  allowMpvOsd: true,
  forwardUnboundKeys: true,
  disabledPlugins: [],
};
const mockInstalledMpvPlugins = new Set<string>();
const mockMpvScriptOpts = new Map<string, string>();

function buildMockMpvPluginsOverview(): import("./types").MpvPluginsOverview {
  const disabled = new Set(mockMpvPluginsConfig.disabledPlugins);
  const vcInstalled = mockInstalledMpvPlugins.has("videoclip");
  const sbInstalled = mockInstalledMpvPlugins.has("sponsorblock");
  return {
    config: {
      ...mockMpvPluginsConfig,
      disabledPlugins: [...mockMpvPluginsConfig.disabledPlugins],
    },
    mpvConfigDir: "~/.local/share/kyaru/mpv",
    scriptsDir: "~/.local/share/kyaru/mpv/scripts",
    scriptOptsDir: "~/.local/share/kyaru/mpv/script-opts",
    hostTools: [
      { name: "ffmpeg", available: true, version: "ffmpeg version 7.1 (mock)" },
      { name: "python3", available: true, version: "Python 3.12.7 (mock)" },
    ],
    plugins: [
      {
        id: "videoclip",
        name: "Videoclip",
        curated: true,
        installed: vcInstalled,
        enabled: vcInstalled && !disabled.has("videoclip"),
        description: "Export video and audio clips from the player.",
        repo: "Ajatt-Tools/videoclip",
        homepageUrl: "https://github.com/Ajatt-Tools/videoclip",
        entryPath: vcInstalled
          ? "~/.local/share/kyaru/mpv/scripts/videoclip"
          : null,
        scriptOptName: "videoclip",
        hasScriptOpt: mockMpvScriptOpts.has("videoclip"),
        requiredTool: "ffmpeg",
        requiredToolAvailable: true,
        defaultKeybinding: "c",
      },
      {
        id: "sponsorblock",
        name: "SponsorBlock",
        curated: true,
        installed: sbInstalled,
        enabled: sbInstalled && !disabled.has("sponsorblock"),
        description:
          "Skips sponsors, intros, and outros on YouTube with chapter markers.",
        repo: "po5/mpv_sponsorblock",
        homepageUrl: "https://github.com/po5/mpv_sponsorblock",
        entryPath: sbInstalled
          ? "~/.local/share/kyaru/mpv/scripts/sponsorblock.lua"
          : null,
        scriptOptName: "sponsorblock",
        hasScriptOpt: mockMpvScriptOpts.has("sponsorblock"),
        requiredTool: "python3",
        requiredToolAvailable: true,
        defaultKeybinding: "g / G / h / H",
      },
    ],
  };
}

let mockJimakuApiKey = "";
let mockJimakuUpdatedAt: number | null = null;

function buildMockJimakuSummary(): import("./types").JimakuConfigSummary {
  const trimmed = mockJimakuApiKey.trim();
  const hasApiKey = trimmed.length > 0;
  const apiKeyHint = !hasApiKey
    ? null
    : trimmed.length <= 6
      ? "••••••"
      : `••••${trimmed.slice(-4)}`;
  return {
    hasApiKey,
    apiKeyHint,
    updatedAt: hasApiKey ? mockJimakuUpdatedAt : null,
  };
}

const mockMediaServers = new Map<string, import("./types").MediaServerSummary>();

const mockWebnovelListeners = new Set<
  (event: import("./types").WebnovelProgressEvent) => void
>();
const mockWebnovelCancelled = new Set<string>();

function parseMockWebnovelUrl(raw: string): {
  provider: import("./types").WebnovelProvider;
  novelId: string;
  canonicalUrl: string;
} {
  const trimmed = raw.trim();
  const withScheme = /^https?:\/\//i.test(trimmed) ? trimmed : `https://${trimmed}`;
  let parsed: URL;
  try {
    parsed = new URL(withScheme);
  } catch {
    throw new Error("That does not look like a valid web novel URL.");
  }
  const host = parsed.hostname.toLowerCase();
  const segs = parsed.pathname.split("/").filter(Boolean);
  if ((host === "syosetu.org" || host === "www.syosetu.org") && segs[0] === "novel" && /^\d+$/.test(segs[1] ?? "")) {
    return {
      provider: "hameln",
      novelId: segs[1],
      canonicalUrl: `https://syosetu.org/novel/${segs[1]}/`,
    };
  }
  if ((host === "ncode.syosetu.com" || host === "novel18.syosetu.com") && /^n[a-z0-9]{3,13}$/i.test(segs[0] ?? "")) {
    const provider = host === "novel18.syosetu.com" ? "narou18" : "narou";
    const id = segs[0].toLowerCase();
    return {
      provider,
      novelId: id,
      canonicalUrl: `https://${host}/${id}/`,
    };
  }
  throw new Error(
    "Unsupported site. Enter a link from syosetu.org, ncode.syosetu.com, or novel18.syosetu.com.",
  );
}

let mockHoshiAndroidConfig: import("./types").HoshiAndroidConfig = {
  targetKind: "google_drive",
  direction: "bidirectional",
  localFolderPath: "",
  importSessions: true,
  exportSessions: true,
  lastSyncAtMs: null,
};

function buildMockHoshiReport(
  request: import("./types").HoshiAndroidRunRequest,
): import("./types").HoshiAndroidSyncReport {
  const targetKind = request.targetKind ?? mockHoshiAndroidConfig.targetKind;
  const direction = request.direction ?? mockHoshiAndroidConfig.direction;
  const importSessions =
    request.importSessions ?? mockHoshiAndroidConfig.importSessions;
  const exportSessions =
    request.exportSessions ?? mockHoshiAndroidConfig.exportSessions;
  const dryRun = Boolean(request.dryRun);
  if (
    targetKind === "local_folder" &&
    !(request.localFolderPath ?? mockHoshiAndroidConfig.localFolderPath).trim()
  ) {
    throw new Error("Enter a local Hoshi Reader / Syncthing folder path first.");
  }
  const detectedLayout =
    targetKind === "google_drive"
      ? "google_drive_hoshi_state"
      : targetKind === "local_folder"
        ? "hoshi_books_dir"
        : "hoshi_books_archive";
  const pull = direction !== "push_to_hoshi";
  const push = direction !== "pull_from_hoshi";
  return {
    targetKind,
    direction,
    dryRun,
    detectedLayout,
    scannedHoshiBooks: 2,
    matchedBooks: 1,
    unmatchedHoshiBooks: 1,
    unitsUpdated: pull ? 1 : 0,
    remoteBooksWritten: push ? 1 : 0,
    bookmarksPulled: pull ? 1 : 0,
    bookmarksPushed: push && !pull ? 1 : 0,
    highlightsMerged: 2,
    sasayakiSynced: 1,
    sessionsImported: pull && importSessions ? 1 : 0,
    sessionsExported: push && exportSessions ? 1 : 0,
    syncedAtMs: Date.now(),
    items: [
      {
        syncKey: "本好きの下剋上 1",
        hoshiTitle: "Ascendance of a Bookworm Vol. 1",
        matched: true,
        workUid: "work-bookworm",
        workTitle: "Ascendance of a Bookworm",
        unitUid: "unit-bookworm-v1",
        unitLabel: "1",
        matchMethod: "title",
        bookmarkAction: pull ? "pulled" : "pushed",
        localCharCount: 42000,
        remoteCharCount: 46500,
        mergedCharCount: pull ? 46500 : 42000,
        highlightsPulled: pull ? 1 : 0,
        highlightsPushed: push ? 1 : 0,
        sasayakiAction: pull ? "pulled" : "pushed",
        sessionsImported: pull && importSessions ? 1 : 0,
        sessionsExported: push && exportSessions ? 1 : 0,
        note: null,
      },
      {
        syncKey: "未登録の短編",
        hoshiTitle: "Unmatched Short Story",
        matched: false,
        workUid: null,
        workTitle: null,
        unitUid: null,
        unitLabel: null,
        matchMethod: null,
        bookmarkAction: "none",
        localCharCount: null,
        remoteCharCount: 3800,
        mergedCharCount: null,
        highlightsPulled: 0,
        highlightsPushed: 0,
        sasayakiAction: "none",
        sessionsImported: 0,
        sessionsExported: 0,
        note: "No matching Kyaru EPUB unit found",
      },
    ],
    warnings: [],
  };
}

let mockWatchMiningSettings: import("./types").WatchMiningSettings = {
  audioPadStartMs: 150,
  audioPadEndMs: 250,
  audioFormat: "mp3",
  screenshotMode: "webp",
  animatedAvifFps: 10,
  animatedAvifMaxWidth: 640,
  animatedAvifMaxDurationSec: 6,
  pictureField: null,
  sentenceAudioField: null,
  sentenceField: null,
  updateLastCardOverwrite: false,
};

const DEFAULT_MOCK_VIDEO_CUES: import("./types").SubtitleCue[] = [
  {
    index: 0,
    startSeconds: 0,
    endSeconds: 5,
    text: "十年という歳月は、人間にとってあまりにも長い。",
  },
  {
    index: 1,
    startSeconds: 5,
    endSeconds: 10,
    text: "それでも、この冒険は確かに価値があった。",
  },
  {
    index: 2,
    startSeconds: 10,
    endSeconds: 16,
    text: "手加減なしで稽古をつけるから、覚悟しておけ。",
  },
  {
    index: 3,
    startSeconds: 16,
    endSeconds: 22,
    text: "夏の森に響く蝉時雨が、少しだけ懐かしかった。",
  },
];

const mockSubtitlesByUnit = new Map<
  string,
  import("./types").VideoSubtitleTrack
>();

let mockDictionaryConfig: import("./types").DictionaryConfig = {
  enabled: true,
  mode: "relay",
  embeddedPort: 19638,
  endpoint: "http://127.0.0.1:19633",
  scanLength: 16,
  triggerMode: "shift_hover",
  ankiDeck: "",
  ankiModel: "",
};

let mockEmbeddedHachidoriStatus: import("./types").EmbeddedHachidoriStatus = {
  installed: false,
  version: null,
  pinnedVersion: "0.6.0",
  running: false,
  origin: null,
  hostUrl: null,
  settingsUrl: null,
  port: 19638,
  extDir: null,
  lastError: null,
};

function extractMockOauthProjectId(clientId: string): string | null {
  const trimmed = clientId.trim();
  if (!trimmed) return null;
  const dashIdx = trimmed.indexOf("-");
  if (dashIdx > 0) {
    const prefix = trimmed.slice(0, dashIdx);
    if (/^\d+$/.test(prefix)) return prefix;
  }
  return null;
}

let mockSyncConfig: import("./types").SyncConfig = {
  enabled: false,
  transportKind: "disabled",
  profileId: "default",
  localFolderPath: "",
  syncCovers: true,
  syncMediaPolicy: "auto_novels_ondemand_manga",
  syncPreferences: true,
  syncMediaServers: false,
  syncJimaku: false,
  autoSyncIntervalMinutes: 0,
};
let mockGoogleDriveAuth: import("./types").GoogleDriveAuthStatus = {
  connected: false,
  accountEmail: null,
  accountName: null,
  tokenExpiresAtMs: null,
  oauthConfigured: true,
  credentialSource: "env",
  customClientId: "",
  hasCustomClientSecret: false,
  oauthProjectId: "123456789012",
  authFlowState: "idle",
  authFlowError: null,
};
let mockRemoteGeneration: number | null = null;
let mockLastSyncAtMs: number | null = null;
let mockRemoteBackupState: Work[] | null = null;

function buildMockSyncStatus(): import("./types").SyncStatus {
  const unconfigured =
    !mockSyncConfig.enabled ||
    mockSyncConfig.transportKind === "disabled" ||
    (mockSyncConfig.transportKind === "google_drive" && !mockGoogleDriveAuth.connected);
  const state = unconfigured ? "unconfigured" : "clean";
  return {
    config: { ...mockSyncConfig },
    state,
    dirty: false,
    lastSyncAtMs: mockLastSyncAtMs,
    lastSyncDeviceId: mockLastSyncAtMs ? "mock-device" : null,
    remoteGeneration: mockRemoteGeneration,
    lastError: null,
    googleDrive: { ...mockGoogleDriveAuth },
  };
}

function csvIdentityKey(title: string, variant: string): string {
  return `${title.trim().toLowerCase()}\0${variant.trim().toLowerCase()}`;
}

function findWorkByIdentity(
  works: Map<string, Work>,
  title: string,
  variant: string,
): Work | undefined {
  const targetKey = csvIdentityKey(title, variant);
  for (const w of works.values()) {
    if (csvIdentityKey(w.title, w.variant) === targetKey) return w;
  }
  return undefined;
}

function buildMockCsvFields(
  w: Work,
  tags: Map<string, Tag>,
  workTags: Map<string, string[]>,
): import("./types").MediaCsvWorkFields {
  const tagList = (workTags.get(w.uid) ?? [])
    .map((id) => tags.get(id))
    .filter((t): t is Tag => Boolean(t))
    .map((t) => `${t.namespace}:${t.name}`)
    .sort();
  const extraSorted: Record<string, string> = {};
  for (const k of Object.keys(w.extraData).sort()) {
    extraSorted[k] = w.extraData[k];
  }
  return {
    category: w.category,
    subcategory: w.subcategory,
    status: w.status,
    trackingStatus: w.trackingStatus,
    language: w.language,
    description: w.description,
    characterCountTarget: w.characterCountTarget,
    unitCountTarget: w.unitCountTarget,
    tags: tagList,
    extraData: extraSorted,
  };
}

function computeMockCsvReviewToken(
  title: string,
  variant: string,
  existing: { fields: import("./types").MediaCsvWorkFields; updatedAt: number } | null,
): string {
  const payload = JSON.stringify({
    title: title.trim().toLowerCase(),
    variant: variant.trim().toLowerCase(),
    existing,
  });
  let h1 = 0x811c9dc5;
  let h2 = 0x9e3779b9;
  for (let i = 0; i < payload.length; i += 1) {
    const ch = payload.charCodeAt(i);
    h1 ^= ch;
    h1 = Math.imul(h1, 0x01000193);
    h2 ^= ch + (i << 1);
    h2 = Math.imul(h2, 0x85ebca6b);
  }
  return `${(h1 >>> 0).toString(16).padStart(8, "0")}${(h2 >>> 0).toString(16).padStart(8, "0")}`;
}

function parseRfc4180Csv(input: string): string[][] {
  const src = input.replace(/^\uFEFF/, "");
  const rows: string[][] = [];
  let row: string[] = [];
  let field = "";
  let inQuotes = false;

  for (let i = 0; i < src.length; i += 1) {
    const ch = src[i];
    if (inQuotes) {
      if (ch === '"') {
        if (src[i + 1] === '"') {
          field += '"';
          i += 1;
        } else {
          inQuotes = false;
        }
      } else {
        field += ch;
      }
    } else if (ch === '"') {
      inQuotes = true;
    } else if (ch === ",") {
      row.push(field);
      field = "";
    } else if (ch === "\r") {
      if (src[i + 1] === "\n") i += 1;
      row.push(field);
      rows.push(row);
      row = [];
      field = "";
    } else if (ch === "\n") {
      row.push(field);
      rows.push(row);
      row = [];
      field = "";
    } else {
      field += ch;
    }
  }
  if (field.length > 0 || row.length > 0) {
    row.push(field);
    rows.push(row);
  }
  return rows.filter((r) => !(r.length === 1 && r[0].trim() === ""));
}

function analyzeMockCsvRows(
  csvContent: string,
  works: Map<string, Work>,
  tags: Map<string, Tag>,
  workTags: Map<string, string[]>,
): {
  analysis: import("./types").MediaCsvAnalysis;
  parsed: Array<{
    rowIndex: number;
    title: string;
    variant: string;
    fields: import("./types").MediaCsvWorkFields;
  }>;
} {
  const records = parseRfc4180Csv(csvContent);
  if (records.length === 0) {
    throw new Error("CSV file is empty");
  }
  const headers = records[0].map((h) => h.trim().toLowerCase());
  const colIdx = (name: string) => headers.indexOf(name);
  if (colIdx("title") < 0 || colIdx("category") < 0) {
    throw new Error("CSV requires at least 'title' and 'category' columns");
  }
  const parsed: Array<{
    rowIndex: number;
    title: string;
    variant: string;
    fields: import("./types").MediaCsvWorkFields;
  }> = [];
  const seenIdentities = new Set<string>();

  for (let i = 1; i < records.length; i += 1) {
    const rec = records[i];
    const cell = (name: string) => {
      const idx = colIdx(name);
      return idx >= 0 && idx < rec.length ? rec[idx] : "";
    };
    const title = cell("title").trim();
    if (!title) throw new Error(`CSV row ${i + 1} has empty title`);
    const variant = cell("variant").trim();
    const idKey = csvIdentityKey(title, variant);
    if (seenIdentities.has(idKey)) {
      throw new Error(`Duplicate work identity ('${title}', '${variant}') in CSV at row ${i}`);
    }
    seenIdentities.add(idKey);
    const rawTags = cell("tags")
      .split(/[;,]/)
      .map((s) => s.trim())
      .filter(Boolean)
      .sort();
    const extraRaw = cell("extra_data").trim();
    const extraParsed: Record<string, string> = extraRaw ? JSON.parse(extraRaw) : {};
    const extraSorted: Record<string, string> = {};
    for (const k of Object.keys(extraParsed).sort()) {
      extraSorted[k] = String(extraParsed[k] ?? "");
    }
    parsed.push({
      rowIndex: i,
      title,
      variant,
      fields: {
        category: (cell("category").trim() || "Reading") as MediaCategory,
        subcategory: cell("subcategory").trim() || "Unknown",
        status: (cell("status").trim() || "Active") as import("./types").WorkStatus,
        trackingStatus: (cell("tracking_status").trim() || "Ongoing") as import("./types").TrackingStatus,
        language: cell("language").trim() || "Japanese",
        description: cell("description"),
        characterCountTarget: Number(cell("character_count_target").trim() || "0") || 0,
        unitCountTarget: Number(cell("unit_count_target").trim() || "0") || 0,
        tags: rawTags,
        extraData: extraSorted,
      },
    });
  }

  let unchangedCount = 0;
  const newRows: import("./types").MediaCsvNewRow[] = [];
  const conflicts: import("./types").MediaCsvConflict[] = [];

  for (const row of parsed) {
    const existing = findWorkByIdentity(works, row.title, row.variant);
    if (!existing) {
      newRows.push({
        rowIndex: row.rowIndex,
        title: row.title,
        variant: row.variant,
        reviewToken: computeMockCsvReviewToken(row.title, row.variant, null),
        incoming: row.fields,
      });
      continue;
    }
    const existingFields = buildMockCsvFields(existing, tags, workTags);
    const diffs: string[] = [];
    if (existingFields.category !== row.fields.category) diffs.push("category");
    if (existingFields.subcategory !== row.fields.subcategory) diffs.push("subcategory");
    if (existingFields.status !== row.fields.status) diffs.push("status");
    if (existingFields.trackingStatus !== row.fields.trackingStatus) diffs.push("trackingStatus");
    if (existingFields.language !== row.fields.language) diffs.push("language");
    if (existingFields.description !== row.fields.description) diffs.push("description");
    if (existingFields.characterCountTarget !== row.fields.characterCountTarget) {
      diffs.push("characterCountTarget");
    }
    if (existingFields.unitCountTarget !== row.fields.unitCountTarget) {
      diffs.push("unitCountTarget");
    }
    if (JSON.stringify(existingFields.tags) !== JSON.stringify(row.fields.tags)) {
      diffs.push("tags");
    }
    if (JSON.stringify(existingFields.extraData) !== JSON.stringify(row.fields.extraData)) {
      diffs.push("extraData");
    }
    if (diffs.length === 0) {
      unchangedCount += 1;
    } else {
      conflicts.push({
        rowIndex: row.rowIndex,
        title: row.title,
        variant: row.variant,
        reviewToken: computeMockCsvReviewToken(row.title, row.variant, {
          fields: existingFields,
          updatedAt: existing.updatedAt,
        }),
        existing: existingFields,
        incoming: row.fields,
        differingFields: diffs,
      });
    }
  }

  return {
    analysis: {
      totalRows: parsed.length,
      unchangedCount,
      newRows,
      conflicts,
    },
    parsed,
  };
}
