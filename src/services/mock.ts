import {
  isClockPacedCategory,
  isMangaSubcategory,
  shiftIsoDate,
  todayIsoDate,
} from "../dashboard/formatters";
import type {
  AnkiSyncConfig,
  AnkiSyncResult,
  AppServices,
  ApplyMetadataImportInput,
  CreateTagInput,
  CreateWorkInput,
  DailyLookupDensityPoint,
  DashboardFilterRequest,
  DashboardRangeBucket,
  DashboardRangeRequest,
  DashboardRangeResponse,
  DashboardSnapshot,
  GoalInput,
  GoalWithProgress,
  HeatmapCell,
  HourlyRhythmBin,
  KanjiDetailResponse,
  KanjiGridCell,
  KanjiSortPreset,
  LibrarySnapshot,
  LibrarySnapshotRequest,
  LinguisticsQueryRequest,
  LinguisticsSnapshot,
  LiveStatsSnapshot,
  ManualSessionInput,
  MediaCategory,
  NlpBackfillResult,
  NoveltyBucketPoint,
  RangeBucketSeriesPoint,
  SessionSummary,
  StreakSummary,
  SystemThemePalette,
  Tag,
  TelemetryConfig,
  TelemetryConfigResponse,
  TodaySummary,
  Unit,
  UpdateWorkInput,
  UpsertUnitInput,
  WeekdayRhythmBin,
  Work,
  WorkDetail,
  WorkSummary,
  WorkTelemetrySummary,
} from "./types";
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
  const nextUid = (prefix: string) => makeUid(prefix, ++uidSeq);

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
        subcategory: "JRPG",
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
    ["work-bookworm", ["tag-fantasy", "tag-immersion"]],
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
        mediaAssetUri: null,
        mediaAssetSha256: null,
        readerProgressJson: "{}",
        createdAt: nowMs - 86_400_000 * 7,
        updatedAt: nowMs - 3_600_000,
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
        mediaAssetUri: null,
        mediaAssetSha256: null,
        readerProgressJson: "{}",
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
  };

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

  const liveListeners = new Set<(snap: LiveStatsSnapshot) => void>();

  const buildWorkSummary = (w: Work): WorkSummary => {
    const wUnits = Array.from(units.values()).filter((u) => u.workUid === w.uid);
    const totalUnitChars = wUnits.reduce((acc, u) => acc + u.characterCount, 0);
    const completedUnitCount = wUnits.filter(
      (u) => u.trackingStatus === "Complete",
    ).length;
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
    { character: "本", frequency: 142, zipfIntensity: 0.96, ankiMaturity: "mature", linkedWordsCount: 14, jlptLevel: 5, joyoGrade: 1 },
    { character: "語", frequency: 118, zipfIntensity: 0.92, ankiMaturity: "mature", linkedWordsCount: 11, jlptLevel: 5, joyoGrade: 2 },
    { character: "魔", frequency: 95, zipfIntensity: 0.87, ankiMaturity: "mature", linkedWordsCount: 9, jlptLevel: 2, joyoGrade: 8 },
    { character: "法", frequency: 88, zipfIntensity: 0.85, ankiMaturity: "mature", linkedWordsCount: 10, jlptLevel: 3, joyoGrade: 4 },
    { character: "読", frequency: 84, zipfIntensity: 0.83, ankiMaturity: "mature", linkedWordsCount: 8, jlptLevel: 5, joyoGrade: 2 },
    { character: "時", frequency: 79, zipfIntensity: 0.81, ankiMaturity: "mature", linkedWordsCount: 12, jlptLevel: 5, joyoGrade: 2 },
    { character: "界", frequency: 71, zipfIntensity: 0.78, ankiMaturity: "mature", linkedWordsCount: 7, jlptLevel: 4, joyoGrade: 3 },
    { character: "言", frequency: 68, zipfIntensity: 0.76, ankiMaturity: "mature", linkedWordsCount: 13, jlptLevel: 5, joyoGrade: 2 },
    { character: "思", frequency: 63, zipfIntensity: 0.74, ankiMaturity: "learning", linkedWordsCount: 9, jlptLevel: 4, joyoGrade: 2 },
    { character: "見", frequency: 60, zipfIntensity: 0.72, ankiMaturity: "mature", linkedWordsCount: 15, jlptLevel: 5, joyoGrade: 1 },
    { character: "書", frequency: 54, zipfIntensity: 0.69, ankiMaturity: "mature", linkedWordsCount: 10, jlptLevel: 5, joyoGrade: 2 },
    { character: "知", frequency: 49, zipfIntensity: 0.66, ankiMaturity: "learning", linkedWordsCount: 8, jlptLevel: 4, joyoGrade: 2 },
    { character: "想", frequency: 44, zipfIntensity: 0.63, ankiMaturity: "learning", linkedWordsCount: 6, jlptLevel: 3, joyoGrade: 3 },
    { character: "旅", frequency: 41, zipfIntensity: 0.61, ankiMaturity: "mature", linkedWordsCount: 5, jlptLevel: 4, joyoGrade: 3 },
    { character: "命", frequency: 37, zipfIntensity: 0.58, ankiMaturity: "learning", linkedWordsCount: 7, jlptLevel: 3, joyoGrade: 3 },
    { character: "貴", frequency: 34, zipfIntensity: 0.55, ankiMaturity: "learning", linkedWordsCount: 4, jlptLevel: 2, joyoGrade: 6 },
    { character: "族", frequency: 32, zipfIntensity: 0.53, ankiMaturity: "mature", linkedWordsCount: 5, jlptLevel: 4, joyoGrade: 3 },
    { character: "兵", frequency: 28, zipfIntensity: 0.49, ankiMaturity: "none", linkedWordsCount: 4, jlptLevel: 2, joyoGrade: 4 },
    { character: "士", frequency: 26, zipfIntensity: 0.47, ankiMaturity: "none", linkedWordsCount: 5, jlptLevel: 2, joyoGrade: 4 },
    { character: "紙", frequency: 23, zipfIntensity: 0.44, ankiMaturity: "mature", linkedWordsCount: 4, jlptLevel: 4, joyoGrade: 2 },
    { character: "羊", frequency: 19, zipfIntensity: 0.40, ankiMaturity: "none", linkedWordsCount: 2, jlptLevel: 2, joyoGrade: 3 },
    { character: "皮", frequency: 17, zipfIntensity: 0.37, ankiMaturity: "learning", linkedWordsCount: 3, jlptLevel: 3, joyoGrade: 3 },
    { character: "契", frequency: 14, zipfIntensity: 0.33, ankiMaturity: "none", linkedWordsCount: 2, jlptLevel: 1, joyoGrade: 8 },
    { character: "約", frequency: 13, zipfIntensity: 0.31, ankiMaturity: "mature", linkedWordsCount: 4, jlptLevel: 3, joyoGrade: 4 },
    { character: "呪", frequency: 11, zipfIntensity: 0.28, ankiMaturity: "none", linkedWordsCount: 2, jlptLevel: 1, joyoGrade: 8 },
    { character: "葬", frequency: 9, zipfIntensity: 0.24, ankiMaturity: "learning", linkedWordsCount: 2, jlptLevel: 1, joyoGrade: 8 },
    { character: "瞑", frequency: 6, zipfIntensity: 0.18, ankiMaturity: "none", linkedWordsCount: 1, jlptLevel: null, joyoGrade: null },
    { character: "儚", frequency: 4, zipfIntensity: 0.14, ankiMaturity: "none", linkedWordsCount: 1, jlptLevel: null, joyoGrade: null },
  ];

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
      telemetryConfig = { ...input };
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

    async getLinguisticsSnapshot(
      req?: LinguisticsQueryRequest,
    ): Promise<LinguisticsSnapshot> {
      const minLookups = req?.minLookups ?? 2;
      const kanjiSort: KanjiSortPreset = req?.kanjiSort ?? "frequency";
      const bucketChars = req?.noveltyBucketChars ?? 25000;
      const workFilter = req?.workUid ? works.get(req.workUid) ?? null : null;

      const sortedKanji = [...kanjiSeed].sort((a, b) => {
        switch (kanjiSort) {
          case "jlpt":
            return (b.jlptLevel ?? 0) - (a.jlptLevel ?? 0) || b.frequency - a.frequency;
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
      });

      const miningCandidates = [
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
      );

      const noveltyCurve: NoveltyBucketPoint[] = Array.from({ length: 8 }, (_, idx) => {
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
      });

      const lookupDensity: DailyLookupDensityPoint[] = Array.from(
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
      );

      return {
        totalUniqueWords: 3840,
        totalUniqueKanji: sortedKanji.length,
        wordsInAnki: 612,
        totalLookups: 498,
        totalMined: 134,
        lookupToMinedConversionPct: 26.9,
        postMiningRelookupRatePct: 8.4,
        untokenizedEventsCount: 0,
        ankiSyncedNotesCount: 612,
        ankiLastSyncedAtMs: ankiConfig.lastSyncedAtMs ?? null,
        miningCandidates,
        relookupLeeches: [
          {
            headword: "契り",
            reading: "ちぎり",
            relookupCount: 3,
            totalLookups: 6,
            maxIntervalDays: 21,
            totalLapses: 2,
            contextSentence: "主従の契りを交わした者は裏切ることを許されない。",
          },
        ],
        kanjiGrid: sortedKanji,
        noveltyCurve,
        lookupDensity,
        ankiRetentionByWork: [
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
        ],
        ankiRetentionByTag: [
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
        ],
      };
    },

    async getKanjiDetail(character: string): Promise<KanjiDetailResponse> {
      const cell = kanjiSeed.find((k) => k.character === character);
      return {
        character,
        totalFrequency: cell?.frequency ?? 12,
        jlptLevel: cell?.jlptLevel ?? 3,
        joyoGrade: cell?.joyoGrade ?? 4,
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
  };
}
