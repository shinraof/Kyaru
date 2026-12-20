import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  Check,
  ChevronLeft,
  ChevronRight,
  FileUp,
  FolderOpen,
  Loader2,
  Pause,
  Play,
  Search,
  Trash2,
} from "lucide-react";
import { formatDuration } from "../../dashboard/formatters";
import { isTauriRuntime } from "../../services";
import type {
  LiveStatsSnapshot,
  MangaMokuroSource,
  MangaSearchMatch,
  MangaVolumeManifest,
  MediaAssetInfo,
  Unit,
} from "../../services/types";
import { KYARU_THEMES } from "../../theme/colorEngine";
import { HoshiModalBottomSheet } from "../epub/HoshiEpubPanels";
import type { KyaruReaderTheme } from "../progress";
import type {
  MangaPageMode,
  MangaReadingDirection,
  MangaZoomMode,
  MokuroDisplayMode,
} from "./mangaLayoutEngine";

export interface MangaReaderPreferences {
  pageMode: MangaPageMode;
  readingDirection: MangaReadingDirection;
  firstPageSingle: boolean;
  zoomMode: MangaZoomMode;
  mokuroVisible: boolean;
  mokuroDisplayMode: MokuroDisplayMode;
  mokuroFontScale: number;
  readerTheme: KyaruReaderTheme;
}

export interface MangaChromePreferences {
  showTitle: boolean;
  showProgress: boolean;
  showScrubber: boolean;
  showBackButton: boolean;
  showReadingSpeed: boolean;
  showReadingTime: boolean;
}

export type MangaPagesSheetTab = "pages" | "search";

const MANGA_CHROME_STORAGE_KEY = "kyaru-manga-ui-prefs-v1";

export const DEFAULT_MANGA_CHROME_PREFS: MangaChromePreferences = {
  showTitle: true,
  showProgress: true,
  showScrubber: true,
  showBackButton: true,
  showReadingSpeed: true,
  showReadingTime: true,
};

export function loadMangaChromePrefs(): MangaChromePreferences {
  try {
    const raw = window.localStorage.getItem(MANGA_CHROME_STORAGE_KEY);
    if (!raw) return { ...DEFAULT_MANGA_CHROME_PREFS };
    const parsed = JSON.parse(raw) as Partial<MangaChromePreferences>;
    if (!parsed || typeof parsed !== "object") {
      return { ...DEFAULT_MANGA_CHROME_PREFS };
    }
    return {
      showTitle:
        typeof parsed.showTitle === "boolean"
          ? parsed.showTitle
          : DEFAULT_MANGA_CHROME_PREFS.showTitle,
      showProgress:
        typeof parsed.showProgress === "boolean"
          ? parsed.showProgress
          : DEFAULT_MANGA_CHROME_PREFS.showProgress,
      showScrubber:
        typeof parsed.showScrubber === "boolean"
          ? parsed.showScrubber
          : DEFAULT_MANGA_CHROME_PREFS.showScrubber,
      showBackButton:
        typeof parsed.showBackButton === "boolean"
          ? parsed.showBackButton
          : DEFAULT_MANGA_CHROME_PREFS.showBackButton,
      showReadingSpeed:
        typeof parsed.showReadingSpeed === "boolean"
          ? parsed.showReadingSpeed
          : DEFAULT_MANGA_CHROME_PREFS.showReadingSpeed,
      showReadingTime:
        typeof parsed.showReadingTime === "boolean"
          ? parsed.showReadingTime
          : DEFAULT_MANGA_CHROME_PREFS.showReadingTime,
    };
  } catch {
    return { ...DEFAULT_MANGA_CHROME_PREFS };
  }
}

export function saveMangaChromePrefs(prefs: MangaChromePreferences): void {
  try {
    window.localStorage.setItem(
      MANGA_CHROME_STORAGE_KEY,
      JSON.stringify(prefs),
    );
  } catch {
    // Ignore quota/private mode failures
  }
}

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

function KvRow({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-center justify-between gap-2 px-3.5 py-2.5 text-xs">
      <span className="text-[var(--m3-on-surface-variant)]">{label}</span>
      <span className="truncate font-mono font-semibold text-[var(--m3-on-surface)]">
        {value}
      </span>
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
                  className="h-3.5 w-3.5 rounded-full border border-black/15"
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

/* -------------------- 1. Pages & OCR Search Sheet -------------------- */

export interface MangaPagesSheetProps {
  manifest: MangaVolumeManifest;
  visiblePageIndices: number[];
  initialTab?: MangaPagesSheetTab;
  onSearch: (query: string) => Promise<MangaSearchMatch[]>;
  onJumpToPage: (pageIndex: number, highlightBlockIndex?: number | null) => void;
  onClose: () => void;
}

export function MangaPagesSheet({
  manifest,
  visiblePageIndices,
  initialTab = "pages",
  onSearch,
  onJumpToPage,
  onClose,
}: MangaPagesSheetProps) {
  const [tab, setTab] = useState<MangaPagesSheetTab>(initialTab);
  const [query, setQuery] = useState("");
  const [searching, setSearching] = useState(false);
  const [results, setResults] = useState<MangaSearchMatch[] | null>(null);
  const [searchError, setSearchError] = useState<string | null>(null);

  useEffect(() => {
    setTab(initialTab);
  }, [initialTab]);

  const handleSearch = async (e: FormEvent) => {
    e.preventDefault();
    const trimmed = query.trim();
    if (!trimmed) {
      setResults(null);
      return;
    }
    setSearching(true);
    setSearchError(null);
    try {
      const matches = await onSearch(trimmed);
      setResults(matches);
    } catch (err) {
      setSearchError(err instanceof Error ? err.message : String(err));
    } finally {
      setSearching(false);
    }
  };

  return (
    <HoshiModalBottomSheet
      title="Pages & Search"
      onClose={onClose}
      tabs={[
        { id: "pages", label: `Pages (${manifest.pageCount})` },
        { id: "search", label: "Search OCR" },
      ]}
      activeTab={tab}
      onTabChange={setTab}
    >
      {tab === "pages" && (
        <div className="grid grid-cols-3 gap-2.5 sm:grid-cols-4">
          {manifest.pages.map((page) => {
            const active = visiblePageIndices.includes(page.index);
            return (
              <button
                key={page.index}
                type="button"
                onClick={() => {
                  onJumpToPage(page.index, null);
                  onClose();
                }}
                className={`group flex flex-col overflow-hidden rounded-xl border text-left transition cursor-pointer ${
                  active
                    ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)]/35 ring-2 ring-[var(--m3-primary)]/40"
                    : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] hover:bg-[var(--m3-surface-high)]"
                }`}
              >
                <div className="aspect-[2/3] w-full overflow-hidden bg-[var(--m3-surface-high)]">
                  <img
                    src={page.imageUrl}
                    alt={`Thumbnail page ${page.pageNumber}`}
                    loading="lazy"
                    decoding="async"
                    className="h-full w-full object-cover transition-transform group-hover:scale-105"
                  />
                </div>
                <div className="flex items-center justify-between px-2 py-1 text-[11px] font-medium">
                  <span className="font-mono text-[var(--m3-on-surface)]">
                    p.{page.pageNumber}
                  </span>
                  {page.blocks.length > 0 && (
                    <span className="rounded bg-[var(--m3-surface-highest)] px-1 text-[10px] text-[var(--m3-on-surface-variant)]">
                      OCR
                    </span>
                  )}
                </div>
              </button>
            );
          })}
        </div>
      )}

      {tab === "search" && (
        <div className="space-y-3">
          {!manifest.hasMokuro ? (
            <div className="rounded-2xl border border-dashed border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] p-4 text-center text-xs text-[var(--m3-on-surface-variant)]">
              No Mokuro OCR layer is attached to this volume yet. Attach a{" "}
              <code className="rounded bg-[var(--m3-surface-high)] px-1">
                .mokuro
              </code>{" "}
              sidecar under <strong>Media &amp; Sidecar</strong> to search text.
            </div>
          ) : (
            <>
              <form onSubmit={(e) => void handleSearch(e)} className="flex gap-2">
                <div className="relative flex-1">
                  <Search className="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--m3-on-surface-variant)]" />
                  <input
                    type="search"
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                    placeholder="Search OCR dialogue…"
                    aria-label="Search OCR dialogue"
                    className="w-full rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] py-2 pl-9 pr-3 text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
                  />
                </div>
                <button
                  type="submit"
                  disabled={searching || !query.trim()}
                  className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
                >
                  {searching && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                  Search
                </button>
              </form>

              {searchError && (
                <div className="rounded-xl border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
                  {searchError}
                </div>
              )}

              {results !== null && results.length === 0 && (
                <div className="py-6 text-center text-xs text-[var(--m3-on-surface-variant)]">
                  No matching OCR lines found.
                </div>
              )}

              {results && results.length > 0 && (
                <div className="space-y-1.5">
                  {results.map((match, idx) => (
                    <button
                      key={`${match.pageIndex}:${match.blockIndex}:${match.charOffset}:${idx}`}
                      type="button"
                      onClick={() => {
                        onJumpToPage(match.pageIndex, match.blockIndex);
                        onClose();
                      }}
                      className="block w-full rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-3.5 py-2.5 text-left transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
                    >
                      <div className="flex items-center justify-between gap-2 text-[11px] font-semibold text-[var(--m3-primary)]">
                        <span>Page {match.pageNumber}</span>
                        <span className="font-mono text-[var(--m3-on-surface-variant)]">
                          Block {match.blockIndex + 1}
                        </span>
                      </div>
                      <div className="mt-1 text-xs leading-relaxed text-[var(--m3-on-surface)]">
                        {match.snippet}
                      </div>
                    </button>
                  ))}
                </div>
              )}
            </>
          )}
        </div>
      )}
    </HoshiModalBottomSheet>
  );
}

/* -------------------- 2. Layout & Mokuro Sheet -------------------- */

export interface MangaLayoutSheetProps {
  prefs: MangaReaderPreferences;
  chromePrefs: MangaChromePreferences;
  zoomPercent: number;
  hasMokuro: boolean;
  onChangePrefs: (patch: Partial<MangaReaderPreferences>) => void;
  onChangeChromePrefs: (patch: Partial<MangaChromePreferences>) => void;
  onChangeZoomPercent: (next: number) => void;
  onClose: () => void;
}

export function MangaLayoutSheet({
  prefs,
  chromePrefs,
  zoomPercent,
  hasMokuro,
  onChangePrefs,
  onChangeChromePrefs,
  onChangeZoomPercent,
  onClose,
}: MangaLayoutSheetProps) {
  return (
    <HoshiModalBottomSheet title="Layout & Mokuro" onClose={onClose}>
      <div className="space-y-3 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] p-3.5">
        <div className="space-y-1.5">
          <div className="text-xs font-semibold text-[var(--m3-on-surface)]">
            Page Layout
          </div>
          <SegmentedRow<MangaPageMode>
            value={prefs.pageMode}
            onChange={(pageMode) => onChangePrefs({ pageMode })}
            options={[
              { id: "single", label: "Single" },
              { id: "spread", label: "Spread" },
              { id: "long_strip", label: "Long Strip" },
            ]}
          />
        </div>

        <div className="space-y-1.5">
          <div className="text-xs font-semibold text-[var(--m3-on-surface)]">
            Reading Direction
          </div>
          <SegmentedRow<MangaReadingDirection>
            value={prefs.readingDirection}
            onChange={(readingDirection) => onChangePrefs({ readingDirection })}
            options={[
              { id: "rtl", label: "RTL (Manga)" },
              { id: "ltr", label: "LTR" },
            ]}
          />
        </div>

        <div className="space-y-1.5">
          <div className="text-xs font-semibold text-[var(--m3-on-surface)]">
            Fit &amp; Zoom Mode
          </div>
          <SegmentedRow<MangaZoomMode>
            value={prefs.zoomMode}
            onChange={(zoomMode) => onChangePrefs({ zoomMode })}
            options={[
              { id: "fit_screen", label: "Fit" },
              { id: "fit_height", label: "Height" },
              { id: "fit_width", label: "Width" },
              { id: "original", label: "1:1" },
            ]}
          />
        </div>

        <div className="space-y-1">
          <div className="flex items-center justify-between text-xs">
            <span className="font-medium text-[var(--m3-on-surface)]">
              Zoom Level
            </span>
            <button
              type="button"
              onClick={() => onChangeZoomPercent(100)}
              className="font-mono font-semibold text-[var(--m3-primary)] hover:underline cursor-pointer"
            >
              {zoomPercent}%
            </button>
          </div>
          <input
            type="range"
            min={50}
            max={250}
            step={5}
            value={zoomPercent}
            aria-label="Zoom level"
            onChange={(e) => onChangeZoomPercent(Number(e.target.value))}
            className="w-full cursor-pointer accent-[var(--m3-primary)]"
          />
        </div>
      </div>

      <div className="divide-y divide-[var(--m3-outline-variant)] overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]">
        <SwitchRow
          label="First Page Solo"
          sub="Keep cover page centered alone in spread mode"
          checked={prefs.firstPageSingle}
          onToggle={() =>
            onChangePrefs({ firstPageSingle: !prefs.firstPageSingle })
          }
        />
      </div>

      <div className="space-y-3 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] p-3.5">
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs font-semibold text-[var(--m3-on-surface)]">
            Mokuro OCR Overlay
          </span>
          {!hasMokuro && (
            <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[10px] font-medium text-[var(--m3-on-surface-variant)]">
              No sidecar
            </span>
          )}
        </div>

        <div className="-mx-3.5 divide-y divide-[var(--m3-outline-variant)] border-y border-[var(--m3-outline-variant)]">
          <SwitchRow
            label="Show OCR Overlay"
            sub="Selectable text boxes aligned over speech bubbles"
            checked={prefs.mokuroVisible}
            onToggle={() =>
              onChangePrefs({ mokuroVisible: !prefs.mokuroVisible })
            }
          />
        </div>

        <div className="space-y-1.5">
          <div className="text-xs font-medium text-[var(--m3-on-surface)]">
            Bubble Display Mode
          </div>
          <SegmentedRow<MokuroDisplayMode>
            value={prefs.mokuroDisplayMode}
            onChange={(mokuroDisplayMode) =>
              onChangePrefs({ mokuroDisplayMode })
            }
            options={[
              { id: "hover", label: "Hover" },
              { id: "always", label: "Always" },
              { id: "outline", label: "Outlines" },
            ]}
          />
        </div>

        <div className="space-y-1">
          <div className="flex items-center justify-between text-xs">
            <span className="font-medium text-[var(--m3-on-surface)]">
              OCR Text Scale
            </span>
            <span className="font-mono font-semibold text-[var(--m3-on-surface-variant)]">
              {prefs.mokuroFontScale.toFixed(1)}x
            </span>
          </div>
          <input
            type="range"
            min={0.7}
            max={1.6}
            step={0.1}
            value={prefs.mokuroFontScale}
            aria-label="OCR text scale"
            onChange={(e) =>
              onChangePrefs({ mokuroFontScale: Number(e.target.value) })
            }
            className="w-full cursor-pointer accent-[var(--m3-primary)]"
          />
        </div>
      </div>

      <div className="divide-y divide-[var(--m3-outline-variant)] overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]">
        <SwitchRow
          label="Show Volume Title"
          checked={chromePrefs.showTitle}
          onToggle={() =>
            onChangeChromePrefs({ showTitle: !chromePrefs.showTitle })
          }
        />
        <SwitchRow
          label="Show Page Progress"
          checked={chromePrefs.showProgress}
          onToggle={() =>
            onChangeChromePrefs({ showProgress: !chromePrefs.showProgress })
          }
        />
        <SwitchRow
          label="Show Scrubber"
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
            onChangeChromePrefs({ showReadingTime: !chromePrefs.showReadingTime })
          }
        />
      </div>
    </HoshiModalBottomSheet>
  );
}

/* -------------------- 3. Display Sheet -------------------- */

export interface MangaDisplaySheetProps {
  readerTheme: KyaruReaderTheme;
  appMode: "light" | "dark";
  onChangeTheme: (theme: KyaruReaderTheme) => void;
  onClose: () => void;
}

export function MangaDisplaySheet({
  readerTheme,
  appMode,
  onChangeTheme,
  onClose,
}: MangaDisplaySheetProps) {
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
        Match Main App Theme (
        {matchedTheme === "kyaru-light" ? "Kyaru Light" : "Kyaru Dark"})
      </button>
    </HoshiModalBottomSheet>
  );
}

/* -------------------- 4. Statistics Sheet -------------------- */

export interface MangaStatisticsSheetProps {
  statsTracking: boolean;
  onToggleStatsTracking: () => void;
  sessionSeconds: number;
  sessionPages: number;
  sessionChars: number;
  livePph: number;
  liveCph: number;
  liveStats?: LiveStatsSnapshot | null;
  currentPageNumber: number;
  totalPages: number;
  totalChars: number;
  hasMokuro: boolean;
  onClose: () => void;
}

export function MangaStatisticsSheet({
  statsTracking,
  onToggleStatsTracking,
  sessionSeconds,
  sessionPages,
  sessionChars,
  livePph,
  liveCph,
  liveStats,
  currentPageNumber,
  totalPages,
  totalChars,
  hasMokuro,
  onClose,
}: MangaStatisticsSheetProps) {
  const effectivePph =
    livePph > 0
      ? livePph
      : sessionSeconds > 0 && sessionPages > 0
        ? (sessionPages / sessionSeconds) * 3600
        : 0;
  const effectiveCph =
    liveCph > 0
      ? liveCph
      : sessionSeconds > 0 && sessionChars > 0
        ? (sessionChars / sessionSeconds) * 3600
        : 0;
  const remSec =
    effectivePph > 0
      ? Math.max(0, ((totalPages - currentPageNumber) / effectivePph) * 3600)
      : 0;
  const pct =
    totalPages > 0 ? ((currentPageNumber / totalPages) * 100).toFixed(1) : "0.0";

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
        <KvRow label="Pages Read" value={sessionPages.toLocaleString()} />
        <KvRow
          label="Pages / Hour"
          value={effectivePph > 0 ? `${Math.round(effectivePph)} pph` : "—"}
        />
        {hasMokuro && (
          <>
            <KvRow
              label="OCR Characters Read"
              value={sessionChars.toLocaleString()}
            />
            <KvRow
              label="Chars / Hour"
              value={
                effectiveCph > 0
                  ? `${Math.round(effectiveCph).toLocaleString()} cph`
                  : "—"
              }
            />
          </>
        )}
        <KvRow label="Reading Time" value={formatDuration(sessionSeconds)} />
        <KvRow
          label="Est. Time Remaining"
          value={remSec > 0 ? formatDuration(remSec) : "—"}
        />
      </div>

      <div className="px-1 pt-1 text-xs font-bold text-[var(--m3-on-surface)]">
        Today
      </div>
      <div className="divide-y divide-[var(--m3-outline-variant)] overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]">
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
        Volume Progress
      </div>
      <div className="divide-y divide-[var(--m3-outline-variant)] overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]">
        <KvRow
          label="Position"
          value={`p.${currentPageNumber} / ${totalPages} (${pct}%)`}
        />
        {hasMokuro && (
          <KvRow label="Volume OCR Chars" value={totalChars.toLocaleString()} />
        )}
      </div>
    </HoshiModalBottomSheet>
  );
}

/* -------------------- 5. Media & Sidecar Sheet -------------------- */

function formatMokuroSourceLabel(source: MangaMokuroSource): string {
  switch (source) {
    case "attached":
      return "Attached Sidecar";
    case "sibling":
      return "Sibling File";
    case "embedded":
      return "Embedded in Archive";
    case "direct":
      return "Direct .mokuro";
    default:
      return "None";
  }
}

export interface MangaMediaSheetProps {
  unit: Unit;
  manifest: MangaVolumeManifest;
  assetInfo?: MediaAssetInfo | null;
  sortedUnits?: Unit[];
  onSelectUnit?: (unitUid: string) => void;
  onOpenBindModal?: () => void;
  onAttachUploadedMokuro: (file: File) => Promise<void>;
  onAttachLocalMokuro: (localPath: string) => Promise<void>;
  onDetachMokuro: () => Promise<void>;
  onClose: () => void;
}

export function MangaMediaSheet({
  unit,
  manifest,
  assetInfo,
  sortedUnits = [],
  onSelectUnit,
  onOpenBindModal,
  onAttachUploadedMokuro,
  onAttachLocalMokuro,
  onDetachMokuro,
  onClose,
}: MangaMediaSheetProps) {
  const desktopRuntime = isTauriRuntime();
  const fileRef = useRef<HTMLInputElement>(null);
  const [localPath, setLocalPath] = useState("");
  const [busy, setBusy] = useState(false);
  const [sidecarError, setSidecarError] = useState<string | null>(null);

  const unitIdx = sortedUnits.findIndex((u) => u.uid === unit.uid);
  const prevUnit = unitIdx > 0 ? sortedUnits[unitIdx - 1] : null;
  const nextUnit =
    unitIdx >= 0 && unitIdx + 1 < sortedUnits.length
      ? sortedUnits[unitIdx + 1]
      : null;

  const runSidecarAction = async (fn: () => Promise<void>) => {
    setBusy(true);
    setSidecarError(null);
    try {
      await fn();
    } catch (err) {
      setSidecarError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <HoshiModalBottomSheet title="Media & Sidecar" onClose={onClose}>
      <div className="divide-y divide-[var(--m3-outline-variant)] overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)]">
        <KvRow
          label="Active File"
          value={assetInfo?.fileName ?? unit.title ?? "Manga"}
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

      {/* Mokuro Sidecar Management */}
      <div className="space-y-2.5 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] p-3.5">
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs font-semibold text-[var(--m3-on-surface)]">
            Mokuro OCR Sidecar
          </span>
          <span
            className={`rounded-full px-2.5 py-0.5 text-[10px] font-semibold ${
              manifest.hasMokuro
                ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                : "bg-[var(--m3-surface-high)] text-[var(--m3-on-surface-variant)]"
            }`}
          >
            {formatMokuroSourceLabel(manifest.mokuroSource)}
          </span>
        </div>

        {manifest.mokuroFileName && (
          <div className="truncate rounded-xl bg-[var(--m3-surface-lowest)] px-2.5 py-1.5 font-mono text-[11px] text-[var(--m3-on-surface-variant)]">
            {manifest.mokuroFileName}
          </div>
        )}

        {sidecarError && (
          <div className="rounded-xl border border-rose-500/40 bg-rose-500/10 px-3 py-1.5 text-[11px] text-rose-300">
            {sidecarError}
          </div>
        )}

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            disabled={busy}
            onClick={() => fileRef.current?.click()}
            className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary-container)] px-3.5 py-1.5 text-xs font-semibold text-[var(--m3-on-primary-container)] hover:brightness-105 disabled:opacity-50 cursor-pointer"
          >
            {busy ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <FileUp className="h-3.5 w-3.5" />
            )}
            Attach .mokuro
          </button>
          <input
            ref={fileRef}
            type="file"
            accept=".mokuro,.json,application/json"
            className="hidden"
            onChange={(e) => {
              const file = e.target.files?.[0];
              if (file) {
                void runSidecarAction(() => onAttachUploadedMokuro(file));
              }
              e.target.value = "";
            }}
          />

          {manifest.mokuroSource === "attached" && (
            <button
              type="button"
              disabled={busy}
              onClick={() => void runSidecarAction(onDetachMokuro)}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] px-3.5 py-1.5 text-xs font-semibold text-[var(--m3-error)] hover:bg-[var(--m3-surface-highest)] disabled:opacity-50 cursor-pointer"
            >
              <Trash2 className="h-3.5 w-3.5" />
              Detach Sidecar
            </button>
          )}
        </div>

        {desktopRuntime && (
          <form
            onSubmit={(e) => {
              e.preventDefault();
              if (!localPath.trim()) return;
              void runSidecarAction(async () => {
                await onAttachLocalMokuro(localPath.trim());
                setLocalPath("");
              });
            }}
            className="flex items-center gap-2"
          >
            <input
              type="text"
              value={localPath}
              onChange={(e) => setLocalPath(e.target.value)}
              placeholder="/path/to/volume.mokuro"
              className="min-w-0 flex-1 rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] px-2.5 py-1.5 font-mono text-[11px] text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
            />
            <button
              type="submit"
              disabled={busy || !localPath.trim()}
              className="rounded-xl bg-[var(--m3-surface-high)] px-3 py-1.5 text-xs font-semibold text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-highest)] disabled:opacity-40 cursor-pointer"
            >
              Link
            </button>
          </form>
        )}
      </div>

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
          Rebind File
        </button>
      )}
    </HoshiModalBottomSheet>
  );
}
