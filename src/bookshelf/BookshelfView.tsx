import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
} from "react";
import {
  ArrowLeft,
  BookOpen,
  Check,
  CheckSquare,
  CloudDownload,
  FolderSync,
  Images,
  Layers,
  Link2,
  Loader2,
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
  SyncTransferProgress,
  WorkSummary,
} from "../services/types";
import {
  BookshelfSeriesModal,
  type BookshelfSeriesLinkedResult,
} from "./BookshelfSeriesModal";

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

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  if (bytes < 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function formatCloudLabel(sizeBytes: number | null | undefined): string {
  if (typeof sizeBytes === "number" && Number.isFinite(sizeBytes) && sizeBytes > 0) {
    return `Cloud · ${formatBytes(sizeBytes)}`;
  }
  return "Cloud";
}

function isUnitRemoteDownloadable(unit: BookshelfUnit): boolean {
  return !unit.isBound && Boolean(unit.connectHostAvailable || unit.cloudAvailable);
}

function formatRemoteSourceLabel(unit: BookshelfUnit): string {
  if (unit.connectHostAvailable) {
    const hostName = unit.connectHostName?.trim() || "Host";
    if (
      typeof unit.cloudSizeBytes === "number" &&
      Number.isFinite(unit.cloudSizeBytes) &&
      unit.cloudSizeBytes > 0
    ) {
      return `Host · ${hostName} · ${formatBytes(unit.cloudSizeBytes)}`;
    }
    return `Host · ${hostName}`;
  }
  return formatCloudLabel(unit.cloudSizeBytes);
}

function formatDownloadProgress(progress: SyncTransferProgress): string {
  if (progress.totalBytes > 0 && progress.bytesTransferred > 0) {
    if (progress.totalBytes >= 1024 * 1024 && progress.bytesTransferred >= 1024 * 1024) {
      const doneMb = (progress.bytesTransferred / (1024 * 1024)).toFixed(1);
      const totalMb = (progress.totalBytes / (1024 * 1024)).toFixed(1);
      return `Downloading · ${doneMb} / ${totalMb} MB`;
    }
    return `Downloading · ${formatBytes(progress.bytesTransferred)} / ${formatBytes(progress.totalBytes)}`;
  }
  return "Downloading…";
}

function formatUnitProgressLabel(unit: BookshelfUnit): string {
  if (unit.isFinished) return "Finished";
  const pct = effectiveUnitPercent(unit);
  if (
    !unit.isBound &&
    !unit.cloudAvailable &&
    !unit.connectHostAvailable &&
    pct <= 0
  ) {
    return "No file";
  }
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
  if (!num) return unit.title.trim() || prefix;
  if (/^(?:vol\.?|ch\.?|ep\.?|route|part)\s+/i.test(num)) {
    return num;
  }
  return `${prefix} ${num}`;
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
  const [storageFilter, setStorageFilter] = useState<"all" | "on_device">("all");
  const [searchQuery, setSearchQuery] = useState("");
  const [selectedSeriesUid, setSelectedSeriesUid] = useState<string | null>(null);

  const [selectionMode, setSelectionMode] = useState(false);
  const [selectedWorkUids, setSelectedWorkUids] = useState<Set<string>>(
    () => new Set(),
  );
  const [openMenuWorkUid, setOpenMenuWorkUid] = useState<string | null>(null);
  const [seriesModalWorkUids, setSeriesModalWorkUids] = useState<
    string[] | null
  >(null);
  const [seriesNotice, setSeriesNotice] = useState<{
    text: string;
    targetWorkUid: string;
  } | null>(null);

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

  const [downloadsByUnit, setDownloadsByUnit] = useState<
    Record<string, SyncTransferProgress>
  >({});
  const mountedRef = useRef(true);
  const activeDownloadUidsRef = useRef<Set<string>>(new Set());
  const activeUnsubsRef = useRef<Set<() => void>>(new Set());

  useEffect(() => {
    if (!openMenuWorkUid) return;
    const handlePointerDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (target?.closest("[data-bookshelf-card-menu]")) return;
      setOpenMenuWorkUid(null);
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpenMenuWorkUid(null);
    };
    window.addEventListener("mousedown", handlePointerDown);
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("mousedown", handlePointerDown);
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [openMenuWorkUid]);

  useEffect(() => {
    mountedRef.current = true;
    const unsubs = activeUnsubsRef.current;
    return () => {
      mountedRef.current = false;
      for (const unsub of unsubs) {
        try {
          unsub();
        } catch {
          // ignore cleanup failure
        }
      }
      unsubs.clear();
    };
  }, []);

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

  const handleDownloadAndRead = useCallback(
    async (workUid: string, unit: BookshelfUnit) => {
      if (activeDownloadUidsRef.current.has(unit.uid)) return;
      activeDownloadUidsRef.current.add(unit.uid);
      setError(null);
      setDownloadsByUnit((prev) => ({
        ...prev,
        [unit.uid]: {
          unitUid: unit.uid,
          sha256: unit.mediaAssetSha256 ?? "",
          bytesTransferred: 0,
          totalBytes: unit.cloudSizeBytes ?? 0,
        },
      }));

      let unsubscribe: (() => void) | null = null;
      try {
        if (typeof services.subscribeMediaDownloadProgress === "function") {
          unsubscribe = await services.subscribeMediaDownloadProgress((prog) => {
            if (!mountedRef.current) return;
            if (
              prog.unitUid === unit.uid ||
              (!prog.unitUid &&
                unit.mediaAssetSha256 &&
                prog.sha256 === unit.mediaAssetSha256)
            ) {
              setDownloadsByUnit((prev) => ({
                ...prev,
                [unit.uid]: prog,
              }));
            }
          });
          if (unsubscribe) {
            activeUnsubsRef.current.add(unsubscribe);
          }
        }

        await services.downloadSyncedUnitMedia(unit.uid);
        if (!mountedRef.current) return;
        await loadBookshelf();
        if (!mountedRef.current) return;
        onShelfMutated?.();
        onOpenReader(workUid, unit.uid);
      } catch (err) {
        if (mountedRef.current) {
          setError(err instanceof Error ? err.message : String(err));
        }
      } finally {
        if (unsubscribe) {
          unsubscribe();
          activeUnsubsRef.current.delete(unsubscribe);
        }
        activeDownloadUidsRef.current.delete(unit.uid);
        if (mountedRef.current) {
          setDownloadsByUnit((prev) => {
            if (!(unit.uid in prev)) return prev;
            const next = { ...prev };
            delete next[unit.uid];
            return next;
          });
        }
      }
    },
    [services, loadBookshelf, onShelfMutated, onOpenReader],
  );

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

  const isWeb = services.kind === "web";

  const runRelinkFolder = async (folderPath: string) => {
    if (!selectedSeries || !folderPath.trim()) return;
    setRelinkBusy(true);
    setRelinkNotice(null);
    setError(null);
    try {
      const res = await services.relinkWorkMediaFolder(
        selectedSeries.uid,
        folderPath.trim(),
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

  const handleRelinkButtonClick = async () => {
    if (!selectedSeries) return;
    if (isWeb) {
      setShowRelinkBar((v) => !v);
      setRelinkNotice(null);
      return;
    }
    setRelinkNotice(null);
    setError(null);
    let picked: string | null = null;
    try {
      picked = await services.pickLocalFolder("Select Bookshelf Folder to Relink");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      return;
    }
    if (!picked?.trim()) return;
    await runRelinkFolder(picked);
  };

  const handleRelinkSubmit = async (e: FormEvent) => {
    e.preventDefault();
    await runRelinkFolder(relinkFolder);
  };

  const hasRemoteBooks = useMemo(
    () => books.some((b) => b.units.some((u) => isUnitRemoteDownloadable(u))),
    [books],
  );

  const filteredBooks = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    const list = books.filter((b) => {
      if (
        storageFilter === "on_device" &&
        !b.units.some((u) => u.isBound)
      ) {
        return false;
      }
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
  }, [
    books,
    prefs.formatFilter,
    prefs.progressFilter,
    prefs.sortBy,
    searchQuery,
    storageFilter,
  ]);

  const posterMinWidth = Math.round(182 * (prefs.gridZoom / 100));

  const toggleSelectionMode = useCallback(() => {
    setSelectionMode((prev) => {
      const next = !prev;
      if (!next) {
        setSelectedWorkUids(new Set());
      } else {
        setOpenMenuWorkUid(null);
        setSeriesNotice(null);
      }
      return next;
    });
  }, []);

  const exitSelectionMode = useCallback(() => {
    setSelectionMode(false);
    setSelectedWorkUids(new Set());
  }, []);

  const toggleBookSelected = useCallback((workUid: string) => {
    setSelectedWorkUids((prev) => {
      const next = new Set(prev);
      if (next.has(workUid)) {
        next.delete(workUid);
      } else {
        next.add(workUid);
      }
      return next;
    });
  }, []);

  const selectAllFiltered = useCallback(() => {
    setSelectedWorkUids(new Set(filteredBooks.map((b) => b.uid)));
  }, [filteredBooks]);

  const clearSelection = useCallback(() => {
    setSelectedWorkUids(new Set());
  }, []);

  const openSeriesModalFor = useCallback((workUids: string[]) => {
    if (workUids.length === 0) return;
    setOpenMenuWorkUid(null);
    setError(null);
    setSeriesModalWorkUids(workUids);
  }, []);

  const seriesModalBooks = useMemo(() => {
    if (!seriesModalWorkUids || seriesModalWorkUids.length === 0) return [];
    const uidSet = new Set(seriesModalWorkUids);
    return books.filter((b) => uidSet.has(b.uid));
  }, [books, seriesModalWorkUids]);

  const selectedCount = useMemo(() => {
    let count = 0;
    for (const book of books) {
      if (selectedWorkUids.has(book.uid)) count += 1;
    }
    return count;
  }, [books, selectedWorkUids]);

  const handleSeriesLinked = useCallback(
    (result: BookshelfSeriesLinkedResult) => {
      setSeriesModalWorkUids(null);
      setSelectionMode(false);
      setSelectedWorkUids(new Set());
      const unitWord = result.linkedCount === 1 ? "book" : "books";
      setSeriesNotice({
        text: `Linked ${result.linkedCount} ${unitWord} into "${result.seriesTitle}"`,
        targetWorkUid: result.targetWorkUid,
      });
      void loadBookshelf();
      onShelfMutated?.();
    },
    [loadBookshelf, onShelfMutated],
  );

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
              disabled={relinkBusy}
              onClick={() => void handleRelinkButtonClick()}
              className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
            >
              {relinkBusy ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <FolderSync className="h-3.5 w-3.5" />
              )}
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

        {relinkNotice && (
          <div
            role="status"
            className="flex items-center justify-between gap-2 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-4 py-2.5 text-xs text-[var(--m3-on-surface)]"
          >
            <span>{relinkNotice}</span>
            <button
              type="button"
              onClick={() => setRelinkNotice(null)}
              className="text-[11px] font-medium text-[var(--m3-primary)] hover:underline cursor-pointer"
            >
              Dismiss
            </button>
          </div>
        )}

        {isWeb && showRelinkBar && (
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
                const heroCloudAvailable = Boolean(
                  heroUnit && isUnitRemoteDownloadable(heroUnit),
                );
                const heroDownload = heroUnit
                  ? downloadsByUnit[heroUnit.uid] ?? null
                  : null;
                return (
                  <button
                    type="button"
                    disabled={Boolean(heroDownload)}
                    onClick={() => {
                      if (heroUnit && heroCloudAvailable) {
                        void handleDownloadAndRead(selectedSeries.uid, heroUnit);
                      } else if (heroUnit && !heroBound) {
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
                    className="inline-flex h-10 items-center gap-2 rounded-full bg-[var(--m3-primary)] px-5 text-xs font-semibold tabular-nums text-[var(--m3-on-primary)] shadow-md transition hover:opacity-90 disabled:opacity-60 cursor-pointer"
                  >
                    {heroDownload ? (
                      <>
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        <span>{formatDownloadProgress(heroDownload)}</span>
                      </>
                    ) : heroCloudAvailable ? (
                      <>
                        <CloudDownload className="h-3.5 w-3.5" />
                        <span>Download &amp; Read ({selectedSeries.resumeUnitLabel})</span>
                      </>
                    ) : heroUnit && !heroBound ? (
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
              const unitCloudAvailable = isUnitRemoteDownloadable(unit);
              const unitDownload = downloadsByUnit[unit.uid] ?? null;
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
                      {unit.isBound ? (
                        <span className="rounded-full bg-[var(--m3-primary-container)]/80 px-2.5 py-0.5 text-xs font-medium text-[var(--m3-on-primary-container)]">
                          {unit.assetBadge ?? "Bound"}
                        </span>
                      ) : unitCloudAvailable ? (
                        <span className="inline-flex items-center gap-1 text-xs font-medium tabular-nums text-[var(--m3-primary)]">
                          {unitDownload ? (
                            <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin" />
                          ) : (
                            <CloudDownload className="h-3.5 w-3.5 shrink-0" />
                          )}
                          <span>
                            {unitDownload
                              ? formatDownloadProgress(unitDownload)
                              : formatRemoteSourceLabel(unit)}
                          </span>
                        </span>
                      ) : (
                        <span className="rounded-full bg-[var(--m3-surface-highest)] px-2.5 py-0.5 text-xs font-medium text-[var(--m3-on-surface-variant)]">
                          {unit.assetBadge ?? "Unbound"}
                        </span>
                      )}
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
                    {unitCloudAvailable ? (
                      <button
                        type="button"
                        disabled={Boolean(unitDownload)}
                        onClick={() => void handleDownloadAndRead(selectedSeries.uid, unit)}
                        className="inline-flex h-9 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold tabular-nums text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-60 cursor-pointer"
                      >
                        {unitDownload ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <CloudDownload className="h-3.5 w-3.5" />
                        )}
                        <span>
                          {unitDownload
                            ? formatDownloadProgress(unitDownload)
                            : "Download & Read"}
                        </span>
                      </button>
                    ) : (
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
                    )}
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
            work={{ ...bindTarget.work, category: "Reading" }}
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
            {books.length > 0 && (
              <button
                type="button"
                aria-pressed={selectionMode}
                onClick={toggleSelectionMode}
                className={`inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full px-3.5 text-xs font-medium transition cursor-pointer ${
                  selectionMode
                    ? "bg-[var(--m3-primary-container)] font-semibold text-[var(--m3-on-primary-container)]"
                    : "border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)]"
                }`}
              >
                <CheckSquare className="h-3.5 w-3.5" />
                <span>Select</span>
              </button>
            )}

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

          {hasRemoteBooks && (
            <div
              className="flex flex-wrap items-center gap-1.5"
              role="group"
              aria-label="Bookshelf storage filter"
            >
              {(
                [
                  ["all", "All"],
                  ["on_device", "On Device"],
                ] as Array<["all" | "on_device", string]>
              ).map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  aria-pressed={storageFilter === id}
                  onClick={() => setStorageFilter(id)}
                  className={`h-8 shrink-0 rounded-full px-3.5 font-medium transition cursor-pointer ${
                    storageFilter === id
                      ? "bg-[var(--m3-primary-container)] font-semibold text-[var(--m3-on-primary-container)]"
                      : "border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
          )}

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

      {selectionMode && (
        <div
          role="region"
          aria-label="Selection actions"
          className="flex flex-wrap items-center justify-between gap-2.5 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-4 py-2.5 text-xs"
        >
          <div className="flex flex-wrap items-center gap-2.5">
            <span className="font-semibold tabular-nums text-[var(--m3-on-surface)]">
              {selectedCount} selected
            </span>
            <button
              type="button"
              onClick={selectAllFiltered}
              disabled={filteredBooks.length === 0}
              className="rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1 font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] disabled:opacity-40 cursor-pointer"
            >
              Select All
            </button>
            {selectedCount > 0 && (
              <button
                type="button"
                onClick={clearSelection}
                className="rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1 font-medium text-[var(--m3-on-surface-variant)] transition hover:bg-[var(--m3-surface-high)] hover:text-[var(--m3-on-surface)] cursor-pointer"
              >
                Clear
              </button>
            )}
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              disabled={selectedCount < 1}
              onClick={() =>
                openSeriesModalFor(
                  books
                    .filter((b) => selectedWorkUids.has(b.uid))
                    .map((b) => b.uid),
                )
              }
              className="inline-flex h-8 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-3.5 font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-40 cursor-pointer"
            >
              <Layers className="h-3.5 w-3.5" />
              <span>Link to Series</span>
            </button>
            <button
              type="button"
              onClick={exitSelectionMode}
              className="h-8 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3.5 font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              Done
            </button>
          </div>
        </div>
      )}

      {seriesNotice && (
        <div
          role="status"
          className="flex flex-wrap items-center justify-between gap-2.5 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-4 py-2.5 text-xs text-[var(--m3-on-surface)]"
        >
          <span className="font-medium">{seriesNotice.text}</span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => {
                setSelectedSeriesUid(seriesNotice.targetWorkUid);
                setSeriesNotice(null);
              }}
              className="rounded-full bg-[var(--m3-primary-container)] px-3 py-1 font-semibold text-[var(--m3-on-primary-container)] transition hover:opacity-90 cursor-pointer"
            >
              Open Series
            </button>
            <button
              type="button"
              onClick={() => setSeriesNotice(null)}
              aria-label="Dismiss notice"
              className="rounded-full p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      )}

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
              const singleCloudAvailable = Boolean(
                isSingle && singleUnit && isUnitRemoteDownloadable(singleUnit),
              );
              const singleDownload = singleUnit
                ? downloadsByUnit[singleUnit.uid] ?? null
                : null;
              const isSelected = selectionMode && selectedWorkUids.has(book.uid);
              const isMenuOpen = !selectionMode && openMenuWorkUid === book.uid;
              const isSyncedUnbound =
                book.units.length > 0 &&
                book.units.every(
                  (u) =>
                    !u.isBound &&
                    !u.cloudAvailable &&
                    !u.connectHostAvailable &&
                    u.assetBadge === "Bind file",
                );
              const singleNeedsBind = Boolean(
                isSingle &&
                  singleUnit &&
                  !singleUnit.isBound &&
                  !isUnitRemoteDownloadable(singleUnit),
              );
              const effectivePct =
                isSingle && singleUnit
                  ? effectiveUnitPercent(singleUnit)
                  : effectiveWorkPercent(book);
              const downloadBarPct =
                singleDownload && singleDownload.totalBytes > 0
                  ? Math.max(
                      0,
                      Math.min(
                        100,
                        Math.round(
                          (singleDownload.bytesTransferred / singleDownload.totalBytes) * 100,
                        ),
                      ),
                    )
                  : null;
              const barPct =
                downloadBarPct !== null
                  ? downloadBarPct
                  : book.isFinished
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
              const hoverLabel = singleDownload
                ? formatDownloadProgress(singleDownload)
                : isSingle
                  ? singleCloudAvailable
                    ? "Download & Read"
                    : singleNeedsBind
                      ? "Bind file"
                      : book.isFinished
                        ? "Read again"
                        : effectivePct > 0
                          ? `Read · ${Math.max(1, Math.round(effectivePct))}%`
                          : "Read"
                  : "Open Bookshelf";
              const progressSummary = formatBookshelfSummary(book);

              const handleCardPrimaryAction = () => {
                if (selectionMode) {
                  toggleBookSelected(book.uid);
                  return;
                }
                if (isSingle && singleUnit) {
                  if (singleUnit.isBound) {
                    onOpenReader(book.uid, singleUnit.uid);
                  } else if (isUnitRemoteDownloadable(singleUnit)) {
                    void handleDownloadAndRead(book.uid, singleUnit);
                  } else {
                    setBindTarget({
                      work: { uid: book.uid, title: book.title },
                      unit: singleUnit,
                    });
                  }
                } else {
                  setSelectedSeriesUid(book.uid);
                }
              };

              return (
                <div
                  key={book.uid}
                  className="group flex min-w-0 flex-col"
                >
                  <div className="relative aspect-[2/3] w-full">
                    <div
                      className={`relative h-full w-full overflow-hidden rounded-[22px] bg-[var(--m3-surface)] shadow-md transition ${
                        isSelected
                          ? "ring-2 ring-[var(--m3-primary)] ring-offset-2 ring-offset-[var(--m3-bg)]"
                          : ""
                      }`}
                    >
                      <button
                        type="button"
                        disabled={!selectionMode && Boolean(singleDownload)}
                        aria-pressed={selectionMode ? isSelected : undefined}
                        aria-label={
                          selectionMode
                            ? `${isSelected ? "Deselect" : "Select"} ${book.title}`
                            : undefined
                        }
                        onClick={handleCardPrimaryAction}
                        className="block h-full w-full cursor-pointer text-left disabled:cursor-wait"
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
                        {selectionMode ? (
                          <span
                            aria-hidden="true"
                            className={`absolute right-2.5 top-2.5 flex h-6 w-6 items-center justify-center rounded-full border transition ${
                              isSelected
                                ? "border-[var(--m3-primary)] bg-[var(--m3-primary)] text-[var(--m3-on-primary)]"
                                : "border-white/80 bg-black/55 text-transparent"
                            }`}
                          >
                            <Check className="h-3.5 w-3.5" />
                          </span>
                        ) : (
                          <div
                            className={`pointer-events-none absolute inset-x-3 bottom-5 flex items-center justify-center transition-all duration-200 ${
                              singleDownload
                                ? "translate-y-0 opacity-100"
                                : "translate-y-1.5 opacity-0 group-hover:translate-y-0 group-hover:opacity-100"
                            }`}
                          >
                            <span className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-3.5 py-1.5 text-xs font-semibold tabular-nums text-[var(--m3-on-primary)] shadow-lg">
                              {singleDownload ? (
                                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                              ) : singleCloudAvailable ? (
                                <CloudDownload className="h-3.5 w-3.5" />
                              ) : singleNeedsBind ? (
                                <Link2 className="h-3.5 w-3.5" />
                              ) : (
                                <Play className="h-3.5 w-3.5" />
                              )}
                              <span>{hoverLabel}</span>
                            </span>
                          </div>
                        )}
                        <div className="absolute inset-x-0 bottom-0 h-1.5 bg-white/25">
                          <div
                            className="h-full bg-[var(--m3-primary)] transition-all"
                            style={{ width: `${barPct}%` }}
                          />
                        </div>
                      </button>
                    </div>

                    {!selectionMode && (
                      <div
                        data-bookshelf-card-menu
                        className="absolute right-2.5 top-2.5 z-20"
                      >
                        <button
                          type="button"
                          aria-label={`More actions for ${book.title}`}
                          aria-haspopup="menu"
                          aria-expanded={isMenuOpen}
                          title={`More actions for ${book.title}`}
                          onClick={(e) => {
                            e.stopPropagation();
                            setOpenMenuWorkUid((prev) =>
                              prev === book.uid ? null : book.uid,
                            );
                          }}
                          className="flex h-8 w-8 items-center justify-center rounded-full bg-black/60 text-white backdrop-blur-md transition hover:bg-black/85 cursor-pointer"
                        >
                          <MoreHorizontal className="h-4 w-4" />
                        </button>

                        {isMenuOpen && (
                          <div
                            role="menu"
                            aria-label={`Actions for ${book.title}`}
                            className="absolute right-0 top-9 z-30 min-w-[180px] rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-1 text-xs shadow-lg"
                          >
                            <button
                              type="button"
                              role="menuitem"
                              onClick={(e) => {
                                e.stopPropagation();
                                openSeriesModalFor([book.uid]);
                              }}
                              className="flex w-full items-center gap-2 rounded-lg px-3 py-2 text-left font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
                            >
                              <Layers className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                              <span>Add to Series...</span>
                            </button>
                            {isSingle && singleUnit ? (
                              <>
                                {book.webnovelUrl && (
                                  <button
                                    type="button"
                                    role="menuitem"
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      setOpenMenuWorkUid(null);
                                      setSelectedSeriesUid(book.uid);
                                    }}
                                    className="flex w-full items-center gap-2 rounded-lg px-3 py-2 text-left font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
                                  >
                                    <BookOpen className="h-3.5 w-3.5 text-[var(--m3-on-surface-variant)]" />
                                    <span>Details &amp; Chapters</span>
                                  </button>
                                )}
                                <button
                                  type="button"
                                  role="menuitem"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    setOpenMenuWorkUid(null);
                                    setBindTarget({
                                      work: { uid: book.uid, title: book.title },
                                      unit: singleUnit,
                                    });
                                  }}
                                  className="flex w-full items-center gap-2 rounded-lg px-3 py-2 text-left font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
                                >
                                  <Link2 className="h-3.5 w-3.5 text-[var(--m3-on-surface-variant)]" />
                                  <span>Bind media file</span>
                                </button>
                              </>
                            ) : (
                              <button
                                type="button"
                                role="menuitem"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  setOpenMenuWorkUid(null);
                                  setSelectedSeriesUid(book.uid);
                                }}
                                className="flex w-full items-center gap-2 rounded-lg px-3 py-2 text-left font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
                              >
                                <BookOpen className="h-3.5 w-3.5 text-[var(--m3-on-surface-variant)]" />
                                <span>Open Volumes</span>
                              </button>
                            )}
                          </div>
                        )}
                      </div>
                    )}
                  </div>

                  <button
                    type="button"
                    disabled={!selectionMode && Boolean(singleDownload)}
                    onClick={handleCardPrimaryAction}
                    className="min-w-0 space-y-1 px-0.5 pt-2.5 text-left cursor-pointer disabled:cursor-wait"
                  >
                    <h3 className="line-clamp-2 text-sm font-semibold leading-snug text-[var(--m3-on-surface)]">
                      {book.title}
                    </h3>
                    <div className="flex flex-wrap items-center gap-1.5 text-xs">
                      <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 font-medium text-[var(--m3-on-surface-variant)]">
                        {book.subcategory}
                      </span>
                      {singleDownload ? (
                        <span className="inline-flex items-center gap-1 font-medium tabular-nums text-[var(--m3-primary)]">
                          <Loader2 className="h-3 w-3 shrink-0 animate-spin" />
                          <span>{formatDownloadProgress(singleDownload)}</span>
                        </span>
                      ) : singleCloudAvailable && singleUnit ? (
                        <span className="inline-flex items-center gap-1 font-medium tabular-nums text-[var(--m3-primary)]">
                          <CloudDownload className="h-3 w-3 shrink-0" />
                          <span>{formatRemoteSourceLabel(singleUnit)}</span>
                        </span>
                      ) : (
                        <span className="m3-display-num text-[var(--m3-on-surface-variant)]">
                          {progressSummary}
                        </span>
                      )}
                    </div>
                  </button>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {seriesModalBooks.length > 0 && (
        <BookshelfSeriesModal
          services={services}
          selectedBooks={seriesModalBooks}
          allBooks={books}
          onLinked={handleSeriesLinked}
          onClose={() => setSeriesModalWorkUids(null)}
        />
      )}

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
          work={{ ...bindTarget.work, category: "Reading" }}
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
