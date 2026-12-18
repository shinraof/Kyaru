import { useEffect, useState } from "react";
import { AlertTriangle, CheckCircle2, Loader2, Sparkles, Trash2, X } from "lucide-react";
import type {
  AppServices,
  BulkSentenceActionResult,
  SentenceCleanupPreset,
  SentenceCleanupPreviewResponse,
} from "../services/types";

interface SentenceCleanupModalProps {
  services: AppServices;
  workUid?: string | null;
  onClose: () => void;
  onCleaned: () => void;
}

const PRESETS: Array<{
  id: SentenceCleanupPreset;
  label: string;
  description: string;
}> = [
  {
    id: "consecutive_duplicates",
    label: "Consecutive OCR Duplicates",
    description: "Repeated identical lines within the same session and time window.",
  },
  {
    id: "exact_duplicates",
    label: "All Exact Duplicates",
    description: "Keep the earliest occurrence and remove repeated identical lines.",
  },
  {
    id: "punctuation_only",
    label: "Punctuation & Symbols Only",
    description: "Lines with 0 Japanese/alphanumeric characters (e.g. ……！？).",
  },
  {
    id: "short_noise",
    label: "Ultra-Short Fragments",
    description: "Lines at or below a configurable character length threshold.",
  },
];

export function SentenceCleanupModal({
  services,
  workUid,
  onClose,
  onCleaned,
}: SentenceCleanupModalProps) {
  const [preset, setPreset] = useState<SentenceCleanupPreset>("consecutive_duplicates");
  const [windowSeconds, setWindowSeconds] = useState(60);
  const [maxChars, setMaxChars] = useState(2);
  const [loading, setLoading] = useState(false);
  const [executing, setExecuting] = useState(false);
  const [preview, setPreview] = useState<SentenceCleanupPreviewResponse | null>(null);
  const [result, setResult] = useState<BulkSentenceActionResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    setLoading(true);
    setError(null);
    setResult(null);
    void services
      .previewSentenceCleanup({
        preset,
        workUid: workUid ?? null,
        windowSeconds,
        maxChars,
      })
      .then((res) => {
        if (active) setPreview(res);
      })
      .catch((err) => {
        if (active) setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [services, preset, workUid, windowSeconds, maxChars]);

  const handleConfirmDelete = async () => {
    if (!preview || preview.matchingUids.length === 0) return;
    setExecuting(true);
    setError(null);
    try {
      const res = await services.bulkModifySentences({
        action: "delete",
        sentenceUids: preview.matchingUids,
      });
      setResult(res);
      onCleaned();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setExecuting(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-[1px]"
      onClick={onClose}
    >
      <div
        className="flex max-h-[86vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-5 py-4">
          <div className="flex items-center gap-2.5">
            <Sparkles className="h-4 w-4 text-[var(--m3-primary)]" />
            <div>
              <h2 className="text-sm font-semibold text-[var(--text-primary)]">
                Sentence Corpus Cleanup
              </h2>
              <p className="text-xs text-[var(--text-muted)]">
                Dry-run scan before deletion; automatically creates a safety backup and recalculates affected session totals.
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
            aria-label="Close cleanup modal"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="min-h-0 flex-1 space-y-4 overflow-y-auto p-5">
          {error && (
            <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-2.5 text-xs text-rose-300">
              {error}
            </div>
          )}

          {result ? (
            <div className="space-y-3 rounded-xl border border-[var(--m3-success)]/30 bg-[var(--m3-success)]/10 p-4">
              <div className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
                <CheckCircle2 className="h-4 w-4 text-[var(--m3-success)]" />
                Cleanup Applied
              </div>
              <p className="text-xs text-[var(--text-secondary)]">
                Removed{" "}
                <span className="font-mono font-semibold tabular-nums">
                  {result.affectedSentences.toLocaleString()}
                </span>{" "}
                sentence{result.affectedSentences === 1 ? "" : "s"} across{" "}
                <span className="font-mono font-semibold tabular-nums">
                  {result.affectedSessions.toLocaleString()}
                </span>{" "}
                session{result.affectedSessions === 1 ? "" : "s"} and scheduled daily rollup updates.
              </p>
            </div>
          ) : (
            <>
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                {PRESETS.map((p) => (
                  <button
                    key={p.id}
                    type="button"
                    onClick={() => setPreset(p.id)}
                    className={`rounded-xl border p-3 text-left transition-colors ${
                      preset === p.id
                        ? "border-[var(--m3-primary)] bg-[var(--m3-primary)]/10"
                        : "border-[var(--border-subtle)] bg-[var(--surface-1)] hover:bg-[var(--surface-hover)]"
                    }`}
                  >
                    <div className="text-xs font-semibold text-[var(--text-primary)]">
                      {p.label}
                    </div>
                    <div className="mt-0.5 text-[11px] text-[var(--text-muted)]">
                      {p.description}
                    </div>
                  </button>
                ))}
              </div>

              {preset === "consecutive_duplicates" && (
                <label className="flex items-center gap-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-4 py-2.5 text-xs text-[var(--text-secondary)]">
                  <span>Duplicate window (seconds):</span>
                  <input
                    type="number"
                    min={1}
                    max={3600}
                    value={windowSeconds}
                    onChange={(e) => setWindowSeconds(Math.max(1, Number(e.target.value) || 60))}
                    className="w-24 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2 py-1 font-mono text-xs tabular-nums text-[var(--text-primary)]"
                  />
                </label>
              )}

              {preset === "short_noise" && (
                <label className="flex items-center gap-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-4 py-2.5 text-xs text-[var(--text-secondary)]">
                  <span>Max cleaned characters:</span>
                  <input
                    type="number"
                    min={0}
                    max={20}
                    value={maxChars}
                    onChange={(e) => setMaxChars(Math.max(0, Number(e.target.value) || 0))}
                    className="w-20 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2 py-1 font-mono text-xs tabular-nums text-[var(--text-primary)]"
                  />
                </label>
              )}

              {loading ? (
                <div className="flex h-32 items-center justify-center">
                  <Loader2 className="h-5 w-5 animate-spin text-[var(--m3-primary)]" />
                </div>
              ) : preview ? (
                <div className="space-y-3">
                  <div className="grid grid-cols-3 gap-3">
                    <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
                      <div className="text-[11px] text-[var(--text-muted)]">Matching Lines</div>
                      <div className="mt-0.5 font-mono text-base font-semibold tabular-nums text-[var(--text-primary)]">
                        {preview.matchingCount.toLocaleString()}
                      </div>
                    </div>
                    <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
                      <div className="text-[11px] text-[var(--text-muted)]">Chars Removed</div>
                      <div className="mt-0.5 font-mono text-base font-semibold tabular-nums text-[var(--m3-warning)]">
                        {preview.totalCharsRemoved.toLocaleString()}
                      </div>
                    </div>
                    <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
                      <div className="text-[11px] text-[var(--text-muted)]">Affected Sessions</div>
                      <div className="mt-0.5 font-mono text-base font-semibold tabular-nums text-[var(--text-secondary)]">
                        {preview.affectedSessions.toLocaleString()}
                      </div>
                    </div>
                  </div>

                  {preview.samples.length === 0 ? (
                    <div className="rounded-xl border border-dashed border-[var(--border-subtle)] py-8 text-center text-xs text-[var(--text-muted)]">
                      No sentences matched this cleanup preset. Your corpus looks clean!
                    </div>
                  ) : (
                    <div>
                      <div className="mb-1.5 flex items-center gap-1.5 text-xs text-[var(--text-secondary)]">
                        <AlertTriangle className="h-3.5 w-3.5 text-[var(--m3-warning)]" />
                        Sample matches ({Math.min(preview.samples.length, 25)} of{" "}
                        {preview.matchingCount.toLocaleString()})
                      </div>
                      <div className="max-h-[210px] divide-y divide-[var(--border-subtle)] overflow-y-auto rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)]">
                        {preview.samples.map((s) => (
                          <div key={s.uid} className="px-3 py-2 text-xs">
                            <div className="flex items-center justify-between text-[11px] text-[var(--text-muted)]">
                              <span>
                                {s.workTitle} · {s.logicalDate}
                              </span>
                              <span className="font-mono tabular-nums">
                                {s.cleanedCharCount} chars · {s.reason}
                              </span>
                            </div>
                            <div className="mt-0.5 truncate text-[var(--text-primary)]">
                              {s.rawText}
                            </div>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}
                </div>
              ) : null}
            </>
          )}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-[var(--border-subtle)] bg-[var(--surface-1)] px-5 py-3">
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border border-[var(--border-subtle)] px-3 py-1.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
          >
            {result ? "Done" : "Cancel"}
          </button>
          {!result && (
            <button
              type="button"
              disabled={!preview || preview.matchingCount === 0 || executing}
              onClick={() => void handleConfirmDelete()}
              className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-3.5 py-1.5 text-xs font-medium text-white transition-opacity hover:bg-rose-500 disabled:opacity-45"
            >
              {executing ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Trash2 className="h-3.5 w-3.5" />
              )}
              Delete {preview ? preview.matchingCount.toLocaleString() : 0} Matching Lines
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
