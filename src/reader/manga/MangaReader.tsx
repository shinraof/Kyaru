import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type PointerEvent as ReactPointerEvent,
  type WheelEvent as ReactWheelEvent,
} from "react";
import { DictionaryPopup } from "../../dictionary/DictionaryPopup";
import {
  ArrowLeft,
  BarChart3,
  Check,
  Copy,
  FolderOpen,
  LayoutGrid,
  MoreHorizontal,
  Palette,
  Send,
  SlidersHorizontal,
  X,
} from "lucide-react";
import type {
  AppServices,
  DictionaryConfig,
  LiveStatsSnapshot,
  MangaReaderProgress,
  MangaVolumeManifest,
  MediaAssetInfo,
  MediaCategory,
  Unit,
} from "../../services/types";
import { KYARU_THEMES } from "../../theme/colorEngine";
import { useTheme } from "../../theme/ThemeContext";
import { normalizeEpubReaderTheme } from "../progress";
import {
  buildMangaPageTelemetryEvents,
  buildMangaSpreads,
  findSpreadIndexForPage,
  normalizeMangaDirection,
  normalizeMangaPageMode,
  normalizeMangaZoomMode,
  normalizeMokuroDisplayMode,
  orderSpreadForDirection,
} from "./mangaLayoutEngine";
import {
  loadMangaChromePrefs,
  MangaDisplaySheet,
  MangaLayoutSheet,
  MangaMediaSheet,
  MangaPagesSheet,
  MangaStatisticsSheet,
  saveMangaChromePrefs,
  type MangaChromePreferences,
  type MangaPagesSheetTab,
  type MangaReaderPreferences,
} from "./MangaReaderPanels";
import {
  MokuroPageCanvas,
  type MokuroLookupTrigger,
} from "./MokuroPageCanvas";

export interface MangaReaderProps {
  services: AppServices;
  workUid: string;
  workCategory: MediaCategory;
  workSubcategory: string;
  unit: Unit;
  mangaProgress: MangaReaderProgress | null | undefined;
  onUpdateMangaProgress: (
    updater: (prev: MangaReaderProgress) => MangaReaderProgress,
    percentComplete: number,
  ) => void;
  onFlushProgress: () => Promise<void> | void;
  onLiveStats: (stats: LiveStatsSnapshot) => void;
  onBack: () => void;
  liveStats?: LiveStatsSnapshot | null;
  assetInfo?: MediaAssetInfo | null;
  sortedUnits?: Unit[];
  onSelectUnit?: (unitUid: string) => void;
  onOpenBindModal?: () => void;
  reloadNonce?: number;
}

type ActiveSheet =
  | "none"
  | "pages"
  | "layout"
  | "display"
  | "statistics"
  | "media";

function formatShortElapsed(totalSeconds: number): string {
  const safe = Math.max(0, Math.floor(totalSeconds));
  const hrs = Math.floor(safe / 3600);
  const mins = Math.floor((safe % 3600) / 60);
  const secs = safe % 60;
  if (hrs > 0) {
    return `${hrs}:${String(mins).padStart(2, "0")}`;
  }
  return `${mins}:${String(secs).padStart(2, "0")}`;
}

function clampZoomPercent(val: number): number {
  return Math.max(50, Math.min(250, Math.round(val)));
}

export function MangaReader({
  services,
  workUid,
  workCategory,
  workSubcategory,
  unit,
  mangaProgress,
  onUpdateMangaProgress,
  onFlushProgress,
  onLiveStats,
  onBack,
  liveStats = null,
  assetInfo = null,
  sortedUnits = [],
  onSelectUnit,
  onOpenBindModal,
  reloadNonce = 0,
}: MangaReaderProps) {
  const { mode: appThemeMode } = useTheme();
  const [manifest, setManifest] = useState<MangaVolumeManifest | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);

  const [currentPageIndex, setCurrentPageIndex] = useState(() =>
    Math.max(0, (mangaProgress?.currentPage ?? 1) - 1),
  );
  const [highlightedBlock, setHighlightedBlock] = useState<{
    pageIndex: number;
    blockIndex: number;
  } | null>(null);

  const [prefs, setPrefs] = useState<MangaReaderPreferences>(() => ({
    pageMode: normalizeMangaPageMode(mangaProgress?.pageMode),
    readingDirection: normalizeMangaDirection(mangaProgress?.readingDirection),
    firstPageSingle: mangaProgress?.firstPageSingle ?? true,
    zoomMode: normalizeMangaZoomMode(mangaProgress?.zoomMode),
    mokuroVisible: mangaProgress?.mokuroVisible ?? true,
    mokuroDisplayMode: normalizeMokuroDisplayMode(
      mangaProgress?.mokuroDisplayMode,
    ),
    mokuroFontScale:
      typeof mangaProgress?.mokuroFontScale === "number" &&
      Number.isFinite(mangaProgress.mokuroFontScale)
        ? Math.max(0.5, Math.min(2.5, mangaProgress.mokuroFontScale))
        : 1.0,
    readerTheme: normalizeEpubReaderTheme(
      mangaProgress?.readerTheme,
      appThemeMode,
    ),
  }));

  const [chromePrefs, setChromePrefs] = useState<MangaChromePreferences>(() =>
    loadMangaChromePrefs(),
  );
  const [zoomPercent, setZoomPercent] = useState(100);
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const dragStateRef = useRef<{
    active: boolean;
    pointerId: number;
    startX: number;
    startY: number;
    originX: number;
    originY: number;
    moved: boolean;
  }>({
    active: false,
    pointerId: -1,
    startX: 0,
    startY: 0,
    originX: 0,
    originY: 0,
    moved: false,
  });

  // UI Chrome & Modal Bottom Sheets
  const [focusMode, setFocusMode] = useState(false);
  const [fabMenuOpen, setFabMenuOpen] = useState(false);
  const [activeSheet, setActiveSheet] = useState<ActiveSheet>("none");
  const [pagesInitialTab, setPagesInitialTab] =
    useState<MangaPagesSheetTab>("pages");
  const [scrubPreviewPage, setScrubPreviewPage] = useState<number | null>(null);

  // Telemetry state
  const [statsTracking, setStatsTracking] = useState(true);
  const statsTrackingRef = useRef(true);
  statsTrackingRef.current = statsTracking;
  const [localSessionSeconds, setLocalSessionSeconds] = useState(0);
  const [localSessionPages, setLocalSessionPages] = useState(0);
  const [localSessionChars, setLocalSessionChars] = useState(0);
  const highestCreditedPageRef = useRef(-1);

  // Lookup card state
  const [dictConfig, setDictConfig] = useState<DictionaryConfig | null>(null);
  const [lookupBanner, setLookupBanner] = useState<MokuroLookupTrigger | null>(
    null,
  );
  const lookupStartMsRef = useRef<number | null>(null);
  const [copiedLookup, setCopiedLookup] = useState(false);

  useEffect(() => {
    let active = true;
    void services
      .getDictionaryConfig()
      .then((cfg) => {
        if (active) setDictConfig(cfg);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [services]);

  const longStripScrollRef = useRef<HTMLDivElement>(null);
  const stripPageRefs = useRef<Map<number, HTMLDivElement>>(new Map());
  const skipStripScrollSyncRef = useRef(false);

  const themeVars = useMemo(
    () => KYARU_THEMES[prefs.readerTheme].tokens as unknown as CSSProperties,
    [prefs.readerTheme],
  );
  const readerBg =
    prefs.readerTheme === "kyaru-light"
      ? "var(--m3-surface-low)"
      : "var(--m3-surface-lowest)";

  // Local 1-second session timer while tracking & visible
  useEffect(() => {
    if (!statsTracking) return;
    const id = window.setInterval(() => {
      if (!document.hidden) {
        setLocalSessionSeconds((s) => s + 1);
      }
    }, 1000);
    return () => window.clearInterval(id);
  }, [statsTracking]);

  // Load manga manifest
  useEffect(() => {
    let active = true;
    setLoading(true);
    setLoadError(null);
    services
      .openUnitManga(unit.uid)
      .then((m) => {
        if (!active) return;
        setManifest(m);
        const maxIdx = Math.max(0, m.pageCount - 1);
        const initialIdx = Math.max(
          0,
          Math.min(maxIdx, (mangaProgress?.currentPage ?? 1) - 1),
        );
        setCurrentPageIndex(initialIdx);
        highestCreditedPageRef.current = initialIdx;
        setPan({ x: 0, y: 0 });
      })
      .catch((err) => {
        if (active) {
          setLoadError(err instanceof Error ? err.message : String(err));
        }
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
    // Intentionally keyed on unit.uid and reloadNonce so progress ticks don't reload manifest
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [services, unit.uid, reloadNonce]);

  const spreads = useMemo(
    () =>
      buildMangaSpreads(
        manifest?.pages ?? [],
        prefs.pageMode,
        prefs.firstPageSingle,
      ),
    [manifest?.pages, prefs.pageMode, prefs.firstPageSingle],
  );

  const currentSpreadIndex = useMemo(
    () => findSpreadIndexForPage(spreads, currentPageIndex),
    [spreads, currentPageIndex],
  );

  const currentSpread = useMemo(
    () => spreads[currentSpreadIndex] ?? [],
    [spreads, currentSpreadIndex],
  );

  const orderedSpreadPages = useMemo(
    () => orderSpreadForDirection(currentSpread, prefs.readingDirection),
    [currentSpread, prefs.readingDirection],
  );

  const visiblePageIndices = useMemo(
    () => (prefs.pageMode === "long_strip" ? [currentPageIndex] : currentSpread),
    [prefs.pageMode, currentPageIndex, currentSpread],
  );

  // Preload adjacent pages (-1, +1, +2, +3)
  useEffect(() => {
    if (!manifest || manifest.pages.length === 0) return;
    const base =
      currentSpread.length > 0
        ? currentSpread[currentSpread.length - 1] ?? currentPageIndex
        : currentPageIndex;
    const offsets = [-1, 1, 2, 3];
    for (const off of offsets) {
      const idx = base + off;
      if (idx >= 0 && idx < manifest.pages.length) {
        const url = manifest.pages[idx]?.imageUrl;
        if (url) {
          const img = new Image();
          img.src = url;
        }
      }
    }
  }, [manifest, currentSpread, currentPageIndex]);

  const persistProgress = useCallback(
    (
      pageIdx: number,
      nextPrefs: MangaReaderPreferences,
      overrideTotalPages?: number,
    ) => {
      const total = overrideTotalPages ?? manifest?.pageCount ?? 0;
      const clampedIdx = total > 0 ? Math.max(0, Math.min(total - 1, pageIdx)) : 0;
      const currentPage = clampedIdx + 1;
      const pct = total > 0 ? (currentPage / total) * 100 : 0;
      onUpdateMangaProgress(
        (prev) => ({
          ...prev,
          currentPage,
          totalPages: total || prev.totalPages,
          pageMode: nextPrefs.pageMode,
          readingDirection: nextPrefs.readingDirection,
          zoomMode: nextPrefs.zoomMode,
          firstPageSingle: nextPrefs.firstPageSingle,
          mokuroVisible: nextPrefs.mokuroVisible,
          mokuroDisplayMode: nextPrefs.mokuroDisplayMode,
          mokuroFontScale: nextPrefs.mokuroFontScale,
          readerTheme: nextPrefs.readerTheme,
        }),
        pct,
      );
    },
    [manifest?.pageCount, onUpdateMangaProgress],
  );

  const emitHighWaterTelemetry = useCallback(
    (targetPageIndex: number) => {
      if (!manifest || !statsTrackingRef.current) return;
      if (highestCreditedPageRef.current < 0) {
        highestCreditedPageRef.current = targetPageIndex;
        return;
      }
      if (targetPageIndex <= highestCreditedPageRef.current) return;

      const startIdx = highestCreditedPageRef.current + 1;
      const endIdx = Math.min(targetPageIndex, manifest.pages.length - 1);
      highestCreditedPageRef.current = endIdx;

      const nowMs = Date.now();
      const events = [];
      let addedPages = 0;
      let addedChars = 0;
      for (let i = startIdx; i <= endIdx; i += 1) {
        const page = manifest.pages[i];
        if (!page) continue;
        events.push(
          ...buildMangaPageTelemetryEvents({
            workUid,
            unitUid: unit.uid,
            category: workCategory,
            subcategory: workSubcategory,
            page,
            nowMs: nowMs + (i - startIdx) * 100,
          }),
        );
        addedPages += 1;
        addedChars += page.charCount;
      }

      if (events.length === 0) return;
      setLocalSessionPages((p) => p + addedPages);
      setLocalSessionChars((c) => c + addedChars);
      void services
        .ingestReadingEvents(events)
        .then(onLiveStats)
        .catch(() => {});
    },
    [
      manifest,
      onLiveStats,
      services,
      unit.uid,
      workCategory,
      workSubcategory,
      workUid,
    ],
  );

  const goToPage = useCallback(
    (
      rawPageIndex: number,
      opts?: { highlightBlockIndex?: number | null; scrollStrip?: boolean },
    ) => {
      if (!manifest || manifest.pages.length === 0) return;
      const clamped = Math.max(
        0,
        Math.min(manifest.pages.length - 1, rawPageIndex),
      );
      setCurrentPageIndex(clamped);
      setPan({ x: 0, y: 0 });
      if (opts?.highlightBlockIndex !== undefined) {
        setHighlightedBlock(
          opts.highlightBlockIndex !== null
            ? { pageIndex: clamped, blockIndex: opts.highlightBlockIndex }
            : null,
        );
      } else {
        setHighlightedBlock(null);
      }

      persistProgress(clamped, prefs);

      const targetSpread =
        prefs.pageMode === "spread"
          ? spreads[findSpreadIndexForPage(spreads, clamped)] ?? [clamped]
          : [clamped];
      const maxVisible = targetSpread[targetSpread.length - 1] ?? clamped;
      emitHighWaterTelemetry(maxVisible);

      if (prefs.pageMode === "long_strip" && opts?.scrollStrip !== false) {
        const el = stripPageRefs.current.get(clamped);
        if (el && typeof el.scrollIntoView === "function") {
          skipStripScrollSyncRef.current = true;
          el.scrollIntoView({ behavior: "auto", block: "start" });
          window.setTimeout(() => {
            skipStripScrollSyncRef.current = false;
          }, 120);
        }
      }
    },
    [emitHighWaterTelemetry, manifest, persistProgress, prefs, spreads],
  );

  const stepSpread = useCallback(
    (delta: -1 | 1) => {
      if (!manifest || spreads.length === 0) return;
      if (prefs.pageMode === "long_strip") {
        goToPage(currentPageIndex + delta);
        return;
      }
      const nextSpreadIdx = Math.max(
        0,
        Math.min(spreads.length - 1, currentSpreadIndex + delta),
      );
      if (nextSpreadIdx === currentSpreadIndex) return;
      const targetSpread = spreads[nextSpreadIdx];
      if (!targetSpread || targetSpread.length === 0) return;
      goToPage(targetSpread[0] ?? 0);
    },
    [
      currentPageIndex,
      currentSpreadIndex,
      goToPage,
      manifest,
      prefs.pageMode,
      spreads,
    ],
  );

  const updatePrefs = useCallback(
    (patch: Partial<MangaReaderPreferences>) => {
      setPrefs((prev) => {
        const next = { ...prev, ...patch };
        persistProgress(currentPageIndex, next);
        return next;
      });
      if (patch.zoomMode) {
        setZoomPercent(100);
        setPan({ x: 0, y: 0 });
      }
    },
    [currentPageIndex, persistProgress],
  );

  const updateChromePrefs = useCallback(
    (patch: Partial<MangaChromePreferences>) => {
      setChromePrefs((prev) => {
        const next = { ...prev, ...patch };
        saveMangaChromePrefs(next);
        return next;
      });
    },
    [],
  );

  const handleOpenLookup = useCallback(
    (trigger: MokuroLookupTrigger) => {
      if (lookupStartMsRef.current === null) {
        void services
          .ingestBreakEvent({ kind: "lookup_open", workUid })
          .catch(() => {});
      }
      lookupStartMsRef.current = Date.now();
      setLookupBanner(trigger);
      setCopiedLookup(false);
    },
    [services, workUid],
  );

  const dismissLookup = useCallback(() => {
    const started = lookupStartMsRef.current;
    lookupStartMsRef.current = null;
    if (lookupBanner && started !== null) {
      const dwellMs = Math.max(100, Date.now() - started);
      void services
        .ingestLookupEvent({
          workUid,
          unitUid: unit.uid,
          category: workCategory,
          headword: lookupBanner.word.slice(0, 64),
          surface: lookupBanner.word.slice(0, 64),
          contextSentence: lookupBanner.sentence,
          dwellMs,
        })
        .catch(() => {});
      void services
        .ingestBreakEvent({ kind: "lookup_close", workUid })
        .catch(() => {});
    }
    setLookupBanner(null);
  }, [lookupBanner, services, unit.uid, workCategory, workUid]);

  const handleLogLookupLine = useCallback(() => {
    if (!lookupBanner) return;
    const text = lookupBanner.sentence.trim();
    if (!text) return;
    void services
      .ingestReadingEvents([
        {
          workUid,
          unitUid: unit.uid,
          category: workCategory,
          subcategory: workSubcategory,
          rawText: text,
          pagesDelta: 0,
          source: "kyaru:manga",
          externalLineId: `${unit.uid}:p${lookupBanner.pageIndex}:b${lookupBanner.blockIndex}:manual`,
        },
      ])
      .then(onLiveStats)
      .catch(() => {});
  }, [
    lookupBanner,
    onLiveStats,
    services,
    unit.uid,
    workCategory,
    workSubcategory,
    workUid,
  ]);

  // Track active page while scrolling in long-strip mode
  useEffect(() => {
    if (prefs.pageMode !== "long_strip" || !manifest) return;
    const root = longStripScrollRef.current;
    if (!root || typeof IntersectionObserver === "undefined") return;

    const obs = new IntersectionObserver(
      (entries) => {
        if (skipStripScrollSyncRef.current) return;
        let bestIdx = -1;
        let bestRatio = 0;
        for (const entry of entries) {
          if (!entry.isIntersecting) continue;
          const raw = (entry.target as HTMLElement).dataset.stripIndex;
          const idx = raw ? Number(raw) : -1;
          if (idx >= 0 && entry.intersectionRatio > bestRatio) {
            bestRatio = entry.intersectionRatio;
            bestIdx = idx;
          }
        }
        if (bestIdx >= 0 && bestIdx !== currentPageIndex) {
          setCurrentPageIndex(bestIdx);
          persistProgress(bestIdx, prefs);
          emitHighWaterTelemetry(bestIdx);
        }
      },
      { root, threshold: [0.35, 0.6, 0.85] },
    );

    for (const el of stripPageRefs.current.values()) {
      obs.observe(el);
    }
    return () => obs.disconnect();
  }, [
    currentPageIndex,
    emitHighWaterTelemetry,
    manifest,
    persistProgress,
    prefs,
  ]);

  // Keyboard shortcuts (ref-backed so listener always sees latest manifest/state without re-subscribing)
  const onKeyDownRef = useRef<(e: KeyboardEvent) => void>(() => {});
  onKeyDownRef.current = (e: KeyboardEvent) => {
    const target = e.target as HTMLElement | null;
    const tag = target?.tagName?.toLowerCase();
    if (
      tag === "input" ||
      tag === "textarea" ||
      tag === "select" ||
      (target?.isContentEditable ?? false)
    ) {
      return;
    }

    if (e.key === "Escape") {
      if (lookupBanner) {
        e.preventDefault();
        dismissLookup();
      } else if (activeSheet !== "none") {
        e.preventDefault();
        setActiveSheet("none");
      } else if (fabMenuOpen) {
        e.preventDefault();
        setFabMenuOpen(false);
      } else if (focusMode) {
        e.preventDefault();
        setFocusMode(false);
      }
      return;
    }

    if (activeSheet !== "none") return;

    const isRtl = prefs.readingDirection === "rtl";
    switch (e.key) {
      case "ArrowLeft":
      case "a":
      case "A":
        e.preventDefault();
        stepSpread(isRtl ? 1 : -1);
        break;
      case "ArrowRight":
      case "d":
      case "D":
        e.preventDefault();
        stepSpread(isRtl ? -1 : 1);
        break;
      case " ":
      case "PageDown":
        e.preventDefault();
        stepSpread(1);
        break;
      case "PageUp":
        e.preventDefault();
        stepSpread(-1);
        break;
      case "Home":
        e.preventDefault();
        goToPage(0);
        break;
      case "End":
        e.preventDefault();
        if (manifest) goToPage(manifest.pageCount - 1);
        break;
      case "m":
      case "M":
        if (manifest?.hasMokuro) {
          e.preventDefault();
          updatePrefs({ mokuroVisible: !prefs.mokuroVisible });
        }
        break;
      case "s":
      case "S":
        e.preventDefault();
        updatePrefs({
          pageMode: prefs.pageMode === "single" ? "spread" : "single",
        });
        break;
      case "+":
      case "=":
        e.preventDefault();
        setZoomPercent((z) => clampZoomPercent(z + 15));
        break;
      case "-":
        e.preventDefault();
        setZoomPercent((z) => {
          const next = clampZoomPercent(z - 15);
          if (next <= 100) setPan({ x: 0, y: 0 });
          return next;
        });
        break;
      case "0":
        e.preventDefault();
        setZoomPercent(100);
        setPan({ x: 0, y: 0 });
        break;
      case "f":
      case "F":
        e.preventDefault();
        setFocusMode((v) => !v);
        break;
      default:
        break;
    }
  };
  useEffect(() => {
    const listener = (e: KeyboardEvent) => onKeyDownRef.current(e);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);

  const handleExit = async () => {
    await onFlushProgress();
    onBack();
  };

  const handleWheel = (e: ReactWheelEvent<HTMLDivElement>) => {
    if (!e.ctrlKey) return;
    e.preventDefault();
    const delta = e.deltaY < 0 ? 15 : -15;
    setZoomPercent((z) => {
      const next = clampZoomPercent(z + delta);
      if (next <= 100) setPan({ x: 0, y: 0 });
      return next;
    });
  };

  const handlePointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (zoomPercent <= 100 || e.button !== 0) return;
    dragStateRef.current = {
      active: true,
      pointerId: e.pointerId,
      startX: e.clientX,
      startY: e.clientY,
      originX: pan.x,
      originY: pan.y,
      moved: false,
    };
    e.currentTarget.setPointerCapture?.(e.pointerId);
  };

  const handlePointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const drag = dragStateRef.current;
    if (!drag.active || drag.pointerId !== e.pointerId) return;
    const dx = e.clientX - drag.startX;
    const dy = e.clientY - drag.startY;
    if (Math.abs(dx) > 6 || Math.abs(dy) > 6) {
      drag.moved = true;
    }
    setPan({ x: drag.originX + dx, y: drag.originY + dy });
  };

  const handlePointerUp = (e: ReactPointerEvent<HTMLDivElement>) => {
    const drag = dragStateRef.current;
    if (drag.active && drag.pointerId === e.pointerId) {
      drag.active = false;
      e.currentTarget.releasePointerCapture?.(e.pointerId);
    }
  };

  const handleStageClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if (dragStateRef.current.moved) {
      dragStateRef.current.moved = false;
      return;
    }
    if (prefs.pageMode === "long_strip") {
      setFocusMode((v) => !v);
      return;
    }
    const rect = e.currentTarget.getBoundingClientRect();
    if (rect.width <= 0) return;
    const relX = (e.clientX - rect.left) / rect.width;
    const isRtl = prefs.readingDirection === "rtl";
    if (relX < 0.25) {
      stepSpread(isRtl ? 1 : -1);
    } else if (relX > 0.75) {
      stepSpread(isRtl ? -1 : 1);
    } else {
      setFocusMode((v) => !v);
    }
  };

  const totalPages = manifest?.pageCount ?? 0;
  const activePageNumber = totalPages > 0 ? currentPageIndex + 1 : 0;
  const pctNum = totalPages > 0 ? (activePageNumber / totalPages) * 100 : 0;
  const pctLabel = `${Math.round(pctNum)}%`;

  const effectiveSessionSecs =
    liveStats?.activeWorkUid === workUid && liveStats.activeReadingSeconds > 0
      ? liveStats.activeReadingSeconds
      : localSessionSeconds;
  const effectiveSessionPages = Math.max(
    localSessionPages,
    liveStats?.activeWorkUid === workUid ? liveStats.pagesRead : 0,
  );
  const effectiveSessionChars = Math.max(
    localSessionChars,
    liveStats?.activeWorkUid === workUid ? liveStats.charactersRead : 0,
  );
  const effectivePph =
    liveStats?.activeWorkUid === workUid && liveStats.livePph > 0
      ? liveStats.livePph
      : effectiveSessionSecs > 0 && effectiveSessionPages > 0
        ? (effectiveSessionPages / effectiveSessionSecs) * 3600
        : 0;
  const effectiveCph =
    liveStats?.activeWorkUid === workUid && liveStats.liveCph > 0
      ? liveStats.liveCph
      : effectiveSessionSecs > 0 && effectiveSessionChars > 0
        ? (effectiveSessionChars / effectiveSessionSecs) * 3600
        : 0;

  const bottomStatsParts: string[] = [];
  if (chromePrefs.showReadingTime) {
    bottomStatsParts.push(formatShortElapsed(effectiveSessionSecs));
  }
  if (effectiveSessionPages > 0) {
    bottomStatsParts.push(`${effectiveSessionPages} pg`);
  }
  if (chromePrefs.showReadingSpeed && effectivePph > 0) {
    bottomStatsParts.push(`${Math.round(effectivePph)} pph`);
  }

  const imageFitClass =
    prefs.zoomMode === "fit_height"
      ? "h-full w-auto max-w-none"
      : prefs.zoomMode === "fit_width"
        ? "w-full h-auto max-h-none"
        : prefs.zoomMode === "original"
          ? "h-auto w-auto max-h-none max-w-none"
          : "max-h-full max-w-full";

  const containerFitClass =
    prefs.zoomMode === "fit_height"
      ? "h-full"
      : prefs.zoomMode === "fit_width"
        ? "w-full"
        : prefs.zoomMode === "original"
          ? ""
          : "max-h-full max-w-full";

  const fabMenuItems: Array<{
    id: ActiveSheet;
    label: string;
    icon: typeof LayoutGrid;
    pagesTab?: MangaPagesSheetTab;
  }> = [
    { id: "pages", label: "Pages & Search", icon: LayoutGrid, pagesTab: "pages" },
    { id: "layout", label: "Layout & Mokuro", icon: SlidersHorizontal },
    { id: "display", label: "Display", icon: Palette },
    { id: "statistics", label: "Statistics", icon: BarChart3 },
    { id: "media", label: "Media & Sidecar", icon: FolderOpen },
  ];

  const openSheet = (id: ActiveSheet, pagesTab?: MangaPagesSheetTab) => {
    setFabMenuOpen(false);
    if (pagesTab) setPagesInitialTab(pagesTab);
    setActiveSheet(id);
  };

  const commitScrub = () => {
    if (scrubPreviewPage === null) return;
    const target = scrubPreviewPage;
    setScrubPreviewPage(null);
    goToPage(target - 1);
  };

  return (
    <div
      data-reader-theme={prefs.readerTheme}
      style={{
        ...themeVars,
        backgroundColor: readerBg,
        color: "var(--m3-on-surface)",
      }}
      className="relative flex h-full w-full flex-col overflow-hidden select-none"
    >
      {/* Top Overlay Chrome */}
      <header
        className={`relative z-20 flex shrink-0 items-center justify-between gap-2 px-4 py-2 transition-opacity duration-150 ${
          focusMode ? "pointer-events-none opacity-0" : "opacity-100"
        }`}
      >
        <div className="min-w-0 flex-1">
          {chromePrefs.showTitle && (
            <h1 className="truncate text-xs font-bold text-[var(--m3-on-surface)]">
              {manifest?.title ?? unit.title ?? "Manga"}
            </h1>
          )}
          {chromePrefs.showProgress && totalPages > 0 && (
            <div className="truncate font-mono text-[11px] text-[var(--m3-on-surface-variant)]">
              p. {activePageNumber} / {totalPages} · {pctLabel}
            </div>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          {zoomPercent !== 100 && (
            <button
              type="button"
              onClick={() => {
                setZoomPercent(100);
                setPan({ x: 0, y: 0 });
              }}
              className="rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] px-2.5 py-1 font-mono text-[11px] font-semibold text-[var(--m3-on-surface)] cursor-pointer"
            >
              {zoomPercent}%
            </button>
          )}
        </div>
      </header>

      {/* Main Manga Reading Stage */}
      <div
        className="relative min-h-0 flex-1 overflow-hidden"
        onWheel={handleWheel}
      >
        {loading ? (
          <div className="flex h-full items-center justify-center text-sm text-[var(--m3-on-surface-variant)]">
            Opening manga archive…
          </div>
        ) : loadError ? (
          <div className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center">
            <div className="max-w-md rounded-2xl border border-rose-500/40 bg-rose-500/10 p-4 text-xs text-rose-300">
              {loadError}
            </div>
            <div className="flex items-center gap-2">
              {onOpenBindModal && (
                <button
                  type="button"
                  onClick={onOpenBindModal}
                  className="rounded-full bg-[var(--m3-primary)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-primary)] cursor-pointer"
                >
                  Rebind File
                </button>
              )}
              <button
                type="button"
                onClick={() => void handleExit()}
                className="rounded-full bg-[var(--m3-surface-high)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-surface)] cursor-pointer"
              >
                Back to Bookshelf
              </button>
            </div>
          </div>
        ) : !manifest || manifest.pages.length === 0 ? (
          <div className="flex h-full items-center justify-center text-sm text-[var(--m3-on-surface-variant)]">
            No readable pages found in this archive.
          </div>
        ) : prefs.pageMode === "long_strip" ? (
          <div
            ref={longStripScrollRef}
            onClick={handleStageClick}
            className="flex h-full w-full flex-col items-center gap-2 overflow-y-auto px-2 py-2"
          >
            {manifest.pages.map((page) => (
              <div
                key={page.index}
                data-strip-index={page.index}
                ref={(node) => {
                  if (node) {
                    stripPageRefs.current.set(page.index, node);
                  } else {
                    stripPageRefs.current.delete(page.index);
                  }
                }}
                className="flex w-full justify-center"
                style={{
                  transform:
                    zoomPercent !== 100
                      ? `scale(${zoomPercent / 100})`
                      : undefined,
                  transformOrigin: "top center",
                }}
              >
                <MokuroPageCanvas
                  page={page}
                  mokuroVisible={prefs.mokuroVisible}
                  mokuroDisplayMode={prefs.mokuroDisplayMode}
                  mokuroFontScale={prefs.mokuroFontScale}
                  highlightedBlockIndex={
                    highlightedBlock?.pageIndex === page.index
                      ? highlightedBlock.blockIndex
                      : null
                  }
                  imageClassName="w-full max-w-4xl h-auto"
                  eager={Math.abs(page.index - currentPageIndex) <= 2}
                  dictionaryConfig={dictConfig}
                  onOpenLookup={handleOpenLookup}
                />
              </div>
            ))}
          </div>
        ) : (
          <div
            onClick={handleStageClick}
            onPointerDown={handlePointerDown}
            onPointerMove={handlePointerMove}
            onPointerUp={handlePointerUp}
            onPointerCancel={handlePointerUp}
            className={`flex h-full w-full items-center justify-center px-2 py-1 ${
              prefs.zoomMode === "fit_screen" ? "overflow-hidden" : "overflow-auto"
            } ${zoomPercent > 100 ? "cursor-grab active:cursor-grabbing" : "cursor-pointer"}`}
          >
            <div
              className="flex h-full w-full items-center justify-center gap-1 transition-transform duration-75"
              style={{
                transform:
                  zoomPercent !== 100 || pan.x !== 0 || pan.y !== 0
                    ? `translate(${pan.x}px, ${pan.y}px) scale(${zoomPercent / 100})`
                    : undefined,
              }}
            >
              {orderedSpreadPages.map((idx) => {
                const page = manifest.pages[idx];
                if (!page) return null;
                return (
                  <MokuroPageCanvas
                    key={page.index}
                    page={page}
                    mokuroVisible={prefs.mokuroVisible}
                    mokuroDisplayMode={prefs.mokuroDisplayMode}
                    mokuroFontScale={prefs.mokuroFontScale}
                    highlightedBlockIndex={
                      highlightedBlock?.pageIndex === page.index
                        ? highlightedBlock.blockIndex
                        : null
                    }
                    imageClassName={imageFitClass}
                    containerClassName={containerFitClass}
                    eager
                    dictionaryConfig={dictConfig}
                    onOpenLookup={handleOpenLookup}
                  />
                );
              })}
            </div>
          </div>
        )}

        {/* Floating Lookup Popup Card */}
        {lookupBanner && (
          <>
            <div className="absolute inset-0 z-20" onClick={dismissLookup} />
            <div className="absolute inset-x-3 bottom-3 z-30 mx-auto max-w-md space-y-2 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] p-4 text-xs text-[var(--m3-on-surface)] shadow-2xl">
              <div className="flex items-start justify-between gap-2">
                <div className="min-w-0 text-base font-bold leading-snug text-[var(--m3-on-surface)]">
                  {lookupBanner.word}
                </div>
                <div className="flex shrink-0 items-center gap-1">
                  <button
                    type="button"
                    onClick={() => {
                      void navigator.clipboard?.writeText(lookupBanner.word);
                      setCopiedLookup(true);
                      window.setTimeout(() => setCopiedLookup(false), 1200);
                    }}
                    className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-surface-high)] px-2.5 py-1 text-xs font-semibold text-[var(--m3-on-surface)] cursor-pointer"
                  >
                    {copiedLookup ? (
                      <Check className="h-3.5 w-3.5" />
                    ) : (
                      <Copy className="h-3.5 w-3.5" />
                    )}
                    Copy
                  </button>
                  <button
                    type="button"
                    onClick={dismissLookup}
                    aria-label="Dismiss lookup"
                    className="flex h-7 w-7 items-center justify-center rounded-full text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                  >
                    <X className="h-4 w-4" />
                  </button>
                </div>
              </div>
              <p className="rounded-xl bg-[var(--m3-surface)] p-2.5 text-xs leading-relaxed text-[var(--m3-on-surface-variant)]">
                {lookupBanner.sentence}
              </p>
              {dictConfig?.enabled !== false && (
                <DictionaryPopup
                  services={services}
                  inline
                  recordTelemetry={false}
                  context={{
                    query: lookupBanner.word,
                    sentence: lookupBanner.sentence,
                    workUid,
                    unitUid: unit.uid,
                    sourceTitle: manifest?.title || unit.title,
                  }}
                  onClose={dismissLookup}
                />
              )}
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => {
                    handleLogLookupLine();
                    dismissLookup();
                  }}
                  className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-primary-container)] px-3 py-1 text-xs font-semibold text-[var(--m3-on-primary-container)] cursor-pointer"
                >
                  <Send className="h-3.5 w-3.5" />
                  Log Line
                </button>
              </div>
            </div>
          </>
        )}
      </div>

      {/* Floating Scrubber Preview Pill */}
      {scrubPreviewPage !== null && totalPages > 0 && (
        <div className="pointer-events-none absolute inset-x-4 bottom-24 z-30 flex justify-center">
          <div className="rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] px-4 py-1.5 font-mono text-xs font-semibold text-[var(--m3-on-surface)] shadow-xl">
            Page {scrubPreviewPage} / {totalPages}
          </div>
        </div>
      )}

      {/* Bottom Overlay Chrome */}
      <footer
        className={`relative z-20 shrink-0 px-3 pt-1.5 pb-3 transition-opacity duration-150 ${
          focusMode ? "pointer-events-none opacity-0" : "opacity-100"
        }`}
      >
        <div className="flex items-center justify-between gap-2">
          <button
            type="button"
            onClick={() => void handleExit()}
            aria-label="Back to Bookshelf"
            title="Back to Bookshelf"
            className={`flex h-14 w-14 shrink-0 items-center justify-center rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)] shadow-lg transition active:scale-95 cursor-pointer ${
              chromePrefs.showBackButton ? "" : "invisible pointer-events-none"
            }`}
          >
            <ArrowLeft className="h-6 w-6" />
          </button>

          <div className="flex min-w-0 flex-1 flex-col items-center justify-center gap-1 px-1">
            {bottomStatsParts.length > 0 && (
              <div className="truncate font-mono text-xs font-medium text-[var(--m3-on-surface-variant)]">
                {bottomStatsParts.join(" · ")}
              </div>
            )}
            {chromePrefs.showScrubber && totalPages > 0 && (
              <input
                type="range"
                min={1}
                max={totalPages}
                value={scrubPreviewPage ?? activePageNumber}
                dir={prefs.readingDirection === "rtl" ? "rtl" : "ltr"}
                aria-label="Manga page scrubber"
                onChange={(e) => setScrubPreviewPage(Number(e.target.value))}
                onPointerUp={commitScrub}
                onTouchEnd={commitScrub}
                onKeyUp={(e) => {
                  if (
                    e.key === "ArrowLeft" ||
                    e.key === "ArrowRight" ||
                    e.key === "Home" ||
                    e.key === "End"
                  ) {
                    commitScrub();
                  }
                }}
                className="h-3 w-full max-w-md cursor-pointer accent-[var(--m3-primary)]"
              />
            )}
          </div>

          <button
            type="button"
            onClick={() => setFabMenuOpen((open) => !open)}
            aria-label="Reader menu"
            aria-expanded={fabMenuOpen}
            title="Reader menu"
            className="relative z-40 flex h-14 w-14 shrink-0 items-center justify-center rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)] shadow-lg transition active:scale-95 cursor-pointer"
          >
            {fabMenuOpen ? (
              <X className="h-6 w-6" />
            ) : (
              <MoreHorizontal className="h-6 w-6" />
            )}
          </button>
        </div>
      </footer>

      {/* Expanding Menu FAB Pills */}
      {fabMenuOpen && (
        <div
          className="absolute inset-0 z-30 bg-black/35"
          onClick={() => setFabMenuOpen(false)}
        >
          <div className="absolute right-3 bottom-20 flex flex-col items-end gap-2">
            {fabMenuItems.map((item) => {
              const Icon = item.icon;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    openSheet(item.id, item.pagesTab);
                  }}
                  className="flex items-center gap-2.5 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-primary-container)] py-2.5 pr-3.5 pl-4 text-xs font-semibold text-[var(--m3-on-primary-container)] shadow-xl transition hover:brightness-105 cursor-pointer"
                >
                  <span>{item.label}</span>
                  <Icon className="h-4 w-4" />
                </button>
              );
            })}
          </div>
        </div>
      )}

      {/* Modal Bottom Sheets */}
      {activeSheet === "pages" && manifest && (
        <MangaPagesSheet
          manifest={manifest}
          visiblePageIndices={visiblePageIndices}
          initialTab={pagesInitialTab}
          onSearch={(q) => services.searchUnitManga(unit.uid, q, 60)}
          onJumpToPage={(pageIdx, blockIdx) =>
            goToPage(pageIdx, { highlightBlockIndex: blockIdx ?? null })
          }
          onClose={() => setActiveSheet("none")}
        />
      )}

      {activeSheet === "layout" && (
        <MangaLayoutSheet
          prefs={prefs}
          chromePrefs={chromePrefs}
          zoomPercent={zoomPercent}
          hasMokuro={Boolean(manifest?.hasMokuro)}
          onChangePrefs={updatePrefs}
          onChangeChromePrefs={updateChromePrefs}
          onChangeZoomPercent={(next) => {
            const clamped = clampZoomPercent(next);
            setZoomPercent(clamped);
            if (clamped <= 100) setPan({ x: 0, y: 0 });
          }}
          onClose={() => setActiveSheet("none")}
        />
      )}

      {activeSheet === "display" && (
        <MangaDisplaySheet
          readerTheme={prefs.readerTheme}
          appMode={appThemeMode}
          onChangeTheme={(readerTheme) => updatePrefs({ readerTheme })}
          onClose={() => setActiveSheet("none")}
        />
      )}

      {activeSheet === "statistics" && (
        <MangaStatisticsSheet
          statsTracking={statsTracking}
          onToggleStatsTracking={() => setStatsTracking((v) => !v)}
          sessionSeconds={effectiveSessionSecs}
          sessionPages={effectiveSessionPages}
          sessionChars={effectiveSessionChars}
          livePph={effectivePph}
          liveCph={effectiveCph}
          liveStats={liveStats}
          currentPageNumber={activePageNumber}
          totalPages={totalPages}
          totalChars={manifest?.totalChars ?? 0}
          hasMokuro={Boolean(manifest?.hasMokuro)}
          onClose={() => setActiveSheet("none")}
        />
      )}

      {activeSheet === "media" && manifest && (
        <MangaMediaSheet
          unit={unit}
          manifest={manifest}
          assetInfo={assetInfo}
          sortedUnits={sortedUnits}
          onSelectUnit={onSelectUnit}
          onOpenBindModal={onOpenBindModal}
          onAttachUploadedMokuro={async (file) => {
            const next = await services.attachUnitUploadedMokuro(unit.uid, file);
            setManifest(next);
          }}
          onAttachLocalMokuro={async (localPath) => {
            const next = await services.attachUnitLocalMokuro(
              unit.uid,
              localPath,
            );
            setManifest(next);
          }}
          onDetachMokuro={async () => {
            const next = await services.detachUnitMokuro(unit.uid);
            setManifest(next);
          }}
          onClose={() => setActiveSheet("none")}
        />
      )}
    </div>
  );
}
