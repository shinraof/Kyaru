import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import {
  Check,
  ChevronLeft,
  ChevronRight,
  Copy,
  FolderOpen,
  Headphones,
  Image as ImageIcon,
  Pause,
  Play,
  Search,
  Trash2,
  X,
} from "lucide-react";
import { formatDuration } from "../../dashboard/formatters";
import { KYARU_THEMES } from "../../theme/colorEngine";
import type {
  EpubBookManifest,
  EpubSearchMatch,
  EpubTocEntry,
  HoshiHighlight,
  HoshiHighlightColor,
  HoshiSasayakiProgress,
  LiveStatsSnapshot,
  MediaAssetInfo,
  Unit,
} from "../../services/types";
import {
  formatTimestampSeconds,
  HOSHI_HIGHLIGHT_SWATCHES,
  type EpubFuriganaMode,
  type KyaruReaderTheme,
} from "../progress";

export interface EpubReaderPreferences {
  layoutMode: "vertical" | "horizontal";
  flowMode: "paginated" | "continuous";
  readerTheme: KyaruReaderTheme;
  fontFamily: "mincho" | "gothic" | "system";
  fontSize: number;
  lineHeight: number;
  horizontalPadding: number;
  furiganaMode: EpubFuriganaMode;
}

export interface EpubChromePreferences {
  verticalPadding: number;
  justifyText: boolean;
  avoidPageBreak: boolean;
  showTitle: boolean;
  showProgress: boolean;
  showChapterProgress: boolean;
  progressCount: "off" | "characters" | "pages";
  showPercentage: boolean;
  alwaysShowProgress: boolean;
  progressPosition: "top" | "bottom";
  showScrubber: boolean;
  showBackButton: boolean;
  showStatsToggle: boolean;
  showReadingSpeed: boolean;
  showReadingTime: boolean;
}

export interface EpubGalleryImage {
  src: string;
  alt: string;
}

export type GoToSheetTab = "chapters" | "highlights" | "gallery";
export type AppearanceSheetTab = "text" | "layout" | "progress" | "display";

const EPUB_CHROME_STORAGE_KEY = "kyaru-epub-ui-prefs-v1";

export const DEFAULT_EPUB_CHROME_PREFS: EpubChromePreferences = {
  verticalPadding: 24,
  justifyText: true,
  avoidPageBreak: true,
  showTitle: true,
  showProgress: true,
  showChapterProgress: false,
  progressCount: "characters",
  showPercentage: true,
  alwaysShowProgress: true,
  progressPosition: "top",
  showScrubber: true,
  showBackButton: true,
  showStatsToggle: true,
  showReadingSpeed: true,
  showReadingTime: true,
};

export function loadEpubChromePrefs(): EpubChromePreferences {
  try {
    const raw = window.localStorage.getItem(EPUB_CHROME_STORAGE_KEY);
    if (!raw) return { ...DEFAULT_EPUB_CHROME_PREFS };
    const parsed = JSON.parse(raw) as Partial<EpubChromePreferences>;
    if (!parsed || typeof parsed !== "object") {
      return { ...DEFAULT_EPUB_CHROME_PREFS };
    }
    return {
      verticalPadding:
        typeof parsed.verticalPadding === "number" &&
        Number.isFinite(parsed.verticalPadding)
          ? Math.max(12, Math.min(72, Math.round(parsed.verticalPadding)))
          : DEFAULT_EPUB_CHROME_PREFS.verticalPadding,
      justifyText:
        typeof parsed.justifyText === "boolean"
          ? parsed.justifyText
          : DEFAULT_EPUB_CHROME_PREFS.justifyText,
      avoidPageBreak:
        typeof parsed.avoidPageBreak === "boolean"
          ? parsed.avoidPageBreak
          : DEFAULT_EPUB_CHROME_PREFS.avoidPageBreak,
      showTitle:
        typeof parsed.showTitle === "boolean"
          ? parsed.showTitle
          : DEFAULT_EPUB_CHROME_PREFS.showTitle,
      showProgress:
        typeof parsed.showProgress === "boolean"
          ? parsed.showProgress
          : DEFAULT_EPUB_CHROME_PREFS.showProgress,
      showChapterProgress:
        typeof parsed.showChapterProgress === "boolean"
          ? parsed.showChapterProgress
          : DEFAULT_EPUB_CHROME_PREFS.showChapterProgress,
      progressCount:
        parsed.progressCount === "off" ||
        parsed.progressCount === "characters" ||
        parsed.progressCount === "pages"
          ? parsed.progressCount
          : DEFAULT_EPUB_CHROME_PREFS.progressCount,
      showPercentage:
        typeof parsed.showPercentage === "boolean"
          ? parsed.showPercentage
          : DEFAULT_EPUB_CHROME_PREFS.showPercentage,
      alwaysShowProgress:
        typeof parsed.alwaysShowProgress === "boolean"
          ? parsed.alwaysShowProgress
          : DEFAULT_EPUB_CHROME_PREFS.alwaysShowProgress,
      progressPosition:
        parsed.progressPosition === "top" || parsed.progressPosition === "bottom"
          ? parsed.progressPosition
          : DEFAULT_EPUB_CHROME_PREFS.progressPosition,
      showScrubber:
        typeof parsed.showScrubber === "boolean"
          ? parsed.showScrubber
          : DEFAULT_EPUB_CHROME_PREFS.showScrubber,
      showBackButton:
        typeof parsed.showBackButton === "boolean"
          ? parsed.showBackButton
          : DEFAULT_EPUB_CHROME_PREFS.showBackButton,
      showStatsToggle:
        typeof parsed.showStatsToggle === "boolean"
          ? parsed.showStatsToggle
          : DEFAULT_EPUB_CHROME_PREFS.showStatsToggle,
      showReadingSpeed:
        typeof parsed.showReadingSpeed === "boolean"
          ? parsed.showReadingSpeed
          : DEFAULT_EPUB_CHROME_PREFS.showReadingSpeed,
      showReadingTime:
        typeof parsed.showReadingTime === "boolean"
          ? parsed.showReadingTime
          : DEFAULT_EPUB_CHROME_PREFS.showReadingTime,
    };
  } catch {
    return { ...DEFAULT_EPUB_CHROME_PREFS };
  }
}

export function saveEpubChromePrefs(prefs: EpubChromePreferences): void {
  try {
    window.localStorage.setItem(EPUB_CHROME_STORAGE_KEY, JSON.stringify(prefs));
  } catch {
    // Ignore storage quota or private mode failures
  }
}

const HIGHLIGHT_COLORS: HoshiHighlightColor[] = [
  "yellow",
  "green",
  "blue",
  "pink",
  "purple",
];

interface SheetTabDef<T extends string> {
  id: T;
  label: string;
}

interface HoshiModalBottomSheetProps<T extends string = string> {
  title: string;
  onClose: () => void;
  headerActions?: ReactNode;
  tabs?: SheetTabDef<T>[];
  activeTab?: T;
  onTabChange?: (tab: T) => void;
  children: ReactNode;
}

export function HoshiModalBottomSheet<T extends string = string>({
  title,
  onClose,
  headerActions,
  tabs,
  activeTab,
  onTabChange,
  children,
}: HoshiModalBottomSheetProps<T>) {
  return (
    <div
      className="absolute inset-0 z-40 flex flex-col justify-end bg-black/45"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <section
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className="mx-auto flex max-h-[82%] w-full max-w-xl flex-col overflow-hidden rounded-t-3xl border-x border-t border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] text-[var(--m3-on-surface)] shadow-2xl"
      >
        <div className="flex shrink-0 flex-col items-center gap-2 px-4 pt-2.5 pb-2">
          <button
            type="button"
            onClick={onClose}
            aria-label="Close sheet"
            className="h-1.5 w-10 rounded-full bg-[var(--m3-on-surface-variant)]/50 transition hover:opacity-80 cursor-pointer"
          />
          <div className="flex w-full items-center justify-between gap-2">
            <h2 className="truncate text-sm font-bold text-[var(--m3-on-surface)]">
              {title}
            </h2>
            <div className="flex shrink-0 items-center gap-1.5">
              {headerActions}
              <button
                type="button"
                onClick={onClose}
                aria-label={`Close ${title}`}
                className="flex h-8 w-8 items-center justify-center rounded-full text-[var(--m3-on-surface-variant)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
          </div>
        </div>

        {tabs && tabs.length > 0 && onTabChange && (
          <div className="shrink-0 overflow-x-auto whitespace-nowrap border-b border-[var(--m3-outline-variant)] px-3">
            <div className="flex items-center gap-1">
              {tabs.map((tab) => {
                const isActive = tab.id === activeTab;
                return (
                  <button
                    key={tab.id}
                    type="button"
                    role="tab"
                    aria-selected={isActive}
                    onClick={() => onTabChange(tab.id)}
                    className={`border-b-2 px-3 py-2 text-xs font-semibold transition cursor-pointer ${
                      isActive
                        ? "border-[var(--m3-primary)] text-[var(--m3-primary)]"
                        : "border-transparent text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                    }`}
                  >
                    {tab.label}
                  </button>
                );
              })}
            </div>
          </div>
        )}

        <div className="min-h-0 flex-1 space-y-3 overflow-y-auto px-4 py-3 text-xs">
          {children}
        </div>
      </section>
    </div>
  );
}

/* -------------------- Reusable Controls -------------------- */

function SwitchRow({
  label,
  sub,
  checked,
  onToggle,
}: {
  label: string;
  sub?: string;
  checked: boolean;
  onToggle: () => void;
}) {
  return (
    <div className="flex items-center justify-between gap-3 px-3.5 py-2.5">
      <div className="min-w-0">
        <div className="text-xs font-medium text-[var(--m3-on-surface)]">
          {label}
        </div>
        {sub && (
          <div className="mt-0.5 text-xs text-[var(--m3-on-surface-variant)]">
            {sub}
          </div>
        )}
      </div>
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        aria-label={label}
        onClick={onToggle}
        className={`flex h-6 w-11 shrink-0 items-center rounded-full border p-0.5 transition cursor-pointer ${
          checked
            ? "border-[var(--m3-primary)] bg-[var(--m3-primary)]"
            : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)]"
        }`}
      >
        <span
          className={`block h-4 w-4 rounded-full transition-transform ${
            checked
              ? "translate-x-5 bg-[var(--m3-on-primary)]"
              : "translate-x-0 bg-[var(--m3-on-surface-variant)]"
          }`}
        />
      </button>
    </div>
  );
}

function StepperRow({
  label,
  valueText,
  onDec,
  onInc,
}: {
  label: string;
  valueText: string;
  onDec: () => void;
  onInc: () => void;
}) {
  return (
    <div className="flex items-center justify-between gap-2 px-3.5 py-2.5">
      <span className="text-xs font-medium text-[var(--m3-on-surface)]">
        {label}
      </span>
      <div className="flex items-center gap-2">
        <span className="min-w-[44px] text-right font-mono text-xs font-semibold text-[var(--m3-on-surface-variant)]">
          {valueText}
        </span>
        <div className="inline-flex items-center overflow-hidden rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)]">
          <button
            type="button"
            onClick={onDec}
            aria-label={`Decrease ${label}`}
            className="border-r border-[var(--m3-outline-variant)] px-3 py-1 text-xs font-bold text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-highest)] cursor-pointer"
          >
            −
          </button>
          <button
            type="button"
            onClick={onInc}
            aria-label={`Increase ${label}`}
            className="px-3 py-1 text-xs font-bold text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-highest)] cursor-pointer"
          >
            +
          </button>
        </div>
      </div>
    </div>
  );
}

function SegmentedRow<T extends string>({
  options,
  value,
  onChange,
}: {
  options: Array<{ id: T; label: string }>;
  value: T;
  onChange: (next: T) => void;
}) {
  return (
    <div className="flex items-center gap-0.5 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] p-0.5">
      {options.map((opt) => {
        const active = opt.id === value;
        return (
          <button
            key={opt.id}
            type="button"
            aria-pressed={active}
            onClick={() => onChange(opt.id)}
            className={`flex-1 rounded-full px-2.5 py-1.5 text-xs font-semibold transition cursor-pointer whitespace-nowrap ${
              active
                ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                : "text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
            }`}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}

function KyaruThemeCards({
  value,
  onChange,
}: {
  value: KyaruReaderTheme;
  onChange: (theme: KyaruReaderTheme) => void;
}) {
  const options: Array<{ id: KyaruReaderTheme; label: string; desc: string }> = [
    {
      id: "kyaru-light",
      label: "Kyaru Light",
      desc: "Crisp light violet Material 3 surface",
    },
    {
      id: "kyaru-dark",
      label: "Kyaru Dark",
      desc: "Deep twilight indigo Material 3 surface",
    },
  ];
  return (
    <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
      {options.map((opt) => {
        const def = KYARU_THEMES[opt.id];
        const active = value === opt.id;
        return (
          <button
            key={opt.id}
            type="button"
            aria-pressed={active}
            onClick={() => onChange(opt.id)}
            className={`flex flex-col gap-2 rounded-2xl border p-3.5 text-left transition cursor-pointer ${
              active
                ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)]"
            }`}
          >
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-bold">{opt.label}</span>
              {active && <Check className="h-4 w-4 shrink-0" />}
            </div>
            <div className="flex items-center gap-1.5">
              {def.swatches.map((hex) => (
                <span
                  key={hex}
                  className="h-4 w-4 rounded-full border border-[var(--m3-outline-variant)]"
                  style={{ backgroundColor: hex }}
                />
              ))}
            </div>
            <span className="text-xs opacity-80">{opt.desc}</span>
          </button>
        );
      })}
    </div>
  );
}

/* -------------------- 1. Go To Sheet -------------------- */

export interface EpubGoToSheetProps {
  manifest: EpubBookManifest;
  currentChapterIndex: number;
  highlights: HoshiHighlight[];
  chapterImages: EpubGalleryImage[];
  initialTab?: GoToSheetTab;
  onSearch: (query: string) => Promise<EpubSearchMatch[]>;
  onJumpToChar: (chapterIndex: number, globalCharOffset?: number | null) => void;
  onUpdateHighlight: (id: string, patch: Partial<HoshiHighlight>) => void;
  onDeleteHighlight: (id: string) => void;
  onOpenImage: (img: EpubGalleryImage) => void;
  onClose: () => void;
}

export function EpubGoToSheet({
  manifest,
  currentChapterIndex,
  highlights,
  chapterImages,
  initialTab = "chapters",
  onSearch,
  onJumpToChar,
  onUpdateHighlight,
  onDeleteHighlight,
  onOpenImage,
  onClose,
}: EpubGoToSheetProps) {
  const [tab, setTab] = useState<GoToSheetTab>(initialTab);
  const [searchOpen, setSearchOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [matches, setMatches] = useState<EpubSearchMatch[]>([]);
  const [searching, setSearching] = useState(false);
  const [hasSearched, setHasSearched] = useState(false);
  const [jumpOffsetDraft, setJumpOffsetDraft] = useState("");

  const [filterColor, setFilterColor] = useState<HoshiHighlightColor | "all">(
    "all",
  );
  const [editingNoteId, setEditingNoteId] = useState<string | null>(null);
  const [noteDraft, setNoteDraft] = useState("");
  const [copiedId, setCopiedId] = useState<string | null>(null);

  useEffect(() => {
    setTab(initialTab);
  }, [initialTab]);

  const findChapterForGlobalChar = (globalChar: number): number => {
    const found = manifest.spine.find(
      (ch) =>
        globalChar >= ch.cumulativeCharStart &&
        globalChar < Math.max(ch.cumulativeCharStart + 1, ch.cumulativeCharEnd),
    );
    return found?.index ?? 0;
  };

  const runSearch = async (e: FormEvent) => {
    e.preventDefault();
    const trimmed = query.trim();
    if (!trimmed) {
      setMatches([]);
      setHasSearched(false);
      return;
    }
    setSearching(true);
    try {
      const hits = await onSearch(trimmed);
      setMatches(hits);
      setHasSearched(true);
    } finally {
      setSearching(false);
    }
  };

  const handleOffsetJump = (e: FormEvent) => {
    e.preventDefault();
    const parsed = Number.parseInt(jumpOffsetDraft.trim(), 10);
    if (!Number.isFinite(parsed) || parsed < 0) return;
    const clamped = Math.min(manifest.totalChars, parsed);
    const chIdx = findChapterForGlobalChar(clamped);
    onJumpToChar(chIdx, clamped);
    onClose();
  };

  const renderTocEntries = (entries: EpubTocEntry[], depth = 0) =>
    entries.map((entry, idx) => {
      const targetIdx = entry.chapterIndex ?? null;
      const isActive = targetIdx !== null && targetIdx === currentChapterIndex;
      const ch = targetIdx !== null ? manifest.spine[targetIdx] : undefined;
      return (
        <div key={`${entry.href}-${entry.label}-${idx}`} className="space-y-1">
          <button
            type="button"
            disabled={targetIdx === null}
            onClick={() => {
              if (targetIdx !== null) {
                onJumpToChar(targetIdx, entry.charOffset ?? ch?.cumulativeCharStart ?? 0);
                onClose();
              }
            }}
            style={{ paddingLeft: `${12 + depth * 14}px` }}
            className={`flex w-full items-center justify-between gap-2 rounded-2xl border py-2.5 pr-3.5 text-left text-xs transition cursor-pointer disabled:opacity-45 ${
              isActive
                ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)]"
            }`}
          >
            <div className="min-w-0">
              <div className="truncate font-semibold">{entry.label}</div>
              {ch && (
                <div className="mt-0.5 font-mono text-xs opacity-75">
                  #{ch.cumulativeCharStart.toLocaleString()} ·{" "}
                  {ch.charCount.toLocaleString()} chars
                </div>
              )}
            </div>
            {isActive && (
              <span className="shrink-0 rounded-full bg-[var(--m3-surface-lowest)] px-2 py-0.5 text-xs font-semibold text-[var(--m3-primary)]">
                Current
              </span>
            )}
          </button>
          {entry.children.length > 0 && (
            <div className="space-y-1">
              {renderTocEntries(entry.children, depth + 1)}
            </div>
          )}
        </div>
      );
    });

  const filteredHighlights = highlights
    .filter((hl) => filterColor === "all" || hl.color === filterColor)
    .slice()
    .sort((a, b) => a.character - b.character);

  const groupedHighlights = new Map<number, HoshiHighlight[]>();
  for (const hl of filteredHighlights) {
    const chIdx = findChapterForGlobalChar(hl.character);
    const list = groupedHighlights.get(chIdx);
    if (list) list.push(hl);
    else groupedHighlights.set(chIdx, [hl]);
  }

  return (
    <HoshiModalBottomSheet
      title="Go To"
      onClose={onClose}
      tabs={[
        { id: "chapters", label: "Chapters" },
        { id: "highlights", label: `Highlights (${highlights.length})` },
        { id: "gallery", label: "Gallery" },
      ]}
      activeTab={tab}
      onTabChange={setTab}
      headerActions={
        <button
          type="button"
          onClick={() => setSearchOpen((v) => !v)}
          aria-label="Toggle book search"
          aria-pressed={searchOpen}
          className={`flex h-8 w-8 items-center justify-center rounded-full border transition cursor-pointer ${
            searchOpen
              ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
              : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)]"
          }`}
        >
          <Search className="h-4 w-4" />
        </button>
      }
    >
      {searchOpen && (
        <div className="space-y-2.5 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] p-3">
          <form onSubmit={(e) => void runSearch(e)} className="flex items-center gap-2">
            <input
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search inside book..."
              className="min-w-0 flex-1 rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] px-3 py-1.5 text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
            />
            <button
              type="submit"
              disabled={searching}
              className="rounded-xl bg-[var(--m3-primary)] px-3 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] cursor-pointer disabled:opacity-60"
            >
              {searching ? "…" : "Find"}
            </button>
          </form>

          <form onSubmit={handleOffsetJump} className="flex items-center gap-2">
            <input
              type="number"
              min={0}
              max={manifest.totalChars}
              value={jumpOffsetDraft}
              onChange={(e) => setJumpOffsetDraft(e.target.value)}
              placeholder={`# offset (0–${manifest.totalChars.toLocaleString()})`}
              className="min-w-0 flex-1 rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] px-3 py-1.5 font-mono text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
            />
            <button
              type="submit"
              className="rounded-xl bg-[var(--m3-primary-container)] px-3 py-1.5 text-xs font-semibold text-[var(--m3-on-primary-container)] cursor-pointer"
            >
              Go
            </button>
          </form>

          {hasSearched && (
            <div className="space-y-1.5">
              <div className="text-xs text-[var(--m3-on-surface-variant)]">
                {matches.length} match{matches.length === 1 ? "" : "es"} found
              </div>
              <div className="max-h-44 space-y-1.5 overflow-y-auto">
                {matches.map((hit, idx) => (
                  <button
                    key={`${hit.chapterIndex}-${hit.globalCharOffset}-${idx}`}
                    type="button"
                    onClick={() => {
                      onJumpToChar(hit.chapterIndex, hit.globalCharOffset);
                      onClose();
                    }}
                    className="w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] p-2.5 text-left text-xs transition hover:border-[var(--m3-primary)] cursor-pointer"
                  >
                    <div className="mb-0.5 flex items-center justify-between gap-2 font-semibold text-[var(--m3-primary)]">
                      <span className="truncate">
                        {hit.chapterTitle ?? `Chapter ${hit.chapterIndex + 1}`}
                      </span>
                      <span className="shrink-0 font-mono">
                        #{hit.globalCharOffset.toLocaleString()}
                      </span>
                    </div>
                    <p className="line-clamp-2 leading-relaxed text-[var(--m3-on-surface)]">
                      {hit.snippet}
                    </p>
                  </button>
                ))}
              </div>
            </div>
          )}
        </div>
      )}

      {tab === "chapters" && (
        <div className="space-y-1.5">
          {manifest.toc.length > 0
            ? renderTocEntries(manifest.toc)
            : manifest.spine.map((ch) => {
                const isActive = ch.index === currentChapterIndex;
                return (
                  <button
                    key={ch.id}
                    type="button"
                    onClick={() => {
                      onJumpToChar(ch.index, ch.cumulativeCharStart);
                      onClose();
                    }}
                    className={`flex w-full items-center justify-between gap-2 rounded-2xl border px-3.5 py-2.5 text-left text-xs transition cursor-pointer ${
                      isActive
                        ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                        : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)]"
                    }`}
                  >
                    <div className="min-w-0">
                      <div className="truncate font-semibold">
                        {ch.title ?? `Chapter ${ch.index + 1}`}
                      </div>
                      <div className="mt-0.5 font-mono text-xs opacity-75">
                        #{ch.cumulativeCharStart.toLocaleString()} ·{" "}
                        {ch.charCount.toLocaleString()} chars
                      </div>
                    </div>
                    {isActive && (
                      <span className="shrink-0 rounded-full bg-[var(--m3-surface-lowest)] px-2 py-0.5 text-xs font-semibold text-[var(--m3-primary)]">
                        Current
                      </span>
                    )}
                  </button>
                );
              })}
        </div>
      )}

      {tab === "highlights" && (
        <div className="space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={() => setFilterColor("all")}
              className={`rounded-full px-3 py-1 text-xs font-semibold cursor-pointer ${
                filterColor === "all"
                  ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                  : "bg-[var(--m3-surface-high)] text-[var(--m3-on-surface-variant)]"
              }`}
            >
              All ({highlights.length})
            </button>
            {HIGHLIGHT_COLORS.map((c) => (
              <button
                key={c}
                type="button"
                onClick={() => setFilterColor(c)}
                title={HOSHI_HIGHLIGHT_SWATCHES[c].label}
                aria-label={`Filter ${HOSHI_HIGHLIGHT_SWATCHES[c].label} highlights`}
                className={`h-6 w-6 rounded-full border-2 transition cursor-pointer ${
                  filterColor === c
                    ? "scale-110 border-[var(--m3-on-surface)]"
                    : "border-transparent opacity-75 hover:opacity-100"
                }`}
                style={{ backgroundColor: HOSHI_HIGHLIGHT_SWATCHES[c].dotHex }}
              />
            ))}
          </div>

          {filteredHighlights.length === 0 ? (
            <div className="rounded-2xl border border-dashed border-[var(--m3-outline-variant)] p-6 text-center text-xs text-[var(--m3-on-surface-variant)]">
              Select any passage inside the EPUB to create a highlight, add a
              note, or log a lookup.
            </div>
          ) : (
            Array.from(groupedHighlights.entries()).map(([chIdx, items]) => {
              const ch = manifest.spine[chIdx];
              return (
                <div key={chIdx} className="space-y-2">
                  <div className="px-1 text-xs font-semibold text-[var(--m3-on-surface-variant)]">
                    {ch?.title ?? `Chapter ${chIdx + 1}`}
                  </div>
                  {items.map((hl) => {
                    const swatch = HOSHI_HIGHLIGHT_SWATCHES[hl.color];
                    const isEditing = editingNoteId === hl.id;
                    return (
                      <div
                        key={hl.id}
                        style={{ borderLeft: `4px solid ${swatch.dotHex}` }}
                        className="space-y-2 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] p-3 text-xs text-[var(--m3-on-surface)]"
                      >
                        <div className="flex items-start justify-between gap-2">
                          <button
                            type="button"
                            onClick={() => {
                              onJumpToChar(chIdx, hl.character);
                              onClose();
                            }}
                            className="min-w-0 flex-1 text-left font-semibold leading-snug hover:underline cursor-pointer"
                          >
                            {hl.text}
                          </button>
                          <div className="flex shrink-0 items-center gap-1">
                            <button
                              type="button"
                              onClick={() => {
                                void navigator.clipboard?.writeText(hl.text);
                                setCopiedId(hl.id);
                                window.setTimeout(() => setCopiedId(null), 1200);
                              }}
                              title="Copy text"
                              aria-label="Copy highlight text"
                              className="rounded-lg p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                            >
                              {copiedId === hl.id ? (
                                <Check className="h-3.5 w-3.5" />
                              ) : (
                                <Copy className="h-3.5 w-3.5" />
                              )}
                            </button>
                            <button
                              type="button"
                              onClick={() => onDeleteHighlight(hl.id)}
                              title="Remove highlight"
                              aria-label="Delete highlight"
                              className="rounded-lg p-1 text-[var(--m3-error)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                            >
                              <Trash2 className="h-3.5 w-3.5" />
                            </button>
                          </div>
                        </div>

                        {hl.textFurigana && (
                          <div className="text-xs text-[var(--m3-on-surface-variant)]">
                            {hl.textFurigana}
                          </div>
                        )}

                        {isEditing ? (
                          <div className="space-y-2 pt-1">
                            <textarea
                              value={noteDraft}
                              onChange={(e) => setNoteDraft(e.target.value)}
                              rows={2}
                              placeholder="Add reading note or definition..."
                              className="w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] px-3 py-1.5 text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
                            />
                            <div className="flex justify-end gap-2">
                              <button
                                type="button"
                                onClick={() => setEditingNoteId(null)}
                                className="rounded-full px-3 py-1 text-xs font-medium text-[var(--m3-on-surface-variant)] cursor-pointer"
                              >
                                Cancel
                              </button>
                              <button
                                type="button"
                                onClick={() => {
                                  onUpdateHighlight(hl.id, {
                                    note: noteDraft.trim() || null,
                                  });
                                  setEditingNoteId(null);
                                }}
                                className="rounded-full bg-[var(--m3-primary)] px-3 py-1 text-xs font-semibold text-[var(--m3-on-primary)] cursor-pointer"
                              >
                                Save
                              </button>
                            </div>
                          </div>
                        ) : (
                          <div className="flex items-center justify-between gap-2 text-xs text-[var(--m3-on-surface-variant)]">
                            <span className="font-mono">
                              #{hl.character.toLocaleString()}
                            </span>
                            <button
                              type="button"
                              onClick={() => {
                                setEditingNoteId(hl.id);
                                setNoteDraft(hl.note ?? "");
                              }}
                              className="font-semibold text-[var(--m3-primary)] hover:underline cursor-pointer"
                            >
                              {hl.note ? "Edit note" : "+ Note"}
                            </button>
                          </div>
                        )}

                        {hl.note && !isEditing && (
                          <p className="rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] px-2.5 py-1.5 text-xs leading-relaxed text-[var(--m3-on-surface)]">
                            {hl.note}
                          </p>
                        )}
                      </div>
                    );
                  })}
                </div>
              );
            })
          )}
        </div>
      )}

      {tab === "gallery" && (
        <div>
          {chapterImages.length === 0 ? (
            <div className="flex flex-col items-center justify-center gap-2 rounded-2xl border border-dashed border-[var(--m3-outline-variant)] p-8 text-center text-xs text-[var(--m3-on-surface-variant)]">
              <ImageIcon className="h-7 w-7 opacity-60" />
              <span>No illustrations found in this chapter.</span>
            </div>
          ) : (
            <div className="grid grid-cols-2 gap-3">
              {chapterImages.map((img, idx) => (
                <button
                  key={`${img.src}-${idx}`}
                  type="button"
                  onClick={() => {
                    onClose();
                    onOpenImage(img);
                  }}
                  className="overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] text-left transition hover:border-[var(--m3-primary)] cursor-pointer"
                >
                  <img
                    src={img.src}
                    alt={img.alt || `Illustration ${idx + 1}`}
                    className="h-36 w-full object-cover"
                  />
                  <div className="truncate px-2.5 py-1.5 text-xs font-medium text-[var(--m3-on-surface)]">
                    {img.alt || `Illustration ${idx + 1}`}
                  </div>
                </button>
              ))}
            </div>
          )}
        </div>
      )}
    </HoshiModalBottomSheet>
  );
}

/* -------------------- 2. Appearance Sheet -------------------- */

export interface EpubAppearanceSheetProps {
  prefs: EpubReaderPreferences;
  chromePrefs: EpubChromePreferences;
  onChangePrefs: (patch: Partial<EpubReaderPreferences>) => void;
  onChangeChromePrefs: (patch: Partial<EpubChromePreferences>) => void;
  onClose: () => void;
}

export function EpubAppearanceSheet({
  prefs,
  chromePrefs,
  onChangePrefs,
  onChangeChromePrefs,
  onClose,
}: EpubAppearanceSheetProps) {
  const [tab, setTab] = useState<AppearanceSheetTab>("text");

  return (
    <HoshiModalBottomSheet
      title="Appearance"
      onClose={onClose}
      tabs={[
        { id: "text", label: "Text" },
        { id: "layout", label: "Layout" },
        { id: "progress", label: "Progress" },
        { id: "display", label: "Display" },
      ]}
      activeTab={tab}
      onTabChange={setTab}
    >
      {tab === "text" && (
        <div className="divide-y divide-[var(--m3-outline-variant)] overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]">
          <StepperRow
            label="Font Size"
            valueText={`${prefs.fontSize}px`}
            onDec={() => onChangePrefs({ fontSize: Math.max(14, prefs.fontSize - 1) })}
            onInc={() => onChangePrefs({ fontSize: Math.min(34, prefs.fontSize + 1) })}
          />
          <div className="space-y-2 p-3.5">
            <div className="text-xs font-medium text-[var(--m3-on-surface)]">
              Text Orientation
            </div>
            <SegmentedRow
              value={prefs.layoutMode}
              onChange={(layoutMode) => onChangePrefs({ layoutMode })}
              options={[
                { id: "vertical", label: "Vertical" },
                { id: "horizontal", label: "Horizontal" },
              ]}
            />
          </div>
          <div className="flex items-center justify-between gap-2 p-3.5">
            <span className="text-xs font-medium text-[var(--m3-on-surface)]">
              Font
            </span>
            <select
              value={prefs.fontFamily}
              onChange={(e) =>
                onChangePrefs({
                  fontFamily: e.target.value as EpubReaderPreferences["fontFamily"],
                })
              }
              aria-label="Reader font"
              className="rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] px-3 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
            >
              <option value="mincho">Noto Serif CJK JP (明朝)</option>
              <option value="gothic">Noto Sans CJK JP (ゴシック)</option>
              <option value="system">System UI</option>
            </select>
          </div>
          <div className="space-y-2 p-3.5">
            <div className="text-xs font-medium text-[var(--m3-on-surface)]">
              Furigana Display
            </div>
            <SegmentedRow
              value={prefs.furiganaMode}
              onChange={(furiganaMode) => onChangePrefs({ furiganaMode })}
              options={[
                { id: "visible", label: "Normal" },
                { id: "dimmed", label: "Dimmed" },
                { id: "hover", label: "Hover" },
                { id: "hidden", label: "Hidden" },
              ]}
            />
          </div>
        </div>
      )}

      {tab === "layout" && (
        <div className="divide-y divide-[var(--m3-outline-variant)] overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]">
          <div className="space-y-2 p-3.5">
            <div className="text-xs font-medium text-[var(--m3-on-surface)]">
              Mode
            </div>
            <SegmentedRow
              value={prefs.flowMode}
              onChange={(flowMode) => onChangePrefs({ flowMode })}
              options={[
                { id: "paginated", label: "Paginated" },
                { id: "continuous", label: "Continuous" },
              ]}
            />
          </div>
          <StepperRow
            label="Horizontal Padding"
            valueText={`${prefs.horizontalPadding}px`}
            onDec={() =>
              onChangePrefs({
                horizontalPadding: Math.max(16, prefs.horizontalPadding - 4),
              })
            }
            onInc={() =>
              onChangePrefs({
                horizontalPadding: Math.min(96, prefs.horizontalPadding + 4),
              })
            }
          />
          <StepperRow
            label="Vertical Padding"
            valueText={`${chromePrefs.verticalPadding}px`}
            onDec={() =>
              onChangeChromePrefs({
                verticalPadding: Math.max(12, chromePrefs.verticalPadding - 4),
              })
            }
            onInc={() =>
              onChangeChromePrefs({
                verticalPadding: Math.min(72, chromePrefs.verticalPadding + 4),
              })
            }
          />
          <StepperRow
            label="Line Height"
            valueText={prefs.lineHeight.toFixed(1)}
            onDec={() =>
              onChangePrefs({
                lineHeight: Math.max(1.4, Math.round((prefs.lineHeight - 0.1) * 10) / 10),
              })
            }
            onInc={() =>
              onChangePrefs({
                lineHeight: Math.min(2.4, Math.round((prefs.lineHeight + 0.1) * 10) / 10),
              })
            }
          />
          <SwitchRow
            label="Avoid Page Break"
            checked={chromePrefs.avoidPageBreak}
            onToggle={() =>
              onChangeChromePrefs({ avoidPageBreak: !chromePrefs.avoidPageBreak })
            }
          />
          <SwitchRow
            label="Justify Text"
            checked={chromePrefs.justifyText}
            onToggle={() =>
              onChangeChromePrefs({ justifyText: !chromePrefs.justifyText })
            }
          />
        </div>
      )}

      {tab === "progress" && (
        <div className="divide-y divide-[var(--m3-outline-variant)] overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]">
          <SwitchRow
            label="Show Title"
            checked={chromePrefs.showTitle}
            onToggle={() =>
              onChangeChromePrefs({ showTitle: !chromePrefs.showTitle })
            }
          />
          <SwitchRow
            label="Show Progress"
            checked={chromePrefs.showProgress}
            onToggle={() =>
              onChangeChromePrefs({ showProgress: !chromePrefs.showProgress })
            }
          />
          <SwitchRow
            label="Show Chapter Progress"
            checked={chromePrefs.showChapterProgress}
            onToggle={() =>
              onChangeChromePrefs({
                showChapterProgress: !chromePrefs.showChapterProgress,
              })
            }
          />
          <div className="space-y-2 p-3.5">
            <div className="text-xs font-medium text-[var(--m3-on-surface)]">
              Count
            </div>
            <SegmentedRow
              value={chromePrefs.progressCount}
              onChange={(progressCount) => onChangeChromePrefs({ progressCount })}
              options={[
                { id: "off", label: "Off" },
                { id: "characters", label: "Characters" },
                { id: "pages", label: "Pages" },
              ]}
            />
          </div>
          <SwitchRow
            label="Show Percentage"
            checked={chromePrefs.showPercentage}
            onToggle={() =>
              onChangeChromePrefs({ showPercentage: !chromePrefs.showPercentage })
            }
          />
          <SwitchRow
            label="Always Show Progress"
            sub="Keep subtle progress visible in Focus Mode"
            checked={chromePrefs.alwaysShowProgress}
            onToggle={() =>
              onChangeChromePrefs({
                alwaysShowProgress: !chromePrefs.alwaysShowProgress,
              })
            }
          />
          <div className="space-y-2 p-3.5">
            <div className="text-xs font-medium text-[var(--m3-on-surface)]">
              Progress Position
            </div>
            <SegmentedRow
              value={chromePrefs.progressPosition}
              onChange={(progressPosition) =>
                onChangeChromePrefs({ progressPosition })
              }
              options={[
                { id: "top", label: "Top" },
                { id: "bottom", label: "Bottom" },
              ]}
            />
          </div>
          <SwitchRow
            label="Show Draggable Progress Bar"
            checked={chromePrefs.showScrubber}
            onToggle={() =>
              onChangeChromePrefs({ showScrubber: !chromePrefs.showScrubber })
            }
          />
          <SwitchRow
            label="Show Back Button"
            checked={chromePrefs.showBackButton}
            onToggle={() =>
              onChangeChromePrefs({ showBackButton: !chromePrefs.showBackButton })
            }
          />
          <SwitchRow
            label="Show Statistics Toggle"
            checked={chromePrefs.showStatsToggle}
            onToggle={() =>
              onChangeChromePrefs({
                showStatsToggle: !chromePrefs.showStatsToggle,
              })
            }
          />
          <SwitchRow
            label="Show Reading Speed"
            checked={chromePrefs.showReadingSpeed}
            onToggle={() =>
              onChangeChromePrefs({
                showReadingSpeed: !chromePrefs.showReadingSpeed,
              })
            }
          />
          <SwitchRow
            label="Show Reading Time"
            checked={chromePrefs.showReadingTime}
            onToggle={() =>
              onChangeChromePrefs({
                showReadingTime: !chromePrefs.showReadingTime,
              })
            }
          />
        </div>
      )}

      {tab === "display" && (
        <KyaruThemeCards
          value={prefs.readerTheme}
          onChange={(readerTheme) => onChangePrefs({ readerTheme })}
        />
      )}
    </HoshiModalBottomSheet>
  );
}

/* -------------------- 3. Display Quick Sheet -------------------- */

export interface EpubDisplaySheetProps {
  readerTheme: KyaruReaderTheme;
  appMode: "light" | "dark";
  onChangeTheme: (theme: KyaruReaderTheme) => void;
  onClose: () => void;
}

export function EpubDisplaySheet({
  readerTheme,
  appMode,
  onChangeTheme,
  onClose,
}: EpubDisplaySheetProps) {
  const matchedTheme: KyaruReaderTheme =
    appMode === "light" ? "kyaru-light" : "kyaru-dark";

  return (
    <HoshiModalBottomSheet title="Display" onClose={onClose}>
      <KyaruThemeCards value={readerTheme} onChange={onChangeTheme} />
      <button
        type="button"
        onClick={() => onChangeTheme(matchedTheme)}
        className="w-full rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-4 py-2.5 text-xs font-semibold text-[var(--m3-primary)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
      >
        Match Main App Theme ({matchedTheme === "kyaru-light" ? "Kyaru Light" : "Kyaru Dark"})
      </button>
    </HoshiModalBottomSheet>
  );
}

/* -------------------- 4. Statistics Sheet -------------------- */

export interface EpubStatisticsSheetProps {
  statsTracking: boolean;
  onToggleStatsTracking: () => void;
  sessionSeconds: number;
  sessionChars: number;
  liveCph: number;
  liveStats?: LiveStatsSnapshot | null;
  bookCharPos: number;
  totalChars: number;
  chapterRemainingChars: number;
  chapterCount: number;
  highlightCount: number;
  onClose: () => void;
}

function KvRow({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-center justify-between gap-2 px-3.5 py-2.5 text-xs">
      <span className="text-[var(--m3-on-surface-variant)]">{label}</span>
      <span className="font-mono font-semibold text-[var(--m3-on-surface)]">
        {value}
      </span>
    </div>
  );
}

export function EpubStatisticsSheet({
  statsTracking,
  onToggleStatsTracking,
  sessionSeconds,
  sessionChars,
  liveCph,
  liveStats,
  bookCharPos,
  totalChars,
  chapterRemainingChars,
  chapterCount,
  highlightCount,
  onClose,
}: EpubStatisticsSheetProps) {
  const effectiveCph =
    liveCph > 0
      ? liveCph
      : sessionSeconds > 0 && sessionChars > 0
        ? (sessionChars / sessionSeconds) * 3600
        : 0;
  const bookRemSec =
    effectiveCph > 0
      ? Math.max(0, ((totalChars - bookCharPos) / effectiveCph) * 3600)
      : 0;
  const chapterRemSec =
    effectiveCph > 0
      ? Math.max(0, (chapterRemainingChars / effectiveCph) * 3600)
      : 0;
  const pct = totalChars > 0 ? ((bookCharPos / totalChars) * 100).toFixed(2) : "0.00";

  return (
    <HoshiModalBottomSheet title="Statistics" onClose={onClose}>
      <div className="flex items-center justify-between px-1">
        <span className="text-xs font-bold text-[var(--m3-on-surface)]">
          Session
        </span>
        <button
          type="button"
          onClick={onToggleStatsTracking}
          className={`inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-xs font-semibold transition cursor-pointer ${
            statsTracking
              ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
              : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] text-[var(--m3-on-surface-variant)]"
          }`}
        >
          {statsTracking ? (
            <>
              <Pause className="h-3.5 w-3.5" />
              Pause
            </>
          ) : (
            <>
              <Play className="h-3.5 w-3.5" />
              Resume
            </>
          )}
        </button>
      </div>
      <div className="divide-y divide-[var(--m3-outline-variant)] overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]">
        <KvRow label="Characters Read" value={sessionChars.toLocaleString()} />
        <KvRow
          label="Reading Speed"
          value={effectiveCph > 0 ? `${Math.round(effectiveCph).toLocaleString()} / h` : "—"}
        />
        <KvRow label="Reading Time" value={formatDuration(sessionSeconds)} />
        <KvRow
          label="Time to finish Book"
          value={bookRemSec > 0 ? formatDuration(bookRemSec) : "—"}
        />
        <KvRow
          label="Time to finish Chapter"
          value={chapterRemSec > 0 ? formatDuration(chapterRemSec) : "—"}
        />
      </div>

      <div className="px-1 pt-1 text-xs font-bold text-[var(--m3-on-surface)]">
        Today
      </div>
      <div className="divide-y divide-[var(--m3-outline-variant)] overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]">
        <KvRow
          label="Characters Read"
          value={(liveStats?.todayTotalCharacters ?? 0).toLocaleString()}
        />
        <KvRow
          label="Immersion Time"
          value={formatDuration(liveStats?.todayTotalImmersionSeconds ?? 0)}
        />
        <KvRow
          label="Lookups"
          value={(liveStats?.todayLookupsCount ?? 0).toLocaleString()}
        />
        <KvRow
          label="Cards Mined"
          value={(liveStats?.todayCardsMined ?? 0).toLocaleString()}
        />
      </div>

      <div className="px-1 pt-1 text-xs font-bold text-[var(--m3-on-surface)]">
        Book Progress
      </div>
      <div className="divide-y divide-[var(--m3-outline-variant)] overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]">
        <KvRow
          label="Position"
          value={`${bookCharPos.toLocaleString()} / ${totalChars.toLocaleString()} (${pct}%)`}
        />
        <KvRow label="Chapters" value={String(chapterCount)} />
        <KvRow label="Saved Highlights" value={String(highlightCount)} />
      </div>
    </HoshiModalBottomSheet>
  );
}

/* -------------------- 5. Media & Sasayaki Sheet -------------------- */

export interface EpubMediaSheetProps {
  unit: Unit;
  assetInfo?: MediaAssetInfo | null;
  sortedUnits?: Unit[];
  sasayaki?: HoshiSasayakiProgress | null;
  onSelectUnit?: (unitUid: string) => void;
  onOpenBindModal?: () => void;
  onClose: () => void;
}

export function EpubMediaSheet({
  unit,
  assetInfo,
  sortedUnits = [],
  sasayaki,
  onSelectUnit,
  onOpenBindModal,
  onClose,
}: EpubMediaSheetProps) {
  const unitIdx = sortedUnits.findIndex((u) => u.uid === unit.uid);
  const prevUnit = unitIdx > 0 ? sortedUnits[unitIdx - 1] : null;
  const nextUnit =
    unitIdx >= 0 && unitIdx + 1 < sortedUnits.length
      ? sortedUnits[unitIdx + 1]
      : null;

  return (
    <HoshiModalBottomSheet title="Media & Sasayaki" onClose={onClose}>
      <div className="divide-y divide-[var(--m3-outline-variant)] overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]">
        <KvRow
          label="Active File"
          value={assetInfo?.fileName ?? unit.title ?? "EPUB"}
        />
        <KvRow label="Source Kind" value={assetInfo?.sourceKind ?? "none"} />
      </div>

      {sortedUnits.length > 1 && onSelectUnit && (
        <div className="space-y-2 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] p-3.5">
          <div className="text-xs font-semibold text-[var(--m3-on-surface)]">
            Volume / Unit Switcher
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={!prevUnit}
              onClick={() => {
                if (prevUnit) {
                  onSelectUnit(prevUnit.uid);
                  onClose();
                }
              }}
              aria-label="Previous unit"
              className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] text-[var(--m3-on-surface)] disabled:opacity-40 cursor-pointer"
            >
              <ChevronLeft className="h-4 w-4" />
            </button>
            <select
              value={unit.uid}
              onChange={(e) => {
                onSelectUnit(e.target.value);
                onClose();
              }}
              aria-label="Select unit"
              className="min-w-0 flex-1 rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] px-2.5 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
            >
              {sortedUnits.map((u) => (
                <option key={u.uid} value={u.uid}>
                  {u.numberLabel ? `#${u.numberLabel} ` : ""}
                  {u.title || u.unitKind}
                </option>
              ))}
            </select>
            <button
              type="button"
              disabled={!nextUnit}
              onClick={() => {
                if (nextUnit) {
                  onSelectUnit(nextUnit.uid);
                  onClose();
                }
              }}
              aria-label="Next unit"
              className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] text-[var(--m3-on-surface)] disabled:opacity-40 cursor-pointer"
            >
              <ChevronRight className="h-4 w-4" />
            </button>
          </div>
        </div>
      )}

      {sasayaki && (
        <div className="space-y-1 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] p-3.5">
          <div className="flex items-center gap-2 text-xs font-semibold text-[var(--m3-primary)]">
            <Headphones className="h-4 w-4" />
            Sasayaki Audiobook Metadata
          </div>
          <div className="text-xs text-[var(--m3-on-surface-variant)]">
            Position {formatTimestampSeconds(sasayaki.lastPosition)} · Rate{" "}
            {sasayaki.rate}x · Delay {sasayaki.delay}s
          </div>
        </div>
      )}

      {onOpenBindModal && (
        <button
          type="button"
          onClick={() => {
            onClose();
            onOpenBindModal();
          }}
          className="inline-flex w-full items-center justify-center gap-2 rounded-2xl bg-[var(--m3-primary)] px-4 py-2.5 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 cursor-pointer"
        >
          <FolderOpen className="h-4 w-4" />
          Manage Media Asset
        </button>
      )}
    </HoshiModalBottomSheet>
  );
}
