import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import {
  ArrowLeft,
  BookOpen,
  FolderSync,
  Images,
  Link2,
  Minus,
  MoreHorizontal,
  Play,
  Plus,
  Search,
  X,
} from "lucide-react";
import { CoverImage } from "../library/CoverImage";
import { EpubImportModal } from "../reader/EpubImportModal";
import { MediaAssetBindModal } from "../reader/MediaAssetBindModal";
import { WebnovelUpdateControl } from "../reader/WebnovelUpdateControl";
import type {
  AppServices,
  BookshelfUnit,
  BookshelfWork,
  WorkSummary,
} from "../services/types";

const SHELF_PREFS_STORAGE_KEY = "kyaru:bookshelf:prefs:v1";
const MIN_ZOOM = 75;
const MAX_ZOOM = 150;
const ZOOM_STEP = 15;

type FormatFilter = "all" | "novel" | "manga";
type ProgressFilter = "all" | "reading" | "unread" | "finished";
type ShelfSort = "recent" | "title";

interface BookshelfPrefs {
  formatFilter: FormatFilter;
  progressFilter: ProgressFilter;
  sortBy: ShelfSort;
  gridZoom: number;
}

const DEFAULT_PREFS: BookshelfPrefs = {
  formatFilter: "all",
  progressFilter: "all",
  sortBy: "recent",
  gridZoom: 100,
};

function clampZoom(z: number): number {
  return Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, Math.round(z)));
}

function parseBookshelfPrefs(raw: unknown): BookshelfPrefs | null {
  if (!raw || typeof raw !== "object") return null;
  const parsed = raw as Partial<BookshelfPrefs>;
  return {
    formatFilter:
      parsed.formatFilter === "novel" || parsed.formatFilter === "manga"
        ? parsed.formatFilter
        : "all",
    progressFilter:
      parsed.progressFilter === "reading" ||
      parsed.progressFilter === "unread" ||
      parsed.progressFilter === "finished"
        ? parsed.progressFilter
        : "all",
    sortBy: parsed.sortBy === "title" ? "title" : "recent",
    gridZoom:
      typeof parsed.gridZoom === "number" ? clampZoom(parsed.gridZoom) : 100,
  };
}

function loadShelfPrefs(): BookshelfPrefs {
  try {
    if (typeof localStorage === "undefined") return DEFAULT_PREFS;
    const raw = localStorage.getItem(SHELF_PREFS_STORAGE_KEY);
    if (!raw) return DEFAULT_PREFS;
    return parseBookshelfPrefs(JSON.parse(raw)) ?? DEFAULT_PREFS;
  } catch {
    return DEFAULT_PREFS;
  }
}

function saveShelfPrefs(prefs: BookshelfPrefs): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(SHELF_PREFS_STORAGE_KEY, JSON.stringify(prefs));
    }
  } catch {
    // non-fatal UI preference failure
  }
}

function isMangaWork(work: BookshelfWork): boolean {
  const lower = work.subcategory.trim().toLowerCase();
  return (
    lower.includes("manga") ||
    lower.includes("comic") ||
    lower.includes("manhwa") ||
    lower.includes("webtoon") ||
    work.units.some((u) => u.surface === "manga")
  );
}

function effectiveUnitPercent(unit: BookshelfUnit): number {
  if (unit.isFinished) return 100;
  const clamped = Math.max(0, Math.min(100, unit.percentComplete));
  if (clamped > 0) return clamped;
  const pageMatch = /\bp\.\s*(\d+)\s*\/\s*(\d+)/i.exec(unit.progressLabel);
  if (pageMatch) {
    const cur = Number.parseInt(pageMatch[1], 10);
    const total = Number.parseInt(pageMatch[2], 10);
    if (cur > 0 && total > 0) {
      return Math.max(0, Math.min(100, (cur / total) * 100));
    }
  }
  const pctMatch = /(\d+(?:\.\d+)?)%/.exec(unit.progressLabel);
  if (pctMatch) {
    const parsed = Number.parseFloat(pctMatch[1]);
    if (Number.isFinite(parsed) && parsed > 0) {
      return Math.max(0, Math.min(100, parsed));
    }
  }
  return 0;
}

function effectiveWorkPercent(work: BookshelfWork): number {
  if (work.isFinished) return 100;
  const clamped = Math.max(0, Math.min(100, work.overallPercentComplete));
  if (clamped > 0) return clamped;
  if (work.units.length === 0) return 0;
  const sum = work.units.reduce((acc, u) => acc + effectiveUnitPercent(u), 0);
  return Math.max(0, Math.min(100, sum / work.units.length));
}

function formatUnitProgressLabel(unit: BookshelfUnit): string {
  if (unit.isFinished) return "Finished";
  const pct = effectiveUnitPercent(unit);
  if (!unit.isBound && pct <= 0) return "No file";
  const rounded = Math.round(pct);
  if (rounded > 0) return `${rounded}%`;
  if (pct > 0) return "1%";
  return "Unread";
}

function formatUnitHeading(unit: BookshelfUnit): string {
  const prefix =
    unit.unitKind === "volume"
      ? "Vol."
      : unit.unitKind === "chapter"
        ? "Ch."
        : unit.unitKind === "episode"
          ? "Ep."
          : unit.unitKind === "route"
            ? "Route"
            : "Part";
  const num = unit.numberLabel.trim();
  return num ? `${prefix} ${num}` : unit.title.trim() || prefix;
}

function formatBookshelfSummary(work: BookshelfWork): string {
  if (work.isFinished) return "Finished";
  const resumeUnit =
    work.units.find((u) => u.uid === work.resumeUnitUid) ??
    work.units.find((u) => u.isBound) ??
    work.units[0] ??
    null;

  if (work.units.length <= 1) {
    if (resumeUnit) {
      const label = formatUnitProgressLabel(resumeUnit);
      return label === "No file" ? "Unread" : label;
    }
    const pct = effectiveWorkPercent(work);
    const rounded = Math.round(pct);
    return rounded > 0 ? `${rounded}%` : pct > 0 ? "1%" : "Unread";
  }

  const rawUnitLabel = resumeUnit
    ? formatUnitProgressLabel(resumeUnit)
    : (() => {
        const pct = effectiveWorkPercent(work);
        const rounded = Math.round(pct);
        return rounded > 0 ? `${rounded}%` : pct > 0 ? "1%" : "Unread";
      })();
  const cleanUnitLabel = rawUnitLabel === "No file" ? "Unread" : rawUnitLabel;
  const rawShortLabel = work.resumeUnitLabel.trim();
  const safeShortLabel =
    rawShortLabel && !/^ch\./i.test(rawShortLabel) ? rawShortLabel : "";
  return safeShortLabel
    ? `${safeShortLabel} · ${cleanUnitLabel}`
    : cleanUnitLabel;
}

function workProgressBucket(work: BookshelfWork): Exclude<ProgressFilter, "all"> {
  if (work.isFinished) return "finished";
  const summary = formatBookshelfSummary(work);
  if (effectiveWorkPercent(work) <= 0 && summary.endsWith("Unread")) {
    return "unread";
  }
  return "reading";
}

export interface BookshelfViewProps {
  services: AppServices;
  refreshNonce?: number;
  onTitleChange: (label: string) => void;
  onOpenReader: (workUid: string, unitUid: string) => void;
  onShelfMutated?: () => void;
}

export function BookshelfView({
  services,
  refreshNonce = 0,
  onTitleChange,
  onOpenReader,
  onShelfMutated,
}: BookshelfViewProps) {
  const [books, setBooks] = useState<BookshelfWork[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [prefs, setPrefs] = useState<BookshelfPrefs>(() => loadShelfPrefs());
  const [searchQuery, setSearchQuery] = useState("");
  const [selectedSeriesUid, setSelectedSeriesUid] = useState<string | null>(null);

  const [importModalMode, setImportModalMode] = useState<"novel" | "manga" | null>(
    null,
  );
  const [importExistingWorks, setImportExistingWorks] = useState<WorkSummary[]>([]);
  const [bindTarget, setBindTarget] = useState<{
    work: Pick<BookshelfWork, "uid" | "title">;
    unit: BookshelfUnit;
  } | null>(null);

  const [showRelinkBar, setShowRelinkBar] = useState(false);
  const [relinkFolder, setRelinkFolder] = useState("");
  const [relinkBusy, setRelinkBusy] = useState(false);
  const [relinkNotice, setRelinkNotice] = useState<string | null>(null);

  const updatePrefs = useCallback(
    (patch: Partial<BookshelfPrefs>) => {
      setPrefs((prev) => {
        const next: BookshelfPrefs = {
          ...prev,
          ...patch,
          gridZoom:
            patch.gridZoom !== undefined ? clampZoom(patch.gridZoom) : prev.gridZoom,
        };
        saveShelfPrefs(next);
        if (
          typeof services.getPortableUiPrefs === "function" &&
          typeof services.savePortableUiPrefs === "function"
        ) {
          void services
            .getPortableUiPrefs()
            .then((existing) =>
              services.savePortableUiPrefs({
                ...(existing && typeof existing === "object" ? existing : {}),
                bookshelfPrefs: next,
              }),
            )
            .catch(() => {
              // Non-fatal portable UI prefs sync failure
            });
        }
        return next;
      });
    },
    [services],
  );

  const loadBookshelf = useCallback(async () => {
    setError(null);
    try {
      const data = await services.getReadingBookshelf();
      setBooks(data);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [services]);

  useEffect(() => {
    void loadBookshelf();
  }, [loadBookshelf, refreshNonce]);

  useEffect(() => {
    if (typeof services.getPortableUiPrefs !== "function") return;
    let cancelled = false;
    void services
      .getPortableUiPrefs()
      .then((remote) => {
        if (cancelled || !remote || typeof remote !== "object") return;
        const parsed = parseBookshelfPrefs(remote.bookshelfPrefs);
        if (parsed) {
          saveShelfPrefs(parsed);
          setPrefs(parsed);
        }
      })
      .catch(() => {
        // Non-fatal portable UI prefs hydration failure
      });
    return () => {
      cancelled = true;
    };
  }, [services, refreshNonce]);

  const selectedSeries = useMemo(
    () =>
      selectedSeriesUid
        ? books.find((b) => b.uid === selectedSeriesUid) ?? null
        : null,
    [books, selectedSeriesUid],
  );

  useEffect(() => {
    if (selectedSeries) {
      onTitleChange(selectedSeries.title);
    } else {
      onTitleChange("Bookshelf");
    }
  }, [selectedSeries, onTitleChange]);

  const openImportModal = async (mode: "novel" | "manga") => {
    setError(null);
    try {
      const snap = await services.getLibrarySnapshot({ includeArchived: false });
      setImportExistingWorks(snap.works.filter((w) => w.category === "Reading"));
    } catch {
      setImportExistingWorks([]);
    }
    setImportModalMode(mode);
  };

  const handleRelinkSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (!selectedSeries || !relinkFolder.trim()) return;
    setRelinkBusy(true);
    setRelinkNotice(null);
    setError(null);
    try {
      const res = await services.relinkWorkMediaFolder(
        selectedSeries.uid,
        relinkFolder.trim(),
      );
      setRelinkNotice(
        `Matched ${res.matchedCount} unit(s), skipped ${res.skippedCount}, unmatched ${res.unmatchedUnitUids.length}.`,
      );
      await loadBookshelf();
      onShelfMutated?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRelinkBusy(false);
    }
  };

  const filteredBooks = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    const list = books.filter((b) => {
      if (prefs.formatFilter === "manga" && !isMangaWork(b)) return false;
      if (prefs.formatFilter === "novel" && isMangaWork(b)) return false;
      if (
        prefs.progressFilter !== "all" &&
        workProgressBucket(b) !== prefs.progressFilter
      ) {
        return false;
      }
      if (q) {
        const hay = `${b.title} ${b.variant} ${b.subcategory}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
    return [...list].sort((a, b) => {
      if (prefs.sortBy === "title") {
        return a.title.localeCompare(b.title, "ja");
      }
      return b.lastReadAt - a.lastReadAt || b.updatedAt - a.updatedAt;
    });
  }, [books, prefs.formatFilter, prefs.progressFilter, prefs.sortBy, searchQuery]);

  const posterMinWidth = Math.round(182 * (prefs.gridZoom / 100));

  if (selectedSeries) {
    return (
      <div className="mx-auto w-full max-w-7xl space-y-5 px-5 py-6 sm:px-8">
        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <button
            type="button"
            onClick={() => {
              setSelectedSeriesUid(null);
              setShowRelinkBar(false);
              setRelinkNotice(null);
            }}
            className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            <ArrowLeft className="h-3.5 w-3.5" />
            <span>Bookshelf</span>
          </button>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={() => {
                setShowRelinkBar((v) => !v);
                setRelinkNotice(null);
              }}
              className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <FolderSync className="h-3.5 w-3.5" />
              <span>Relink Folder</span>
            </button>
            <button
              type="button"
              onClick={() =>
                void openImportModal(isMangaWork(selectedSeries) ? "manga" : "novel")
              }
              className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] shadow-sm transition hover:opacity-90 cursor-pointer"
            >
              {isMangaWork(selectedSeries) ? (
                <Images className="h-3.5 w-3.5" />
              ) : (
                <BookOpen className="h-3.5 w-3.5" />
              )}
              <span>
                {isMangaWork(selectedSeries) ? "Import Manga" : "Import Novel"}
              </span>
            </button>
          </div>
        </div>

        {error && (
          <div className="rounded-2xl bg-[var(--m3-error)]/15 px-4 py-2.5 text-xs text-[var(--m3-error)]">
            {error}
          </div>
        )}

        {showRelinkBar && (
          <form
            onSubmit={(e) => void handleRelinkSubmit(e)}
            className="m3-card-20 flex flex-wrap items-center gap-2.5 p-4"
          >
            <input
              type="text"
              value={relinkFolder}
              onChange={(e) => setRelinkFolder(e.target.value)}
              placeholder="/path/to/bookshelf/folder (matches SHA-256 first, then filename)"
              className="h-10 min-w-[220px] flex-1 rounded-full bg-[var(--m3-surface-high)] px-4 font-mono text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:outline-none focus:ring-2 focus:ring-[var(--m3-primary)]"
            />
            <button
              type="submit"
              disabled={relinkBusy || !relinkFolder.trim()}
              className="h-10 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
            >
              {relinkBusy ? "Scanning..." : "Scan & Relink"}
            </button>
            {relinkNotice && (
              <span className="w-full text-xs font-medium text-[var(--m3-primary)]">
                {relinkNotice}
              </span>
            )}
          </form>
        )}

        <section className="m3-card-28 flex flex-col items-start gap-6 p-5 sm:flex-row sm:p-6">
          <CoverImage
            services={services}
            sha256={selectedSeries.coverBlobSha256}
            title={selectedSeries.title}
            className="h-52 w-36 shrink-0 self-center rounded-2xl shadow-lg sm:self-start"
          />
          <div className="min-w-0 flex-1 space-y-3">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-2xl font-bold tracking-tight text-[var(--m3-on-surface)]">
                {selectedSeries.title}
              </h1>
              <span className="rounded-full bg-[var(--m3-surface-high)] px-3 py-0.5 text-xs font-medium text-[var(--m3-on-surface-variant)]">
                {selectedSeries.subcategory}
              </span>
              <span className="m3-display-num rounded-full bg-[var(--m3-primary-container)] px-3 py-0.5 text-xs font-semibold text-[var(--m3-on-primary-container)]">
                {selectedSeries.boundUnitCount}/{selectedSeries.units.length} files ready
              </span>
            </div>
            {selectedSeries.description && (
              <p className="max-w-2xl text-sm leading-relaxed text-[var(--m3-on-surface-variant)]">
                {selectedSeries.description}
              </p>
            )}
            <div className="flex flex-wrap items-center gap-3 pt-1">
              {(() => {
                const heroUnit =
                  selectedSeries.units.find(
                    (u) => u.uid === selectedSeries.resumeUnitUid,
                  ) ??
                  selectedSeries.units[0] ??
                  null;
                const heroBound = Boolean(heroUnit?.isBound);
                return (
                  <button
                    type="button"
                    onClick={() => {
                      if (heroUnit && !heroBound) {
                        setBindTarget({
                          work: {
                            uid: selectedSeries.uid,
                            title: selectedSeries.title,
                          },
                          unit: heroUnit,
                        });
                      } else {
                        onOpenReader(
                          selectedSeries.uid,
                          selectedSeries.resumeUnitUid,
                        );
                      }
                    }}
                    className="inline-flex h-10 items-center gap-2 rounded-full bg-[var(--m3-primary)] px-5 text-xs font-semibold text-[var(--m3-on-primary)] shadow-md transition hover:opacity-90 cursor-pointer"
                  >
                    {heroUnit && !heroBound ? (
                      <>
                        <Link2 className="h-3.5 w-3.5" />
                        <span>Bind file ({selectedSeries.resumeUnitLabel})</span>
                      </>
                    ) : (
                      <>
                        <Play className="h-3.5 w-3.5" />
                        <span>Read {selectedSeries.resumeUnitLabel}</span>
                      </>
                    )}
                  </button>
                );
              })()}
              <span className="text-xs text-[var(--m3-on-surface-variant)]">
                Progress: {formatBookshelfSummary(selectedSeries)}
              </span>
            </div>
            {selectedSeries.webnovelUrl && (
              <div className="border-t border-[var(--m3-outline-variant)]/40 pt-3">
                <WebnovelUpdateControl
                  services={services}
                  workUid={selectedSeries.uid}
                  provider={selectedSeries.webnovelProvider}
                  url={selectedSeries.webnovelUrl}
                  chaptersCount={selectedSeries.webnovelChaptersCount}
                  onUpdated={() => {
                    void loadBookshelf();
                    onShelfMutated?.();
                  }}
                />
              </div>
            )}
          </div>
        </section>

        <section className="m3-card-28 space-y-3 p-5 sm:p-6">
          <div className="flex items-center justify-between">
            <h2 className="text-base font-semibold text-[var(--m3-on-surface)]">
              Volumes
            </h2>
            <span className="m3-display-num text-xs text-[var(--m3-on-surface-variant)]">
              {selectedSeries.units.length} volumes
            </span>
          </div>

          <div className="space-y-2.5">
            {selectedSeries.units.map((unit) => {
              const barPct = unit.isFinished
                ? 100
                : Math.max(0, Math.min(100, Math.round(effectiveUnitPercent(unit))));
              const progressText = formatUnitProgressLabel(unit);
              return (
                <div
                  key={unit.uid}
                  className="flex flex-col justify-between gap-3 rounded-2xl bg-[var(--m3-surface)] px-4 py-3.5 transition hover:bg-[var(--m3-surface-high)] sm:flex-row sm:items-center"
                >
                  <div className="min-w-0 flex-1 space-y-1.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="m3-display-num text-xs font-bold text-[var(--m3-primary)]">
                        {formatUnitHeading(unit)}
                      </span>
                      <span className="truncate text-sm font-medium text-[var(--m3-on-surface)]">
                        {unit.title || formatUnitHeading(unit)}
                      </span>
                      <span
                        className={`rounded-full px-2.5 py-0.5 text-xs font-medium ${
                          unit.isBound
                            ? "bg-[var(--m3-primary-container)]/80 text-[var(--m3-on-primary-container)]"
                            : "bg-[var(--m3-surface-highest)] text-[var(--m3-on-surface-variant)]"
                        }`}
                      >
                        {unit.assetBadge ?? "Unbound"}
                      </span>
                    </div>
                    <div className="flex items-center gap-2.5 text-xs text-[var(--m3-on-surface-variant)]">
                      <div className="h-1.5 w-28 overflow-hidden rounded-full bg-[var(--m3-surface-highest)]">
                        <div
                          className="h-full rounded-full bg-[var(--m3-primary)] transition-all"
                          style={{ width: `${barPct}%` }}
                        />
                      </div>
                      <span className="m3-display-num">{progressText}</span>
                    </div>
                  </div>

                  <div className="flex shrink-0 items-center gap-2">
                    <button
                      type="button"
                      onClick={() =>
                        setBindTarget({
                          work: {
                            uid: selectedSeries.uid,
                            title: selectedSeries.title,
                          },
                          unit,
                        })
                      }
                      className="inline-flex h-9 items-center gap-1.5 rounded-full bg-[var(--m3-surface-high)] px-3.5 text-xs font-semibold text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-highest)] cursor-pointer"
                    >
                      <Link2 className="h-3.5 w-3.5" />
                      <span>Bind File</span>
                    </button>
                    <button
                      type="button"
                      disabled={!unit.isBound}
                      onClick={() => onOpenReader(selectedSeries.uid, unit.uid)}
                      className={`inline-flex h-9 items-center gap-1.5 rounded-full px-4 text-xs font-semibold transition ${
                        unit.isBound
                          ? "bg-[var(--m3-primary)] text-[var(--m3-on-primary)] hover:opacity-90 cursor-pointer"
                          : "bg-[var(--m3-surface-highest)] text-[var(--m3-on-surface-variant)] opacity-50 cursor-not-allowed"
                      }`}
                    >
                      <Play className="h-3.5 w-3.5" />
                      <span>Read</span>
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        </section>

        {importModalMode !== null && (
          <EpubImportModal
            services={services}
            existingWorks={importExistingWorks}
            mode={importModalMode}
            onImported={() => {
              void loadBookshelf();
              onShelfMutated?.();
            }}
            onOpenReader={(wUid, uUid) => {
              setImportModalMode(null);
              onOpenReader(wUid, uUid);
            }}
            onClose={() => setImportModalMode(null)}
          />
        )}

        {bindTarget && (
          <MediaAssetBindModal
            services={services}
            work={bindTarget.work}
            unit={bindTarget.unit}
            onClose={() => setBindTarget(null)}
            onUnitUpdated={() => {
              void loadBookshelf();
              onShelfMutated?.();
            }}
            onOpenReader={(wUid, uUid) => {
              setBindTarget(null);
              onOpenReader(wUid, uUid);
            }}
          />
        )}
      </div>
    );
  }

  return (
    <div className="mx-auto w-full max-w-7xl space-y-5 px-5 py-6 sm:px-8">
      {/* Unified Header */}
      <header className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="text-2xl font-bold tracking-tight text-[var(--m3-on-surface)]">
          Library
        </h1>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => void openImportModal("novel")}
            className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] shadow-sm transition hover:opacity-90 cursor-pointer"
          >
            <BookOpen className="h-3.5 w-3.5" />
            <span>Import Novel</span>
          </button>
          <button
            type="button"
            onClick={() => void openImportModal("manga")}
            className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] shadow-sm transition hover:opacity-90 cursor-pointer"
          >
            <Images className="h-3.5 w-3.5" />
            <span>Import Manga</span>
          </button>
        </div>
      </header>

      {/* Unified Search & Controls Row */}
      <div className="space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <div className="relative flex min-w-[200px] max-w-md flex-1 items-center">
            <Search className="pointer-events-none absolute left-3.5 h-3.5 w-3.5 text-[var(--m3-on-surface-variant)]" />
            <input
              type="search"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="Search books & manga..."
              className="h-9 w-full rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] pl-9 pr-16 text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
            />
            <div className="absolute right-2 flex items-center gap-1">
              {searchQuery && (
                <button
                  type="button"
                  onClick={() => setSearchQuery("")}
                  aria-label="Clear search"
                  className="rounded-full p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              )}
              <span className="m3-display-num rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                {filteredBooks.length}
              </span>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <div
              className="inline-flex h-9 items-center gap-0.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-1 text-xs"
              role="group"
              aria-label="Bookshelf sort"
            >
              <button
                type="button"
                data-active={prefs.sortBy === "recent"}
                onClick={() => updatePrefs({ sortBy: "recent" })}
                className={`h-7 rounded-full px-3 font-medium transition cursor-pointer ${
                  prefs.sortBy === "recent"
                    ? "bg-[var(--m3-primary)] text-[var(--m3-on-primary)]"
                    : "text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                }`}
              >
                Recent
              </button>
              <button
                type="button"
                data-active={prefs.sortBy === "title"}
                onClick={() => updatePrefs({ sortBy: "title" })}
                className={`h-7 rounded-full px-3 font-medium transition cursor-pointer ${
                  prefs.sortBy === "title"
                    ? "bg-[var(--m3-primary)] text-[var(--m3-on-primary)]"
                    : "text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                }`}
              >
                Title
              </button>
            </div>

            <div
              className="hidden h-9 items-center rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-1 text-xs sm:inline-flex"
              aria-label="Cover zoom"
            >
              <button
                type="button"
                disabled={prefs.gridZoom <= MIN_ZOOM}
                onClick={() => updatePrefs({ gridZoom: prefs.gridZoom - ZOOM_STEP })}
                aria-label="Zoom out covers"
                className="rounded-full p-1.5 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] disabled:opacity-40 cursor-pointer"
              >
                <Minus className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                onClick={() => updatePrefs({ gridZoom: 100 })}
                title="Reset cover zoom to 100%"
                className="m3-display-num min-w-[44px] text-center font-medium text-[var(--m3-on-surface)] cursor-pointer"
              >
                {prefs.gridZoom}%
              </button>
              <button
                type="button"
                disabled={prefs.gridZoom >= MAX_ZOOM}
                onClick={() => updatePrefs({ gridZoom: prefs.gridZoom + ZOOM_STEP })}
                aria-label="Zoom in covers"
                className="rounded-full p-1.5 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] disabled:opacity-40 cursor-pointer"
              >
                <Plus className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
          <div
            className="flex flex-wrap items-center gap-1.5"
            role="group"
            aria-label="Format filter"
          >
            {(
              [
                ["all", "All"],
                ["novel", "Novels"],
                ["manga", "Manga"],
              ] as Array<[FormatFilter, string]>
            ).map(([id, label]) => (
              <button
                key={id}
                type="button"
                onClick={() => updatePrefs({ formatFilter: id })}
                className={`h-8 shrink-0 rounded-full px-3.5 font-medium transition cursor-pointer ${
                  prefs.formatFilter === id
                    ? "bg-[var(--m3-primary-container)] font-semibold text-[var(--m3-on-primary-container)]"
                    : "border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                }`}
              >
                {label}
              </button>
            ))}
          </div>

          <div
            className="flex flex-wrap items-center gap-1.5"
            role="group"
            aria-label="Bookmark filter"
          >
            {(
              [
                ["all", "All"],
                ["reading", "In Progress"],
                ["unread", "Unread"],
                ["finished", "Finished"],
              ] as Array<[ProgressFilter, string]>
            ).map(([id, label]) => (
              <button
                key={id}
                type="button"
                onClick={() => updatePrefs({ progressFilter: id })}
                className={`h-8 shrink-0 rounded-full px-3.5 font-medium transition cursor-pointer ${
                  prefs.progressFilter === id
                    ? "bg-[var(--m3-primary-container)] font-semibold text-[var(--m3-on-primary-container)]"
                    : "border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                }`}
              >
                {label}
              </button>
            ))}
          </div>
        </div>
      </div>

      {error && (
        <div className="rounded-2xl bg-[var(--m3-error)]/15 px-4 py-2.5 text-xs text-[var(--m3-error)]">
          {error}
        </div>
      )}

      {/* 2:3 Poster Bookshelf Grid */}
      <div className="flex-1 pt-1">
        {loading ? (
          <div className="py-12 text-center text-sm text-[var(--m3-on-surface-variant)]">
            Loading bookshelf...
          </div>
        ) : filteredBooks.length === 0 ? (
          <div className="m3-card-28 mx-auto mt-10 max-w-md space-y-3 p-8 text-center">
            <BookOpen className="mx-auto h-8 w-8 text-[var(--m3-primary)]" />
            <p className="text-sm font-semibold text-[var(--m3-on-surface)]">
              {books.length === 0
                ? "Your bookshelf is empty"
                : "No matching books on your shelf"}
            </p>
            <p className="text-xs text-[var(--m3-on-surface-variant)]">
              {books.length === 0
                ? "Import .epub novels or .cbz / .mokuro manga to start reading."
                : "Try clearing search terms or switching your format and bookmark filters."}
            </p>
            <div className="flex flex-wrap items-center justify-center gap-2">
              <button
                type="button"
                onClick={() => void openImportModal("novel")}
                className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] shadow-sm transition hover:opacity-90 cursor-pointer"
              >
                <BookOpen className="h-3.5 w-3.5" />
                <span>Import Novel</span>
              </button>
              <button
                type="button"
                onClick={() => void openImportModal("manga")}
                className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] shadow-sm transition hover:opacity-90 cursor-pointer"
              >
                <Images className="h-3.5 w-3.5" />
                <span>Import Manga</span>
              </button>
            </div>
          </div>
        ) : (
          <div
            className="grid gap-5"
            style={{
              gridTemplateColumns: `repeat(auto-fill, minmax(min(44vw, ${posterMinWidth}px), 1fr))`,
            }}
          >
            {filteredBooks.map((book) => {
              const isSingle = book.units.length <= 1;
              const singleUnit = isSingle ? book.units[0] ?? null : null;
              const isSyncedUnbound =
                book.units.length > 0 &&
                book.units.every((u) => !u.isBound && u.assetBadge === "Bind file");
              const singleNeedsBind = Boolean(
                isSingle && singleUnit && !singleUnit.isBound,
              );
              const effectivePct = isSingle && singleUnit
                ? effectiveUnitPercent(singleUnit)
                : effectiveWorkPercent(book);
              const barPct = book.isFinished
                ? 100
                : Math.max(0, Math.min(100, Math.round(effectivePct)));
              const topBadge = book.isFinished
                ? "Finished"
                : isSingle
                  ? isSyncedUnbound
                    ? "Bind file"
                    : ""
                  : isMangaWork(book)
                    ? `${book.units.length} vols`
                    : `${book.units.length} books`;
              const hoverLabel = isSingle
                ? singleNeedsBind
                  ? "Bind file"
                  : book.isFinished
                    ? "Read again"
                    : effectivePct > 0
                      ? `Read · ${Math.max(1, Math.round(effectivePct))}%`
                      : "Read"
                : "Open Bookshelf";
              const progressSummary = formatBookshelfSummary(book);

              return (
                <div
                  key={book.uid}
                  className="group flex min-w-0 flex-col"
                >
                  <div className="relative aspect-[2/3] w-full overflow-hidden rounded-[22px] bg-[var(--m3-surface)] shadow-md">
                    <button
                      type="button"
                      onClick={() => {
                        if (isSingle && singleUnit) {
                          if (singleUnit.isBound) {
                            onOpenReader(book.uid, singleUnit.uid);
                          } else {
                            setBindTarget({
                              work: { uid: book.uid, title: book.title },
                              unit: singleUnit,
                            });
                          }
                        } else {
                          setSelectedSeriesUid(book.uid);
                        }
                      }}
                      className="block h-full w-full cursor-pointer text-left"
                    >
                      <CoverImage
                        services={services}
                        sha256={book.coverBlobSha256}
                        title={book.title}
                        className="h-full w-full rounded-none transition-transform duration-300 group-hover:scale-[1.03]"
                      />
                      <div className="pointer-events-none absolute inset-x-0 bottom-0 h-24 bg-gradient-to-t from-black/80 via-black/30 to-transparent" />
                      {topBadge && (
                        <span
                          className={`absolute left-2.5 top-2.5 rounded-full px-2.5 py-0.5 text-xs font-semibold backdrop-blur-md ${
                            book.isFinished
                              ? "bg-emerald-500/85 text-white"
                              : isSyncedUnbound && isSingle
                                ? "bg-black/60 text-white/90"
                                : "bg-black/65 text-white"
                          }`}
                        >
                          {topBadge}
                        </span>
                      )}
                      <div className="pointer-events-none absolute inset-x-3 bottom-5 flex translate-y-1.5 items-center justify-center opacity-0 transition-all duration-200 group-hover:translate-y-0 group-hover:opacity-100">
                        <span className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-3.5 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] shadow-lg">
                          {singleNeedsBind ? (
                            <Link2 className="h-3.5 w-3.5" />
                          ) : (
                            <Play className="h-3.5 w-3.5" />
                          )}
                          <span>{hoverLabel}</span>
                        </span>
                      </div>
                      <div className="absolute inset-x-0 bottom-0 h-1.5 bg-white/25">
                        <div
                          className="h-full bg-[var(--m3-primary)] transition-all"
                          style={{ width: `${barPct}%` }}
                        />
                      </div>
                    </button>

                    {isSingle && singleUnit && (
                      <button
                        type="button"
                        aria-label={
                          book.webnovelUrl
                            ? "Novel details and check for new chapters"
                            : "Bind media file"
                        }
                        title={
                          book.webnovelUrl
                            ? "Novel details & check for new chapters"
                            : "Bind media file"
                        }
                        onClick={(e) => {
                          e.stopPropagation();
                          if (book.webnovelUrl) {
                            setSelectedSeriesUid(book.uid);
                          } else {
                            setBindTarget({
                              work: { uid: book.uid, title: book.title },
                              unit: singleUnit,
                            });
                          }
                        }}
                        className="absolute right-2.5 top-2.5 flex h-8 w-8 items-center justify-center rounded-full bg-black/60 text-white backdrop-blur-md transition hover:bg-black/85 cursor-pointer"
                      >
                        <MoreHorizontal className="h-4 w-4" />
                      </button>
                    )}
                  </div>

                  <button
                    type="button"
                    onClick={() => {
                      if (isSingle && singleUnit) {
                        if (singleUnit.isBound) {
                          onOpenReader(book.uid, singleUnit.uid);
                        } else {
                          setBindTarget({
                            work: { uid: book.uid, title: book.title },
                            unit: singleUnit,
                          });
                        }
                      } else {
                        setSelectedSeriesUid(book.uid);
                      }
                    }}
                    className="min-w-0 space-y-1 px-0.5 pt-2.5 text-left cursor-pointer"
                  >
                    <h3 className="line-clamp-2 text-sm font-semibold leading-snug text-[var(--m3-on-surface)]">
                      {book.title}
                    </h3>
                    <div className="flex flex-wrap items-center gap-1.5 text-xs">
                      <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 font-medium text-[var(--m3-on-surface-variant)]">
                        {book.subcategory}
                      </span>
                      <span className="m3-display-num text-[var(--m3-on-surface-variant)]">
                        {progressSummary}
                      </span>
                    </div>
                  </button>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {importModalMode !== null && (
        <EpubImportModal
          services={services}
          existingWorks={importExistingWorks}
          mode={importModalMode}
          onImported={() => {
            void loadBookshelf();
            onShelfMutated?.();
          }}
          onOpenReader={(wUid, uUid) => {
            setImportModalMode(null);
            onOpenReader(wUid, uUid);
          }}
          onClose={() => setImportModalMode(null)}
        />
      )}

      {bindTarget && (
        <MediaAssetBindModal
          services={services}
          work={bindTarget.work}
          unit={bindTarget.unit}
          onClose={() => setBindTarget(null)}
          onUnitUpdated={() => {
            void loadBookshelf();
            onShelfMutated?.();
          }}
          onOpenReader={(wUid, uUid) => {
            setBindTarget(null);
            onOpenReader(wUid, uUid);
          }}
        />
      )}
    </div>
  );
}
