import { useEffect, useMemo, useState, type FormEvent } from "react";
import {
  AlertCircle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Download,
  Film,
  FolderOpen,
  FolderSearch,
  Link2,
  Loader2,
  Magnet,
  Play,
  Radio,
  Search,
  Server,
  Subtitles,
  X,
  Youtube,
} from "lucide-react";
import type {
  AppServices,
  ImportMediaServerSeriesResult,
  ImportScannedVideoShowsInput,
  ImportScannedVideoShowsResult,
  ImportTorrentResult,
  ScannedVideoEpisode,
  ScannedVideoFolderResult,
  ScannedVideoShow,
  WatchShelfWork,
  YoutubeImportResult,
  YoutubeInspectResult,
  YtdlpStatus,
} from "../services/types";
import { formatTimestampSeconds } from "../reader/progress";
import { MediaServerImportPanel } from "./MediaServerImportPanel";
import { TorrentImportPanel } from "./TorrentImportPanel";

export interface VideoImportModalProps {
  services: AppServices;
  existingShows: WatchShelfWork[];
  defaultWorkUid?: string | null;
  onClose: () => void;
  onImported: (result: YoutubeImportResult, openImmediately: boolean) => void;
  onLocalFolderImported?: (result: ImportScannedVideoShowsResult) => void;
  onTorrentImported?: (result: ImportTorrentResult) => void;
  onMediaServerImported?: (result: ImportMediaServerSeriesResult) => void;
  onOpenMediaServerSettings?: () => void;
}

type ImportTab = "youtube" | "local" | "mediaServer" | "torrent";

interface LocalShowDraft {
  selected: boolean;
  workUid: string;
  title: string;
  subcategory: string;
  expanded: boolean;
  selectedEpisodePaths: Set<string>;
}

function formatFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "";
  if (bytes >= 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(1)} GB`;
  }
  if (bytes >= 1024 * 1024) {
    return `${Math.round(bytes / (1024 * 1024))} MB`;
  }
  if (bytes >= 1024) {
    return `${Math.round(bytes / 1024)} KB`;
  }
  return `${bytes} B`;
}

export function VideoImportModal({
  services,
  existingShows,
  defaultWorkUid = null,
  onClose,
  onImported,
  onLocalFolderImported,
  onTorrentImported,
  onMediaServerImported,
  onOpenMediaServerSettings,
}: VideoImportModalProps) {
  const [tab, setTab] = useState<ImportTab>("youtube");

  // YouTube / yt-dlp state
  const [ytdlpStatus, setYtdlpStatus] = useState<YtdlpStatus | null>(null);
  const [ytUrl, setYtUrl] = useState("");
  const [inspecting, setInspecting] = useState(false);
  const [inspected, setInspected] = useState<YoutubeInspectResult | null>(null);
  const [ytMode, setYtMode] = useState<"stream" | "download">("stream");
  const [ytWorkUid, setYtWorkUid] = useState<string>(defaultWorkUid ?? "");
  const [ytWorkTitle, setYtWorkTitle] = useState("");
  const [importing, setImporting] = useState(false);
  const [openAfterImport, setOpenAfterImport] = useState(true);
  const [error, setError] = useState<string | null>(null);

  // Local folder scan & link state
  const [folderPath, setFolderPath] = useState("");
  const [browsingFolder, setBrowsingFolder] = useState(false);
  const [scanningFolder, setScanningFolder] = useState(false);
  const [scanResult, setScanResult] = useState<ScannedVideoFolderResult | null>(
    null,
  );
  const [showDrafts, setShowDrafts] = useState<Record<string, LocalShowDraft>>(
    {},
  );
  const [showSearchQuery, setShowSearchQuery] = useState("");

  useEffect(() => {
    let active = true;
    void services
      .checkYtdlpStatus()
      .then((s) => {
        if (active) setYtdlpStatus(s);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [services]);

  const handleInspectYoutube = async () => {
    const trimmed = ytUrl.trim();
    if (!trimmed) return;
    setInspecting(true);
    setError(null);
    setInspected(null);
    try {
      const info = await services.inspectYoutubeUrl(trimmed);
      setInspected(info);
      if (!ytWorkTitle.trim() && !ytWorkUid) {
        setYtWorkTitle(info.channel);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setInspecting(false);
    }
  };

  const handleImportYoutube = async (e: FormEvent) => {
    e.preventDefault();
    const trimmed = ytUrl.trim();
    if (!trimmed) {
      setError("Paste a YouTube video URL first.");
      return;
    }
    setImporting(true);
    setError(null);
    try {
      const res = await services.importYoutubeVideo({
        url: trimmed,
        mode: ytMode,
        workUid: ytWorkUid || null,
        workTitle: ytWorkUid ? null : ytWorkTitle.trim() || null,
        subcategory: "YouTube",
      });
      onImported(res, openAfterImport);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setImporting(false);
    }
  };

  const runFolderScan = async (targetPath: string) => {
    const trimmed = targetPath.trim();
    if (!trimmed) {
      setError("Select or enter a folder path to scan.");
      return;
    }
    setScanningFolder(true);
    setError(null);
    try {
      const res = await services.scanLocalVideoFolder({ folderPath: trimmed });
      const nextDrafts: Record<string, LocalShowDraft> = {};
      for (const show of res.shows) {
        const prelinkedWorkUid =
          show.matchedWorkUid ??
          (res.shows.length === 1 && defaultWorkUid ? defaultWorkUid : "");
        nextDrafts[show.key] = {
          selected: show.episodes.length > 0,
          workUid: prelinkedWorkUid,
          title: show.suggestedTitle,
          subcategory: show.subcategory || "Anime",
          expanded: res.shows.length <= 2,
          selectedEpisodePaths: new Set(show.episodes.map((ep) => ep.videoPath)),
        };
      }
      setScanResult(res);
      setShowDrafts(nextDrafts);
      setShowSearchQuery("");
    } catch (err) {
      setScanResult(null);
      setShowDrafts({});
      setShowSearchQuery("");
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setScanningFolder(false);
    }
  };

  const handleBrowseFolder = async () => {
    setBrowsingFolder(true);
    setError(null);
    try {
      const picked = await services.pickLocalFolder(
        "Select Video Folder to Scan",
      );
      if (picked && picked.trim()) {
        setFolderPath(picked);
        await runFolderScan(picked);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBrowsingFolder(false);
    }
  };

  const handleScanFolderSubmit = async (e: FormEvent) => {
    e.preventDefault();
    await runFolderScan(folderPath);
  };

  const updateShowDraft = (
    showKey: string,
    updater: (prev: LocalShowDraft) => LocalShowDraft,
  ) => {
    setShowDrafts((prev) => {
      const current = prev[showKey];
      if (!current) return prev;
      return { ...prev, [showKey]: updater(current) };
    });
  };

  const toggleShowSelected = (show: ScannedVideoShow) => {
    updateShowDraft(show.key, (draft) => {
      const nextSelected = !draft.selected;
      const nextPaths =
        nextSelected && draft.selectedEpisodePaths.size === 0
          ? new Set(show.episodes.map((ep) => ep.videoPath))
          : draft.selectedEpisodePaths;
      return {
        ...draft,
        selected: nextSelected,
        selectedEpisodePaths: nextPaths,
      };
    });
  };

  const toggleEpisodeSelected = (showKey: string, videoPath: string) => {
    updateShowDraft(showKey, (draft) => {
      const nextPaths = new Set(draft.selectedEpisodePaths);
      if (nextPaths.has(videoPath)) {
        nextPaths.delete(videoPath);
      } else {
        nextPaths.add(videoPath);
      }
      return {
        ...draft,
        selected: nextPaths.size > 0,
        selectedEpisodePaths: nextPaths,
      };
    });
  };

  const selectedShowEntries = useMemo(() => {
    if (!scanResult) return [];
    return scanResult.shows
      .map((show) => {
        const draft = showDrafts[show.key];
        if (!draft || !draft.selected) return null;
        const episodes = show.episodes.filter((ep) =>
          draft.selectedEpisodePaths.has(ep.videoPath),
        );
        if (episodes.length === 0) return null;
        return { show, draft, episodes };
      })
      .filter(
        (
          entry,
        ): entry is {
          show: ScannedVideoShow;
          draft: LocalShowDraft;
          episodes: ScannedVideoEpisode[];
        } => entry !== null,
      );
  }, [scanResult, showDrafts]);

  const selectedShowCount = selectedShowEntries.length;
  const selectedEpisodeCount = selectedShowEntries.reduce(
    (sum, entry) => sum + entry.episodes.length,
    0,
  );

  const trimmedShowSearch = showSearchQuery.trim().toLowerCase();
  const visibleShows = useMemo(() => {
    if (!scanResult) return [];
    if (!trimmedShowSearch) return scanResult.shows;
    return scanResult.shows.filter((show) => {
      const draft = showDrafts[show.key];
      const title = (draft?.title ?? show.suggestedTitle).toLowerCase();
      return (
        title.includes(trimmedShowSearch) ||
        show.suggestedTitle.toLowerCase().includes(trimmedShowSearch) ||
        show.folderPath.toLowerCase().includes(trimmedShowSearch) ||
        (show.matchedWorkTitle?.toLowerCase().includes(trimmedShowSearch) ??
          false)
      );
    });
  }, [scanResult, showDrafts, trimmedShowSearch]);

  const allVisibleShowsSelected = Boolean(
    visibleShows.length > 0 &&
      visibleShows.every((show) => showDrafts[show.key]?.selected),
  );

  const handleToggleAllShows = () => {
    if (!scanResult || visibleShows.length === 0) return;
    const selectAll = !allVisibleShowsSelected;
    setShowDrafts((prev) => {
      const next: Record<string, LocalShowDraft> = { ...prev };
      for (const show of visibleShows) {
        const draft = next[show.key];
        if (!draft) continue;
        next[show.key] = {
          ...draft,
          selected: selectAll,
          selectedEpisodePaths:
            selectAll && draft.selectedEpisodePaths.size === 0
              ? new Set(show.episodes.map((ep) => ep.videoPath))
              : draft.selectedEpisodePaths,
        };
      }
      return next;
    });
  };

  const handleImportScannedShows = async () => {
    if (selectedShowEntries.length === 0) {
      setError("Select at least one show and episode to import.");
      return;
    }
    setImporting(true);
    setError(null);
    try {
      const payload: ImportScannedVideoShowsInput = {
        shows: selectedShowEntries.map(({ show, draft, episodes }) => ({
          workUid: draft.workUid || null,
          title: (draft.title.trim() || show.suggestedTitle).trim(),
          subcategory: (
            draft.subcategory.trim() ||
            show.subcategory ||
            "Anime"
          ).trim(),
          episodes: episodes.map((ep) => ({
            videoPath: ep.videoPath,
            numberLabel: ep.numberLabel,
            title: ep.title,
            sortIndex: ep.sortIndex,
            subtitlePath: ep.subtitlePath,
          })),
        })),
      };
      const res = await services.importScannedVideoShows(payload);
      onLocalFolderImported?.(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setImporting(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-sm">
      <div
        className={`flex max-h-[90vh] w-full flex-col overflow-hidden rounded-[28px] border border-[var(--border-subtle)] bg-[var(--m3-surface)] shadow-2xl ${
          tab === "mediaServer" || tab === "local" ? "max-w-2xl" : "max-w-xl"
        }`}
      >
        {/* Header */}
        <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-6 py-4">
          <div className="flex items-center gap-2.5">
            <Film className="h-5 w-5 text-[var(--m3-primary)]" />
            <h2 className="text-base font-bold text-[var(--m3-on-surface)]">
              Import Video
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close import modal"
            className="rounded-full p-1.5 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Mode Switcher Tabs */}
        <div className="flex gap-1.5 border-b border-[var(--border-subtle)] px-6 py-2.5">
          <button
            type="button"
            onClick={() => {
              setTab("youtube");
              setError(null);
            }}
            className={`inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-semibold transition cursor-pointer ${
              tab === "youtube"
                ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
            }`}
          >
            <Youtube className="h-3.5 w-3.5" />
            YouTube URL
          </button>
          <button
            type="button"
            onClick={() => {
              setTab("local");
              setError(null);
            }}
            className={`inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-semibold transition cursor-pointer ${
              tab === "local"
                ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
            }`}
          >
            <FolderOpen className="h-3.5 w-3.5" />
            Local Folder
          </button>
          <button
            type="button"
            onClick={() => {
              setTab("mediaServer");
              setError(null);
            }}
            className={`inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-semibold transition cursor-pointer ${
              tab === "mediaServer"
                ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
            }`}
          >
            <Server className="h-3.5 w-3.5" />
            Media Server
          </button>
          {services.torrentsSupported && (
            <button
              type="button"
              onClick={() => {
                setTab("torrent");
                setError(null);
              }}
              className={`inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-semibold transition cursor-pointer ${
                tab === "torrent"
                  ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                  : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
              }`}
            >
              <Magnet className="h-3.5 w-3.5" />
              Torrent
            </button>
          )}
        </div>

        <div className="flex-1 overflow-y-auto p-6 text-xs">
          {error && (
            <div className="mb-4 flex items-start gap-2 rounded-xl border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-rose-300">
              <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" />
              <span>{error}</span>
            </div>
          )}

          {tab === "mediaServer" ? (
            <MediaServerImportPanel
              services={services}
              existingShows={existingShows}
              defaultWorkUid={defaultWorkUid}
              onCancel={onClose}
              onImported={(res) => onMediaServerImported?.(res)}
              onOpenSettings={
                onOpenMediaServerSettings
                  ? () => {
                      onClose();
                      onOpenMediaServerSettings();
                    }
                  : undefined
              }
            />
          ) : tab === "torrent" ? (
            <TorrentImportPanel
              services={services}
              existingShows={existingShows}
              defaultWorkUid={defaultWorkUid}
              onCancel={onClose}
              onImported={(res) => onTorrentImported?.(res)}
            />
          ) : tab === "youtube" ? (
            <form onSubmit={(e) => void handleImportYoutube(e)} className="space-y-4">
              {/* yt-dlp Status */}
              {ytdlpStatus && (
                <div
                  className={`flex items-center gap-2 rounded-xl border px-3 py-2 text-[11px] ${
                    ytdlpStatus.available
                      ? "border-emerald-500/35 bg-emerald-500/10 text-emerald-300"
                      : "border-amber-500/40 bg-amber-500/10 text-amber-200"
                  }`}
                >
                  {ytdlpStatus.available ? (
                    <>
                      <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
                      <span>
                        yt-dlp ready ({ytdlpStatus.version ?? "installed"})
                      </span>
                    </>
                  ) : (
                    <>
                      <AlertCircle className="h-3.5 w-3.5 shrink-0" />
                      <span>{ytdlpStatus.error ?? "yt-dlp not detected on PATH"}</span>
                    </>
                  )}
                </div>
              )}

              {/* URL Input + Inspect */}
              <div className="space-y-1.5">
                <label className="block font-medium text-[var(--m3-on-surface-variant)]">
                  YouTube Video URL
                </label>
                <div className="flex gap-2">
                  <input
                    type="url"
                    value={ytUrl}
                    onChange={(e) => setYtUrl(e.target.value)}
                    placeholder="https://www.youtube.com/watch?v=..."
                    className="flex-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 font-mono text-xs text-[var(--m3-on-surface)]"
                  />
                  <button
                    type="button"
                    disabled={inspecting || !ytUrl.trim()}
                    onClick={() => void handleInspectYoutube()}
                    className="inline-flex items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-high)] px-3.5 py-2 text-xs font-semibold text-[var(--m3-on-surface)] disabled:opacity-50 cursor-pointer"
                  >
                    {inspecting ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Search className="h-3.5 w-3.5" />
                    )}
                    Inspect
                  </button>
                </div>
              </div>

              {/* Inspected Preview Card */}
              {inspected && (
                <div className="space-y-2 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-3.5">
                  <div className="font-semibold text-sm text-[var(--m3-on-surface)]">
                    {inspected.title}
                  </div>
                  <div className="flex flex-wrap items-center gap-2 text-[11px] text-[var(--m3-on-surface-variant)]">
                    <span>{inspected.channel}</span>
                    {inspected.durationSeconds > 0 && (
                      <>
                        <span>·</span>
                        <span className="font-mono">
                          {formatTimestampSeconds(inspected.durationSeconds)}
                        </span>
                      </>
                    )}
                  </div>
                  <div className="flex flex-wrap items-center gap-1.5 pt-1">
                    <Subtitles className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                    {inspected.manualJaSubs && (
                      <span className="rounded-full bg-emerald-500/15 px-2.5 py-0.5 text-[11px] font-medium text-emerald-300">
                        Manual Japanese Subtitles
                      </span>
                    )}
                    {inspected.autoJaSubs && (
                      <span className="rounded-full bg-[var(--m3-primary-container)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--m3-on-primary-container)]">
                        Auto-Generated Japanese Subtitles
                      </span>
                    )}
                    {!inspected.manualJaSubs && !inspected.autoJaSubs && (
                      <span className="rounded-full bg-[var(--m3-surface-high)] px-2.5 py-0.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                        No Japanese subtitles detected
                      </span>
                    )}
                  </div>
                </div>
              )}

              {/* Playback Mode: Stream vs Download */}
              <div className="space-y-1.5">
                <div className="font-medium text-[var(--m3-on-surface-variant)]">
                  Playback Mode
                </div>
                <div className="grid grid-cols-2 gap-2.5">
                  <button
                    type="button"
                    onClick={() => setYtMode("stream")}
                    className={`flex flex-col gap-1 rounded-2xl border p-3 text-left transition cursor-pointer ${
                      ytMode === "stream"
                        ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)]/40"
                        : "border-[var(--border-subtle)] bg-[var(--m3-surface-low)] hover:bg-[var(--m3-surface-high)]"
                    }`}
                  >
                    <div className="flex items-center gap-1.5 font-semibold text-[var(--m3-on-surface)]">
                      <Radio className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                      Stream
                    </div>
                    <span className="text-[11px] text-[var(--m3-on-surface-variant)]">
                      Downloads Japanese subtitles &amp; streams video on demand
                    </span>
                  </button>
                  <button
                    type="button"
                    onClick={() => setYtMode("download")}
                    className={`flex flex-col gap-1 rounded-2xl border p-3 text-left transition cursor-pointer ${
                      ytMode === "download"
                        ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)]/40"
                        : "border-[var(--border-subtle)] bg-[var(--m3-surface-low)] hover:bg-[var(--m3-surface-high)]"
                    }`}
                  >
                    <div className="flex items-center gap-1.5 font-semibold text-[var(--m3-on-surface)]">
                      <Download className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                      Download
                    </div>
                    <span className="text-[11px] text-[var(--m3-on-surface-variant)]">
                      Saves MP4 + subtitles locally for offline playback &amp; frame capture
                    </span>
                  </button>
                </div>
              </div>

              {/* Group into existing show or new show */}
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <label className="block space-y-1">
                  <span className="font-medium text-[var(--m3-on-surface-variant)]">
                    Add to Show (Optional)
                  </span>
                  <select
                    value={ytWorkUid}
                    onChange={(e) => setYtWorkUid(e.target.value)}
                    className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)]"
                  >
                    <option value="">Create / Match by Channel</option>
                    {existingShows.map((s) => (
                      <option key={s.uid} value={s.uid}>
                        {s.title}
                      </option>
                    ))}
                  </select>
                </label>

                {!ytWorkUid && (
                  <label className="block space-y-1">
                    <span className="font-medium text-[var(--m3-on-surface-variant)]">
                      Show / Channel Name
                    </span>
                    <input
                      type="text"
                      value={ytWorkTitle}
                      onChange={(e) => setYtWorkTitle(e.target.value)}
                      placeholder="Auto from channel"
                      className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)]"
                    />
                  </label>
                )}
              </div>

              <label className="flex cursor-pointer items-center gap-2 pt-1">
                <input
                  type="checkbox"
                  checked={openAfterImport}
                  onChange={(e) => setOpenAfterImport(e.target.checked)}
                  className="accent-[var(--m3-primary)]"
                />
                <span className="text-[var(--m3-on-surface)]">
                  Open in player immediately after import
                </span>
              </label>

              <div className="flex justify-end gap-2 pt-2">
                <button
                  type="button"
                  onClick={onClose}
                  className="rounded-full px-4 py-2 text-xs font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  Cancel
                </button>
                <button
                  type="submit"
                  disabled={importing || !ytUrl.trim()}
                  className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-5 py-2 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
                >
                  {importing ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Play className="h-3.5 w-3.5" />
                  )}
                  {ytMode === "download"
                    ? "Download & Import"
                    : "Import Stream & Subtitles"}
                </button>
              </div>
            </form>
          ) : (
            <div className="space-y-4">
              {/* Step 1: Select & Scan Folder */}
              {services.kind === "web" ? (
                <form
                  onSubmit={(e) => void handleScanFolderSubmit(e)}
                  className="space-y-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-4"
                >
                  <div>
                    <div className="text-xs font-semibold text-[var(--m3-on-surface)]">
                      1. Select &amp; Scan Folder
                    </div>
                    <p className="mt-0.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                      Recursively scans subfolders for videos (.mkv, .mp4, .webm, etc.)
                      and auto-pairs matching .srt/.ass/.vtt subtitles.
                    </p>
                  </div>

                  <div className="flex gap-2">
                    <input
                      type="text"
                      aria-label="Local video folder path"
                      value={folderPath}
                      onChange={(e) => setFolderPath(e.target.value)}
                      placeholder="/path/to/Videos/Anime"
                      className="flex-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-2 font-mono text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)]/70"
                    />
                    <button
                      type="submit"
                      disabled={scanningFolder || importing || !folderPath.trim()}
                      className="inline-flex shrink-0 items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-high)] px-3.5 py-2 text-xs font-semibold text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-highest)] disabled:opacity-50 cursor-pointer"
                    >
                      {scanningFolder ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <FolderSearch className="h-3.5 w-3.5" />
                      )}
                      Scan Folder
                    </button>
                  </div>
                </form>
              ) : (
                <div className="space-y-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-4">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div>
                      <div className="text-xs font-semibold text-[var(--m3-on-surface)]">
                        1. Select &amp; Scan Folder
                      </div>
                      <p className="mt-0.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                        Recursively scans subfolders for videos (.mkv, .mp4, .webm, etc.)
                        and auto-pairs matching .srt/.ass/.vtt subtitles.
                      </p>
                    </div>
                    {!folderPath.trim() && (
                      <button
                        type="button"
                        disabled={browsingFolder || scanningFolder || importing}
                        onClick={() => void handleBrowseFolder()}
                        className="inline-flex shrink-0 items-center gap-1.5 rounded-full bg-[var(--m3-primary-container)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-primary-container)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
                      >
                        {browsingFolder ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <FolderOpen className="h-3.5 w-3.5" />
                        )}
                        Choose Video Folder…
                      </button>
                    )}
                  </div>

                  {folderPath.trim() && (
                    <div className="flex flex-wrap items-center gap-2">
                      <div
                        aria-label="Selected video folder path"
                        title={folderPath}
                        className="flex min-w-[200px] flex-1 items-center rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-2 font-mono text-xs text-[var(--m3-on-surface)]"
                      >
                        <span className="truncate">{folderPath}</span>
                      </div>
                      <button
                        type="button"
                        disabled={browsingFolder || scanningFolder || importing}
                        onClick={() => void handleBrowseFolder()}
                        className="inline-flex shrink-0 items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3.5 py-2 text-xs font-semibold text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                      >
                        {browsingFolder ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <FolderOpen className="h-3.5 w-3.5" />
                        )}
                        Change Folder…
                      </button>
                      <button
                        type="button"
                        disabled={scanningFolder || importing}
                        onClick={() => void runFolderScan(folderPath)}
                        className="inline-flex shrink-0 items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-high)] px-3.5 py-2 text-xs font-semibold text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-highest)] disabled:opacity-50 cursor-pointer"
                      >
                        {scanningFolder ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <FolderSearch className="h-3.5 w-3.5" />
                        )}
                        Rescan
                      </button>
                    </div>
                  )}
                </div>
              )}

              {/* Scanning state */}
              {scanningFolder && (
                <div className="flex items-center justify-center gap-2 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)]/60 py-10 text-xs text-[var(--m3-on-surface-variant)]">
                  <Loader2 className="h-4 w-4 animate-spin text-[var(--m3-primary)]" />
                  <span>Scanning folder and subfolders for episodes &amp; subtitles...</span>
                </div>
              )}

              {/* Truncation Notice */}
              {!scanningFolder && scanResult?.truncated && (
                <div
                  role="status"
                  className="flex items-start gap-2 rounded-xl border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-[11px] text-amber-200"
                >
                  <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span>
                    Scan reached the safety entry limit
                    {typeof scanResult.scannedEntries === "number"
                      ? ` (${scanResult.scannedEntries.toLocaleString()} entries scanned)`
                      : ""}
                    . Some deeply nested folders may not appear — try scanning a
                    more specific subfolder if anything is missing.
                  </span>
                </div>
              )}

              {/* Empty scan result */}
              {!scanningFolder && scanResult && scanResult.shows.length === 0 && (
                <div className="rounded-2xl border border-dashed border-[var(--border-subtle)] bg-[var(--m3-surface-low)]/60 px-5 py-8 text-center">
                  <Film className="mx-auto mb-2 h-7 w-7 text-[var(--m3-on-surface-variant)]/50" />
                  <div className="text-xs font-semibold text-[var(--m3-on-surface)]">
                    No supported video files found
                  </div>
                  <p className="mt-1 text-[11px] text-[var(--m3-on-surface-variant)]">
                    Checked{" "}
                    <span className="font-mono">{scanResult.rootFolderPath}</span> and
                    all subfolders for supported video formats (.mkv, .mp4, .webm, .m4v,
                    .mov, .avi, .ts, .m2ts, .flv, .wmv, etc.).
                  </p>
                </div>
              )}

              {/* Step 2: Review Detected Shows, Episodes & Subtitles */}
              {!scanningFolder && scanResult && scanResult.shows.length > 0 && (
                <div className="space-y-3">
                  {/* Summary Bar */}
                  <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3.5 py-2.5 text-[11px]">
                    <div className="flex flex-wrap items-center gap-1.5 font-medium text-[var(--m3-on-surface)]">
                      <span>
                        {scanResult.shows.length}{" "}
                        {scanResult.shows.length === 1 ? "show" : "shows"}
                      </span>
                      <span className="text-[var(--m3-on-surface-variant)]">·</span>
                      <span>
                        {scanResult.totalVideoCount}{" "}
                        {scanResult.totalVideoCount === 1 ? "video" : "videos"}
                      </span>
                      <span className="text-[var(--m3-on-surface-variant)]">·</span>
                      <span className="text-emerald-300">
                        {scanResult.matchedSubtitleCount} paired{" "}
                        {scanResult.matchedSubtitleCount === 1
                          ? "subtitle"
                          : "subtitles"}
                      </span>
                      {scanResult.unmatchedSubtitles.length > 0 && (
                        <>
                          <span className="text-[var(--m3-on-surface-variant)]">·</span>
                          <span className="text-[var(--m3-on-surface-variant)]">
                            {scanResult.unmatchedSubtitles.length} unmatched
                          </span>
                        </>
                      )}
                    </div>

                    {scanResult.shows.length > 1 && visibleShows.length > 0 && (
                      <button
                        type="button"
                        onClick={handleToggleAllShows}
                        className="text-[11px] font-semibold text-[var(--m3-primary)] hover:underline cursor-pointer"
                      >
                        {trimmedShowSearch
                          ? allVisibleShowsSelected
                            ? "Deselect matching"
                            : "Select matching"
                          : allVisibleShowsSelected
                            ? "Deselect all"
                            : "Select all"}
                      </button>
                    )}
                  </div>

                  {/* Quick Filter Input for Large Libraries */}
                  {scanResult.shows.length > 10 && (
                    <div className="flex items-center gap-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-1.5">
                      <Search className="h-3.5 w-3.5 shrink-0 text-[var(--m3-on-surface-variant)]" />
                      <input
                        type="text"
                        aria-label="Filter detected shows"
                        value={showSearchQuery}
                        onChange={(e) => setShowSearchQuery(e.target.value)}
                        placeholder={`Filter ${scanResult.shows.length} detected shows by title or folder...`}
                        className="flex-1 bg-transparent text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)]/70 focus:outline-none"
                      />
                      {trimmedShowSearch && (
                        <>
                          <span className="shrink-0 text-[10px] text-[var(--m3-on-surface-variant)]">
                            {visibleShows.length}/{scanResult.shows.length}
                          </span>
                          <button
                            type="button"
                            aria-label="Clear show filter"
                            onClick={() => setShowSearchQuery("")}
                            className="rounded-full p-0.5 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                          >
                            <X className="h-3 w-3" />
                          </button>
                        </>
                      )}
                    </div>
                  )}

                  {/* Detected Show Cards */}
                  <div className="space-y-3">
                    {visibleShows.length === 0 ? (
                      <div className="rounded-2xl border border-dashed border-[var(--border-subtle)] bg-[var(--m3-surface-low)]/60 px-4 py-6 text-center text-[11px] text-[var(--m3-on-surface-variant)]">
                        <div>
                          No detected shows match &ldquo;{showSearchQuery.trim()}&rdquo;.
                        </div>
                        <button
                          type="button"
                          onClick={() => setShowSearchQuery("")}
                          className="mt-2 font-semibold text-[var(--m3-primary)] hover:underline cursor-pointer"
                        >
                          Clear filter
                        </button>
                      </div>
                    ) : (
                    visibleShows.map((show) => {
                      const draft = showDrafts[show.key];
                      if (!draft) return null;
                      const selectedEpCount = show.episodes.filter((ep) =>
                        draft.selectedEpisodePaths.has(ep.videoPath),
                      ).length;
                      const linkedExistingShow = existingShows.find(
                        (s) => s.uid === draft.workUid,
                      );
                      const hasMatchedOptionOutsideShelf = Boolean(
                        show.matchedWorkUid &&
                          !existingShows.some((s) => s.uid === show.matchedWorkUid),
                      );
                      const displayTitle = linkedExistingShow
                        ? linkedExistingShow.title
                        : draft.workUid && draft.workUid === show.matchedWorkUid
                          ? show.matchedWorkTitle || show.suggestedTitle
                          : draft.title.trim() || show.suggestedTitle;

                      return (
                        <div
                          key={show.key}
                          className={`rounded-2xl border transition ${
                            draft.selected
                              ? "border-[var(--border-subtle)] bg-[var(--m3-surface-low)]"
                              : "border-[var(--border-subtle)]/60 bg-[var(--m3-surface-low)]/40 opacity-70"
                          }`}
                        >
                          {/* Show Header */}
                          <div className="flex items-start justify-between gap-3 p-3.5">
                            <label className="flex min-w-0 flex-1 cursor-pointer items-start gap-2.5">
                              <input
                                type="checkbox"
                                aria-label={`Select show ${show.suggestedTitle}`}
                                checked={draft.selected}
                                onChange={() => toggleShowSelected(show)}
                                className="mt-0.5 accent-[var(--m3-primary)]"
                              />
                              <div className="min-w-0 flex-1">
                                <div className="flex flex-wrap items-center gap-2">
                                  <span className="truncate text-sm font-semibold text-[var(--m3-on-surface)]">
                                    {displayTitle}
                                  </span>
                                  <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[10px] font-medium text-[var(--m3-on-surface-variant)]">
                                    {selectedEpCount}/{show.episodes.length} ep
                                    {show.episodes.length === 1 ? "" : "s"}
                                  </span>
                                  <span
                                    className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[10px] font-medium ${
                                      show.subtitledCount > 0
                                        ? "bg-emerald-500/15 text-emerald-300"
                                        : "bg-[var(--m3-surface-high)] text-[var(--m3-on-surface-variant)]"
                                    }`}
                                  >
                                    <Subtitles className="h-3 w-3" />
                                    {show.subtitledCount}/{show.episodes.length} subs
                                  </span>
                                </div>
                                <div className="mt-0.5 truncate font-mono text-[10px] text-[var(--m3-on-surface-variant)]">
                                  {show.folderPath}
                                </div>
                              </div>
                            </label>

                            <button
                              type="button"
                              onClick={() =>
                                updateShowDraft(show.key, (prev) => ({
                                  ...prev,
                                  expanded: !prev.expanded,
                                }))
                              }
                              className="inline-flex shrink-0 items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1 text-[11px] font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                            >
                              {draft.expanded ? (
                                <ChevronDown className="h-3.5 w-3.5" />
                              ) : (
                                <ChevronRight className="h-3.5 w-3.5" />
                              )}
                              Episodes
                            </button>
                          </div>

                          {/* Link to Show Controls */}
                          <div className="grid grid-cols-1 gap-2.5 border-t border-[var(--border-subtle)]/70 px-3.5 py-3 sm:grid-cols-12">
                            <label className="block space-y-1 sm:col-span-5">
                              <span className="font-medium text-[11px] text-[var(--m3-on-surface-variant)]">
                                Link to Show
                              </span>
                              <select
                                aria-label={`Link ${show.suggestedTitle} to show`}
                                value={draft.workUid}
                                onChange={(e) =>
                                  updateShowDraft(show.key, (prev) => ({
                                    ...prev,
                                    workUid: e.target.value,
                                  }))
                                }
                                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
                              >
                                <option value="">Create new show</option>
                                {hasMatchedOptionOutsideShelf && show.matchedWorkUid && (
                                  <option value={show.matchedWorkUid}>
                                    {show.matchedWorkTitle ?? "Existing show"} (matched)
                                  </option>
                                )}
                                {existingShows.map((existing) => (
                                  <option key={existing.uid} value={existing.uid}>
                                    {existing.title}
                                  </option>
                                ))}
                              </select>
                            </label>

                            {!draft.workUid ? (
                              <>
                                <label className="block space-y-1 sm:col-span-4">
                                  <span className="font-medium text-[11px] text-[var(--m3-on-surface-variant)]">
                                    Show Title
                                  </span>
                                  <input
                                    type="text"
                                    aria-label={`Show title for ${show.suggestedTitle}`}
                                    value={draft.title}
                                    onChange={(e) =>
                                      updateShowDraft(show.key, (prev) => ({
                                        ...prev,
                                        title: e.target.value,
                                      }))
                                    }
                                    placeholder={show.suggestedTitle}
                                    className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
                                  />
                                </label>
                                <label className="block space-y-1 sm:col-span-3">
                                  <span className="font-medium text-[11px] text-[var(--m3-on-surface-variant)]">
                                    Subcategory
                                  </span>
                                  <input
                                    type="text"
                                    aria-label={`Subcategory for ${show.suggestedTitle}`}
                                    value={draft.subcategory}
                                    onChange={(e) =>
                                      updateShowDraft(show.key, (prev) => ({
                                        ...prev,
                                        subcategory: e.target.value,
                                      }))
                                    }
                                    placeholder="Anime"
                                    className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
                                  />
                                </label>
                              </>
                            ) : (
                              <div className="flex items-end sm:col-span-7">
                                <div className="inline-flex items-center gap-1.5 rounded-xl border border-[var(--m3-primary)]/35 bg-[var(--m3-primary-container)]/35 px-3 py-1.5 text-[11px] font-medium text-[var(--m3-on-surface)]">
                                  <Link2 className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                                  <span>
                                    {draft.workUid === show.matchedWorkUid
                                      ? "Auto-matched to existing Watch show"
                                      : "Linked to existing Watch show"}
                                  </span>
                                </div>
                              </div>
                            )}
                          </div>

                          {/* Expandable Episode List */}
                          {draft.expanded && (
                            <div className="space-y-1.5 border-t border-[var(--border-subtle)]/70 px-3.5 py-2.5">
                              {show.episodes.map((ep) => {
                                const epChecked = draft.selectedEpisodePaths.has(
                                  ep.videoPath,
                                );
                                const sizeLabel = formatFileSize(ep.fileSizeBytes);
                                return (
                                  <label
                                    key={ep.videoPath}
                                    className={`flex cursor-pointer items-start gap-2.5 rounded-xl px-2.5 py-1.5 transition hover:bg-[var(--m3-surface-high)]/60 ${
                                      epChecked ? "" : "opacity-55"
                                    }`}
                                  >
                                    <input
                                      type="checkbox"
                                      aria-label={`Select episode ${ep.numberLabel || ep.fileName}`}
                                      checked={epChecked}
                                      onChange={() =>
                                        toggleEpisodeSelected(show.key, ep.videoPath)
                                      }
                                      className="mt-0.5 accent-[var(--m3-primary)]"
                                    />
                                    <div className="min-w-0 flex-1 space-y-0.5">
                                      <div className="flex flex-wrap items-center gap-1.5">
                                        <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[10px] font-semibold text-[var(--m3-on-surface)]">
                                          {ep.numberLabel || "Ep."}
                                        </span>
                                        <span className="truncate font-medium text-[var(--m3-on-surface)]">
                                          {ep.title}
                                        </span>
                                        {ep.subtitleFileName ? (
                                          <span className="inline-flex max-w-[240px] items-center gap-1 truncate rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-medium text-emerald-300">
                                            <Subtitles className="h-3 w-3 shrink-0" />
                                            <span className="truncate">
                                              {ep.subtitleFileName}
                                            </span>
                                          </span>
                                        ) : (
                                          <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[10px] text-[var(--m3-on-surface-variant)]">
                                            No subtitle
                                          </span>
                                        )}
                                        {ep.alreadyImportedUnitUid && (
                                          <span className="rounded-full bg-amber-500/15 px-2 py-0.5 text-[10px] font-medium text-amber-300">
                                            Already imported
                                          </span>
                                        )}
                                      </div>
                                      <div className="flex items-center gap-2 truncate font-mono text-[10px] text-[var(--m3-on-surface-variant)]">
                                        <span className="truncate">
                                          {ep.relativePath || ep.fileName}
                                        </span>
                                        {sizeLabel && (
                                          <span className="shrink-0">· {sizeLabel}</span>
                                        )}
                                      </div>
                                    </div>
                                  </label>
                                );
                              })}
                            </div>
                          )}
                        </div>
                      );
                    }))}
                  </div>
                </div>
              )}

              {/* Step 3: Import Actions Footer */}
              <div className="sticky bottom-0 -mx-6 -mb-6 mt-4 flex justify-end gap-2 border-t border-[var(--border-subtle)] bg-[var(--m3-surface)]/95 px-6 py-3.5 backdrop-blur-sm">
                <button
                  type="button"
                  onClick={onClose}
                  className="rounded-full px-4 py-2 text-xs font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  Cancel
                </button>
                <button
                  type="button"
                  disabled={
                    importing ||
                    scanningFolder ||
                    selectedShowCount === 0 ||
                    selectedEpisodeCount === 0
                  }
                  onClick={() => void handleImportScannedShows()}
                  className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-5 py-2 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
                >
                  {importing ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Film className="h-3.5 w-3.5" />
                  )}
                  {selectedShowCount > 0
                    ? `Import ${selectedShowCount} ${selectedShowCount === 1 ? "Show" : "Shows"} (${selectedEpisodeCount} ${selectedEpisodeCount === 1 ? "Episode" : "Episodes"})`
                    : "Import Shows"}
                </button>
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
