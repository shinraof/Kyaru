import { useEffect, useRef, useState } from "react";
import {
  AlertCircle,
  CheckCircle2,
  Download,
  Globe,
  Loader2,
  RefreshCw,
  XCircle,
} from "lucide-react";
import type {
  AppServices,
  WebnovelCheckUpdateResult,
  WebnovelDownloadResult,
  WebnovelProgressEvent,
} from "../services/types";
import { formatWebnovelProviderName } from "./WebnovelImportPanel";

export interface WebnovelUpdateControlProps {
  services: AppServices;
  workUid: string;
  provider?: string | null;
  url: string;
  chaptersCount?: number | null;
  onUpdated?: (result: WebnovelDownloadResult) => void;
}

export function WebnovelUpdateControl({
  services,
  workUid,
  provider,
  url,
  chaptersCount,
  onUpdated,
}: WebnovelUpdateControlProps) {
  const [checking, setChecking] = useState(false);
  const [checkResult, setCheckResult] = useState<WebnovelCheckUpdateResult | null>(null);
  const [updating, setUpdating] = useState(false);
  const [activeJobId, setActiveJobId] = useState<string | null>(null);
  const activeJobIdRef = useRef<string | null>(null);
  const [progress, setProgress] = useState<WebnovelProgressEvent | null>(null);
  const [updateResult, setUpdateResult] = useState<WebnovelDownloadResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setCheckResult(null);
    setUpdateResult(null);
    setError(null);
    setProgress(null);
  }, [workUid]);

  useEffect(() => {
    if (!updating) return;
    let unsub: (() => void) | null = null;
    let disposed = false;

    void services
      .subscribeWebnovelProgress((ev) => {
        if (disposed) return;
        if (activeJobIdRef.current && ev.jobId !== activeJobIdRef.current) {
          return;
        }
        setProgress(ev);
      })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unsub = fn;
        }
      })
      .catch(() => {});

    return () => {
      disposed = true;
      unsub?.();
    };
  }, [services, updating]);

  const handleCheck = async () => {
    setChecking(true);
    setError(null);
    setUpdateResult(null);
    try {
      const res = await services.checkWebnovelUpdates(workUid);
      setCheckResult(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setChecking(false);
    }
  };

  const handleApplyUpdate = async () => {
    const jobId = `wn-upd-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    activeJobIdRef.current = jobId;
    setActiveJobId(jobId);
    setUpdating(true);
    setError(null);
    setProgress({
      jobId,
      stage: "downloading",
      current: 0,
      total: checkResult?.remoteChapters ?? 0,
      chapterTitle: null,
      message: "Downloading new chapters…",
      workUid,
      unitUid: null,
    });

    try {
      const res = await services.updateWebnovel({
        workUid,
        jobId,
      });
      setUpdateResult(res);
      setCheckResult(null);
      onUpdated?.(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setUpdating(false);
      activeJobIdRef.current = null;
      setActiveJobId(null);
    }
  };

  const handleCancel = async () => {
    if (!activeJobId) return;
    try {
      await services.cancelWebnovelJob(activeJobId);
    } catch {
      // best effort
    }
  };

  const displayedChapters =
    updateResult?.totalChapters ?? checkResult?.localChapters ?? chaptersCount ?? null;

  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-2 text-xs">
      <div className="m3-display-num inline-flex flex-wrap items-center gap-1.5 text-[var(--m3-on-surface-variant)]">
        <Globe className="h-3.5 w-3.5 shrink-0 text-[var(--m3-primary)]" />
        <a
          href={url}
          target="_blank"
          rel="noopener noreferrer"
          onClick={(e) => {
            e.preventDefault();
            void services.openExternalUrl(url).catch((err) => {
              setError(err instanceof Error ? err.message : String(err));
            });
          }}
          className="font-medium text-[var(--m3-on-surface)] hover:text-[var(--m3-primary)] hover:underline cursor-pointer"
        >
          {formatWebnovelProviderName(provider)}
        </a>
        {displayedChapters !== null && displayedChapters > 0 && (
          <>
            <span aria-hidden="true">·</span>
            <span>{displayedChapters.toLocaleString()} chapters</span>
          </>
        )}
      </div>

      {!updating && (!checkResult || checkResult.newChaptersCount === 0) && (
        <button
          type="button"
          disabled={checking}
          onClick={() => void handleCheck()}
          className="inline-flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-full bg-[var(--m3-surface-high)] px-3.5 text-xs font-semibold text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-highest)] disabled:opacity-50 cursor-pointer"
        >
          {checking ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
          ) : (
            <RefreshCw className="h-3.5 w-3.5" />
          )}
          <span>{checking ? "Checking…" : "Check for New Chapters"}</span>
        </button>
      )}

      {!updating && checkResult && checkResult.newChaptersCount === 0 && (
        <span className="m3-display-num inline-flex items-center gap-1 text-[var(--m3-on-surface-variant)]">
          <CheckCircle2 className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
          <span>Up to date ({checkResult.remoteChapters.toLocaleString()} chapters)</span>
        </span>
      )}

      {!updating && checkResult && checkResult.newChaptersCount > 0 && (
        <div className="inline-flex flex-wrap items-center gap-2">
          <span className="m3-display-num font-medium text-[var(--m3-primary)]">
            +{checkResult.newChaptersCount.toLocaleString()} new{" "}
            {checkResult.newChaptersCount === 1 ? "chapter" : "chapters"} available
          </span>
          <button
            type="button"
            onClick={() => void handleApplyUpdate()}
            className="inline-flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-full bg-[var(--m3-primary)] px-3.5 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 cursor-pointer"
          >
            <Download className="h-3.5 w-3.5" />
            <span>Download +{checkResult.newChaptersCount}</span>
          </button>
        </div>
      )}

      {updating && (
        <div className="inline-flex flex-wrap items-center gap-2">
          <span className="m3-display-num inline-flex items-center gap-1.5 text-[var(--m3-on-surface)]">
            <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--m3-primary)]" />
            <span>
              {progress?.stage === "awaiting_verification"
                ? "Waiting for site verification…"
                : progress && progress.total > 0
                  ? `Updating (${progress.current}/${progress.total})…`
                  : "Updating EPUB…"}
            </span>
          </span>
          <button
            type="button"
            onClick={() => void handleCancel()}
            className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded-full bg-[var(--m3-surface-high)] px-2.5 text-xs font-medium text-[var(--m3-error)] hover:bg-[var(--m3-surface-highest)] cursor-pointer"
          >
            <XCircle className="h-3.5 w-3.5" />
            <span>Cancel</span>
          </button>
        </div>
      )}

      {!updating && updateResult && (
        <span className="m3-display-num inline-flex items-center gap-1 font-medium text-[var(--m3-primary)]">
          <CheckCircle2 className="h-3.5 w-3.5" />
          <span>
            Updated (+{updateResult.newChaptersAdded.toLocaleString()},{" "}
            {updateResult.totalChapters.toLocaleString()} total)
          </span>
        </span>
      )}

      {error && (
        <span className="inline-flex items-center gap-1 text-[var(--m3-error)]" role="alert">
          <AlertCircle className="h-3.5 w-3.5 shrink-0" />
          <span>{error}</span>
        </span>
      )}
    </div>
  );
}
