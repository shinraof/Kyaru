import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  ArrowLeft,
  BookOpen,
  CheckCircle2,
  Download,
  Globe,
  Link2,
  Loader2,
  RefreshCw,
  Search,
  Settings2,
  StopCircle,
  X,
} from "lucide-react";
import type {
  AppServices,
  ImportedMangaResult,
  MokuroCatalogIndex,
  MokuroCatalogSeries,
  MokuroCatalogSeriesDetail,
  MokuroCatalogUrlResolution,
  WorkSummary,
} from "../services/types";

const DEFAULT_CATALOG_BASE_URL = "https://mokuro.moe";
const CATALOG_URL_STORAGE_KEY = "kyaru:mokuro:catalogBaseUrl:v1";
const PAGE_SIZE = 60;

type TitleLangPref = "native" | "romaji" | "english";
type CatalogSort = "title" | "latest" | "catalog";
type VolumeQueueState = "idle" | "queued" | "downloading" | "done" | "error";

interface VolumeDownloadStatus {
  state: VolumeQueueState;
  error?: string;
  result?: ImportedMangaResult;
}

export interface MokuroCatalogPanelProps {
  services: AppServices;
  readingWorks: WorkSummary[];
  onImported: (results: ImportedMangaResult[]) => void;
  onOpenReader?: (workUid: string, unitUid: string) => void;
}

function loadSavedBaseUrl(): string {
  try {
    if (typeof localStorage === "undefined") return DEFAULT_CATALOG_BASE_URL;
    const saved = localStorage.getItem(CATALOG_URL_STORAGE_KEY)?.trim();
    return saved || DEFAULT_CATALOG_BASE_URL;
  } catch {
    return DEFAULT_CATALOG_BASE_URL;
  }
}

function saveBaseUrl(url: string): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(CATALOG_URL_STORAGE_KEY, url.trim() || DEFAULT_CATALOG_BASE_URL);
    }
  } catch {
    // ignore quota errors
  }
}

function displaySeriesTitle(s: MokuroCatalogSeries, lang: TitleLangPref): string {
  if (lang === "english") {
    return s.englishTitle || s.romajiTitle || s.nativeTitle || s.seriesTitle;
  }
  if (lang === "romaji") {
    return s.romajiTitle || s.englishTitle || s.nativeTitle || s.seriesTitle;
  }
  return s.nativeTitle || s.romajiTitle || s.englishTitle || s.seriesTitle;
}

export function MokuroCatalogPanel({
  services,
  readingWorks,
  onImported,
  onOpenReader,
}: MokuroCatalogPanelProps) {
  const [baseUrl, setBaseUrl] = useState<string>(() => loadSavedBaseUrl());
  const [baseUrlDraft, setBaseUrlDraft] = useState<string>(() => loadSavedBaseUrl());
  const [showUrlConfig, setShowUrlConfig] = useState(false);

  // Catalog index state
  const [catalog, setCatalog] = useState<MokuroCatalogIndex | null>(null);
  const [loadingCatalog, setLoadingCatalog] = useState(false);
  const [catalogError, setCatalogError] = useState<string | null>(null);

  // Search & filter state
  const [searchQuery, setSearchQuery] = useState("");
  const [selectedTag, setSelectedTag] = useState<string>("all");
  const [selectedGenres, setSelectedGenres] = useState<Set<string>>(() => new Set());
  const [sortBy, setSortBy] = useState<CatalogSort>("title");
  const [titleLang, setTitleLang] = useState<TitleLangPref>("native");
  const [visibleCount, setVisibleCount] = useState(PAGE_SIZE);

  // Path A URL paste state
  const [pastedUrl, setPastedUrl] = useState("");
  const [resolvingUrl, setResolvingUrl] = useState(false);
  const [urlError, setUrlError] = useState<string | null>(null);
  const [directCbz, setDirectCbz] = useState<
    Extract<MokuroCatalogUrlResolution, { kind: "directCbz" }> | null
  >(null);
  const [directWorkUid, setDirectWorkUid] = useState("");
  const [directWorkTitle, setDirectWorkTitle] = useState("");
  const [directNumberLabel, setDirectNumberLabel] = useState("");
  const [directImporting, setDirectImporting] = useState(false);
  const [directResult, setDirectResult] = useState<ImportedMangaResult | null>(null);

  // Selected series detail & sequential volume download state
  const [selectedSeries, setSelectedSeries] = useState<MokuroCatalogSeriesDetail | null>(null);
  const [selectedSeriesCover, setSelectedSeriesCover] = useState<string | null>(null);
  const [loadingSeries, setLoadingSeries] = useState(false);
  const [seriesError, setSeriesError] = useState<string | null>(null);
  const [targetWorkUid, setTargetWorkUid] = useState<string>("");
  const [checkedVolumes, setCheckedVolumes] = useState<Set<string>>(() => new Set());
  const [volumeStatus, setVolumeStatus] = useState<Record<string, VolumeDownloadStatus>>({});
  const [downloadingBatch, setDownloadingBatch] = useState(false);
  const cancelBatchRef = useRef(false);

  const loadCatalog = useCallback(
    async (targetBaseUrl: string) => {
      setLoadingCatalog(true);
      setCatalogError(null);
      try {
        const idx = await services.fetchMokuroCatalog(targetBaseUrl);
        setCatalog(idx);
        setSelectedGenres(new Set());
        setVisibleCount(PAGE_SIZE);
      } catch (err) {
        setCatalogError(err instanceof Error ? err.message : String(err));
      } finally {
        setLoadingCatalog(false);
      }
    },
    [services],
  );

  useEffect(() => {
    void loadCatalog(baseUrl);
  }, [loadCatalog, baseUrl]);

  const openSeries = useCallback(
    async (seriesTitle: string, targetBaseUrl: string, coverUrl?: string | null) => {
      setLoadingSeries(true);
      setSeriesError(null);
      setDirectCbz(null);
      setDirectResult(null);
      setSelectedSeriesCover(coverUrl ?? null);
      setCheckedVolumes(new Set());
      setVolumeStatus({});
      setTargetWorkUid("");
      try {
        const detail = await services.fetchMokuroSeriesDetail(seriesTitle, targetBaseUrl);
        setSelectedSeries(detail);
        // Auto-select first volume if there is only one volume
        if (detail.volumes.length === 1 && detail.volumes[0]) {
          setCheckedVolumes(new Set([detail.volumes[0].volumeTitle]));
        }
      } catch (err) {
        setSeriesError(err instanceof Error ? err.message : String(err));
      } finally {
        setLoadingSeries(false);
      }
    },
    [services],
  );

  const handleResolvePastedUrl = useCallback(async () => {
    const trimmed = pastedUrl.trim();
    if (!trimmed) return;
    setResolvingUrl(true);
    setUrlError(null);
    setDirectCbz(null);
    setDirectResult(null);
    try {
      const resolved = await services.resolveMokuroCatalogUrl(trimmed, baseUrl);
      if (resolved.kind === "series") {
        const cover = catalog?.series.find(
          (s) => s.seriesTitle.toLowerCase() === resolved.seriesTitle.toLowerCase(),
        )?.coverUrl;
        await openSeries(resolved.seriesTitle, resolved.baseUrl, cover ?? null);
      } else {
        setSelectedSeries(null);
        setDirectCbz(resolved);
        setDirectWorkUid("");
        setDirectWorkTitle(resolved.suggestedWorkTitle);
        setDirectNumberLabel(resolved.suggestedNumberLabel);
      }
    } catch (err) {
      setUrlError(err instanceof Error ? err.message : String(err));
    } finally {
      setResolvingUrl(false);
    }
  }, [pastedUrl, baseUrl, catalog, openSeries, services]);

  const handleSaveBaseUrl = () => {
    const next = baseUrlDraft.trim() || DEFAULT_CATALOG_BASE_URL;
    saveBaseUrl(next);
    setBaseUrl(next);
    setBaseUrlDraft(next);
    setShowUrlConfig(false);
    setSelectedSeries(null);
    setDirectCbz(null);
  };

  const handleResetBaseUrl = () => {
    saveBaseUrl(DEFAULT_CATALOG_BASE_URL);
    setBaseUrl(DEFAULT_CATALOG_BASE_URL);
    setBaseUrlDraft(DEFAULT_CATALOG_BASE_URL);
    setShowUrlConfig(false);
    setSelectedSeries(null);
    setDirectCbz(null);
  };

  const toggleGenre = (genre: string) => {
    setSelectedGenres((prev) => {
      const next = new Set(prev);
      if (next.has(genre)) next.delete(genre);
      else next.add(genre);
      return next;
    });
    setVisibleCount(PAGE_SIZE);
  };

  const filteredSeries = useMemo(() => {
    if (!catalog) return [];
    const q = searchQuery.trim().toLowerCase();
    let list = catalog.series;
    if (q) {
      list = list.filter((s) => {
        if (s.seriesTitle.toLowerCase().includes(q)) return true;
        if (s.nativeTitle?.toLowerCase().includes(q)) return true;
        if (s.romajiTitle?.toLowerCase().includes(q)) return true;
        if (s.englishTitle?.toLowerCase().includes(q)) return true;
        if (s.synonyms.some((syn) => syn.toLowerCase().includes(q))) return true;
        return (s.genres ?? []).some((g) => g.toLowerCase().includes(q));
      });
    }
    if (selectedTag !== "all") {
      list = list.filter((s) => s.tag === selectedTag);
    }
    if (selectedGenres.size > 0) {
      list = list.filter((s) => {
        const gs = new Set(s.genres ?? []);
        for (const req of selectedGenres) {
          if (!gs.has(req)) return false;
        }
        return true;
      });
    }
    if (sortBy === "title") {
      return [...list].sort((a, b) =>
        displaySeriesTitle(a, titleLang).localeCompare(displaySeriesTitle(b, titleLang)),
      );
    }
    if (sortBy === "latest") {
      return [...list].sort((a, b) => (b.updatedAt ?? "").localeCompare(a.updatedAt ?? ""));
    }
    return list;
  }, [catalog, searchQuery, selectedTag, selectedGenres, sortBy, titleLang]);

  const toggleVolume = (volumeTitle: string) => {
    setCheckedVolumes((prev) => {
      const next = new Set(prev);
      if (next.has(volumeTitle)) next.delete(volumeTitle);
      else next.add(volumeTitle);
      return next;
    });
  };

  const handleDownloadSelectedVolumes = async () => {
    if (!selectedSeries) return;
    const toDownload = selectedSeries.volumes.filter((v) => checkedVolumes.has(v.volumeTitle));
    if (toDownload.length === 0) return;

    cancelBatchRef.current = false;
    setDownloadingBatch(true);
    setSeriesError(null);

    setVolumeStatus((prev) => {
      const next = { ...prev };
      for (const vol of toDownload) {
        next[vol.volumeTitle] = { state: "queued" };
      }
      return next;
    });

    const importedResults: ImportedMangaResult[] = [];
    let resolvedWorkUid = targetWorkUid;

    for (const vol of toDownload) {
      if (cancelBatchRef.current) {
        setVolumeStatus((prev) => {
          const next = { ...prev };
          if (next[vol.volumeTitle]?.state === "queued") {
            next[vol.volumeTitle] = { state: "idle" };
          }
          return next;
        });
        continue;
      }

      setVolumeStatus((prev) => ({
        ...prev,
        [vol.volumeTitle]: { state: "downloading" },
      }));

      try {
        const res = await services.importMokuroCatalogVolume({
          baseUrl: selectedSeries.baseUrl,
          seriesTitle: selectedSeries.seriesTitle,
          volumeTitle: vol.volumeTitle,
          cbzUrl: vol.cbzUrl,
          mokuroUrl: vol.mokuroUrl,
          workUid: resolvedWorkUid || null,
          workTitle: resolvedWorkUid ? null : selectedSeries.displayTitle,
          workVariant: resolvedWorkUid ? null : selectedSeries.tag,
          subcategory: "Manga",
          language: "Japanese",
          numberLabel: vol.numberLabel || null,
          unitTitle: vol.volumeTitle,
          anilistId: selectedSeries.anilistId,
          malId: selectedSeries.malId,
        });
        // Keep subsequent volumes in the same series grouped under the first created/matched work
        if (!resolvedWorkUid) {
          resolvedWorkUid = res.work.work.uid;
        }
        importedResults.push(res);
        setVolumeStatus((prev) => ({
          ...prev,
          [vol.volumeTitle]: { state: "done", result: res },
        }));
      } catch (err) {
        setVolumeStatus((prev) => ({
          ...prev,
          [vol.volumeTitle]: {
            state: "error",
            error: err instanceof Error ? err.message : String(err),
          },
        }));
      }
    }

    setDownloadingBatch(false);
    if (importedResults.length > 0) {
      onImported(importedResults);
    }
  };

  const handleDirectCbzImport = async () => {
    if (!directCbz) return;
    setDirectImporting(true);
    setUrlError(null);
    try {
      const res = await services.importMokuroCatalogVolume({
        baseUrl,
        cbzUrl: directCbz.cbzUrl,
        mokuroUrl: directCbz.mokuroUrl,
        workUid: directWorkUid || null,
        workTitle: directWorkUid ? null : directWorkTitle.trim() || directCbz.suggestedWorkTitle,
        subcategory: "Manga",
        language: "Japanese",
        numberLabel: directNumberLabel.trim() || null,
        unitTitle: directCbz.fileName.replace(/\.(cbz|zip)$/i, ""),
      });
      setDirectResult(res);
      onImported([res]);
    } catch (err) {
      setUrlError(err instanceof Error ? err.message : String(err));
    } finally {
      setDirectImporting(false);
    }
  };

  return (
    <div className="space-y-4">
      {/* Top Bar: URL Paste (Path A) + Configurable Catalog Base URL */}
      <div className="space-y-2.5 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] p-3.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--m3-on-surface)]">
            <Link2 className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
            <span>Paste Catalog, Reader, or Direct .cbz URL</span>
          </div>
          <button
            type="button"
            onClick={() => setShowUrlConfig((v) => !v)}
            className="inline-flex items-center gap-1 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1 text-[11px] font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            <Settings2 className="h-3 w-3" />
            Catalog Source: <span className="font-mono text-[var(--m3-on-surface)]">{baseUrl}</span>
          </button>
        </div>

        <div className="flex flex-wrap gap-2">
          <input
            type="url"
            value={pastedUrl}
            onChange={(e) => setPastedUrl(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                void handleResolvePastedUrl();
              }
            }}
            placeholder="https://mokuro.moe/catalog#Series, reader.mokuro.app/#/upload?cbz=..., or https://.../vol01.cbz"
            className="min-w-[240px] flex-1 rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-3 py-1.5 text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
          />
          <button
            type="button"
            disabled={resolvingUrl || !pastedUrl.trim()}
            onClick={() => void handleResolvePastedUrl()}
            className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
          >
            {resolvingUrl ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Globe className="h-3.5 w-3.5" />
            )}
            Open URL
          </button>
        </div>

        {showUrlConfig && (
          <div className="flex flex-wrap items-center gap-2 rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] p-2.5 text-xs">
            <label className="text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
              Catalog Base URL
            </label>
            <input
              type="url"
              value={baseUrlDraft}
              onChange={(e) => setBaseUrlDraft(e.target.value)}
              placeholder={DEFAULT_CATALOG_BASE_URL}
              className="min-w-[200px] flex-1 rounded-lg border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] px-2.5 py-1 font-mono text-xs text-[var(--m3-on-surface)]"
            />
            <button
              type="button"
              onClick={handleSaveBaseUrl}
              className="rounded-full bg-[var(--m3-primary)] px-3 py-1 text-[11px] font-semibold text-[var(--m3-on-primary)] cursor-pointer"
            >
              Save &amp; Reload
            </button>
            <button
              type="button"
              onClick={handleResetBaseUrl}
              className="rounded-full border border-[var(--m3-outline-variant)] px-2.5 py-1 text-[11px] text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              Reset
            </button>
          </div>
        )}

        {urlError && (
          <div className="flex items-start gap-2 rounded-xl border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
            <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>{urlError}</span>
          </div>
        )}
      </div>

      {/* Direct CBZ URL Import Card */}
      {directCbz && (
        <div className="space-y-3 rounded-2xl border border-[var(--m3-primary)]/40 bg-[var(--m3-surface-low)] p-4 text-xs">
          <div className="flex items-center justify-between gap-2">
            <div>
              <div className="font-semibold text-[var(--m3-on-surface)]">
                Direct Volume URL Ready
              </div>
              <div className="mt-0.5 break-all font-mono text-[11px] text-[var(--m3-on-surface-variant)]">
                {directCbz.cbzUrl}
              </div>
              {directCbz.mokuroUrl && (
                <div className="mt-0.5 text-[11px] text-emerald-400">
                  Matching .mokuro sidecar will be fetched automatically if available
                </div>
              )}
            </div>
            <button
              type="button"
              onClick={() => {
                setDirectCbz(null);
                setDirectResult(null);
              }}
              className="rounded-full p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              aria-label="Dismiss direct URL"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <label className="block">
              <span className="mb-1 block text-[11px] text-[var(--m3-on-surface-variant)]">
                Attach to Existing Series
              </span>
              <select
                value={directWorkUid}
                onChange={(e) => setDirectWorkUid(e.target.value)}
                className="w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
              >
                <option value="">Auto-create / match by title</option>
                {readingWorks.map((w) => (
                  <option key={w.uid} value={w.uid}>
                    {w.title}
                    {w.variant ? ` (${w.variant})` : ""}
                  </option>
                ))}
              </select>
            </label>

            <label className="block">
              <span className="mb-1 block text-[11px] text-[var(--m3-on-surface-variant)]">
                Series Title
              </span>
              <input
                type="text"
                disabled={Boolean(directWorkUid)}
                value={directWorkTitle}
                onChange={(e) => setDirectWorkTitle(e.target.value)}
                className="w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)] disabled:opacity-50"
              />
            </label>

            <label className="block">
              <span className="mb-1 block text-[11px] text-[var(--m3-on-surface-variant)]">
                Volume #
              </span>
              <input
                type="text"
                value={directNumberLabel}
                onChange={(e) => setDirectNumberLabel(e.target.value)}
                placeholder="1"
                className="w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
              />
            </label>
          </div>

          <div className="flex flex-wrap items-center justify-end gap-2">
            {directResult && onOpenReader && (
              <button
                type="button"
                onClick={() =>
                  onOpenReader(directResult.work.work.uid, directResult.unit.uid)
                }
                className="inline-flex items-center gap-1.5 rounded-full bg-emerald-600 px-4 py-1.5 text-xs font-semibold text-white hover:bg-emerald-500 cursor-pointer"
              >
                <BookOpen className="h-3.5 w-3.5" />
                Open in Reader
              </button>
            )}
            <button
              type="button"
              disabled={directImporting}
              onClick={() => void handleDirectCbzImport()}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
            >
              {directImporting ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              {directImporting ? "Downloading & Importing..." : "Download & Import"}
            </button>
          </div>
        </div>
      )}

      {/* Selected Series Volume Picker */}
      {loadingSeries ? (
        <div className="flex items-center justify-center gap-2 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] py-12 text-xs text-[var(--m3-on-surface-variant)]">
          <Loader2 className="h-4 w-4 animate-spin text-[var(--m3-primary)]" />
          Loading volumes from catalog...
        </div>
      ) : selectedSeries ? (
        <div className="space-y-3 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] p-4">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="flex items-start gap-3">
              <button
                type="button"
                disabled={downloadingBatch}
                onClick={() => setSelectedSeries(null)}
                className="mt-0.5 inline-flex items-center gap-1 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-3 py-1 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
              >
                <ArrowLeft className="h-3.5 w-3.5" />
                Catalog
              </button>
              {selectedSeriesCover && (
                <img
                  src={selectedSeriesCover}
                  alt={selectedSeries.displayTitle}
                  className="h-16 w-12 rounded-lg object-cover border border-[var(--m3-outline-variant)]"
                />
              )}
              <div>
                <h3 className="text-sm font-bold text-[var(--m3-on-surface)]">
                  {selectedSeries.displayTitle}
                </h3>
                <div className="mt-0.5 flex flex-wrap items-center gap-1.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                  <span>{selectedSeries.volumes.length} volumes</span>
                  {selectedSeries.tag && (
                    <span className="rounded-full bg-[var(--m3-secondary-container)] px-2 py-0.5 text-[10px] font-semibold text-[var(--m3-on-secondary-container)]">
                      {selectedSeries.tag}
                    </span>
                  )}
                  {selectedSeries.anilistId && (
                    <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[10px]">
                      AniList #{selectedSeries.anilistId}
                    </span>
                  )}
                  {selectedSeries.malId && (
                    <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[10px]">
                      MAL #{selectedSeries.malId}
                    </span>
                  )}
                </div>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <select
                aria-label="Target library series"
                disabled={downloadingBatch}
                value={targetWorkUid}
                onChange={(e) => setTargetWorkUid(e.target.value)}
                className="rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
              >
                <option value="">Auto-create / match series</option>
                {readingWorks.map((w) => (
                  <option key={w.uid} value={w.uid}>
                    Attach to: {w.title}
                    {w.variant ? ` (${w.variant})` : ""}
                  </option>
                ))}
              </select>
            </div>
          </div>

          {seriesError && (
            <div className="flex items-start gap-2 rounded-xl border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
              <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span>{seriesError}</span>
            </div>
          )}

          <div className="flex flex-wrap items-center justify-between gap-2 border-y border-[var(--m3-outline-variant)]/50 py-2 text-xs">
            <div className="flex items-center gap-2">
              <button
                type="button"
                disabled={downloadingBatch}
                onClick={() =>
                  setCheckedVolumes(
                    new Set(selectedSeries.volumes.map((v) => v.volumeTitle)),
                  )
                }
                className="rounded-full border border-[var(--m3-outline-variant)] px-2.5 py-1 text-[11px] font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
              >
                Select All ({selectedSeries.volumes.length})
              </button>
              {checkedVolumes.size > 0 && (
                <button
                  type="button"
                  disabled={downloadingBatch}
                  onClick={() => setCheckedVolumes(new Set())}
                  className="rounded-full border border-[var(--m3-outline-variant)] px-2.5 py-1 text-[11px] font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                >
                  Clear
                </button>
              )}
            </div>

            <div className="flex items-center gap-2">
              {downloadingBatch && (
                <button
                  type="button"
                  onClick={() => {
                    cancelBatchRef.current = true;
                  }}
                  className="inline-flex items-center gap-1 rounded-full border border-rose-500/40 bg-rose-500/15 px-3 py-1.5 text-xs font-semibold text-rose-300 hover:bg-rose-500/25 cursor-pointer"
                >
                  <StopCircle className="h-3.5 w-3.5" />
                  Cancel Remaining
                </button>
              )}
              <button
                type="button"
                disabled={downloadingBatch || checkedVolumes.size === 0}
                onClick={() => void handleDownloadSelectedVolumes()}
                className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
              >
                {downloadingBatch ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Download className="h-3.5 w-3.5" />
                )}
                {downloadingBatch
                  ? "Downloading Sequentially..."
                  : `Download & Import (${checkedVolumes.size})`}
              </button>
            </div>
          </div>

          <div className="max-h-72 space-y-1.5 overflow-y-auto pr-1">
            {selectedSeries.volumes.map((vol) => {
              const checked = checkedVolumes.has(vol.volumeTitle);
              const st = volumeStatus[vol.volumeTitle];
              return (
                <div
                  key={vol.volumeTitle}
                  className={`flex items-center justify-between gap-3 rounded-xl border px-3 py-2 text-xs transition ${
                    st?.state === "done"
                      ? "border-emerald-500/40 bg-emerald-500/10"
                      : st?.state === "error"
                        ? "border-rose-500/40 bg-rose-500/10"
                        : checked
                          ? "border-[var(--m3-primary)]/50 bg-[var(--m3-primary-container)]/25"
                          : "border-[var(--m3-outline-variant)]/50 bg-[var(--m3-surface)]"
                  }`}
                >
                  <label className="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5">
                    <input
                      type="checkbox"
                      disabled={downloadingBatch}
                      checked={checked}
                      onChange={() => toggleVolume(vol.volumeTitle)}
                      className="accent-[var(--m3-primary)]"
                    />
                    <div className="min-w-0">
                      <div className="truncate font-medium text-[var(--m3-on-surface)]">
                        {vol.volumeTitle}
                      </div>
                      {st?.error && (
                        <div className="mt-0.5 text-[11px] text-rose-300">
                          {st.error}
                        </div>
                      )}
                    </div>
                  </label>

                  <div className="flex shrink-0 items-center gap-2">
                    {vol.numberLabel && (
                      <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[10px] text-[var(--m3-on-surface-variant)]">
                        Vol. {vol.numberLabel}
                      </span>
                    )}
                    {st?.state === "queued" && (
                      <span className="text-[11px] text-[var(--m3-on-surface-variant)]">
                        Queued
                      </span>
                    )}
                    {st?.state === "downloading" && (
                      <span className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--m3-primary)]">
                        <Loader2 className="h-3 w-3 animate-spin" />
                        Downloading…
                      </span>
                    )}
                    {st?.state === "done" && (
                      <span className="inline-flex items-center gap-1 text-[11px] font-semibold text-emerald-400">
                        <CheckCircle2 className="h-3.5 w-3.5" />
                        Imported
                      </span>
                    )}
                    {st?.state === "done" && st.result && onOpenReader && (
                      <button
                        type="button"
                        onClick={() =>
                          onOpenReader(st.result!.work.work.uid, st.result!.unit.uid)
                        }
                        className="rounded-full bg-[var(--m3-primary)] px-2.5 py-0.5 text-[11px] font-semibold text-[var(--m3-on-primary)] cursor-pointer"
                      >
                        Open
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      ) : (
        /* Path B — In-App Catalog Browser */
        <div className="space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <div className="relative min-w-[200px] flex-1">
              <Search className="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-[var(--m3-on-surface-variant)]" />
              <input
                type="search"
                value={searchQuery}
                onChange={(e) => {
                  setSearchQuery(e.target.value);
                  setVisibleCount(PAGE_SIZE);
                }}
                placeholder="Search Mokuro catalog (Japanese, Romaji, English, or synonyms)..."
                className="w-full rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] py-1.5 pr-3 pl-8 text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
              />
            </div>

            <select
              aria-label="Catalog title language"
              value={titleLang}
              onChange={(e) => setTitleLang(e.target.value as TitleLangPref)}
              className="rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] px-3 py-1.5 text-xs text-[var(--m3-on-surface)]"
            >
              <option value="native">Native Title</option>
              <option value="romaji">Romaji</option>
              <option value="english">English</option>
            </select>

            {catalog && catalog.tags.length > 0 && (
              <select
                aria-label="Edition filter"
                value={selectedTag}
                onChange={(e) => {
                  setSelectedTag(e.target.value);
                  setVisibleCount(PAGE_SIZE);
                }}
                className="rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] px-3 py-1.5 text-xs text-[var(--m3-on-surface)]"
              >
                <option value="all">All Editions</option>
                {catalog.tags.map((t) => (
                  <option key={t} value={t}>
                    {t}
                  </option>
                ))}
              </select>
            )}

            <select
              aria-label="Catalog sort"
              value={sortBy}
              onChange={(e) => setSortBy(e.target.value as CatalogSort)}
              className="rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] px-3 py-1.5 text-xs text-[var(--m3-on-surface)]"
            >
              <option value="title">Sort: Title</option>
              <option value="latest">Sort: Latest Updated</option>
              <option value="catalog">Sort: Catalog Order</option>
            </select>

            <button
              type="button"
              disabled={loadingCatalog}
              onClick={() => void loadCatalog(baseUrl)}
              className="inline-flex items-center gap-1 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] px-3 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
              title="Refresh catalog"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${loadingCatalog ? "animate-spin" : ""}`} />
              Refresh
            </button>
          </div>

          {/* Multi-select Catalog Genre / Tag Pills (matches mokuro.moe/catalog/) */}
          {catalog && catalog.genreCounts && catalog.genreCounts.length > 0 && (
            <div
              role="group"
              aria-label="Catalog genre tags"
              className="flex flex-wrap items-center gap-1.5"
            >
              {catalog.genreCounts.map((gc) => {
                const active = selectedGenres.has(gc.name);
                return (
                  <button
                    key={gc.name}
                    type="button"
                    aria-pressed={active}
                    onClick={() => toggleGenre(gc.name)}
                    className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[11px] font-medium transition cursor-pointer ${
                      active
                        ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                        : "border-[var(--m3-outline-variant)]/70 bg-[var(--m3-surface-low)] text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)]"
                    }`}
                  >
                    <span>{gc.name}</span>
                    <span
                      className={`text-[10px] tabular-nums ${
                        active
                          ? "text-[var(--m3-on-primary-container)]/80"
                          : "text-[var(--m3-on-surface-variant)]"
                      }`}
                    >
                      {gc.count}
                    </span>
                  </button>
                );
              })}
              {selectedGenres.size > 0 && (
                <button
                  type="button"
                  onClick={() => {
                    setSelectedGenres(new Set());
                    setVisibleCount(PAGE_SIZE);
                  }}
                  className="inline-flex items-center gap-1 rounded-full border border-dashed border-[var(--m3-outline-variant)] px-2.5 py-1 text-[11px] font-medium text-[var(--m3-primary)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  <X className="h-3 w-3" />
                  Clear tags
                </button>
              )}
            </div>
          )}

          {catalogError && (
            <div className="flex items-start gap-2 rounded-xl border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
              <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span>{catalogError}</span>
            </div>
          )}

          {loadingCatalog && !catalog ? (
            <div className="flex items-center justify-center gap-2 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] py-12 text-xs text-[var(--m3-on-surface-variant)]">
              <Loader2 className="h-4 w-4 animate-spin text-[var(--m3-primary)]" />
              Fetching catalog index from {baseUrl}...
            </div>
          ) : (
            <>
              <div className="flex items-center justify-between text-[11px] text-[var(--m3-on-surface-variant)]">
                <span>
                  Showing {Math.min(visibleCount, filteredSeries.length)} of{" "}
                  {filteredSeries.length} series
                  {catalog ? ` (${catalog.totalSeries} total)` : ""}
                </span>
                <span>Downloads run sequentially and save offline to Kyaru</span>
              </div>

              {filteredSeries.length === 0 ? (
                <div className="rounded-2xl border border-dashed border-[var(--m3-outline-variant)] py-10 text-center text-xs text-[var(--m3-on-surface-variant)]">
                  No catalog series matched your search.
                </div>
              ) : (
                <div className="grid max-h-80 grid-cols-1 gap-2 overflow-y-auto pr-1 sm:grid-cols-2">
                  {filteredSeries.slice(0, visibleCount).map((entry) => {
                    const heading = displaySeriesTitle(entry, titleLang);
                    const sub =
                      titleLang === "native"
                        ? entry.englishTitle || entry.romajiTitle
                        : entry.nativeTitle;
                    return (
                      <button
                        key={entry.seriesTitle}
                        type="button"
                        onClick={() =>
                          void openSeries(
                            entry.seriesTitle,
                            catalog?.baseUrl ?? baseUrl,
                            entry.coverUrl,
                          )
                        }
                        className="flex items-center gap-3 rounded-2xl border border-[var(--m3-outline-variant)]/60 bg-[var(--m3-surface-low)] p-2.5 text-left transition hover:border-[var(--m3-primary)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                      >
                        {entry.coverUrl ? (
                          <img
                            src={entry.coverUrl}
                            alt={heading}
                            loading="lazy"
                            className="h-14 w-10 shrink-0 rounded-lg object-cover bg-[var(--m3-surface-high)]"
                          />
                        ) : (
                          <div className="flex h-14 w-10 shrink-0 items-center justify-center rounded-lg bg-[var(--m3-surface-high)] text-xs font-bold text-[var(--m3-on-surface-variant)]">
                            漫
                          </div>
                        )}
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-xs font-semibold text-[var(--m3-on-surface)]">
                            {heading}
                          </div>
                          {sub && sub !== heading && (
                            <div className="mt-0.5 truncate text-[11px] text-[var(--m3-on-surface-variant)]">
                              {sub}
                            </div>
                          )}
                          <div className="mt-1 flex flex-wrap items-center gap-1">
                            {entry.tag && (
                              <span className="rounded-full bg-[var(--m3-secondary-container)] px-2 py-0.5 text-[10px] font-medium text-[var(--m3-on-secondary-container)]">
                                {entry.tag}
                              </span>
                            )}
                            {entry.anilistId && (
                              <span className="rounded-full bg-[var(--m3-surface)] px-1.5 py-0.5 text-[10px] text-[var(--m3-on-surface-variant)]">
                                AniList
                              </span>
                            )}
                          </div>
                        </div>
                      </button>
                    );
                  })}
                </div>
              )}

              {visibleCount < filteredSeries.length && (
                <div className="flex justify-center pt-1">
                  <button
                    type="button"
                    onClick={() => setVisibleCount((n) => n + PAGE_SIZE)}
                    className="rounded-full border border-[var(--m3-outline-variant)] px-4 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                  >
                    Show more ({filteredSeries.length - visibleCount} remaining)
                  </button>
                </div>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}
