import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeft,
  Download,
  Film,
  FolderSync,
  Loader2,
  Play,
  Plus,
  RefreshCw,
  Search,
  Server,
  Subtitles,
  Tv,
  Youtube,
} from "lucide-react";
import { CoverImage } from "../library/CoverImage";
import { formatTimestampSeconds } from "../reader/progress";
import type {
  AppServices,
  ImportMediaServerSeriesResult,
  ImportScannedVideoShowsResult,
  ImportTorrentResult,
  SyncTransferProgress,
  TorrentJobSnapshot,
  WatchShelfUnit,
  WatchShelfWork,
  YoutubeImportResult,
} from "../services/types";
import { JimakuSearchModal } from "./JimakuSearchModal";
import { VideoImportModal } from "./VideoImportModal";
import { TorrentDownloadsDrawer } from "./TorrentDownloadsDrawer";

type WatchStorageFilter = "all" | "on_device";

function formatFileSize(bytes: number | null | undefined): string | null {
  if (typeof bytes !== "number" || !Number.isFinite(bytes) || bytes <= 0) {
    return null;
  }
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  if (bytes < 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function formatConnectDownloadProgress(progress: SyncTransferProgress): string {
  if (progress.totalBytes > 0 && progress.bytesTransferred > 0) {
    const pct = Math.min(
      100,
      Math.round((progress.bytesTransferred / progress.totalBytes) * 100),
    );
    return `Downloading · ${pct}%`;
  }
  return "Downloading…";
}

export interface WatchViewProps {
  services: AppServices;
  refreshNonce?: number;
  onTitleChange?: (label: string) => void;
  onOpenPlayer: (workUid: string, unitUid: string) => void;
  onShelfMutated?: () => void;
  onOpenMediaServerSettings?: () => void;
}

export function WatchView({
  services,
  refreshNonce = 0,
  onTitleChange,
  onOpenPlayer,
  onShelfMutated,
  onOpenMediaServerSettings,
}: WatchViewProps) {
  const [shows, setShows] = useState<WatchShelfWork[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [storageFilter, setStorageFilter] = useState<WatchStorageFilter>("all");
  const [selectedWorkUid, setSelectedWorkUid] = useState<string | null>(null);
  const [showImportModal, setShowImportModal] = useState(false);
  const [relinking, setRelinking] = useState(false);
  const [refreshingServer, setRefreshingServer] = useState(false);
  const [attachingUnitUid, setAttachingUnitUid] = useState<string | null>(null);
  const [connectDownloads, setConnectDownloads] = useState<
    Record<string, SyncTransferProgress>
  >({});
  const [jimakuTarget, setJimakuTarget] = useState<{
    workTitle: string;
    unitUid: string;
    unitLabel: string;
  } | null>(null);
  const [torrentJobs, setTorrentJobs] = useState<TorrentJobSnapshot[]>([]);
  const [showDownloads, setShowDownloads] = useState(false);
  const subInputRef = useRef<HTMLInputElement | null>(null);
  const pendingSubUnitRef = useRef<string | null>(null);
  const mountedRef = useRef(true);
  const activeConnectDownloadsRef = useRef<Set<string>>(new Set());
  const connectDownloadUnsubsRef = useRef<Set<() => void>>(new Set());

  useEffect(() => {
    mountedRef.current = true;
    const unsubs = connectDownloadUnsubsRef.current;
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

  const loadShelf = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const items = await services.listWatchShelf();
      setShows(items);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [services]);

  useEffect(() => {
    void loadShelf();
  }, [loadShelf, refreshNonce]);

  const completedTorrentFilesRef = useRef<number | null>(null);

  const torrentsSupported = services.torrentsSupported;

  useEffect(() => {
    if (!torrentsSupported) return;
    let active = true;
    let unsubscribe: (() => void) | null = null;
    const countCompleted = (jobs: TorrentJobSnapshot[]) =>
      jobs.reduce(
        (sum, j) => sum + j.files.filter((f) => f.complete).length,
        0,
      );
    void services
      .listTorrents()
      .then((jobs) => {
        if (!active) return;
        completedTorrentFilesRef.current = countCompleted(jobs);
        setTorrentJobs(jobs);
      })
      .catch(() => {});
    void services
      .subscribeTorrents((jobs) => {
        if (!active) return;
        const done = countCompleted(jobs);
        const prev = completedTorrentFilesRef.current;
        completedTorrentFilesRef.current = done;
        setTorrentJobs(jobs);
        if (prev !== null && done > prev) {
          void loadShelf();
        }
      })
      .then((unsub) => {
        if (active) unsubscribe = unsub;
        else unsub();
      });
    return () => {
      active = false;
      unsubscribe?.();
    };
  }, [services, loadShelf, torrentsSupported]);

  /** Per-unit download progress (0..1) for videos still downloading. */
  const unitDownloadProgress = useMemo(() => {
    const map = new Map<string, number>();
    for (const job of torrentJobs) {
      for (const f of job.files) {
        if (f.kind !== "video" || !f.unitUid || f.complete) continue;
        map.set(f.unitUid, f.size > 0 ? f.downloaded / f.size : 0);
      }
    }
    return map;
  }, [torrentJobs]);

  const activeDownloadCount = useMemo(
    () =>
      torrentJobs.filter(
        (j) => j.state === "downloading" || j.state === "initializing",
      ).length,
    [torrentJobs],
  );

  const selectedShow = useMemo(
    () => shows.find((s) => s.uid === selectedWorkUid) ?? null,
    [shows, selectedWorkUid],
  );

  useEffect(() => {
    if (selectedShow) {
      onTitleChange?.(selectedShow.title);
    } else {
      onTitleChange?.("Watch");
    }
  }, [selectedShow, onTitleChange]);

  const hasConnectHostEpisodes = useMemo(
    () => shows.some((s) => s.units.some((u) => Boolean(u.isConnectHostStream))),
    [shows],
  );

  const filteredShows = useMemo(() => {
    const q = search.trim().toLowerCase();
    return shows.filter((s) => {
      if (
        storageFilter === "on_device" &&
        !s.units.some((u) => !u.isConnectHostStream)
      ) {
        return false;
      }
      if (!q) return true;
      return (
        s.title.toLowerCase().includes(q) ||
        s.subcategory.toLowerCase().includes(q)
      );
    });
  }, [shows, search, storageFilter]);

  const continueWatching = useMemo(() => {
    const items: Array<{ show: WatchShelfWork; unit: WatchShelfUnit }> = [];
    for (const show of shows) {
      for (const unit of show.units) {
        if (storageFilter === "on_device" && unit.isConnectHostStream) {
          continue;
        }
        if (unit.positionSeconds > 0 || unit.lastOpenedAt) {
          items.push({ show, unit });
        }
      }
    }
    return items
      .sort(
        (a, b) =>
          (b.unit.lastOpenedAt ?? 0) - (a.unit.lastOpenedAt ?? 0) ||
          b.unit.positionSeconds - a.unit.positionSeconds,
      )
      .slice(0, 6);
  }, [shows, storageFilter]);

  const handleDownloadConnectVideo = useCallback(
    async (unit: WatchShelfUnit) => {
      if (activeConnectDownloadsRef.current.has(unit.uid)) return;
      activeConnectDownloadsRef.current.add(unit.uid);
      setError(null);
      setConnectDownloads((prev) => ({
        ...prev,
        [unit.uid]: {
          unitUid: unit.uid,
          sha256: "",
          bytesTransferred: 0,
          totalBytes: unit.remoteFileSizeBytes ?? 0,
        },
      }));

      let unsubscribe: (() => void) | null = null;
      try {
        if (typeof services.subscribeMediaDownloadProgress === "function") {
          unsubscribe = await services.subscribeMediaDownloadProgress((prog) => {
            if (!mountedRef.current) return;
            if (prog.unitUid === unit.uid) {
              setConnectDownloads((prev) => ({
                ...prev,
                [unit.uid]: prog,
              }));
            }
          });
          if (unsubscribe) {
            connectDownloadUnsubsRef.current.add(unsubscribe);
          }
        }
        const res = await services.downloadConnectVideo(unit.uid);
        if (!mountedRef.current) return;
        const sizeLabel = formatFileSize(res.bytesDownloaded);
        setToast(
          `Downloaded "${unit.title}" to device${sizeLabel ? ` (${sizeLabel})` : ""}.`,
        );
        onShelfMutated?.();
        await loadShelf();
      } catch (err) {
        if (mountedRef.current) {
          setError(err instanceof Error ? err.message : String(err));
        }
      } finally {
        if (unsubscribe) {
          unsubscribe();
          connectDownloadUnsubsRef.current.delete(unsubscribe);
        }
        activeConnectDownloadsRef.current.delete(unit.uid);
        if (mountedRef.current) {
          setConnectDownloads((prev) => {
            if (!(unit.uid in prev)) return prev;
            const next = { ...prev };
            delete next[unit.uid];
            return next;
          });
        }
      }
    },
    [services, loadShelf, onShelfMutated],
  );

  const handleImported = (
    result: YoutubeImportResult,
    openImmediately: boolean,
  ) => {
    setShowImportModal(false);
    setToast(
      `Imported "${result.title}" (${result.subtitleCount} subtitle cue${result.subtitleCount === 1 ? "" : "s"}).`,
    );
    onShelfMutated?.();
    void loadShelf();
    if (openImmediately) {
      onOpenPlayer(result.workUid, result.unitUid);
    }
  };

  const handleTorrentImported = (result: ImportTorrentResult) => {
    setShowImportModal(false);
    setToast(
      `Added ${result.unitUids.length} episode${result.unitUids.length === 1 ? "" : "s"} to Downloads.`,
    );
    onShelfMutated?.();
    void loadShelf();
    if (result.mode === "stream" && result.firstUnitUid) {
      onOpenPlayer(result.workUid, result.firstUnitUid);
    }
  };

  const handleMediaServerImported = (result: ImportMediaServerSeriesResult) => {
    setShowImportModal(false);
    const totalTouched = result.importedCount + result.updatedCount;
    setToast(
      `Imported "${result.title}" (${result.importedCount} new${result.updatedCount > 0 ? `, ${result.updatedCount} updated` : ""}${totalTouched === 0 ? "0 changes" : ""}).`,
    );
    setSelectedWorkUid(result.workUid);
    onShelfMutated?.();
    void loadShelf();
  };

  const handleLocalFolderImported = (result: ImportScannedVideoShowsResult) => {
    setShowImportModal(false);
    const showCount = result.shows.length;
    const totalEpisodes =
      result.totalImportedEpisodes + result.totalUpdatedEpisodes;
    const subPart =
      result.totalPairedSubtitles > 0
        ? `, ${result.totalPairedSubtitles} subtitle${result.totalPairedSubtitles === 1 ? "" : "s"} paired`
        : "";
    if (showCount === 1) {
      const only = result.shows[0];
      setToast(
        `Imported "${only.title}" (${only.importedEpisodes} new${only.updatedEpisodes > 0 ? `, ${only.updatedEpisodes} updated` : ""}${subPart}).`,
      );
      if (selectedWorkUid !== only.workUid) {
        setSelectedWorkUid(null);
      }
    } else {
      setToast(
        `Imported ${showCount} shows (${totalEpisodes} episode${totalEpisodes === 1 ? "" : "s"}${subPart}).`,
      );
      setSelectedWorkUid(null);
    }
    onShelfMutated?.();
    void loadShelf();
  };

  const handleRefreshMediaServerWork = async (workUid: string) => {
    setRefreshingServer(true);
    setError(null);
    try {
      const report = await services.refreshMediaServerWork(workUid);
      setToast(
        report.addedCount > 0
          ? `Added ${report.addedCount} new episode${report.addedCount === 1 ? "" : "s"} (${report.totalEpisodes} total).`
          : `Up to date (${report.totalEpisodes} episode${report.totalEpisodes === 1 ? "" : "s"}).`,
      );
      onShelfMutated?.();
      void loadShelf();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRefreshingServer(false);
    }
  };

  const handleRelinkShowFolder = async (workUid: string) => {
    setError(null);
    let folder: string | null = null;
    try {
      folder = await services.pickLocalFolder("Select Video Folder to Relink");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      return;
    }
    if (!folder?.trim()) return;
    setRelinking(true);
    try {
      const report = await services.relinkWorkMediaFolder(
        workUid,
        folder.trim(),
      );
      setToast(
        `Relinked ${report.matchedCount} episode${report.matchedCount === 1 ? "" : "s"} (${report.skippedCount} skipped).`,
      );
      onShelfMutated?.();
      void loadShelf();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRelinking(false);
    }
  };

  const handleSubtitleFileSelected = async (
    file: File | null,
    unitUid: string | null,
  ) => {
    if (!file || !unitUid) return;
    setAttachingUnitUid(unitUid);
    setError(null);
    try {
      const buf = new Uint8Array(await file.arrayBuffer());
      const track = await services.attachUnitSubtitleBytes(
        unitUid,
        file.name,
        Array.from(buf),
      );
      setToast(
        `Paired "${track.fileName ?? file.name}" (${track.cues.length} cues).`,
      );
      onShelfMutated?.();
      void loadShelf();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setAttachingUnitUid(null);
      pendingSubUnitRef.current = null;
    }
  };

  return (
    <div className="mx-auto w-full max-w-7xl space-y-5 px-5 py-6 sm:px-8">
      {/* Hidden subtitle file picker for per-episode Attach Subtitles */}
      <input
        ref={subInputRef}
        type="file"
        accept=".srt,.vtt,.ass,.ssa"
        className="hidden"
        onChange={(e) => {
          const f = e.target.files?.[0] ?? null;
          e.target.value = "";
          void handleSubtitleFileSelected(f, pendingSubUnitRef.current);
        }}
      />

      {/* Unified Header */}
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-2.5">
          {selectedShow && (
            <button
              type="button"
              onClick={() => setSelectedWorkUid(null)}
              className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <ArrowLeft className="h-3.5 w-3.5" />
              All Shows
            </button>
          )}
          <div className="min-w-0">
            <h1 className="truncate text-2xl font-bold tracking-tight text-[var(--m3-on-surface)]">
              {selectedShow ? selectedShow.title : "Watch"}
            </h1>
            {selectedShow && (
              <p className="text-xs text-[var(--m3-on-surface-variant)]">
                {selectedShow.subcategory || "Anime"}
                {selectedShow.mediaServerKind
                  ? ` · ${selectedShow.mediaServerKind === "jellyfin" ? "Jellyfin" : "Plex"}`
                  : ""}
                {" · "}
                {selectedShow.episodeCount} episode
                {selectedShow.episodeCount === 1 ? "" : "s"}
              </p>
            )}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {services.torrentsSupported && (
            <button
              type="button"
              onClick={() => setShowDownloads(true)}
              className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <Download className="h-3.5 w-3.5" />
              <span>Downloads</span>
              {activeDownloadCount > 0 && (
                <span className="rounded-full bg-[var(--m3-primary)] px-1.5 text-[10px] font-bold text-[var(--m3-on-primary)]">
                  {activeDownloadCount}
                </span>
              )}
            </button>
          )}

          {selectedShow?.mediaServerUid && (
            <button
              type="button"
              disabled={refreshingServer}
              onClick={() => void handleRefreshMediaServerWork(selectedShow.uid)}
              className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
            >
              {refreshingServer ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <RefreshCw className="h-3.5 w-3.5" />
              )}
              <span>Refresh Episodes</span>
            </button>
          )}

          {selectedShow && !selectedShow.mediaServerUid && (
            <button
              type="button"
              disabled={relinking}
              onClick={() => void handleRelinkShowFolder(selectedShow.uid)}
              className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
            >
              {relinking ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <FolderSync className="h-3.5 w-3.5" />
              )}
              <span>Relink Folder</span>
            </button>
          )}

          <button
            type="button"
            onClick={() => setShowImportModal(true)}
            className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] shadow-sm transition hover:opacity-90 cursor-pointer"
          >
            <Plus className="h-3.5 w-3.5" />
            <span>Import Video</span>
          </button>
        </div>
      </header>

      {/* Unified Search & Storage Filter Row */}
      {!selectedShow && (
        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <div className="relative flex min-w-[200px] max-w-md flex-1 items-center">
            <Search className="pointer-events-none absolute left-3.5 h-3.5 w-3.5 text-[var(--m3-on-surface-variant)]" />
            <input
              type="search"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="Filter shows..."
              className="h-9 w-full rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] pl-9 pr-14 text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
            />
            <span className="m3-display-num absolute right-2 rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[11px] font-medium tabular-nums text-[var(--m3-on-surface-variant)]">
              {filteredShows.length}
            </span>
          </div>

          {hasConnectHostEpisodes && (
            <div
              role="group"
              aria-label="Watch storage filter"
              className="inline-flex h-9 items-center gap-0.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-1 text-xs"
            >
              {(
                [
                  ["all", "All"],
                  ["on_device", "On Device"],
                ] as Array<[WatchStorageFilter, string]>
              ).map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  aria-pressed={storageFilter === id}
                  onClick={() => setStorageFilter(id)}
                  className={`h-7 rounded-full px-3 font-medium transition cursor-pointer ${
                    storageFilter === id
                      ? "bg-[var(--m3-primary)] text-[var(--m3-on-primary)]"
                      : "text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
          )}
        </div>
      )}

      {error && (
        <div className="rounded-2xl border border-rose-500/40 bg-rose-500/10 px-4 py-3 text-xs text-rose-300">
          {error}
        </div>
      )}

      {toast && (
        <div className="flex items-center justify-between rounded-2xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-2.5 text-xs text-emerald-300">
          <span>{toast}</span>
          <button
            type="button"
            onClick={() => setToast(null)}
            className="text-[11px] underline cursor-pointer"
          >
            Dismiss
          </button>
        </div>
      )}

      {loading ? (
        <div className="flex items-center justify-center gap-2 py-16 text-xs text-[var(--m3-on-surface-variant)]">
          <Loader2 className="h-4 w-4 animate-spin" />
          Loading Watch shelf...
        </div>
      ) : selectedShow ? (
        /* Series -> Episodes Drilldown */
        <section className="space-y-2.5">
          {selectedShow.units.some((u) => Boolean(u.isConnectHostStream)) && (
            <div className="flex items-center justify-end">
              <div
                role="group"
                aria-label="Episode storage filter"
                className="inline-flex h-8 items-center gap-0.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-1 text-xs"
              >
                {(
                  [
                    ["all", "All"],
                    ["on_device", "On Device"],
                  ] as Array<[WatchStorageFilter, string]>
                ).map(([id, label]) => (
                  <button
                    key={id}
                    type="button"
                    aria-pressed={storageFilter === id}
                    onClick={() => setStorageFilter(id)}
                    className={`h-6 rounded-full px-3 font-medium transition cursor-pointer ${
                      storageFilter === id
                        ? "bg-[var(--m3-primary)] text-[var(--m3-on-primary)]"
                        : "text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>
          )}

          {selectedShow.units
            .filter(
              (unit) =>
                storageFilter === "all" || !unit.isConnectHostStream,
            )
            .map((unit) => {
            const pct =
              unit.durationSeconds > 0
                ? Math.min(
                    100,
                    Math.round((unit.positionSeconds / unit.durationSeconds) * 100),
                  )
                : Math.round(unit.percentComplete);
            const connectDl = connectDownloads[unit.uid] ?? null;
            const hostSizeLabel = formatFileSize(unit.remoteFileSizeBytes);
            const hostName =
              unit.connectHostName || selectedShow.connectHostName || "Host";
            return (
              <div
                key={unit.uid}
                className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-4 transition hover:bg-[var(--m3-surface-high)]/60"
              >
                <div className="min-w-0 flex-1 space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="rounded-full bg-[var(--m3-surface-high)] px-2.5 py-0.5 text-[11px] font-semibold text-[var(--m3-on-surface)]">
                      {unit.numberLabel || "Ep."}
                    </span>
                    <span className="truncate text-sm font-semibold text-[var(--m3-on-surface)]">
                      {unit.title}
                    </span>
                    {unit.isYoutubeStream && (
                      <span className="inline-flex items-center gap-1 rounded-full bg-rose-500/15 px-2 py-0.5 text-[10px] font-semibold text-rose-300">
                        <Youtube className="h-3 w-3" />
                        YouTube Stream
                      </span>
                    )}
                    {unit.isMediaServerStream && (
                      <span className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--m3-primary)]">
                        <Server className="h-3 w-3" />
                        {selectedShow.mediaServerKind === "plex"
                          ? "Plex"
                          : "Jellyfin"}
                      </span>
                    )}
                    {unit.isConnectHostStream && (
                      <span className="text-[11px] font-medium tabular-nums text-[var(--m3-primary)]">
                        Host · {hostName}
                        {hostSizeLabel ? ` · ${hostSizeLabel}` : ""}
                      </span>
                    )}
                    {unitDownloadProgress.has(unit.uid) && (
                      <span className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-primary-container)] px-2 py-0.5 text-[10px] font-semibold tabular-nums text-[var(--m3-on-primary-container)]">
                        <Download className="h-3 w-3" />
                        {Math.floor((unitDownloadProgress.get(unit.uid) ?? 0) * 100)}%
                      </span>
                    )}
                    {unit.hasSubtitles ? (
                      <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-semibold text-emerald-300">
                        <Subtitles className="h-3 w-3" />
                        {unit.subtitleFileName || "Subtitles paired"}
                      </span>
                    ) : (
                      <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[10px] text-[var(--m3-on-surface-variant)]">
                        {unit.isMediaServerStream
                          ? "Auto-fetches JA subs on open"
                          : unit.isConnectHostStream
                            ? "Host subtitles streamed on open"
                            : "No subtitles paired"}
                      </span>
                    )}
                  </div>
                  <div className="flex items-center gap-3 text-[11px] font-mono tabular-nums text-[var(--m3-on-surface-variant)]">
                    <span>
                      {unit.positionSeconds > 0
                        ? `Resume at ${formatTimestampSeconds(unit.positionSeconds)} (${pct}%)`
                        : "Not started"}
                    </span>
                    {unit.durationSeconds > 0 && (
                      <span>· {formatTimestampSeconds(unit.durationSeconds)}</span>
                    )}
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  {unit.isConnectHostStream && (
                    <button
                      type="button"
                      disabled={Boolean(connectDl)}
                      onClick={() => void handleDownloadConnectVideo(unit)}
                      className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5 text-xs font-medium tabular-nums text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-60 cursor-pointer"
                    >
                      {connectDl ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Download className="h-3.5 w-3.5" />
                      )}
                      <span>
                        {connectDl
                          ? formatConnectDownloadProgress(connectDl)
                          : "Download to Device"}
                      </span>
                    </button>
                  )}

                  <button
                    type="button"
                    onClick={() =>
                      setJimakuTarget({
                        workTitle: selectedShow.title,
                        unitUid: unit.uid,
                        unitLabel: unit.numberLabel || unit.title,
                      })
                    }
                    className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                  >
                    <Search className="h-3.5 w-3.5" />
                    Jimaku
                  </button>

                  <button
                    type="button"
                    disabled={attachingUnitUid === unit.uid}
                    onClick={() => {
                      pendingSubUnitRef.current = unit.uid;
                      subInputRef.current?.click();
                    }}
                    className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                  >
                    {attachingUnitUid === unit.uid ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Subtitles className="h-3.5 w-3.5" />
                    )}
                    {unit.hasSubtitles ? "Replace Subtitles" : "Attach Subtitles"}
                  </button>

                  <button
                    type="button"
                    onClick={() => onOpenPlayer(selectedShow.uid, unit.uid)}
                    className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] cursor-pointer"
                  >
                    <Play className="h-3.5 w-3.5" />
                    {unit.positionSeconds > 0 ? "Resume" : "Watch"}
                  </button>
                </div>
              </div>
            );
          })}
        </section>
      ) : shows.length === 0 ? (
        /* Empty Watch Shelf */
        <div className="flex flex-col items-center justify-center rounded-3xl border border-dashed border-[var(--border-subtle)] bg-[var(--m3-surface-low)]/60 px-6 py-16 text-center">
          <Tv className="mb-3 h-10 w-10 text-[var(--m3-primary)] opacity-80" />
          <h2 className="text-base font-bold text-[var(--m3-on-surface)]">
            No videos bound yet
          </h2>
          <p className="mt-1 max-w-md text-xs text-[var(--m3-on-surface-variant)]">
            Import from Jellyfin or Plex, a YouTube URL, a torrent, or local
            episode videos to start watching with interactive subtitles.
          </p>
          <button
            type="button"
            onClick={() => setShowImportModal(true)}
            className="mt-5 inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] shadow-sm transition hover:opacity-90 cursor-pointer"
          >
            <Plus className="h-3.5 w-3.5" />
            <span>Import Video</span>
          </button>
        </div>
      ) : (
        <div className="space-y-7">
          {/* Continue Watching Strip */}
          {continueWatching.length > 0 && (
            <section className="space-y-3">
              <h2 className="text-xs font-semibold uppercase tracking-wider text-[var(--m3-on-surface-variant)]">
                Continue Watching
              </h2>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
                {continueWatching.map(({ show, unit }) => {
                  const pct =
                    unit.durationSeconds > 0
                      ? Math.min(
                          100,
                          Math.round(
                            (unit.positionSeconds / unit.durationSeconds) * 100,
                          ),
                        )
                      : Math.round(unit.percentComplete);
                  return (
                    <button
                      key={unit.uid}
                      type="button"
                      onClick={() => onOpenPlayer(show.uid, unit.uid)}
                      className="flex flex-col gap-2 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-3.5 text-left transition hover:border-[var(--m3-primary)] hover:bg-[var(--m3-surface-high)]/60 cursor-pointer"
                    >
                      <div className="flex items-center justify-between gap-2 text-[11px]">
                        <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 font-semibold text-[var(--m3-on-surface)]">
                          {unit.numberLabel || "Ep."}
                        </span>
                        <span className="font-mono tabular-nums text-[var(--m3-on-surface-variant)]">
                          {formatTimestampSeconds(unit.positionSeconds)}
                          {unit.durationSeconds > 0
                            ? ` / ${formatTimestampSeconds(unit.durationSeconds)}`
                            : ""}
                        </span>
                      </div>
                      <div className="truncate text-sm font-semibold text-[var(--m3-on-surface)]">
                        {show.title}
                      </div>
                      <div className="flex items-center justify-between gap-2 text-xs text-[var(--m3-on-surface-variant)]">
                        <span className="truncate">{unit.title}</span>
                        {unit.isConnectHostStream && (
                          <span className="shrink-0 text-[11px] font-medium text-[var(--m3-primary)]">
                            Host · {unit.connectHostName || show.connectHostName || "Host"}
                          </span>
                        )}
                      </div>
                      <div className="h-1.5 overflow-hidden rounded-full bg-[var(--m3-surface-highest)]">
                        <div
                          className="h-full bg-[var(--m3-primary)]"
                          style={{ width: `${pct}%` }}
                        />
                      </div>
                    </button>
                  );
                })}
              </div>
            </section>
          )}

          {/* Bound Shows Grid */}
          <section className="space-y-3">
            <h2 className="text-xs font-semibold uppercase tracking-wider text-[var(--m3-on-surface-variant)]">
              Shows
            </h2>
            <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-4">
              {filteredShows.map((show) => {
                const showHostName =
                  show.connectHostName ||
                  show.units.find((u) => u.isConnectHostStream)?.connectHostName ||
                  (show.units.some((u) => u.isConnectHostStream) ? "Host" : null);
                return (
                <button
                  key={show.uid}
                  type="button"
                  onClick={() => setSelectedWorkUid(show.uid)}
                  className="group flex flex-col overflow-hidden rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] text-left transition hover:border-[var(--m3-primary)] hover:shadow-md cursor-pointer"
                >
                  <div className="relative aspect-[16/10] w-full overflow-hidden bg-[var(--m3-surface-high)]">
                    {show.coverBlobSha256 ? (
                      <CoverImage
                        services={services}
                        sha256={show.coverBlobSha256}
                        title={show.title}
                        className="h-full w-full object-cover transition duration-300 group-hover:scale-105"
                      />
                    ) : (
                      <div className="flex h-full w-full items-center justify-center text-[var(--m3-on-surface-variant)]/40">
                        <Film className="h-10 w-10" />
                      </div>
                    )}
                    <span className="absolute top-2 left-2 rounded-full bg-black/65 px-2.5 py-0.5 text-[10px] font-semibold text-white backdrop-blur-sm">
                      {show.subcategory || "Anime"}
                    </span>
                    <span className="absolute right-2 bottom-2 rounded-full bg-black/65 px-2 py-0.5 text-[10px] font-medium tabular-nums text-white backdrop-blur-sm">
                      {show.episodeCount} ep{show.episodeCount === 1 ? "" : "s"}
                    </span>
                  </div>
                  <div className="space-y-1 p-3">
                    <div className="truncate text-sm font-semibold text-[var(--m3-on-surface)]">
                      {show.title}
                    </div>
                    <div className="text-[11px] tabular-nums text-[var(--m3-on-surface-variant)]">
                      {showHostName ? (
                        <span className="font-medium text-[var(--m3-primary)]">
                          Host · {showHostName} ·{" "}
                        </span>
                      ) : show.mediaServerKind ? (
                        `${show.mediaServerKind === "jellyfin" ? "Jellyfin" : "Plex"} · `
                      ) : (
                        ""
                      )}
                      {show.subtitledCount}/{show.episodeCount} subtitles paired
                    </div>
                  </div>
                </button>
                );
              })}
            </div>
          </section>
        </div>
      )}

      {showImportModal && (
        <VideoImportModal
          services={services}
          existingShows={shows}
          defaultWorkUid={selectedWorkUid}
          onClose={() => setShowImportModal(false)}
          onImported={handleImported}
          onLocalFolderImported={handleLocalFolderImported}
          onTorrentImported={handleTorrentImported}
          onMediaServerImported={handleMediaServerImported}
          onOpenMediaServerSettings={onOpenMediaServerSettings}
        />
      )}

      {showDownloads && (
        <TorrentDownloadsDrawer
          services={services}
          jobs={torrentJobs}
          onClose={() => setShowDownloads(false)}
          onError={(msg) => setError(msg)}
          onRemoved={() => {
            onShelfMutated?.();
            void loadShelf();
          }}
        />
      )}

      {jimakuTarget && (
        <JimakuSearchModal
          services={services}
          unitUid={jimakuTarget.unitUid}
          workTitle={jimakuTarget.workTitle}
          unitLabel={jimakuTarget.unitLabel}
          onAttached={(track) => {
            setToast(
              `Attached "${track.fileName ?? "subtitles"}" (${track.cues.length} cues) from Jimaku.`,
            );
            onShelfMutated?.();
            void loadShelf();
          }}
          onClose={() => setJimakuTarget(null)}
        />
      )}
    </div>
  );
}
