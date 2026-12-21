import { useState } from "react";
import { Loader2, Pause, Play, Trash2, X } from "lucide-react";
import type { AppServices, TorrentJobSnapshot } from "../services/types";
import { formatBytes } from "./TorrentImportPanel";

export interface TorrentDownloadsDrawerProps {
  services: AppServices;
  jobs: TorrentJobSnapshot[];
  onClose: () => void;
  onError: (message: string) => void;
  onRemoved?: () => void;
}

export function formatEta(seconds: number | null): string {
  if (seconds == null || !Number.isFinite(seconds)) return "";
  const s = Math.max(0, Math.round(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m ${s % 60}s`;
  return `${s}s`;
}

const STATE_LABEL: Record<TorrentJobSnapshot["state"], string> = {
  offline: "Offline",
  initializing: "Checking",
  downloading: "Downloading",
  paused: "Paused",
  completed: "Completed",
  error: "Error",
};

export function TorrentDownloadsDrawer({
  services,
  jobs,
  onClose,
  onError,
  onRemoved,
}: TorrentDownloadsDrawerProps) {
  const [busy, setBusy] = useState<string | null>(null);
  const [confirmRemove, setConfirmRemove] = useState<string | null>(null);
  const [deleteFiles, setDeleteFiles] = useState(false);

  const run = async (infoHash: string, fn: () => Promise<void>) => {
    setBusy(infoHash);
    try {
      await fn();
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="fixed inset-0 z-40 flex justify-end bg-black/40" onClick={onClose}>
      <aside
        aria-label="Downloads"
        className="flex h-full w-full max-w-md flex-col border-l border-[var(--border-subtle)] bg-[var(--m3-surface)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-5 py-4">
          <h2 className="text-base font-bold text-[var(--m3-on-surface)]">Downloads</h2>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close downloads"
            className="rounded-full p-1.5 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex-1 space-y-2.5 overflow-y-auto p-4 text-xs">
          {jobs.length === 0 && (
            <div className="py-12 text-center text-[var(--m3-on-surface-variant)]">
              No downloads
            </div>
          )}
          {jobs.map((job) => {
            const pct = Math.round(job.progress * 100);
            const active = job.state === "downloading" || job.state === "initializing";
            const canToggle = job.state !== "completed" && job.state !== "error";
            return (
              <div
                key={job.infoHash}
                className="space-y-2 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-3.5"
              >
                <div className="flex items-start justify-between gap-2">
                  <div className="min-w-0">
                    <div className="truncate font-semibold text-[var(--m3-on-surface)]" title={job.name}>
                      {job.workTitle || job.name}
                    </div>
                    <div className="truncate text-[11px] text-[var(--m3-on-surface-variant)]" title={job.name}>
                      {job.name}
                    </div>
                  </div>
                  <span
                    className={`shrink-0 rounded-full px-2 py-0.5 text-[10px] font-semibold ${
                      job.state === "completed"
                        ? "bg-emerald-500/15 text-emerald-300"
                        : job.state === "error"
                          ? "bg-rose-500/15 text-rose-300"
                          : "bg-[var(--m3-surface-high)] text-[var(--m3-on-surface-variant)]"
                    }`}
                  >
                    {STATE_LABEL[job.state]}
                  </span>
                </div>

                <div
                  className="h-1.5 overflow-hidden rounded-full bg-[var(--m3-surface-highest)]"
                  role="progressbar"
                  aria-valuenow={pct}
                  aria-valuemin={0}
                  aria-valuemax={100}
                >
                  <div className="h-full bg-[var(--m3-primary)]" style={{ width: `${pct}%` }} />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 font-mono text-[10px] text-[var(--m3-on-surface-variant)]">
                  <span>
                    {pct}% · {formatBytes(job.downloadedBytes)} / {formatBytes(job.totalBytes)}
                  </span>
                  {active && job.downloadSpeedBps > 0 && (
                    <span>
                      {formatBytes(job.downloadSpeedBps)}/s
                      {job.etaSeconds != null ? ` · ${formatEta(job.etaSeconds)}` : ""}
                    </span>
                  )}
                </div>

                {job.error && <div className="text-[11px] text-rose-300">{job.error}</div>}

                {confirmRemove === job.infoHash ? (
                  <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl bg-[var(--m3-surface-high)] px-3 py-2">
                    <label className="flex cursor-pointer items-center gap-1.5 text-[11px] text-[var(--m3-on-surface)]">
                      <input
                        type="checkbox"
                        checked={deleteFiles}
                        onChange={(e) => setDeleteFiles(e.target.checked)}
                        className="accent-rose-500"
                      />
                      Delete files
                    </label>
                    <div className="flex gap-1.5">
                      <button
                        type="button"
                        onClick={() => setConfirmRemove(null)}
                        className="rounded-full px-3 py-1 text-[11px] text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface)] cursor-pointer"
                      >
                        Cancel
                      </button>
                      <button
                        type="button"
                        disabled={busy === job.infoHash}
                        onClick={() =>
                          void run(job.infoHash, async () => {
                            await services.removeTorrent(job.infoHash, deleteFiles);
                            setConfirmRemove(null);
                            onRemoved?.();
                          })
                        }
                        className="rounded-full bg-rose-500/80 px-3 py-1 text-[11px] font-semibold text-white disabled:opacity-50 cursor-pointer"
                      >
                        Remove
                      </button>
                    </div>
                  </div>
                ) : (
                  <div className="flex justify-end gap-1.5">
                    {canToggle && (
                      <button
                        type="button"
                        disabled={busy === job.infoHash}
                        onClick={() =>
                          void run(job.infoHash, () =>
                            job.state === "paused" || job.state === "offline"
                              ? services.resumeTorrent(job.infoHash)
                              : services.pauseTorrent(job.infoHash),
                          )
                        }
                        className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] px-3 py-1 text-[11px] font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                      >
                        {busy === job.infoHash ? (
                          <Loader2 className="h-3 w-3 animate-spin" />
                        ) : job.state === "paused" || job.state === "offline" ? (
                          <Play className="h-3 w-3" />
                        ) : (
                          <Pause className="h-3 w-3" />
                        )}
                        {job.state === "paused" || job.state === "offline" ? "Resume" : "Pause"}
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={() => {
                        setConfirmRemove(job.infoHash);
                        setDeleteFiles(false);
                      }}
                      aria-label={`Remove ${job.name}`}
                      className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] px-3 py-1 text-[11px] font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                    >
                      <Trash2 className="h-3 w-3" />
                      Remove
                    </button>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </aside>
    </div>
  );
}
