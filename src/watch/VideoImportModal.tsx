import { useEffect, useState, type FormEvent } from "react";
import {
  AlertCircle,
  CheckCircle2,
  Download,
  Film,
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
  ImportTorrentResult,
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
  onTorrentImported?: (result: ImportTorrentResult) => void;
  onMediaServerImported?: (result: ImportMediaServerSeriesResult) => void;
  onOpenMediaServerSettings?: () => void;
}

type ImportTab = "youtube" | "local" | "mediaServer" | "torrent";

export function VideoImportModal({
  services,
  existingShows,
  defaultWorkUid = null,
  onClose,
  onImported,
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

  // Local video state
  const [localVideoPath, setLocalVideoPath] = useState("");
  const [localSubtitlePath, setLocalSubtitlePath] = useState("");
  const [localWorkUid, setLocalWorkUid] = useState<string>(defaultWorkUid ?? "");
  const [localWorkTitle, setLocalWorkTitle] = useState("");
  const [localNumberLabel, setLocalNumberLabel] = useState("");
  const [localUnitTitle, setLocalUnitTitle] = useState("");
  const [localSubcategory, setLocalSubcategory] = useState("Anime");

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

  const handleImportLocal = async (e: FormEvent) => {
    e.preventDefault();
    if (!localVideoPath.trim()) {
      setError("Enter a local video file path.");
      return;
    }
    setImporting(true);
    setError(null);
    try {
      const res = await services.importLocalVideo({
        videoPath: localVideoPath.trim(),
        subtitlePath: localSubtitlePath.trim() || null,
        workUid: localWorkUid || null,
        workTitle: localWorkUid ? null : localWorkTitle.trim() || null,
        numberLabel: localNumberLabel.trim() || null,
        unitTitle: localUnitTitle.trim() || null,
        subcategory: localSubcategory.trim() || "Anime",
      });
      onImported(res, openAfterImport);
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
          tab === "mediaServer" ? "max-w-2xl" : "max-w-xl"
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
            <Film className="h-3.5 w-3.5" />
            Local Video File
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
            <form onSubmit={(e) => void handleImportLocal(e)} className="space-y-4">
              <label className="block space-y-1">
                <span className="font-medium text-[var(--m3-on-surface-variant)]">
                  Local Video Path (.mp4, .webm, .mkv)
                </span>
                <input
                  type="text"
                  value={localVideoPath}
                  onChange={(e) => setLocalVideoPath(e.target.value)}
                  placeholder="/path/to/Frieren_01.mp4"
                  className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 font-mono text-xs text-[var(--m3-on-surface)]"
                />
              </label>

              <label className="block space-y-1">
                <span className="font-medium text-[var(--m3-on-surface-variant)]">
                  Subtitle Path (Optional — auto-pairs sibling .srt/.vtt/.ass)
                </span>
                <input
                  type="text"
                  value={localSubtitlePath}
                  onChange={(e) => setLocalSubtitlePath(e.target.value)}
                  placeholder="Leave blank to auto-detect matching subtitle"
                  className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 font-mono text-xs text-[var(--m3-on-surface)]"
                />
              </label>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <label className="block space-y-1">
                  <span className="font-medium text-[var(--m3-on-surface-variant)]">
                    Add to Existing Show
                  </span>
                  <select
                    value={localWorkUid}
                    onChange={(e) => setLocalWorkUid(e.target.value)}
                    className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)]"
                  >
                    <option value="">Create New Show</option>
                    {existingShows.map((s) => (
                      <option key={s.uid} value={s.uid}>
                        {s.title}
                      </option>
                    ))}
                  </select>
                </label>

                {!localWorkUid && (
                  <label className="block space-y-1">
                    <span className="font-medium text-[var(--m3-on-surface-variant)]">
                      Show Title
                    </span>
                    <input
                      type="text"
                      value={localWorkTitle}
                      onChange={(e) => setLocalWorkTitle(e.target.value)}
                      placeholder="Auto from filename"
                      className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)]"
                    />
                  </label>
                )}
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <label className="block space-y-1">
                  <span className="font-medium text-[var(--m3-on-surface-variant)]">
                    Episode Label
                  </span>
                  <input
                    type="text"
                    value={localNumberLabel}
                    onChange={(e) => setLocalNumberLabel(e.target.value)}
                    placeholder="Ep. 1"
                    className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)]"
                  />
                </label>
                <label className="block space-y-1">
                  <span className="font-medium text-[var(--m3-on-surface-variant)]">
                    Episode Title
                  </span>
                  <input
                    type="text"
                    value={localUnitTitle}
                    onChange={(e) => setLocalUnitTitle(e.target.value)}
                    placeholder="Auto from filename"
                    className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)]"
                  />
                </label>
                <label className="block space-y-1">
                  <span className="font-medium text-[var(--m3-on-surface-variant)]">
                    Subcategory
                  </span>
                  <input
                    type="text"
                    value={localSubcategory}
                    onChange={(e) => setLocalSubcategory(e.target.value)}
                    placeholder="Anime"
                    className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)]"
                  />
                </label>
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
                  disabled={importing || !localVideoPath.trim()}
                  className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-5 py-2 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
                >
                  {importing ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Film className="h-3.5 w-3.5" />
                  )}
                  Import Local Video
                </button>
              </div>
            </form>
          )}
        </div>
      </div>
    </div>
  );
}
