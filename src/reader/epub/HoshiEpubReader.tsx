import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { DictionaryPopup } from "../../dictionary/DictionaryPopup";
import {
  extractTextAtPoint,
  matchesDictionaryHoverTrigger,
} from "../../dictionary/triggerScan";
import {
  ArrowLeft,
  BarChart3,
  Check,
  Copy,
  CornerUpLeft,
  CornerUpRight,
  Headphones,
  Highlighter,
  ListTree,
  MoreHorizontal,
  Palette,
  Send,
  Sparkles,
  Timer,
  Trash2,
  Type,
  X,
} from "lucide-react";
import { KYARU_THEMES } from "../../theme/colorEngine";
import { useTheme } from "../../theme/ThemeContext";
import type {
  AppServices,
  DictionaryConfig,
  EpubBookManifest,
  EpubChapterContent,
  HoshiEpubProgress,
  HoshiHighlight,
  HoshiHighlightColor,
  LiveStatsSnapshot,
  MediaAssetInfo,
  MediaCategory,
  Unit,
} from "../../services/types";
import {
  HOSHI_HIGHLIGHT_SWATCHES,
  normalizeEpubReaderTheme,
  normalizeFuriganaMode,
} from "../progress";
import {
  applyHighlightsToContainer,
  buildEpubSentenceEvents,
  extractSelectionContext,
  extractSentencesInCharRange,
  findDomPointForCharOffset,
  indexContainerTextOffsets,
  type SelectionContextResult,
  type TextNodeSpan,
} from "./epubDomEngine";
import {
  EpubAppearanceSheet,
  EpubDisplaySheet,
  EpubGoToSheet,
  EpubMediaSheet,
  EpubStatisticsSheet,
  loadEpubChromePrefs,
  saveEpubChromePrefs,
  type EpubChromePreferences,
  type EpubGalleryImage,
  type EpubReaderPreferences,
  type GoToSheetTab,
} from "./HoshiEpubPanels";

export interface HoshiEpubReaderProps {
  services: AppServices;
  workUid: string;
  workCategory: MediaCategory;
  workSubcategory: string;
  unit: Unit;
  epubProgress: HoshiEpubProgress | null | undefined;
  onUpdateEpubProgress: (
    updater: (prev: HoshiEpubProgress) => HoshiEpubProgress,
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
}

type ActiveSheet =
  | "none"
  | "goto"
  | "appearance"
  | "display"
  | "statistics"
  | "media";

interface JumpTarget {
  chapterIndex: number;
  globalCharOffset: number;
}

const HIGHLIGHT_COLORS: HoshiHighlightColor[] = [
  "yellow",
  "green",
  "blue",
  "pink",
  "purple",
];

const PAGE_GAP = 32;

function fontFamilyCss(family: EpubReaderPreferences["fontFamily"]): string {
  switch (family) {
    case "mincho":
      return '"Shippori Mincho", "Yu Mincho", "Hiragino Mincho ProN", "Noto Serif CJK JP", serif';
    case "gothic":
      return '"Hiragino Kaku Gothic ProN", "Yu Gothic", "Noto Sans CJK JP", sans-serif';
    default:
      return "system-ui, -apple-system, sans-serif";
  }
}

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

function getSafeRangeRect(range: Range, fallbackEl: HTMLElement): DOMRect {
  if (typeof range.getBoundingClientRect === "function") {
    return range.getBoundingClientRect();
  }
  return (
    range.startContainer.parentElement?.getBoundingClientRect() ??
    fallbackEl.getBoundingClientRect()
  );
}

export function HoshiEpubReader({
  services,
  workUid,
  workCategory,
  workSubcategory,
  unit,
  epubProgress,
  onUpdateEpubProgress,
  onFlushProgress,
  onLiveStats,
  onBack,
  liveStats = null,
  assetInfo = null,
  sortedUnits = [],
  onSelectUnit,
  onOpenBindModal,
}: HoshiEpubReaderProps) {
  const { mode: appThemeMode } = useTheme();
  const [manifest, setManifest] = useState<EpubBookManifest | null>(null);
  const [chapterIndex, setChapterIndex] = useState<number>(
    () => epubProgress?.bookmark?.chapterIndex ?? 0,
  );
  const [chapter, setChapter] = useState<EpubChapterContent | null>(null);
  const [chapterImages, setChapterImages] = useState<EpubGalleryImage[]>([]);
  const [loadingManifest, setLoadingManifest] = useState(true);
  const [loadingChapter, setLoadingChapter] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);

  // Android chrome & sheets
  const [focusMode, setFocusMode] = useState(false);
  const [fabMenuOpen, setFabMenuOpen] = useState(false);
  const [activeSheet, setActiveSheet] = useState<ActiveSheet>("none");
  const [goToInitialTab, setGoToInitialTab] =
    useState<GoToSheetTab>("chapters");
  const [fullscreenImage, setFullscreenImage] =
    useState<EpubGalleryImage | null>(null);
  const [imageZoom, setImageZoom] = useState(1);

  // Jump history
  const [jumpBackTarget, setJumpBackTarget] = useState<JumpTarget | null>(null);
  const [jumpForwardTarget, setJumpForwardTarget] = useState<JumpTarget | null>(
    null,
  );

  // Scrubber preview
  const [scrubPreviewChar, setScrubPreviewChar] = useState<number | null>(null);

  // Statistics tracking state
  const [statsTracking, setStatsTracking] = useState(true);
  const statsTrackingRef = useRef(true);
  statsTrackingRef.current = statsTracking;
  const [localSessionSeconds, setLocalSessionSeconds] = useState(0);
  const [localSessionChars, setLocalSessionChars] = useState(0);

  // Preferences synced with HoshiEpubProgress (theme restricted to Kyaru Light / Dark)
  const [prefs, setPrefs] = useState<EpubReaderPreferences>(() => ({
    layoutMode:
      epubProgress?.layoutMode === "horizontal" ? "horizontal" : "vertical",
    flowMode:
      epubProgress?.flowMode === "continuous" ? "continuous" : "paginated",
    readerTheme: normalizeEpubReaderTheme(
      epubProgress?.readerTheme,
      appThemeMode,
    ),
    fontFamily:
      epubProgress?.fontFamily &&
      ["mincho", "gothic", "system"].includes(epubProgress.fontFamily)
        ? epubProgress.fontFamily
        : "mincho",
    fontSize: epubProgress?.fontSize ?? 20,
    lineHeight: epubProgress?.lineHeight ?? 1.9,
    horizontalPadding: epubProgress?.horizontalPadding ?? 40,
    furiganaMode: normalizeFuriganaMode(epubProgress?.furiganaMode),
  }));

  const [chromePrefs, setChromePrefs] = useState<EpubChromePreferences>(() =>
    loadEpubChromePrefs(),
  );

  // Pagination & Scroll State
  const viewportRef = useRef<HTMLDivElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const [viewportSize, setViewportSize] = useState({ width: 720, height: 560 });
  const [pageCount, setPageCount] = useState(1);
  const [pageIndex, setPageIndex] = useState(0);
  const [verticalColsAlongY, setVerticalColsAlongY] = useState(true);
  const [chapterFrac, setChapterFrac] = useState(0);

  // Navigation / Relayout offset restoration refs
  const pendingLocalCharJumpRef = useRef<number | null>(null);
  const pendingJumpToEndRef = useRef(false);
  const currentLocalCharOffsetRef = useRef(0);
  const spansRef = useRef<TextNodeSpan[]>([]);

  // Telemetry & Break Tracking refs
  const highWaterByChapterRef = useRef<Map<number, number>>(new Map());
  const visibleCharOffsetRef = useRef(0);
  const spanStartMsRef = useRef(Date.now());
  const hasEmittedEventsRef = useRef(false);
  const activeChapterRef = useRef<EpubChapterContent | null>(null);
  activeChapterRef.current = chapter;
  const flowModeRef = useRef(prefs.flowMode);
  flowModeRef.current = prefs.flowMode;
  const telemetryThrottleRef = useRef(0);
  const hiddenSinceRef = useRef<number | null>(null);

  // Selection & Lookup Popup state
  const [dictConfig, setDictConfig] = useState<DictionaryConfig | null>(null);
  const lastHoverScanRef = useRef<{ key: string; at: number }>({
    key: "",
    at: 0,
  });
  const [selectionState, setSelectionState] = useState<{
    ctx: SelectionContextResult;
    x: number;
    y: number;
  } | null>(null);
  const [lookupBanner, setLookupBanner] = useState<{
    word: string;
    furigana: string | null;
    sentence: string;
    sentenceStartOffset: number;
  } | null>(null);
  const [activeHighlightPopover, setActiveHighlightPopover] = useState<{
    highlight: HoshiHighlight;
    x: number;
    y: number;
  } | null>(null);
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

  const padX = useMemo(
    () =>
      Math.min(
        prefs.horizontalPadding,
        Math.max(16, Math.floor(viewportSize.width * 0.18)),
      ),
    [prefs.horizontalPadding, viewportSize.width],
  );
  const padY = useMemo(
    () =>
      Math.min(
        chromePrefs.verticalPadding,
        Math.max(12, Math.floor(viewportSize.height * 0.14)),
      ),
    [chromePrefs.verticalPadding, viewportSize.height],
  );
  const innerW = Math.max(200, viewportSize.width - padX * 2);
  const innerH = Math.max(200, viewportSize.height - padY * 2);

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

  // 1. Open EPUB Manifest on unit change
  useEffect(() => {
    let active = true;
    setLoadingManifest(true);
    setLoadError(null);
    setManifest(null);
    setChapter(null);
    setChapterImages([]);
    setSelectionState(null);
    setActiveHighlightPopover(null);
    setLookupBanner(null);
    setJumpBackTarget(null);
    setJumpForwardTarget(null);
    setScrubPreviewChar(null);
    setLocalSessionSeconds(0);
    setLocalSessionChars(0);
    highWaterByChapterRef.current.clear();
    visibleCharOffsetRef.current = 0;
    spanStartMsRef.current = Date.now();
    hasEmittedEventsRef.current = false;

    const initialBookmark = epubProgress?.bookmark ?? null;
    const targetChapter = initialBookmark?.chapterIndex ?? 0;

    services
      .openUnitEpub(unit.uid)
      .then((res) => {
        if (!active) return;
        setManifest(res);
        const clampedCh = Math.max(
          0,
          Math.min(Math.max(0, res.spine.length - 1), targetChapter),
        );
        const spineCh = res.spine[clampedCh];
        if (spineCh) {
          const initialLocalChar =
            initialBookmark &&
            initialBookmark.characterCount > spineCh.cumulativeCharStart &&
            initialBookmark.characterCount <= spineCh.cumulativeCharEnd
              ? initialBookmark.characterCount - spineCh.cumulativeCharStart
              : Math.round(
                  spineCh.charCount *
                    Math.max(0, Math.min(1, initialBookmark?.progress ?? 0)),
                );
          pendingLocalCharJumpRef.current = initialLocalChar;
          highWaterByChapterRef.current.set(clampedCh, initialLocalChar);
        }
        if (!epubProgress?.layoutMode) {
          setPrefs((prev) => ({
            ...prev,
            layoutMode: res.direction === "rtl" ? "vertical" : "horizontal",
          }));
        }
        setChapterIndex(clampedCh);
      })
      .catch((err) => {
        if (!active) return;
        setLoadError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (active) setLoadingManifest(false);
      });

    return () => {
      active = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [services, unit.uid]);

  // 2. Load active Spine Chapter whenever manifest + chapterIndex change
  useEffect(() => {
    if (!manifest || manifest.spine.length === 0) return;
    let active = true;
    setLoadingChapter(true);
    setLoadError(null);
    setSelectionState(null);
    setActiveHighlightPopover(null);

    services
      .loadUnitEpubChapter(unit.uid, chapterIndex)
      .then((loaded) => {
        if (!active) return;
        spanStartMsRef.current = Date.now();
        setChapter(loaded);
      })
      .catch((err) => {
        if (!active) return;
        setLoadError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (active) setLoadingChapter(false);
      });

    return () => {
      active = false;
    };
  }, [services, unit.uid, manifest, chapterIndex]);

  // 3. Observe Viewport Dimensions cleanly
  useEffect(() => {
    const el = viewportRef.current;
    if (!el) return;
    const updateSize = () => {
      const rect = el.getBoundingClientRect();
      if (rect.width > 40 && rect.height > 40) {
        setViewportSize({
          width: Math.floor(rect.width),
          height: Math.floor(rect.height),
        });
      }
    };
    updateSize();
    if (typeof ResizeObserver === "function") {
      const observer = new ResizeObserver(updateSize);
      observer.observe(el);
      return () => observer.disconnect();
    }
    window.addEventListener("resize", updateSize);
    return () => window.removeEventListener("resize", updateSize);
  }, []);

  const measureLayoutRef = useRef<() => void>(() => {});

  // 4. Populate DOM container, normalize SVG image wrappers, extract gallery images & apply Hoshi Highlights
  useLayoutEffect(() => {
    const el = contentRef.current;
    if (!el || !chapter) return;
    el.innerHTML = chapter.bodyHtml;

    const XLINK_NS = "http://www.w3.org/1999/xlink";
    const VECTOR_SHAPES =
      "path, rect, circle, ellipse, line, polygon, polyline, text, use, foreignObject";
    const readSvgHref = (imageEl: Element): string =>
      (
        imageEl.getAttribute("href") ??
        imageEl.getAttribute("xlink:href") ??
        imageEl.getAttributeNS?.(XLINK_NS, "href") ??
        ""
      ).trim();

    // Japanese light novel EPUBs routinely wrap full-page covers/illustrations in
    // <svg width="100%" height="100%" viewBox="..."><image xlink:href="..."/></svg>,
    // which collapses to 0px inside vertical-rl / shrink-wrapped containers.
    // Convert pure single-image SVG wrappers into native <img> elements.
    for (const svg of Array.from(el.querySelectorAll("svg"))) {
      const svgImages = Array.from(svg.querySelectorAll("image"));
      if (svgImages.length === 1 && !svg.querySelector(VECTOR_SHAPES)) {
        const href = readSvgHref(svgImages[0]);
        if (href) {
          const img = el.ownerDocument.createElement("img");
          img.setAttribute("src", href);
          img.alt =
            svg.querySelector("title")?.textContent?.trim() ||
            svg.getAttribute("aria-label")?.trim() ||
            svgImages[0].getAttribute("alt")?.trim() ||
            "Illustration";
          img.className = "kyaru-epub-svg-image";
          const svgId = svg.getAttribute("id");
          if (svgId) img.id = svgId;
          svg.replaceWith(img);
        }
      }
    }

    const domImgs = Array.from(el.querySelectorAll("img"));
    const imgs: EpubGalleryImage[] = domImgs
      .map((img) => ({
        src: img.getAttribute("src") ?? img.src ?? "",
        alt: img.alt || "",
      }))
      .filter((item) => item.src.length > 0);
    for (const svgImg of Array.from(el.querySelectorAll("svg image"))) {
      const src = readSvgHref(svgImg);
      if (src.length > 0) {
        const svgParent = svgImg.closest("svg");
        const alt =
          svgParent?.querySelector("title")?.textContent?.trim() ||
          svgImg.getAttribute("alt") ||
          "";
        imgs.push({ src, alt });
      }
    }
    setChapterImages(imgs);

    const highlights = epubProgress?.highlights ?? [];
    applyHighlightsToContainer(
      el,
      highlights,
      chapter.cumulativeCharStart,
      chapter.charCount,
    );
    spansRef.current = indexContainerTextOffsets(el).spans;

    const handleImgLayout = () => {
      measureLayoutRef.current();
    };
    for (const img of domImgs) {
      if (!img.complete) {
        img.addEventListener("load", handleImgLayout, { once: true });
        img.addEventListener("error", handleImgLayout, { once: true });
      }
    }
    return () => {
      for (const img of domImgs) {
        img.removeEventListener("load", handleImgLayout);
        img.removeEventListener("error", handleImgLayout);
      }
    };
  }, [chapter, epubProgress?.highlights, prefs.flowMode]);

  // 5. Measure pagination and restore target page / scroll position after render
  const measureAndPositionLayout = useCallback(() => {
    const el = contentRef.current;
    const sc = scrollRef.current;
    if (!el || !chapter) return;

    if (prefs.flowMode === "continuous") {
      setPageCount(1);
      setPageIndex(0);
      if (sc) {
        const jumpChar = pendingLocalCharJumpRef.current;
        if (jumpChar !== null) {
          pendingLocalCharJumpRef.current = null;
          const pt = findDomPointForCharOffset(spansRef.current, jumpChar, false);
          if (pt?.node.parentElement) {
            pt.node.parentElement.scrollIntoView?.({
              inline: "center",
              block: "center",
            });
          }
        }
      }
      return;
    }

    if (prefs.layoutMode === "horizontal") {
      const stride = innerW + PAGE_GAP;
      const total = Math.max(
        1,
        Math.ceil((el.scrollWidth + PAGE_GAP - 4) / stride),
      );
      setPageCount(total);

      if (pendingJumpToEndRef.current) {
        pendingJumpToEndRef.current = false;
        pendingLocalCharJumpRef.current = null;
        setPageIndex(total - 1);
      } else if (pendingLocalCharJumpRef.current !== null) {
        const targetChar = pendingLocalCharJumpRef.current;
        pendingLocalCharJumpRef.current = null;
        const pt = findDomPointForCharOffset(spansRef.current, targetChar, false);
        if (pt) {
          const rng = el.ownerDocument.createRange();
          rng.setStart(pt.node, pt.offset);
          rng.collapse(true);
          const charRect = getSafeRangeRect(rng, el);
          const elRect = el.getBoundingClientRect();
          const untransformedX = charRect.left - elRect.left;
          const targetPage = Math.max(
            0,
            Math.min(total - 1, Math.floor(Math.max(0, untransformedX) / stride)),
          );
          const pageStartChar = Math.floor(
            chapter.charCount * (targetPage / Math.max(1, total)),
          );
          const curHigh =
            highWaterByChapterRef.current.get(chapter.chapterIndex) ?? 0;
          if (curHigh < pageStartChar) {
            highWaterByChapterRef.current.set(
              chapter.chapterIndex,
              pageStartChar,
            );
          }
          setPageIndex(targetPage);
        } else {
          setPageIndex(0);
        }
      } else {
        setPageIndex((p) => Math.max(0, Math.min(total - 1, p)));
      }
    } else {
      const alongY = el.scrollHeight > innerH + 8;
      setVerticalColsAlongY(alongY);
      const stride = alongY ? innerH + PAGE_GAP : innerW + PAGE_GAP;
      const spanPx = alongY ? el.scrollHeight : el.scrollWidth;
      const total = Math.max(
        1,
        Math.ceil((spanPx + PAGE_GAP - 4) / stride),
      );
      setPageCount(total);

      if (pendingJumpToEndRef.current) {
        pendingJumpToEndRef.current = false;
        pendingLocalCharJumpRef.current = null;
        setPageIndex(total - 1);
      } else if (pendingLocalCharJumpRef.current !== null) {
        const targetChar = pendingLocalCharJumpRef.current;
        pendingLocalCharJumpRef.current = null;
        const pt = findDomPointForCharOffset(spansRef.current, targetChar, false);
        if (pt) {
          const rng = el.ownerDocument.createRange();
          rng.setStart(pt.node, pt.offset);
          rng.collapse(true);
          const charRect = getSafeRangeRect(rng, el);
          const elRect = el.getBoundingClientRect();
          const pos = alongY
            ? charRect.top - elRect.top
            : elRect.right - charRect.right;
          const targetPage = Math.max(
            0,
            Math.min(total - 1, Math.floor(Math.max(0, pos) / stride)),
          );
          const pageStartChar = Math.floor(
            chapter.charCount * (targetPage / Math.max(1, total)),
          );
          const curHigh =
            highWaterByChapterRef.current.get(chapter.chapterIndex) ?? 0;
          if (curHigh < pageStartChar) {
            highWaterByChapterRef.current.set(
              chapter.chapterIndex,
              pageStartChar,
            );
          }
          setPageIndex(targetPage);
        } else {
          setPageIndex(0);
        }
      } else {
        setPageIndex((p) => Math.max(0, Math.min(total - 1, p)));
      }
    }
  }, [chapter, innerH, innerW, prefs.flowMode, prefs.layoutMode]);
  measureLayoutRef.current = measureAndPositionLayout;

  useLayoutEffect(() => {
    measureAndPositionLayout();
    const timer = window.setTimeout(measureAndPositionLayout, 80);
    return () => window.clearTimeout(timer);
  }, [
    measureAndPositionLayout,
    prefs.fontSize,
    prefs.lineHeight,
    prefs.fontFamily,
    prefs.horizontalPadding,
    chromePrefs.verticalPadding,
    chromePrefs.justifyText,
    chromePrefs.avoidPageBreak,
  ]);

  const onUpdateEpubProgressRef = useRef(onUpdateEpubProgress);
  onUpdateEpubProgressRef.current = onUpdateEpubProgress;
  const onFlushProgressRef = useRef(onFlushProgress);
  onFlushProgressRef.current = onFlushProgress;
  const onLiveStatsRef = useRef(onLiveStats);
  onLiveStatsRef.current = onLiveStats;

  const commitChapterRange = useCallback(
    (
      targetChapter: EpubChapterContent,
      targetEndOffset: number,
      opts: { allowIncompleteTail: boolean; pagesDelta: number; nowMs?: number },
    ) => {
      const el = contentRef.current;
      if (!el) return;
      const now = opts.nowMs ?? Date.now();
      const prevHigh =
        highWaterByChapterRef.current.get(targetChapter.chapterIndex) ?? 0;
      const clampedEnd = Math.max(
        0,
        Math.min(targetChapter.charCount, targetEndOffset),
      );
      const delta = clampedEnd - prevHigh;
      if (delta <= 0) return;

      // When stats tracking is paused or user jumped past a huge chunk, advance watermark only
      if (!statsTrackingRef.current || delta > 3500) {
        highWaterByChapterRef.current.set(
          targetChapter.chapterIndex,
          clampedEnd,
        );
        spanStartMsRef.current = now;
        return;
      }

      const slices = extractSentencesInCharRange(
        el,
        spansRef.current,
        prevHigh,
        clampedEnd,
      );
      if (slices.length === 0) return;

      let toCommit = slices;
      if (!opts.allowIncompleteTail && clampedEnd < targetChapter.charCount) {
        let lastCompleteIdx = -1;
        for (let i = slices.length - 1; i >= 0; i -= 1) {
          if (slices[i].complete) {
            lastCompleteIdx = i;
            break;
          }
        }
        if (lastCompleteIdx < 0) {
          if (delta < 1200) return;
          toCommit = slices;
        } else {
          toCommit = slices.slice(0, lastCompleteIdx + 1);
        }
      }
      if (toCommit.length === 0) return;

      const lastSlice = toCommit[toCommit.length - 1];
      const nextHigh = Math.max(
        prevHigh,
        lastSlice.chapterStartOffset + lastSlice.charLength,
      );
      const events = buildEpubSentenceEvents({
        workUid,
        unitUid: unit.uid,
        category: workCategory,
        subcategory: workSubcategory,
        chapterIndex: targetChapter.chapterIndex,
        slices: toCommit,
        spanStartMs: spanStartMsRef.current,
        spanEndMs: now,
        pagesDelta: opts.pagesDelta,
      });
      if (events.length === 0) return;

      const addedChars = toCommit.reduce((acc, s) => acc + s.charLength, 0);
      highWaterByChapterRef.current.set(targetChapter.chapterIndex, nextHigh);
      spanStartMsRef.current = now;
      telemetryThrottleRef.current = now;
      hasEmittedEventsRef.current = true;
      setLocalSessionChars((prev) => prev + addedChars);
      void services
        .ingestReadingEvents(events)
        .then((snap) => onLiveStatsRef.current(snap))
        .catch(() => {});
    },
    [services, unit.uid, workCategory, workSubcategory, workUid],
  );

  const commitChapterRangeRef = useRef(commitChapterRange);
  commitChapterRangeRef.current = commitChapterRange;

  // 6. Sync bookmark progress & continuous-mode sentence telemetry whenever page/scroll changes
  useEffect(() => {
    if (!manifest || !chapter) return;

    const frac =
      prefs.flowMode === "paginated"
        ? pageCount <= 1
          ? 1
          : pageIndex / Math.max(1, pageCount - 1)
        : chapterFrac;
    const clampedFrac = Math.max(0, Math.min(1, frac));
    const localCharOffset = Math.min(
      chapter.charCount,
      Math.round(
        chapter.charCount *
          (prefs.flowMode === "paginated"
            ? (pageIndex + 1) / Math.max(1, pageCount)
            : clampedFrac),
      ),
    );
    currentLocalCharOffsetRef.current = localCharOffset;
    visibleCharOffsetRef.current = localCharOffset;
    const globalCharOffset = Math.min(
      manifest.totalChars,
      chapter.cumulativeCharStart + localCharOffset,
    );
    const totalPct =
      manifest.totalChars > 0
        ? Math.min(100, (globalCharOffset / manifest.totalChars) * 100)
        : 0;

    onUpdateEpubProgressRef.current(
      (prev) => ({
        ...prev,
        bookId: manifest.bookId,
        fontSize: prefs.fontSize,
        layoutMode: prefs.layoutMode,
        flowMode: prefs.flowMode,
        lineHeight: prefs.lineHeight,
        furiganaMode: prefs.furiganaMode,
        readerTheme: prefs.readerTheme,
        fontFamily: prefs.fontFamily,
        horizontalPadding: prefs.horizontalPadding,
        bookmark: {
          chapterIndex: chapter.chapterIndex,
          progress: clampedFrac,
          characterCount: globalCharOffset,
        },
      }),
      totalPct,
    );

    if (prefs.flowMode === "continuous") {
      const prevHigh =
        highWaterByChapterRef.current.get(chapter.chapterIndex) ?? 0;
      const delta = localCharOffset - prevHigh;
      const now = Date.now();
      if (delta >= 15 && now - telemetryThrottleRef.current >= 1200) {
        commitChapterRange(chapter, localCharOffset, {
          allowIncompleteTail: localCharOffset >= chapter.charCount,
          pagesDelta: 0,
          nowMs: now,
        });
      }
    }
  }, [
    chapter,
    chapterFrac,
    commitChapterRange,
    manifest,
    pageCount,
    pageIndex,
    prefs,
  ]);

  // 7. Visibility flush + break event on window blur / hide (>5s)
  useEffect(() => {
    const handleVisibility = () => {
      if (document.visibilityState === "hidden") {
        const now = Date.now();
        hiddenSinceRef.current = now;
        if (activeChapterRef.current && now - spanStartMsRef.current >= 5_000) {
          commitChapterRangeRef.current(
            activeChapterRef.current,
            visibleCharOffsetRef.current,
            {
              allowIncompleteTail: true,
              pagesDelta: flowModeRef.current === "paginated" ? 1 : 0,
              nowMs: now,
            },
          );
        }
        void onFlushProgressRef.current();
      } else if (hiddenSinceRef.current !== null) {
        const now = Date.now();
        const awayMs = now - hiddenSinceRef.current;
        hiddenSinceRef.current = null;
        if (awayMs > 5_000) {
          spanStartMsRef.current = now;
          void services
            .ingestBreakEvent({ kind: "window_unfocus", workUid })
            .then((snap) => onLiveStatsRef.current(snap))
            .catch(() => {});
        }
      }
    };
    document.addEventListener("visibilitychange", handleVisibility);
    return () =>
      document.removeEventListener("visibilitychange", handleVisibility);
  }, [services, workUid]);

  // 8. Flush final visible page/sentences and close trailing session span on unmount
  useEffect(() => {
    return () => {
      const now = Date.now();
      if (
        activeChapterRef.current &&
        !document.hidden &&
        now - spanStartMsRef.current >= 5_000
      ) {
        commitChapterRangeRef.current(
          activeChapterRef.current,
          visibleCharOffsetRef.current,
          {
            allowIncompleteTail: true,
            pagesDelta: flowModeRef.current === "paginated" ? 1 : 0,
            nowMs: now,
          },
        );
      }
      if (hasEmittedEventsRef.current) {
        hasEmittedEventsRef.current = false;
        void services
          .ingestBreakEvent({ kind: "pause", workUid, timestampMs: now })
          .then((snap) => onLiveStatsRef.current(snap))
          .catch(() => {});
      }
    };
  }, [services, unit.uid, workUid]);

  const bookCharPos = chapter
    ? chapter.cumulativeCharStart +
      Math.round(
        chapter.charCount *
          (prefs.flowMode === "paginated"
            ? (pageIndex + 1) / Math.max(1, pageCount)
            : chapterFrac),
      )
    : 0;
  const bookPctNum =
    manifest && manifest.totalChars > 0
      ? (bookCharPos / manifest.totalChars) * 100
      : 0;
  const bookPctStr = bookPctNum.toFixed(2);
  const chapterLocalChars = chapter
    ? Math.max(0, bookCharPos - chapter.cumulativeCharStart)
    : 0;

  const formatProgressLine = useCallback(
    (cur: number, total: number): string => {
      const parts: string[] = [];
      if (chromePrefs.progressCount === "characters") {
        parts.push(`${cur.toLocaleString()} / ${total.toLocaleString()}`);
      } else if (chromePrefs.progressCount === "pages") {
        const curPage = Math.max(1, Math.round(cur / 350));
        const totPage = Math.max(1, Math.round(total / 350));
        parts.push(`${curPage} / ${totPage}`);
      }
      if (chromePrefs.showPercentage) {
        const p = total > 0 ? (cur / total) * 100 : 0;
        parts.push(`${p.toFixed(2)}%`);
      }
      return parts.join(" ");
    },
    [chromePrefs.progressCount, chromePrefs.showPercentage],
  );

  // Navigation helpers
  const jumpToChapterAndChar = useCallback(
    (targetChapter: number, globalCharOffset?: number | null) => {
      if (!manifest) return;
      const clampedCh = Math.max(
        0,
        Math.min(manifest.spine.length - 1, targetChapter),
      );
      const spineCh = manifest.spine[clampedCh];
      const localChar =
        spineCh && typeof globalCharOffset === "number"
          ? Math.max(
              0,
              Math.min(
                spineCh.charCount,
                globalCharOffset - spineCh.cumulativeCharStart,
              ),
            )
          : 0;
      highWaterByChapterRef.current.set(clampedCh, localChar);
      spanStartMsRef.current = Date.now();

      if (clampedCh === chapterIndex) {
        pendingLocalCharJumpRef.current = localChar;
        measureAndPositionLayout();
      } else {
        pendingLocalCharJumpRef.current = localChar;
        setChapterIndex(clampedCh);
      }
    },
    [chapterIndex, manifest, measureAndPositionLayout],
  );

  const navigateWithHistory = useCallback(
    (targetChapter: number, globalCharOffset?: number | null) => {
      setJumpBackTarget({
        chapterIndex,
        globalCharOffset: bookCharPos,
      });
      setJumpForwardTarget(null);
      jumpToChapterAndChar(targetChapter, globalCharOffset);
    },
    [bookCharPos, chapterIndex, jumpToChapterAndChar],
  );

  const handleJumpBack = () => {
    if (!jumpBackTarget) return;
    const prevPos: JumpTarget = {
      chapterIndex,
      globalCharOffset: bookCharPos,
    };
    const dest = jumpBackTarget;
    setJumpBackTarget(null);
    setJumpForwardTarget(prevPos);
    jumpToChapterAndChar(dest.chapterIndex, dest.globalCharOffset);
  };

  const handleJumpForward = () => {
    if (!jumpForwardTarget) return;
    const prevPos: JumpTarget = {
      chapterIndex,
      globalCharOffset: bookCharPos,
    };
    const dest = jumpForwardTarget;
    setJumpForwardTarget(null);
    setJumpBackTarget(prevPos);
    jumpToChapterAndChar(dest.chapterIndex, dest.globalCharOffset);
  };

  const goNextPage = useCallback(() => {
    setSelectionState(null);
    setActiveHighlightPopover(null);
    if (chapter) {
      const isLastPage =
        prefs.flowMode === "continuous" || pageIndex + 1 >= pageCount;
      commitChapterRange(chapter, visibleCharOffsetRef.current, {
        allowIncompleteTail: isLastPage,
        pagesDelta: prefs.flowMode === "paginated" ? 1 : 0,
      });
    }
    if (prefs.flowMode === "continuous") {
      if (manifest && chapterIndex + 1 < manifest.spine.length) {
        pendingLocalCharJumpRef.current = 0;
        setChapterIndex((i) => i + 1);
      }
      return;
    }
    if (pageIndex + 1 < pageCount) {
      setPageIndex((p) => p + 1);
    } else if (manifest && chapterIndex + 1 < manifest.spine.length) {
      pendingLocalCharJumpRef.current = 0;
      setChapterIndex((i) => i + 1);
    }
  }, [
    chapter,
    chapterIndex,
    commitChapterRange,
    manifest,
    pageCount,
    pageIndex,
    prefs.flowMode,
  ]);

  const goPrevPage = useCallback(() => {
    setSelectionState(null);
    setActiveHighlightPopover(null);
    if (prefs.flowMode === "continuous") {
      if (chapterIndex > 0) {
        pendingLocalCharJumpRef.current = 0;
        setChapterIndex((i) => i - 1);
      }
      return;
    }
    if (pageIndex > 0) {
      setPageIndex((p) => p - 1);
    } else if (chapterIndex > 0) {
      pendingJumpToEndRef.current = true;
      setChapterIndex((i) => i - 1);
    }
  }, [chapterIndex, pageIndex, prefs.flowMode]);

  const dismissLookup = useCallback(() => {
    setLookupBanner(null);
    void services
      .ingestBreakEvent({ kind: "lookup_close", workUid })
      .catch(() => {});
  }, [services, workUid]);

  // Keyboard navigation & Android back-stack Escape handling
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (fullscreenImage) {
          setFullscreenImage(null);
          return;
        }
        if (activeSheet !== "none") {
          setActiveSheet("none");
          return;
        }
        if (fabMenuOpen) {
          setFabMenuOpen(false);
          return;
        }
        if (lookupBanner) {
          dismissLookup();
          return;
        }
        if (selectionState) {
          setSelectionState(null);
          return;
        }
        if (activeHighlightPopover) {
          setActiveHighlightPopover(null);
          return;
        }
        if (focusMode) {
          setFocusMode(false);
          return;
        }
      }

      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable)
      ) {
        return;
      }
      const isRtl = prefs.layoutMode === "vertical";
      if (e.key === "ArrowLeft") {
        e.preventDefault();
        if (isRtl) goNextPage();
        else goPrevPage();
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        if (isRtl) goPrevPage();
        else goNextPage();
      } else if (e.key === "PageDown" || (e.key === " " && !e.shiftKey)) {
        e.preventDefault();
        goNextPage();
      } else if (e.key === "PageUp" || (e.key === " " && e.shiftKey)) {
        e.preventDefault();
        goPrevPage();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    activeHighlightPopover,
    activeSheet,
    dismissLookup,
    fabMenuOpen,
    focusMode,
    fullscreenImage,
    goNextPage,
    goPrevPage,
    lookupBanner,
    prefs.layoutMode,
    selectionState,
  ]);

  // Preference updates preserve current reading char offset
  const updatePrefs = useCallback((patch: Partial<EpubReaderPreferences>) => {
    pendingLocalCharJumpRef.current = currentLocalCharOffsetRef.current;
    setPrefs((prev) => ({ ...prev, ...patch }));
  }, []);

  const updateChromePrefs = useCallback(
    (patch: Partial<EpubChromePreferences>) => {
      pendingLocalCharJumpRef.current = currentLocalCharOffsetRef.current;
      setChromePrefs((prev) => {
        const next = { ...prev, ...patch };
        saveEpubChromePrefs(next);
        return next;
      });
    },
    [],
  );

  const toggleStatsTracking = useCallback(() => {
    setStatsTracking((prev) => {
      const next = !prev;
      if (!next) {
        void services
          .ingestBreakEvent({ kind: "pause", workUid })
          .then(onLiveStats)
          .catch(() => {});
      } else {
        spanStartMsRef.current = Date.now();
      }
      return next;
    });
  }, [onLiveStats, services, workUid]);

  // Text selection + highlight mark interaction
  const handleViewportMouseUp = useCallback(() => {
    const container = contentRef.current;
    const viewport = viewportRef.current;
    if (!container || !viewport) return;

    const sel = window.getSelection();
    if (!sel || sel.rangeCount === 0 || sel.isCollapsed) {
      setSelectionState(null);
      return;
    }
    const range = sel.getRangeAt(0);
    if (!container.contains(range.commonAncestorContainer)) {
      setSelectionState(null);
      return;
    }
    const ctx = extractSelectionContext(container, range, spansRef.current);
    if (!ctx) {
      setSelectionState(null);
      return;
    }
    const rect = getSafeRangeRect(range, viewport);
    const vpRect = viewport.getBoundingClientRect();
    const x = Math.max(
      140,
      Math.min(vpRect.width - 140, rect.left - vpRect.left + rect.width / 2),
    );
    const y = Math.max(54, rect.top - vpRect.top - 10);
    setActiveHighlightPopover(null);
    setSelectionState({ ctx, x, y });
  }, []);

  const handleViewportMouseMove = useCallback(
    (e: ReactMouseEvent<HTMLDivElement>) => {
      const enabled = dictConfig ? dictConfig.enabled : true;
      if (!enabled) return;
      const triggerMode = dictConfig?.triggerMode ?? "shift_hover";
      if (!matchesDictionaryHoverTrigger(triggerMode, e)) return;
      const container = contentRef.current;
      if (!container) return;
      const now = Date.now();
      if (now - lastHoverScanRef.current.at < 140) return;

      const scanLength = dictConfig?.scanLength ?? 16;
      const scanned = extractTextAtPoint(
        e.clientX,
        e.clientY,
        scanLength,
        container,
      );
      if (!scanned) return;
      if (lastHoverScanRef.current.key === scanned.text) return;
      lastHoverScanRef.current = { key: scanned.text, at: now };

      const wasOpen = lookupBanner !== null;
      setLookupBanner({
        word: scanned.text,
        furigana: null,
        sentence: scanned.sentence,
        sentenceStartOffset: 0,
      });
      if (!wasOpen) {
        void services
          .ingestBreakEvent({ kind: "lookup_open", workUid })
          .catch(() => {});
      }
      void services
        .ingestLookupEvent({
          headword: scanned.text,
          surface: scanned.text,
          contextSentence: scanned.sentence,
          workUid,
          unitUid: unit.uid,
          category: workCategory,
        })
        .then(onLiveStats)
        .catch(() => {});
    },
    [dictConfig, lookupBanner, onLiveStats, services, unit.uid, workCategory, workUid],
  );

  const handleContentClick = useCallback(
    (e: ReactMouseEvent<HTMLDivElement>) => {
      const target = e.target as HTMLElement | null;
      if (!target) return;

      // 1. Existing highlight mark click
      const mark = target.closest("mark.kyaru-hoshi-hl") as HTMLElement | null;
      if (mark?.dataset.hlId && viewportRef.current) {
        const hl = (epubProgress?.highlights ?? []).find(
          (item) => item.id === mark.dataset.hlId,
        );
        if (hl) {
          e.stopPropagation();
          const rect = mark.getBoundingClientRect();
          const vpRect = viewportRef.current.getBoundingClientRect();
          setSelectionState(null);
          setActiveHighlightPopover({
            highlight: hl,
            x: Math.max(
              130,
              Math.min(
                vpRect.width - 130,
                rect.left - vpRect.left + rect.width / 2,
              ),
            ),
            y: Math.max(54, rect.top - vpRect.top - 10),
          });
          return;
        }
      }

      // 2. Inline image or SVG illustration opens fullscreen viewer
      const img = target.closest("img") as HTMLImageElement | null;
      if (img) {
        const src = img.getAttribute("src") ?? img.src;
        if (src) {
          e.stopPropagation();
          setImageZoom(1);
          setFullscreenImage({ src, alt: img.alt || "Illustration" });
          return;
        }
      }
      const svg = target.closest("svg");
      if (svg) {
        const svgImg = svg.querySelector("image");
        const src = (
          svgImg?.getAttribute("href") ??
          svgImg?.getAttribute("xlink:href") ??
          svgImg?.getAttributeNS?.("http://www.w3.org/1999/xlink", "href") ??
          ""
        ).trim();
        if (src) {
          e.stopPropagation();
          setImageZoom(1);
          const alt =
            svg.querySelector("title")?.textContent?.trim() ||
            svgImg?.getAttribute("alt") ||
            "Illustration";
          setFullscreenImage({ src, alt });
          return;
        }
      }

      // 3. Internal EPUB link or same-chapter #fragment click
      const anchor = target.closest("a") as HTMLAnchorElement | null;
      if (anchor && manifest) {
        const kyaruHref = anchor.getAttribute("data-kyaru-href");
        const rawHrefAttr = anchor.getAttribute("href") ?? "";
        const targetRef =
          kyaruHref ??
          (rawHrefAttr.startsWith("#") && !rawHrefAttr.startsWith("#kyaru-nav:")
            ? `${chapter?.href ?? ""}${rawHrefAttr}`
            : null);
        if (targetRef) {
          e.preventDefault();
          e.stopPropagation();
          const [hrefPath, frag] = targetRef.split("#");
          const findTocOffset = (
            entries: typeof manifest.toc,
          ): number | null => {
            for (const item of entries) {
              if (
                item.href === targetRef &&
                typeof item.charOffset === "number"
              ) {
                return item.charOffset;
              }
              const nested = findTocOffset(item.children);
              if (nested !== null) return nested;
            }
            return null;
          };
          const tocCharOffset = findTocOffset(manifest.toc);
          const targetSpine = manifest.spine.find((s) => s.href === hrefPath);
          if (targetSpine) {
            if (
              targetSpine.index === chapterIndex &&
              frag &&
              contentRef.current
            ) {
              const escFrag =
                typeof CSS !== "undefined" && typeof CSS.escape === "function"
                  ? CSS.escape(frag)
                  : frag.replace(/[^a-zA-Z0-9_-]/g, "");
              const fragEl = escFrag
                ? contentRef.current.querySelector(`#${escFrag}`)
                : null;
              if (fragEl && spansRef.current.length > 0) {
                const matchSpan = spansRef.current.find((sp) =>
                  fragEl.contains(sp.node),
                );
                if (matchSpan) {
                  navigateWithHistory(
                    chapterIndex,
                    targetSpine.cumulativeCharStart + matchSpan.startChar,
                  );
                  return;
                }
              }
            }
            navigateWithHistory(
              targetSpine.index,
              tocCharOffset ?? targetSpine.cumulativeCharStart,
            );
          }
          return;
        }
      }

      // 4. Ignore clicks when text is selected
      const sel = window.getSelection();
      if (sel && !sel.isCollapsed) return;

      if (activeHighlightPopover) {
        setActiveHighlightPopover(null);
        return;
      }
      if (lookupBanner) {
        dismissLookup();
        return;
      }

      // 5. Edge tap turns page (22% zones); neutral center toggles Focus Mode
      if (prefs.flowMode === "paginated" && viewportRef.current) {
        const vpRect = viewportRef.current.getBoundingClientRect();
        const relX = (e.clientX - vpRect.left) / Math.max(1, vpRect.width);
        const isRtl = prefs.layoutMode === "vertical";
        if (relX < 0.22) {
          if (isRtl) goNextPage();
          else goPrevPage();
          return;
        }
        if (relX > 0.78) {
          if (isRtl) goPrevPage();
          else goNextPage();
          return;
        }
      }
      setFocusMode((f) => !f);
    },
    [
      activeHighlightPopover,
      chapter?.href,
      chapterIndex,
      dismissLookup,
      epubProgress?.highlights,
      goNextPage,
      goPrevPage,
      lookupBanner,
      manifest,
      navigateWithHistory,
      prefs.flowMode,
      prefs.layoutMode,
    ],
  );

  const createHighlightFromSelection = (color: HoshiHighlightColor) => {
    if (!selectionState || !chapter) return;
    const { ctx } = selectionState;
    const newHl: HoshiHighlight = {
      id: `hl-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      character: chapter.cumulativeCharStart + ctx.chapterStartOffset,
      offset: ctx.charLength,
      text: ctx.text,
      textFurigana: ctx.textFurigana,
      color,
      createdAt: Date.now(),
    };
    const pct =
      manifest && manifest.totalChars > 0
        ? (newHl.character / manifest.totalChars) * 100
        : 0;
    onUpdateEpubProgress(
      (prev) => ({
        ...prev,
        highlights: [...(prev.highlights ?? []), newHl],
      }),
      pct,
    );
    window.getSelection()?.removeAllRanges();
    setSelectionState(null);
  };

  const handleLookupSelection = () => {
    if (!selectionState) return;
    const { ctx } = selectionState;
    setLookupBanner({
      word: ctx.text,
      furigana: ctx.textFurigana,
      sentence: ctx.sentenceContext,
      sentenceStartOffset: ctx.sentenceStartOffset,
    });
    void services
      .ingestBreakEvent({ kind: "lookup_open", workUid })
      .catch(() => {});
    void services
      .ingestLookupEvent({
        headword: ctx.text,
        surface: ctx.text,
        reading: ctx.textFurigana ?? undefined,
        contextSentence: ctx.sentenceContext,
        workUid,
        unitUid: unit.uid,
        category: workCategory,
      })
      .then(onLiveStats)
      .catch(() => {});
    setSelectionState(null);
  };

  const handleLogSentence = (
    sentence: string,
    sentenceStartOffset: number,
  ) => {
    hasEmittedEventsRef.current = true;
    void services
      .ingestReadingEvents([
        {
          workUid,
          unitUid: unit.uid,
          category: workCategory,
          subcategory: workSubcategory,
          rawText: sentence,
          source: "kyaru:epub",
          externalLineId: chapter
            ? `${unit.uid}:ch${chapter.chapterIndex}:${sentenceStartOffset}`
            : undefined,
        },
      ])
      .then(onLiveStats)
      .catch(() => {});
  };

  const handleLogSentenceSelection = () => {
    if (!selectionState) return;
    const { ctx } = selectionState;
    handleLogSentence(ctx.sentenceContext, ctx.sentenceStartOffset);
    setSelectionState(null);
  };

  // Scrubber commit
  const commitScrub = () => {
    if (scrubPreviewChar === null || !manifest) return;
    const targetGlobal = scrubPreviewChar;
    setScrubPreviewChar(null);
    const ch = manifest.spine.find(
      (s) =>
        targetGlobal >= s.cumulativeCharStart &&
        targetGlobal < Math.max(s.cumulativeCharStart + 1, s.cumulativeCharEnd),
    );
    navigateWithHistory(ch?.index ?? 0, targetGlobal);
  };

  const scrubChapter = useMemo(() => {
    if (scrubPreviewChar === null || !manifest) return null;
    return (
      manifest.spine.find(
        (s) =>
          scrubPreviewChar >= s.cumulativeCharStart &&
          scrubPreviewChar <
            Math.max(s.cumulativeCharStart + 1, s.cumulativeCharEnd),
      ) ??
      manifest.spine[0] ??
      null
    );
  }, [manifest, scrubPreviewChar]);

  const themeTokens = KYARU_THEMES[prefs.readerTheme].tokens;
  const readerBg =
    prefs.readerTheme === "kyaru-light"
      ? "var(--m3-surface-low)"
      : "var(--m3-surface-lowest)";
  const furiganaCss =
    prefs.furiganaMode === "hidden"
      ? ".kyaru-epub-content rt { visibility: hidden; }"
      : prefs.furiganaMode === "dimmed"
        ? ".kyaru-epub-content rt { opacity: 0.42; }"
        : prefs.furiganaMode === "hover"
          ? ".kyaru-epub-content rt { opacity: 0; transition: opacity 150ms ease; } .kyaru-epub-content ruby:hover rt { opacity: 1; }"
          : ".kyaru-epub-content rt { opacity: 0.9; }";

  const readerCss = `
    ${chapter?.scopedStyles ?? ""}
    .kyaru-epub-content {
      font-family: ${fontFamilyCss(prefs.fontFamily)};
      font-size: ${prefs.fontSize}px;
      line-height: ${prefs.lineHeight};
      color: var(--m3-on-surface);
      text-align: ${chromePrefs.justifyText ? "justify" : "start"};
      word-break: break-word;
      overflow-wrap: break-word;
    }
    .kyaru-epub-content h1, .kyaru-epub-content h2, .kyaru-epub-content h3 {
      font-weight: 700;
      margin: 0.8em 0;
      break-after: avoid;
    }
    .kyaru-epub-content p {
      margin: 0.35em 0;
      break-inside: ${chromePrefs.avoidPageBreak ? "avoid" : "auto"};
    }
    .kyaru-epub-content img, .kyaru-epub-content svg {
      max-width: ${Math.max(180, innerW - 16)}px;
      max-height: ${Math.max(180, innerH - 24)}px;
      object-fit: contain;
      break-inside: avoid;
      cursor: zoom-in;
    }
    .kyaru-epub-content img {
      width: auto;
      height: auto;
    }
    .kyaru-epub-content img.kyaru-epub-svg-image {
      display: block;
      margin: 0 auto;
    }
    .kyaru-epub-content ruby {
      ruby-align: center;
      break-inside: avoid;
    }
    .kyaru-epub-content rt {
      font-size: 0.52em;
      user-select: none;
    }
    ${furiganaCss}
    .kyaru-epub-content mark.kyaru-hoshi-hl {
      border-radius: 3px;
      padding: 0 1px;
      cursor: pointer;
      color: inherit;
    }
    .kyaru-epub-content mark.kyaru-hoshi-hl[data-hl-color="yellow"] { background: rgba(234, 179, 8, 0.34); }
    .kyaru-epub-content mark.kyaru-hoshi-hl[data-hl-color="green"] { background: rgba(34, 197, 94, 0.3); }
    .kyaru-epub-content mark.kyaru-hoshi-hl[data-hl-color="blue"] { background: rgba(59, 130, 246, 0.3); }
    .kyaru-epub-content mark.kyaru-hoshi-hl[data-hl-color="pink"] { background: rgba(236, 72, 153, 0.3); }
    .kyaru-epub-content mark.kyaru-hoshi-hl[data-hl-color="purple"] { background: rgba(168, 85, 247, 0.32); }
  `;

  let trackTransform = "none";
  if (prefs.flowMode === "paginated") {
    if (prefs.layoutMode === "horizontal") {
      trackTransform = `translate3d(-${pageIndex * (innerW + PAGE_GAP)}px, 0, 0)`;
    } else if (verticalColsAlongY) {
      trackTransform = `translate3d(0, -${pageIndex * (innerH + PAGE_GAP)}px, 0)`;
    } else {
      trackTransform = `translate3d(${pageIndex * (innerW + PAGE_GAP)}px, 0, 0)`;
    }
  }

  const totalChars = manifest?.totalChars ?? 0;
  const progressLineText = formatProgressLine(bookCharPos, totalChars);
  const chapterProgressLineText = chapter
    ? formatProgressLine(chapterLocalChars, chapter.charCount)
    : "";

  const effectiveSessionChars =
    localSessionChars > 0 ? localSessionChars : liveStats?.charactersRead ?? 0;
  const effectiveSessionSecs =
    localSessionSeconds > 0
      ? localSessionSeconds
      : liveStats?.activeReadingSeconds ?? 0;
  const effectiveCph =
    liveStats && liveStats.liveCph > 0
      ? liveStats.liveCph
      : effectiveSessionSecs > 0 && effectiveSessionChars > 0
        ? (effectiveSessionChars / effectiveSessionSecs) * 3600
        : 0;

  const bottomStatsParts: string[] = [];
  if (chromePrefs.showReadingSpeed && effectiveCph > 0) {
    bottomStatsParts.push(`${Math.round(effectiveCph).toLocaleString()} / h`);
  }
  if (chromePrefs.showReadingTime) {
    bottomStatsParts.push(formatShortElapsed(effectiveSessionSecs));
  }

  const scrubberValue =
    scrubPreviewChar !== null
      ? totalChars > 0
        ? Math.round((scrubPreviewChar / totalChars) * 1000)
        : 0
      : totalChars > 0
        ? Math.round((bookCharPos / totalChars) * 1000)
        : 0;

  const fabMenuItems: Array<{
    id: Exclude<ActiveSheet, "none">;
    label: string;
    icon: typeof Palette;
  }> = [
    { id: "media", label: "Media & Sasayaki", icon: Headphones },
    { id: "statistics", label: "Statistics", icon: BarChart3 },
    { id: "goto", label: "Go To", icon: ListTree },
    { id: "appearance", label: "Appearance", icon: Type },
    { id: "display", label: "Display", icon: Palette },
  ];

  const openSheet = (sheet: Exclude<ActiveSheet, "none">) => {
    setFabMenuOpen(false);
    if (sheet === "goto") setGoToInitialTab("chapters");
    setActiveSheet(sheet);
  };

  return (
    <div
      data-reader-theme={prefs.readerTheme}
      className="relative flex h-full w-full flex-col overflow-hidden select-none"
      style={{
        ...(themeTokens as unknown as CSSProperties),
        backgroundColor: readerBg,
        color: "var(--m3-on-surface)",
      }}
    >
      <style>{readerCss}</style>

      {/* Focus Mode subtle top progress indicator */}
      {focusMode &&
        chromePrefs.alwaysShowProgress &&
        chromePrefs.showProgress &&
        progressLineText && (
          <div className="pointer-events-none absolute inset-x-0 top-2 z-20 flex justify-center">
            <span className="rounded-full px-2.5 py-0.5 font-mono text-xs text-[var(--m3-on-surface-variant)] opacity-80">
              {progressLineText}
            </span>
          </div>
        )}

      {/* Top Android Overlay Chrome (ReaderTopInfo) — kept in flow via opacity to prevent reflow */}
      <header
        className={`relative z-20 flex shrink-0 items-start justify-between gap-2 px-3 pt-2.5 pb-1.5 transition-opacity duration-150 ${
          focusMode ? "pointer-events-none opacity-0" : "opacity-100"
        }`}
      >
        {/* Top-Left: Timer toggle + Jump Back pill */}
        <div className="flex min-w-[92px] shrink-0 items-center gap-1.5">
          {chromePrefs.showStatsToggle && (
            <button
              type="button"
              onClick={toggleStatsTracking}
              aria-label={
                statsTracking
                  ? "Pause statistics tracking"
                  : "Resume statistics tracking"
              }
              aria-pressed={statsTracking}
              title={
                statsTracking
                  ? "Tracking live reading stats (click to pause)"
                  : "Tracking paused (click to resume)"
              }
              className={`flex h-9 w-9 items-center justify-center rounded-full transition cursor-pointer ${
                statsTracking
                  ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                  : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
              }`}
            >
              <Timer className="h-5 w-5" />
            </button>
          )}
          {jumpBackTarget && (
            <button
              type="button"
              onClick={handleJumpBack}
              aria-label={`Jump back to character ${jumpBackTarget.globalCharOffset}`}
              className="inline-flex items-center gap-1 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1 font-mono text-xs font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <CornerUpLeft className="h-3.5 w-3.5" />
              <span>{jumpBackTarget.globalCharOffset.toLocaleString()}</span>
            </button>
          )}
        </div>

        {/* Top-Center: Book Title + Progress */}
        <div className="min-w-0 flex-1 text-center">
          {chromePrefs.showTitle && (
            <div className="truncate text-sm font-semibold text-[var(--m3-on-surface)]">
              {manifest?.title ?? unit.title}
            </div>
          )}
          {chromePrefs.progressPosition === "top" &&
            chromePrefs.showProgress &&
            progressLineText && (
              <div className="truncate font-mono text-xs text-[var(--m3-on-surface-variant)]">
                {progressLineText}
              </div>
            )}
          {chromePrefs.progressPosition === "top" &&
            chromePrefs.showChapterProgress &&
            chapterProgressLineText && (
              <div className="truncate font-mono text-xs text-[var(--m3-on-surface-variant)]">
                ({chapterProgressLineText})
              </div>
            )}
        </div>

        {/* Top-Right: Jump Forward pill */}
        <div className="flex min-w-[92px] shrink-0 items-center justify-end gap-1.5">
          {jumpForwardTarget && (
            <button
              type="button"
              onClick={handleJumpForward}
              aria-label={`Jump forward to character ${jumpForwardTarget.globalCharOffset}`}
              className="inline-flex items-center gap-1 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1 font-mono text-xs font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <span>{jumpForwardTarget.globalCharOffset.toLocaleString()}</span>
              <CornerUpRight className="h-3.5 w-3.5" />
            </button>
          )}
        </div>
      </header>

      {/* Main Full-Bleed Reading Stage */}
      <div
        ref={viewportRef}
        onMouseUp={handleViewportMouseUp}
        onMouseMove={handleViewportMouseMove}
        onKeyUp={handleViewportMouseUp}
        className="relative min-h-0 flex-1 overflow-hidden select-text"
      >
        {(loadingManifest || loadingChapter) && (
          <div className="absolute inset-0 z-10 flex items-center justify-center bg-black/10 text-xs font-semibold backdrop-blur-[1px]">
            {loadingManifest ? "Unpacking EPUB manifest…" : "Loading chapter…"}
          </div>
        )}

        {loadError ? (
          <div className="flex h-full items-center justify-center p-8 text-center">
            <div className="max-w-md space-y-2 rounded-2xl border border-[var(--m3-error)]/40 bg-[var(--m3-error)]/10 p-5 text-xs text-[var(--m3-error)]">
              <div className="font-bold">Could not load EPUB archive</div>
              <p>{loadError}</p>
            </div>
          </div>
        ) : prefs.flowMode === "paginated" ? (
          <div
            className="h-full w-full overflow-hidden"
            style={{ padding: `${padY}px ${padX}px` }}
          >
            <div
              ref={contentRef}
              onClick={handleContentClick}
              className="kyaru-epub-content transition-transform duration-150 ease-out"
              style={{
                writingMode:
                  prefs.layoutMode === "vertical"
                    ? "vertical-rl"
                    : "horizontal-tb",
                width: `${innerW}px`,
                height: `${innerH}px`,
                columnWidth: `${
                  prefs.layoutMode === "vertical" ? innerH : innerW
                }px`,
                columnGap: `${PAGE_GAP}px`,
                columnFill: "auto",
                transform: trackTransform,
              }}
            />
          </div>
        ) : (
          <div
            ref={scrollRef}
            onScroll={(e) => {
              const sc = e.currentTarget;
              if (prefs.layoutMode === "vertical") {
                const maxX = Math.max(1, sc.scrollWidth - sc.clientWidth);
                setChapterFrac(
                  Math.min(1, Math.max(0, Math.abs(sc.scrollLeft) / maxX)),
                );
              } else {
                const maxY = Math.max(1, sc.scrollHeight - sc.clientHeight);
                setChapterFrac(
                  Math.min(1, Math.max(0, sc.scrollTop / maxY)),
                );
              }
            }}
            className={`h-full w-full ${
              prefs.layoutMode === "vertical"
                ? "overflow-x-auto overflow-y-hidden"
                : "overflow-y-auto overflow-x-hidden"
            }`}
            style={{
              writingMode:
                prefs.layoutMode === "vertical"
                  ? "vertical-rl"
                  : "horizontal-tb",
              padding: `${padY}px ${padX}px`,
            }}
          >
            <div
              ref={contentRef}
              onClick={handleContentClick}
              className={`kyaru-epub-content ${
                prefs.layoutMode === "horizontal"
                  ? "mx-auto max-w-3xl pb-16"
                  : "h-full"
              }`}
            />
          </div>
        )}

        {/* Selection Floating 5-Color Highlight Swatch Pill */}
        {selectionState && (
          <div
            style={{
              left: `${selectionState.x}px`,
              top: `${selectionState.y}px`,
            }}
            className="absolute z-30 flex -translate-x-1/2 -translate-y-full items-center gap-1.5 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] px-3 py-1.5 text-xs text-[var(--m3-on-surface)] shadow-xl"
          >
            {HIGHLIGHT_COLORS.map((c) => (
              <button
                key={c}
                type="button"
                onClick={() => createHighlightFromSelection(c)}
                title={`Highlight (${HOSHI_HIGHLIGHT_SWATCHES[c].label})`}
                aria-label={`Highlight ${HOSHI_HIGHLIGHT_SWATCHES[c].label}`}
                className="h-5 w-5 rounded-full border border-[var(--m3-outline-variant)] transition hover:scale-110 cursor-pointer"
                style={{ backgroundColor: HOSHI_HIGHLIGHT_SWATCHES[c].dotHex }}
              />
            ))}
            <div className="mx-0.5 h-4 w-px bg-[var(--m3-outline-variant)]" />
            <button
              type="button"
              onClick={handleLookupSelection}
              className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-primary-container)] px-2.5 py-0.5 font-semibold text-[var(--m3-on-primary-container)] cursor-pointer"
            >
              <Sparkles className="h-3.5 w-3.5" />
              Look up
            </button>
            <button
              type="button"
              onClick={handleLogSentenceSelection}
              className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-surface-high)] px-2.5 py-0.5 font-semibold text-[var(--m3-on-surface)] cursor-pointer"
            >
              <Send className="h-3.5 w-3.5" />
              Log
            </button>
          </div>
        )}

        {/* Clicked Highlight Popover */}
        {activeHighlightPopover && (
          <div
            style={{
              left: `${activeHighlightPopover.x}px`,
              top: `${activeHighlightPopover.y}px`,
            }}
            className="absolute z-30 flex -translate-x-1/2 -translate-y-full items-center gap-2 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] px-3 py-2 text-xs text-[var(--m3-on-surface)] shadow-xl"
          >
            {HIGHLIGHT_COLORS.map((c) => (
              <button
                key={c}
                type="button"
                onClick={() => {
                  onUpdateEpubProgress(
                    (prev) => ({
                      ...prev,
                      highlights: (prev.highlights ?? []).map((h) =>
                        h.id === activeHighlightPopover.highlight.id
                          ? { ...h, color: c }
                          : h,
                      ),
                    }),
                    Number(bookPctStr),
                  );
                  setActiveHighlightPopover(null);
                }}
                aria-label={`Recolor ${HOSHI_HIGHLIGHT_SWATCHES[c].label}`}
                className={`h-4 w-4 rounded-full border-2 transition cursor-pointer ${
                  activeHighlightPopover.highlight.color === c
                    ? "scale-125 border-[var(--m3-on-surface)]"
                    : "border-transparent opacity-75"
                }`}
                style={{ backgroundColor: HOSHI_HIGHLIGHT_SWATCHES[c].dotHex }}
              />
            ))}
            <button
              type="button"
              onClick={() => {
                setGoToInitialTab("highlights");
                setActiveSheet("goto");
                setActiveHighlightPopover(null);
              }}
              className="rounded-full bg-[var(--m3-surface-high)] px-2.5 py-0.5 font-semibold text-[var(--m3-on-surface)] cursor-pointer"
            >
              Notes
            </button>
            <button
              type="button"
              onClick={() => {
                const idToDelete = activeHighlightPopover.highlight.id;
                onUpdateEpubProgress(
                  (prev) => ({
                    ...prev,
                    highlights: (prev.highlights ?? []).filter(
                      (h) => h.id !== idToDelete,
                    ),
                  }),
                  Number(bookPctStr),
                );
                setActiveHighlightPopover(null);
              }}
              aria-label="Delete highlight"
              className="rounded-full p-1 text-[var(--m3-error)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              title="Delete highlight"
            >
              <Trash2 className="h-3.5 w-3.5" />
            </button>
          </div>
        )}

        {/* Floating Android Lookup Popup Card */}
        {lookupBanner && (
          <>
            <div
              className="absolute inset-0 z-20"
              onClick={dismissLookup}
            />
            <div className="absolute inset-x-3 bottom-3 z-30 mx-auto max-w-md space-y-2 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] p-4 text-xs text-[var(--m3-on-surface)] shadow-2xl">
              <div className="flex items-start justify-between gap-2">
                <div className="min-w-0">
                  {lookupBanner.furigana && (
                    <div className="text-xs text-[var(--m3-on-surface-variant)]">
                      {lookupBanner.furigana}
                    </div>
                  )}
                  <div className="text-lg font-bold leading-tight text-[var(--m3-on-surface)]">
                    {lookupBanner.word}
                  </div>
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
              <div className="flex flex-wrap items-center gap-2 pt-0.5">
                <button
                  type="button"
                  onClick={() => {
                    handleLogSentence(
                      lookupBanner.sentence,
                      lookupBanner.sentenceStartOffset,
                    );
                    dismissLookup();
                  }}
                  className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-primary-container)] px-3 py-1 text-xs font-semibold text-[var(--m3-on-primary-container)] cursor-pointer"
                >
                  <Send className="h-3.5 w-3.5" />
                  Log Sentence
                </button>
                <button
                  type="button"
                  onClick={() => {
                    if (!chapter) return;
                    const newHl: HoshiHighlight = {
                      id: `hl-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
                      character:
                        chapter.cumulativeCharStart +
                        lookupBanner.sentenceStartOffset,
                      offset: lookupBanner.word.length,
                      text: lookupBanner.word,
                      textFurigana: lookupBanner.furigana,
                      color: "yellow",
                      createdAt: Date.now(),
                    };
                    onUpdateEpubProgress(
                      (prev) => ({
                        ...prev,
                        highlights: [...(prev.highlights ?? []), newHl],
                      }),
                      bookPctNum,
                    );
                    dismissLookup();
                  }}
                  className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-surface-high)] px-3 py-1 text-xs font-semibold text-[var(--m3-on-surface)] cursor-pointer"
                >
                  <Highlighter className="h-3.5 w-3.5" />
                  Highlight
                </button>
              </div>
            </div>
          </>
        )}
      </div>

      {/* Floating Scrubber Chapter Preview Pill */}
      {scrubPreviewChar !== null && scrubChapter && (
        <div className="pointer-events-none absolute inset-x-4 bottom-24 z-30 flex justify-center">
          <div className="max-w-xs rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] px-4 py-2 text-center shadow-xl">
            <div className="truncate text-xs font-semibold text-[var(--m3-on-surface)]">
              {scrubChapter.title ?? `Chapter ${scrubChapter.index + 1}`}
            </div>
            <div className="mt-0.5 font-mono text-xs text-[var(--m3-on-surface-variant)]">
              {formatProgressLine(scrubPreviewChar, totalChars)}
            </div>
          </div>
        </div>
      )}

      {/* Bottom Android Overlay Chrome (ReaderBottomChrome + Scrubber + ReaderFabMenu) */}
      <footer
        className={`relative z-20 shrink-0 px-3 pt-1.5 pb-3 transition-opacity duration-150 ${
          focusMode ? "pointer-events-none opacity-0" : "opacity-100"
        }`}
      >
        <div className="flex items-center justify-between gap-2">
          {/* Bottom-Left 56px Back FAB */}
          <button
            type="button"
            onClick={onBack}
            aria-label="Back to Dashboard"
            title="Back to Kyaru Dashboard"
            className={`flex h-14 w-14 shrink-0 items-center justify-center rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)] shadow-lg transition active:scale-95 cursor-pointer ${
              chromePrefs.showBackButton ? "" : "invisible pointer-events-none"
            }`}
          >
            <ArrowLeft className="h-6 w-6" />
          </button>

          {/* Bottom-Center Stats + Draggable RTL/LTR Scrubber */}
          <div className="flex min-w-0 flex-1 flex-col items-center justify-center gap-1 px-1">
            {bottomStatsParts.length > 0 && (
              <div className="truncate font-mono text-xs font-medium text-[var(--m3-on-surface-variant)]">
                {bottomStatsParts.join(" · ")}
              </div>
            )}
            {chromePrefs.progressPosition === "bottom" &&
              chromePrefs.showProgress &&
              progressLineText && (
                <div className="truncate font-mono text-xs text-[var(--m3-on-surface-variant)]">
                  {progressLineText}
                  {chromePrefs.showChapterProgress && chapterProgressLineText
                    ? ` (${chapterProgressLineText})`
                    : ""}
                </div>
              )}
            {chromePrefs.showScrubber && totalChars > 0 && (
              <input
                type="range"
                min={0}
                max={1000}
                value={scrubberValue}
                dir={prefs.layoutMode === "vertical" ? "rtl" : "ltr"}
                aria-label="Reading progress scrubber"
                onChange={(e) => {
                  const frac = Number(e.target.value) / 1000;
                  setScrubPreviewChar(Math.round(totalChars * frac));
                }}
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

          {/* Bottom-Right 56px ReaderFabMenu Toggle */}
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

      {/* Expanding ReaderFabMenu Scrim & Pill Stack */}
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
                    openSheet(item.id);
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
      {activeSheet === "goto" && manifest && (
        <EpubGoToSheet
          manifest={manifest}
          currentChapterIndex={chapterIndex}
          highlights={epubProgress?.highlights ?? []}
          chapterImages={chapterImages}
          initialTab={goToInitialTab}
          onSearch={(q) => services.searchUnitEpub(unit.uid, q, 60)}
          onJumpToChar={(idx, globalChar) => navigateWithHistory(idx, globalChar)}
          onUpdateHighlight={(id, patch) => {
            onUpdateEpubProgress(
              (prev) => ({
                ...prev,
                highlights: (prev.highlights ?? []).map((h) =>
                  h.id === id ? { ...h, ...patch } : h,
                ),
              }),
              bookPctNum,
            );
          }}
          onDeleteHighlight={(id) => {
            onUpdateEpubProgress(
              (prev) => ({
                ...prev,
                highlights: (prev.highlights ?? []).filter((h) => h.id !== id),
              }),
              bookPctNum,
            );
          }}
          onOpenImage={(img) => {
            setImageZoom(1);
            setFullscreenImage(img);
          }}
          onClose={() => setActiveSheet("none")}
        />
      )}

      {activeSheet === "appearance" && (
        <EpubAppearanceSheet
          prefs={prefs}
          chromePrefs={chromePrefs}
          onChangePrefs={updatePrefs}
          onChangeChromePrefs={updateChromePrefs}
          onClose={() => setActiveSheet("none")}
        />
      )}

      {activeSheet === "display" && (
        <EpubDisplaySheet
          readerTheme={prefs.readerTheme}
          appMode={appThemeMode}
          onChangeTheme={(readerTheme) => updatePrefs({ readerTheme })}
          onClose={() => setActiveSheet("none")}
        />
      )}

      {activeSheet === "statistics" && (
        <EpubStatisticsSheet
          statsTracking={statsTracking}
          onToggleStatsTracking={toggleStatsTracking}
          sessionSeconds={effectiveSessionSecs}
          sessionChars={effectiveSessionChars}
          liveCph={effectiveCph}
          liveStats={liveStats}
          bookCharPos={bookCharPos}
          totalChars={totalChars}
          chapterRemainingChars={
            chapter ? Math.max(0, chapter.charCount - chapterLocalChars) : 0
          }
          chapterCount={manifest?.spine.length ?? 0}
          highlightCount={epubProgress?.highlights.length ?? 0}
          onClose={() => setActiveSheet("none")}
        />
      )}

      {activeSheet === "media" && manifest && (
        <EpubMediaSheet
          unit={unit}
          assetInfo={assetInfo}
          sortedUnits={sortedUnits}
          sasayaki={epubProgress?.sasayaki}
          onSelectUnit={onSelectUnit}
          onOpenBindModal={onOpenBindModal}
          onClose={() => setActiveSheet("none")}
        />
      )}

      {/* Fullscreen Zoomable Illustration Overlay */}
      {fullscreenImage && (
        <div
          className="absolute inset-0 z-50 flex flex-col"
          style={{
            backgroundColor: readerBg,
            color: "var(--m3-on-surface)",
          }}
        >
          <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--m3-outline-variant)] px-4 py-3">
            <span className="truncate text-xs font-semibold">
              {fullscreenImage.alt || "Illustration"}
            </span>
            <div className="flex shrink-0 items-center gap-1.5">
              {[1, 1.5, 2].map((z) => (
                <button
                  key={z}
                  type="button"
                  onClick={() => setImageZoom(z)}
                  className={`rounded-full border px-2.5 py-1 text-xs font-semibold cursor-pointer ${
                    imageZoom === z
                      ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                      : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]"
                  }`}
                >
                  {z.toFixed(1)}x
                </button>
              ))}
              <button
                type="button"
                onClick={() => setFullscreenImage(null)}
                aria-label="Close fullscreen image"
                className="flex h-8 w-8 items-center justify-center rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] cursor-pointer"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
          </div>
          <div className="flex flex-1 items-center justify-center overflow-auto p-4">
            <img
              src={fullscreenImage.src}
              alt={fullscreenImage.alt || "Illustration"}
              className="max-h-full max-w-full object-contain transition-transform duration-150"
              style={{ transform: `scale(${imageZoom})` }}
            />
          </div>
        </div>
      )}
    </div>
  );
}
