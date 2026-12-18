import { useEffect, useState } from "react";
import {
  ArrowUpRight,
  BookmarkCheck,
  Check,
  Copy,
  Loader2,
  MessageSquareText,
  X,
} from "lucide-react";
import type {
  AppServices,
  SentenceContextResponse,
  SentenceRecord,
  SentenceSortBy,
} from "../services/types";

export interface SentenceDrawerFilter {
  title: string;
  subtitle?: string;
  sentenceUid?: string;
  kanjiChar?: string;
  wordHeadword?: string;
  wordReading?: string;
  workUid?: string | null;
}

interface SentenceContextDrawerProps {
  services: AppServices;
  filter: SentenceDrawerFilter | null;
  familiarityMinOccurrences: number | null;
  onClose: () => void;
  onOpenInExplorer: (opts: {
    kanjiChar?: string;
    wordHeadword?: string;
    wordReading?: string;
    query?: string;
  }) => void;
}

function formatTime(tsMs: number): string {
  const d = new Date(tsMs);
  if (Number.isNaN(d.getTime())) return "";
  return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

function highlightMatches(text: string, needle?: string): React.ReactNode {
  const q = needle?.trim();
  if (!q) return text;
  const parts = text.split(q);
  if (parts.length === 1) return text;
  return parts.map((part, i) => (
    <span key={i}>
      {part}
      {i < parts.length - 1 && (
        <mark className="rounded bg-[var(--m3-primary)]/25 px-0.5 text-[var(--text-primary)]">
          {q}
        </mark>
      )}
    </span>
  ));
}

export function SentenceContextDrawer({
  services,
  filter,
  familiarityMinOccurrences,
  onClose,
  onOpenInExplorer,
}: SentenceContextDrawerProps) {
  const [sortBy, setSortBy] = useState<SentenceSortBy>("i1_first");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [sentences, setSentences] = useState<SentenceRecord[]>([]);
  const [totalCount, setTotalCount] = useState(0);
  const [expandedUid, setExpandedUid] = useState<string | null>(null);
  const [contextMap, setContextMap] = useState<Record<string, SentenceContextResponse>>({});
  const [loadingCtxUid, setLoadingCtxUid] = useState<string | null>(null);
  const [copiedUid, setCopiedUid] = useState<string | null>(null);

  useEffect(() => {
    if (!filter) return;
    let active = true;
    setLoading(true);
    setError(null);
    setContextMap({});

    if (filter.sentenceUid) {
      setExpandedUid(filter.sentenceUid);
      void services
        .getSentenceContext(filter.sentenceUid, 3, familiarityMinOccurrences)
        .then((ctx) => {
          if (!active) return;
          setSentences([ctx.target]);
          setTotalCount(1);
          setContextMap({ [ctx.target.uid]: ctx });
        })
        .catch((err) => {
          if (!active) return;
          setError(err instanceof Error ? err.message : String(err));
        })
        .finally(() => {
          if (active) setLoading(false);
        });
    } else {
      setExpandedUid(null);
      void services
        .searchSentences({
          kanjiChar: filter.kanjiChar ?? null,
          wordHeadword: filter.wordHeadword ?? null,
          wordReading: filter.wordReading ?? null,
          workUid: filter.workUid ?? null,
          familiarityMinOccurrences,
          sortBy,
          limit: 100,
          offset: 0,
        })
        .then((res) => {
          if (!active) return;
          setSentences(res.items);
          setTotalCount(res.totalCount);
        })
        .catch((err) => {
          if (!active) return;
          setError(err instanceof Error ? err.message : String(err));
        })
        .finally(() => {
          if (active) setLoading(false);
        });
    }

    return () => {
      active = false;
    };
  }, [services, filter, sortBy, familiarityMinOccurrences]);

  if (!filter) return null;

  const handleToggleContext = async (uid: string) => {
    if (expandedUid === uid) {
      setExpandedUid(null);
      return;
    }
    setExpandedUid(uid);
    if (contextMap[uid]) return;
    setLoadingCtxUid(uid);
    try {
      const ctx = await services.getSentenceContext(uid, 2, familiarityMinOccurrences);
      setContextMap((prev) => ({ ...prev, [uid]: ctx }));
    } finally {
      setLoadingCtxUid(null);
    }
  };

  const handleCopy = async (uid: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedUid(uid);
      setTimeout(() => setCopiedUid((cur) => (cur === uid ? null : cur)), 1500);
    } catch {
      // Clipboard may be unavailable in restricted contexts
    }
  };

  const highlightNeedle = filter.wordHeadword || filter.kanjiChar;

  return (
    <div
      className="fixed inset-0 z-50 flex justify-end bg-black/50 backdrop-blur-[1px]"
      onClick={onClose}
    >
      <aside
        className="flex h-full w-full max-w-2xl flex-col border-l border-[var(--border-subtle)] bg-[var(--bg-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-start justify-between gap-3 border-b border-[var(--border-subtle)] px-5 py-4">
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <MessageSquareText className="h-4 w-4 shrink-0 text-[var(--m3-primary)]" />
              <h2 className="truncate text-base font-semibold text-[var(--text-primary)]">
                {filter.title}
              </h2>
            </div>
            <p className="mt-0.5 text-xs text-[var(--text-muted)]">
              {filter.subtitle ??
                `${totalCount.toLocaleString()} stored sentence${totalCount === 1 ? "" : "s"} in corpus`}
            </p>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            {!filter.sentenceUid && (
              <button
                type="button"
                onClick={() => {
                  onOpenInExplorer({
                    kanjiChar: filter.kanjiChar,
                    wordHeadword: filter.wordHeadword,
                    wordReading: filter.wordReading,
                  });
                  onClose();
                }}
                className="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
              >
                Open in Explorer
                <ArrowUpRight className="h-3.5 w-3.5" />
              </button>
            )}
            <button
              type="button"
              onClick={onClose}
              className="rounded-lg p-1.5 text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
              aria-label="Close sentence drawer"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        {!filter.sentenceUid && (
          <div className="flex items-center justify-between border-b border-[var(--border-subtle)] bg-[var(--surface-1)] px-5 py-2.5 text-xs">
            <span className="font-mono tabular-nums text-[var(--text-muted)]">
              Showing {sentences.length.toLocaleString()} of {totalCount.toLocaleString()}
            </span>
            <label className="flex items-center gap-2 text-[var(--text-secondary)]">
              <span>Order:</span>
              <select
                value={sortBy}
                onChange={(e) => setSortBy(e.target.value as SentenceSortBy)}
                className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2 py-1 text-xs text-[var(--text-primary)]"
              >
                <option value="i1_first">i+1 First (Best Examples)</option>
                <option value="easiest">Easiest First</option>
                <option value="newest">Most Recent</option>
                <option value="oldest">Oldest First</option>
              </select>
            </label>
          </div>
        )}

        <div className="min-h-0 flex-1 overflow-y-auto p-5">
          {loading ? (
            <div className="flex h-40 items-center justify-center">
              <Loader2 className="h-5 w-5 animate-spin text-[var(--m3-primary)]" />
            </div>
          ) : error ? (
            <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 p-4 text-xs text-rose-300">
              {error}
            </div>
          ) : sentences.length === 0 ? (
            <div className="rounded-xl border border-dashed border-[var(--border-subtle)] py-12 text-center text-xs text-[var(--text-muted)]">
              No stored sentences matched this selection yet.
            </div>
          ) : (
            <div className="space-y-3">
              {sentences.map((s) => {
                const isExpanded = expandedUid === s.uid;
                const ctx = contextMap[s.uid];
                const bucketColor =
                  s.readabilityBucket === "i0"
                    ? "var(--m3-success)"
                    : s.readabilityBucket === "i1"
                      ? "var(--m3-primary)"
                      : s.readabilityBucket === "i2_3"
                        ? "var(--m3-warning)"
                        : "var(--text-muted)";

                return (
                  <article
                    key={s.uid}
                    className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3.5"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-[var(--text-muted)]">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-medium text-[var(--text-secondary)]">
                          {s.workTitle}
                          {s.unitLabel ? ` · ${s.unitLabel}` : ""}
                        </span>
                        <span className="font-mono tabular-nums">
                          {s.logicalDate} {formatTime(s.timestampMs)}
                        </span>
                        <span className="font-mono tabular-nums">
                          {s.cleanedCharCount} chars
                        </span>
                      </div>

                      <div className="flex items-center gap-2">
                        <span
                          style={{ color: bucketColor }}
                          className="font-mono text-[11px] font-semibold"
                        >
                          {s.readabilityBucket === "i0"
                            ? "i+0"
                            : s.readabilityBucket === "i1"
                              ? "i+1"
                              : s.readabilityBucket === "i2_3"
                                ? `${s.unknownWordCount} unk`
                                : s.readabilityBucket === "i4_plus"
                                  ? `${s.unknownWordCount} unk`
                                  : "pending"}
                        </span>
                        {s.isMined && (
                          <span
                            title={
                              s.ankiNoteIds.length > 0
                                ? `Anki Note ID: ${s.ankiNoteIds.join(", ")}`
                                : "Mined in Anki"
                            }
                            className="inline-flex items-center gap-1 font-medium text-[var(--m3-success)]"
                          >
                            <BookmarkCheck className="h-3.5 w-3.5" />
                            Mined
                          </span>
                        )}
                        <button
                          type="button"
                          onClick={() => void handleCopy(s.uid, s.rawText)}
                          className="rounded p-1 text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
                          title="Copy sentence"
                        >
                          {copiedUid === s.uid ? (
                            <Check className="h-3.5 w-3.5 text-[var(--m3-success)]" />
                          ) : (
                            <Copy className="h-3.5 w-3.5" />
                          )}
                        </button>
                      </div>
                    </div>

                    <p className="mt-2 text-sm leading-relaxed text-[var(--text-primary)]">
                      {highlightMatches(s.rawText, highlightNeedle)}
                    </p>

                    {s.unknownWords.length > 0 && (
                      <div className="mt-2.5 flex flex-wrap items-center gap-1.5 text-[11px]">
                        <span className="text-[var(--text-muted)]">Unknown:</span>
                        {s.unknownWords.map((w) => (
                          <button
                            key={`${w.headword}:${w.reading}`}
                            type="button"
                            onClick={() => {
                              onOpenInExplorer({
                                wordHeadword: w.headword,
                                wordReading: w.reading,
                              });
                              onClose();
                            }}
                            title={`${w.headword} (${w.reading || w.pos}) · ${w.lookupCount} lookups · ${w.occurrenceCount} seen`}
                            className="rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-1.5 py-0.5 text-[var(--text-primary)] hover:border-[var(--m3-primary)]"
                          >
                            {w.headword}
                            {w.reading && w.reading !== w.headword ? (
                              <span className="ml-1 text-[var(--text-muted)]">
                                ({w.reading})
                              </span>
                            ) : null}
                          </button>
                        ))}
                      </div>
                    )}

                    {s.ankiNoteIds.length > 0 && (
                      <div className="mt-2 font-mono text-[10px] tabular-nums text-[var(--text-muted)]">
                        Anki Note{s.ankiNoteIds.length > 1 ? "s" : ""}:{" "}
                        {s.ankiNoteIds.join(", ")}
                      </div>
                    )}

                    <div className="mt-2.5 border-t border-[var(--border-subtle)] pt-2">
                      <button
                        type="button"
                        onClick={() => void handleToggleContext(s.uid)}
                        className="text-[11px] font-medium text-[var(--m3-primary)] hover:underline"
                      >
                        {isExpanded ? "Hide surrounding session lines" : "Show surrounding session context"}
                      </button>

                      {isExpanded && (
                        <div className="mt-2 space-y-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-2.5 text-xs">
                          {loadingCtxUid === s.uid ? (
                            <div className="flex items-center gap-2 text-[var(--text-muted)]">
                              <Loader2 className="h-3.5 w-3.5 animate-spin" />
                              Loading dialogue context…
                            </div>
                          ) : ctx ? (
                            <>
                              {ctx.before.map((b) => (
                                <div key={b.uid} className="text-[var(--text-muted)]">
                                  <span className="mr-2 font-mono text-[10px] tabular-nums">
                                    {formatTime(b.timestampMs)}
                                  </span>
                                  {b.rawText}
                                </div>
                              ))}
                              <div className="rounded bg-[var(--m3-primary)]/12 px-2 py-1 font-medium text-[var(--text-primary)]">
                                <span className="mr-2 font-mono text-[10px] tabular-nums text-[var(--m3-primary)]">
                                  {formatTime(ctx.target.timestampMs)}
                                </span>
                                {ctx.target.rawText}
                              </div>
                              {ctx.after.map((a) => (
                                <div key={a.uid} className="text-[var(--text-muted)]">
                                  <span className="mr-2 font-mono text-[10px] tabular-nums">
                                    {formatTime(a.timestampMs)}
                                  </span>
                                  {a.rawText}
                                </div>
                              ))}
                              {ctx.before.length === 0 && ctx.after.length === 0 && (
                                <div className="text-[11px] text-[var(--text-muted)]">
                                  No adjacent lines recorded in this session.
                                </div>
                              )}
                            </>
                          ) : null}
                        </div>
                      )}
                    </div>
                  </article>
                );
              })}
            </div>
          )}
        </div>
      </aside>
    </div>
  );
}
