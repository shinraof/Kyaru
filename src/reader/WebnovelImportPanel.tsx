import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  AlertCircle,
  BookOpen,
  CheckCircle2,
  Download,
  Globe,
  Loader2,
  RotateCcw,
  ShieldCheck,
  XCircle,
} from "lucide-react";
import type {
  AppServices,
  WebnovelDownloadResult,
  WebnovelInspectResult,
  WebnovelProgressEvent,
  WebnovelProvider,
  WorkSummary,
} from "../services/types";

export interface WebnovelImportPanelProps {
  services: AppServices;
  existingWorks: WorkSummary[];
  onImported: () => void;
  onOpenReader: (workUid: string, unitUid: string) => void;
  onClose: () => void;
}

export function formatWebnovelProviderName(
  provider: WebnovelProvider | string | null | undefined,
): string {
  switch ((provider ?? "").toLowerCase()) {
    case "hameln":
      return "Hameln";
    case "narou":
      return "Shousetsuka ni Narou";
    case "narou18":
      return "Narou (R18)";
    default:
      return "Web Novel";
  }
}

export function WebnovelImportPanel({
  services,
  existingWorks,
  onImported,
  onOpenReader,
  onClose,
}: WebnovelImportPanelProps) {
  const [urlInput, setUrlInput] = useState("");
  const [inspecting, setInspecting] = useState(false);
  const [preview, setPreview] = useState<WebnovelInspectResult | null>(null);

  const [workTitle, setWorkTitle] = useState("");
  const [subcategory, setSubcategory] = useState("Web Novel");
  const [targetWorkUid, setTargetWorkUid] = useState<string>("");
  const [includeNotes, setIncludeNotes] = useState(true);

  const [downloading, setDownloading] = useState(false);
  const [activeJobId, setActiveJobId] = useState<string | null>(null);
  const activeJobIdRef = useRef<string | null>(null);
  const [progress, setProgress] = useState<WebnovelProgressEvent | null>(null);
  const [result, setResult] = useState<WebnovelDownloadResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [canResume, setCanResume] = useState(false);

  const readingWorks = existingWorks.filter((w) => w.category === "Reading");

  useEffect(() => {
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
  }, [services]);

  const handleInspect = async (e?: FormEvent) => {
    e?.preventDefault();
    const trimmed = urlInput.trim();
    if (!trimmed) {
      setError("Enter a Hameln or Narou web novel URL.");
      return;
    }
    setInspecting(true);
    setError(null);
    setResult(null);
    setCanResume(false);
    setProgress(null);

    try {
      const inspected = await services.inspectWebnovelUrl(trimmed);
      setPreview(inspected);
      setWorkTitle(inspected.matchedWorkTitle ?? inspected.title);
      setTargetWorkUid(inspected.matchedWorkUid ?? "");
      setIncludeNotes(inspected.existingIncludeNotes ?? true);
      if (inspected.matchedWorkUid) {
        const matched = readingWorks.find((w) => w.uid === inspected.matchedWorkUid);
        if (matched?.subcategory) {
          setSubcategory(matched.subcategory);
        }
      } else {
        setSubcategory("Web Novel");
      }
    } catch (err) {
      setPreview(null);
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setInspecting(false);
    }
  };

  const handleDownload = async () => {
    if (!preview) return;
    const jobId = `wn-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
    activeJobIdRef.current = jobId;
    setActiveJobId(jobId);
    setDownloading(true);
    setError(null);
    setCanResume(false);
    setResult(null);
    setProgress({
      jobId,
      stage: "inspecting",
      current: 0,
      total: preview.chapterCount,
      chapterTitle: null,
      message: "Preparing download…",
      workUid: targetWorkUid || null,
      unitUid: null,
    });

    try {
      const res = await services.downloadWebnovel({
        url: preview.canonicalUrl,
        jobId,
        workUid: targetWorkUid || null,
        workTitle: workTitle.trim() || preview.title,
        subcategory: subcategory.trim() || "Web Novel",
        includeNotes,
      });
      setResult(res);
      onImported();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(msg);
      setCanResume(true);
    } finally {
      setDownloading(false);
      activeJobIdRef.current = null;
      setActiveJobId(null);
    }
  };

  const handleCancelDownload = async () => {
    if (!activeJobId) return;
    try {
      await services.cancelWebnovelJob(activeJobId);
    } catch {
      // best effort cancellation
    }
  };

  const handleReset = () => {
    setUrlInput("");
    setPreview(null);
    setResult(null);
    setProgress(null);
    setError(null);
    setCanResume(false);
    setWorkTitle("");
    setSubcategory("Web Novel");
    setTargetWorkUid("");
    setIncludeNotes(true);
  };

  const pct =
    progress && progress.total > 0
      ? Math.max(0, Math.min(100, Math.round((progress.current / progress.total) * 100)))
      : 0;

  const isUpdatingMatched = Boolean(
    preview?.matchedWorkUid && targetWorkUid === preview.matchedWorkUid,
  );

  return (
    <div className="space-y-4">
      {/* URL Input Row */}
      <form onSubmit={(e) => void handleInspect(e)} className="space-y-1.5">
        <label
          htmlFor="webnovel-url-input"
          className="block text-xs font-medium text-[var(--m3-on-surface-variant)]"
        >
          Web Novel URL
        </label>
        <div className="flex flex-col gap-2 sm:flex-row">
          <div className="relative flex-1">
            <Globe className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-[var(--m3-on-surface-variant)]" />
            <input
              id="webnovel-url-input"
              type="url"
              value={urlInput}
              disabled={inspecting || downloading}
              onChange={(e) => {
                setUrlInput(e.target.value);
                if (error) setError(null);
              }}
              placeholder="https://syosetu.org/novel/432227/ or https://ncode.syosetu.com/n1234ab/"
              className="h-10 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] pl-9 pr-3 text-sm text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)]/60 focus:border-[var(--m3-primary)] focus:outline-none disabled:opacity-60"
            />
          </div>
          <button
            type="submit"
            disabled={inspecting || downloading || !urlInput.trim()}
            className="inline-flex h-10 shrink-0 items-center justify-center gap-1.5 whitespace-nowrap rounded-xl bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
          >
            {inspecting ? (
              <>
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                <span>Inspecting…</span>
              </>
            ) : (
              <span>Inspect</span>
            )}
          </button>
        </div>
        <p className="text-xs text-[var(--m3-on-surface-variant)]">
          Supports Hameln (syosetu.org) and Shousetsuka ni Narou (ncode.syosetu.com &amp; R18 novel18.syosetu.com).
        </p>
      </form>

      {/* Site Verification Notice */}
      {progress?.stage === "awaiting_verification" && downloading && (
        <div
          role="status"
          className="flex items-start gap-2.5 rounded-xl bg-[var(--m3-surface-high)] px-3.5 py-3 text-xs text-[var(--m3-on-surface)]"
        >
          <ShieldCheck className="mt-0.5 h-4 w-4 shrink-0 text-[var(--m3-primary)]" />
          <div className="space-y-0.5">
            <p className="font-semibold">Site verification required</p>
            <p className="text-[var(--m3-on-surface-variant)]">
              {progress.message ||
                "Complete the check in the “Kyaru — Site Verification” window to continue downloading."}
            </p>
          </div>
        </div>
      )}

      {/* Error Notice */}
      {error && (
        <div
          role="alert"
          className="flex items-start justify-between gap-3 rounded-xl bg-[var(--m3-error)]/12 px-3.5 py-3 text-xs text-[var(--m3-error)]"
        >
          <div className="flex items-start gap-2">
            <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" />
            <span>{error}</span>
          </div>
          {canResume && preview && !downloading && (
            <button
              type="button"
              onClick={() => void handleDownload()}
              className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-lg bg-[var(--m3-surface-high)] px-2.5 py-1 text-xs font-semibold text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-highest)] cursor-pointer"
            >
              <RotateCcw className="h-3 w-3" />
              <span>Resume</span>
            </button>
          )}
        </div>
      )}

      {/* Completed State */}
      {result && !downloading && (
        <div className="space-y-3 border-t border-[var(--m3-outline-variant)]/40 pt-4">
          <div className="flex items-start gap-2.5 text-sm text-[var(--m3-on-surface)]">
            <CheckCircle2 className="mt-0.5 h-5 w-5 shrink-0 text-[var(--m3-primary)]" />
            <div className="space-y-0.5">
              <p className="font-semibold">{result.title}</p>
              <p className="m3-display-num text-xs text-[var(--m3-on-surface-variant)]">
                {result.createdWork
                  ? `Imported ${result.totalChapters.toLocaleString()} chapters as a single EPUB.`
                  : result.newChaptersAdded > 0
                    ? `Added ${result.newChaptersAdded.toLocaleString()} new chapters (${result.totalChapters.toLocaleString()} total).`
                    : `Rebuilt EPUB with ${result.totalChapters.toLocaleString()} chapters.`}
              </p>
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
            <button
              type="button"
              onClick={handleReset}
              className="inline-flex h-9 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-full bg-[var(--m3-surface-high)] px-4 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-highest)] cursor-pointer"
            >
              <span>Import Another</span>
            </button>
            <button
              type="button"
              onClick={() => onOpenReader(result.workUid, result.unitUid)}
              className="inline-flex h-9 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 cursor-pointer"
            >
              <BookOpen className="h-3.5 w-3.5" />
              <span>Read Now</span>
            </button>
          </div>
        </div>
      )}

      {/* Preview + Import Configuration */}
      {preview && !result && (
        <div className="space-y-4 border-t border-[var(--m3-outline-variant)]/40 pt-4">
          {/* Quiet inline metadata (zero-pill discipline) */}
          <div className="space-y-1">
            <div className="m3-display-num flex flex-wrap items-center gap-x-2 gap-y-0.5 text-xs text-[var(--m3-on-surface-variant)]">
              <span className="font-semibold text-[var(--m3-primary)]">
                {formatWebnovelProviderName(preview.provider)}
              </span>
              <span aria-hidden="true">·</span>
              <span>
                {preview.isShortStory
                  ? "Short story"
                  : `${preview.chapterCount.toLocaleString()} ${preview.chapterCount === 1 ? "chapter" : "chapters"}`}
              </span>
              {preview.status && (
                <>
                  <span aria-hidden="true">·</span>
                  <span>{preview.status}</span>
                </>
              )}
              {preview.author && (
                <>
                  <span aria-hidden="true">·</span>
                  <span>{preview.author}</span>
                </>
              )}
            </div>
            <h3 className="text-base font-semibold text-[var(--m3-on-surface)]">
              {preview.title}
            </h3>
            {preview.description && (
              <p className="line-clamp-3 text-xs leading-relaxed text-[var(--m3-on-surface-variant)]">
                {preview.description}
              </p>
            )}
          </div>

          {preview.matchedWorkUid && (
            <p className="m3-display-num rounded-xl bg-[var(--m3-surface-high)] px-3 py-2 text-xs text-[var(--m3-on-surface-variant)]">
              Matched existing library work{" "}
              <strong className="font-semibold text-[var(--m3-on-surface)]">
                {preview.matchedWorkTitle}
              </strong>
              {preview.existingChapterCount !== null
                ? ` (${preview.existingChapterCount.toLocaleString()} local → ${preview.chapterCount.toLocaleString()} remote)`
                : ""}
              . Your reading progress will be preserved.
            </p>
          )}

          {/* Editable import options */}
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div className="space-y-1">
              <label
                htmlFor="webnovel-work-title"
                className="block text-xs font-medium text-[var(--m3-on-surface-variant)]"
              >
                Title
              </label>
              <input
                id="webnovel-work-title"
                type="text"
                value={workTitle}
                disabled={downloading}
                onChange={(e) => setWorkTitle(e.target.value)}
                className="h-9 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-3 text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none disabled:opacity-60"
              />
            </div>

            <div className="space-y-1">
              <label
                htmlFor="webnovel-subcategory"
                className="block text-xs font-medium text-[var(--m3-on-surface-variant)]"
              >
                Subcategory
              </label>
              <input
                id="webnovel-subcategory"
                type="text"
                value={subcategory}
                disabled={downloading}
                onChange={(e) => setSubcategory(e.target.value)}
                className="h-9 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-3 text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none disabled:opacity-60"
              />
            </div>

            <div className="space-y-1 sm:col-span-2">
              <label
                htmlFor="webnovel-target-work"
                className="block text-xs font-medium text-[var(--m3-on-surface-variant)]"
              >
                Library Work
              </label>
              <select
                id="webnovel-target-work"
                value={targetWorkUid}
                disabled={downloading}
                onChange={(e) => setTargetWorkUid(e.target.value)}
                className="h-9 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-3 text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none disabled:opacity-60"
              >
                <option value="">Create new Reading work (single EPUB)</option>
                {readingWorks.map((w) => (
                  <option key={w.uid} value={w.uid}>
                    {w.variant ? `${w.title} (${w.variant})` : w.title}
                  </option>
                ))}
              </select>
            </div>
          </div>

          {/* Confirmed per-import preface/afterword toggle */}
          <label className="flex cursor-pointer items-center gap-2.5 text-xs text-[var(--m3-on-surface)]">
            <input
              type="checkbox"
              checked={includeNotes}
              disabled={downloading}
              onChange={(e) => setIncludeNotes(e.target.checked)}
              className="h-4 w-4 rounded border-[var(--m3-outline-variant)] accent-[var(--m3-primary)]"
            />
            <span>Include chapter prefaces &amp; afterwords (前書き・後書き)</span>
          </label>

          {/* Active Download Progress */}
          {downloading && progress && (
            <div className="space-y-2 border-t border-[var(--m3-outline-variant)]/40 pt-3">
              <div className="flex items-center justify-between gap-2 text-xs">
                <span className="truncate font-medium text-[var(--m3-on-surface)]">
                  {progress.stage === "downloading"
                    ? progress.chapterTitle
                      ? `Downloading: ${progress.chapterTitle}`
                      : "Downloading chapters…"
                    : progress.stage === "building"
                      ? "Building EPUB 3…"
                      : progress.stage === "importing"
                        ? "Saving to library…"
                        : progress.stage === "awaiting_verification"
                          ? "Waiting for site verification…"
                          : progress.message || "Preparing…"}
                </span>
                {progress.total > 0 && (
                  <span className="m3-display-num shrink-0 font-semibold text-[var(--m3-on-surface-variant)]">
                    {progress.current.toLocaleString()} / {progress.total.toLocaleString()}
                  </span>
                )}
              </div>
              <div className="h-2 w-full overflow-hidden rounded-full bg-[var(--m3-surface-high)]">
                <div
                  className="h-full rounded-full bg-[var(--m3-primary)] transition-all duration-200"
                  style={{ width: `${Math.max(4, pct)}%` }}
                />
              </div>
            </div>
          )}

          {/* Action Row */}
          <div className="flex items-center justify-end gap-2 pt-1">
            {downloading ? (
              <button
                type="button"
                onClick={() => void handleCancelDownload()}
                className="inline-flex h-9 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-full bg-[var(--m3-surface-high)] px-4 text-xs font-semibold text-[var(--m3-error)] transition hover:bg-[var(--m3-surface-highest)] cursor-pointer"
              >
                <XCircle className="h-3.5 w-3.5" />
                <span>Cancel</span>
              </button>
            ) : (
              <>
                <button
                  type="button"
                  onClick={onClose}
                  className="inline-flex h-9 shrink-0 items-center whitespace-nowrap rounded-full bg-[var(--m3-surface-high)] px-4 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-highest)] cursor-pointer"
                >
                  Close
                </button>
                <button
                  type="button"
                  onClick={() => void handleDownload()}
                  className="inline-flex h-9 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 cursor-pointer"
                >
                  <Download className="h-3.5 w-3.5" />
                  <span>{isUpdatingMatched ? "Update Existing Novel" : "Download & Import"}</span>
                </button>
              </>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
