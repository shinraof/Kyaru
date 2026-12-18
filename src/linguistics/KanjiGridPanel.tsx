import { useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowUpRight, Loader2, X } from "lucide-react";
import type {
  AppServices,
  KanjiDetailResponse,
  KanjiGridCell,
  KanjiSortPreset,
} from "../services/types";

interface KanjiGridPanelProps {
  services: AppServices;
  workUid?: string | null;
  cells: KanjiGridCell[];
  sortPreset: KanjiSortPreset;
  onSortChange: (sort: KanjiSortPreset) => void;
  onInspectKanjiSentences?: (character: string) => void;
  onInspectWordSentences?: (headword: string, reading?: string) => void;
}

const COLS = 10;

export function KanjiGridPanel({
  services,
  workUid,
  cells,
  sortPreset,
  onSortChange,
  onInspectKanjiSentences,
  onInspectWordSentences,
}: KanjiGridPanelProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const requestSeqRef = useRef(0);
  const [selectedChar, setSelectedChar] = useState<string | null>(null);
  const [detail, setDetail] = useState<KanjiDetailResponse | null>(null);
  const [loadingDetail, setLoadingDetail] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);

  const rows = useMemo(() => {
    const chunked: KanjiGridCell[][] = [];
    for (let i = 0; i < cells.length; i += COLS) {
      chunked.push(cells.slice(i, i + COLS));
    }
    return chunked;
  }, [cells]);

  const rowVirtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 56,
    overscan: 4,
  });

  useEffect(() => {
    if (!selectedChar) return;
    const reqId = ++requestSeqRef.current;
    setLoadingDetail(true);
    setDetailError(null);
    void services
      .getKanjiDetail(selectedChar, workUid)
      .then((res) => {
        if (requestSeqRef.current === reqId) {
          setDetail(res);
        }
      })
      .catch((err) => {
        if (requestSeqRef.current === reqId) {
          setDetailError(err instanceof Error ? err.message : String(err));
        }
      })
      .finally(() => {
        if (requestSeqRef.current === reqId) {
          setLoadingDetail(false);
        }
      });
  }, [services, selectedChar, workUid]);

  const handleInspect = (ch: string) => {
    setSelectedChar(ch);
  };

  return (
    <section className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-[var(--text-primary)]">
            Kanji Grid ({cells.length.toLocaleString()} unique)
          </h2>
          <p className="text-xs text-[var(--text-muted)]">
            Zipf √freq intensity shading with Anki maturity indicator; click any kanji for words &amp; sentences
          </p>
        </div>

        <select
          value={sortPreset}
          onChange={(e) => onSortChange(e.target.value as KanjiSortPreset)}
          className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1 text-xs text-[var(--text-primary)]"
        >
          <option value="frequency">Sort: Frequency</option>
          <option value="jlpt">Sort: JLPT (N5 → N1)</option>
          <option value="joyo">Sort: Jōyō Grade</option>
          <option value="anki_maturity">Sort: Anki Maturity</option>
          <option value="codepoint">Sort: Unicode</option>
        </select>
      </div>

      {cells.length === 0 ? (
        <div className="rounded-xl border border-dashed border-[var(--border-subtle)] py-10 text-center text-xs text-[var(--text-muted)]">
          No kanji occurrences tokenized yet. Ingest reading events or run NLP backfill.
        </div>
      ) : (
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
          <div
            ref={scrollRef}
            className="h-[320px] overflow-y-auto rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-2 lg:col-span-2"
          >
            <div
              style={{
                height: `${rowVirtualizer.getTotalSize()}px`,
                width: "100%",
                position: "relative",
              }}
            >
              {rowVirtualizer.getVirtualItems().map((vRow) => {
                const rowCells = rows[vRow.index];
                return (
                  <div
                    key={vRow.index}
                    style={{
                      position: "absolute",
                      top: 0,
                      left: 0,
                      width: "100%",
                      height: `${vRow.size}px`,
                      transform: `translateY(${vRow.start}px)`,
                    }}
                    className="grid grid-cols-10 gap-1.5 pb-1.5"
                  >
                    {rowCells.map((cell) => {
                      const alpha = (0.12 + cell.zipfIntensity * 0.58).toFixed(2);
                      const isSelected = selectedChar === cell.character;
                      const dotColor =
                        cell.ankiMaturity === "mature"
                          ? "bg-emerald-400"
                          : cell.ankiMaturity === "learning"
                            ? "bg-amber-400"
                            : "bg-transparent";
                      return (
                        <button
                          key={cell.character}
                          type="button"
                          onClick={() => void handleInspect(cell.character)}
                          title={`${cell.character} · ${cell.frequency} occurrences · Anki: ${cell.ankiMaturity}`}
                          style={{
                            backgroundColor: `color-mix(in srgb, var(--accent) ${Math.round(
                              Number(alpha) * 100,
                            )}%, transparent)`,
                          }}
                          className={`relative flex flex-col items-center justify-center rounded-lg border text-base font-medium transition-transform hover:scale-105 ${
                            isSelected
                              ? "border-[var(--accent)] ring-1 ring-[var(--accent)]"
                              : "border-[var(--border-subtle)]"
                          }`}
                        >
                          <span className="text-[var(--text-primary)]">{cell.character}</span>
                          <span className={`absolute top-1 right-1 h-1.5 w-1.5 rounded-full ${dotColor}`} />
                        </button>
                      );
                    })}
                  </div>
                );
              })}
            </div>
          </div>

          <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-4">
            {!selectedChar ? (
              <div className="flex h-full items-center justify-center text-center text-xs text-[var(--text-muted)]">
                Select a kanji from the grid to inspect matching vocabulary and source sentences.
              </div>
            ) : loadingDetail ? (
              <div className="flex h-full items-center justify-center">
                <Loader2 className="h-5 w-5 animate-spin text-[var(--accent)]" />
              </div>
            ) : detailError ? (
              <div className="flex h-full items-center justify-center text-center text-xs text-rose-400">
                {detailError}
              </div>
            ) : detail ? (
              <div className="flex h-[288px] flex-col">
                <div className="flex items-center justify-between border-b border-[var(--border-subtle)] pb-2">
                  <div className="flex flex-wrap items-baseline gap-2">
                    <span className="text-2xl font-bold text-[var(--text-primary)]">
                      {detail.character}
                    </span>
                    <span className="text-xs text-[var(--text-muted)]">
                      {detail.totalFrequency.toLocaleString()} occurrences
                    </span>
                    {detail.jlptLevel !== null && (
                      <span className="rounded bg-[var(--accent-soft)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--accent)]">
                        N{detail.jlptLevel}
                      </span>
                    )}
                    {detail.joyoGrade !== null && (
                      <span className="rounded bg-[var(--surface-2)] px-1.5 py-0.5 text-[10px] text-[var(--text-secondary)]">
                        {detail.joyoGrade <= 6 ? `G${detail.joyoGrade}` : "Jōyō"}
                      </span>
                    )}
                  </div>
                  <button
                    type="button"
                    onClick={() => {
                      setSelectedChar(null);
                      setDetail(null);
                    }}
                    className="rounded p-1 text-[var(--text-muted)] hover:bg-[var(--surface-hover)]"
                  >
                    <X className="h-3.5 w-3.5" />
                  </button>
                </div>

                <div className="mt-2 min-h-0 flex-1 space-y-3 overflow-y-auto pr-1 text-xs">
                  <div>
                    <div className="mb-1 flex items-center justify-between">
                      <span className="font-medium text-[var(--text-secondary)]">Top Words</span>
                      {onInspectWordSentences && (
                        <span className="text-[10px] text-[var(--text-muted)]">
                          Click word for sentences
                        </span>
                      )}
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {detail.words.slice(0, 12).map((w) =>
                        onInspectWordSentences ? (
                          <button
                            key={`${w.headword}:${w.reading}`}
                            type="button"
                            onClick={() => onInspectWordSentences(w.headword, w.reading)}
                            className={`inline-flex items-center gap-1 rounded-md border px-2 py-0.5 transition-colors cursor-pointer ${
                              w.inAnki
                                ? "border-emerald-500/40 bg-emerald-500/10 text-emerald-300 hover:bg-emerald-500/20"
                                : "border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-primary)] hover:border-[var(--accent)]"
                            }`}
                          >
                            <span>
                              {w.headword} ({w.occurrenceCount})
                            </span>
                          </button>
                        ) : (
                          <span
                            key={`${w.headword}:${w.reading}`}
                            className={`rounded-md border px-2 py-0.5 ${
                              w.inAnki
                                ? "border-emerald-500/40 bg-emerald-500/10 text-emerald-300"
                                : "border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-primary)]"
                            }`}
                          >
                            {w.headword} ({w.occurrenceCount})
                          </span>
                        ),
                      )}
                    </div>
                  </div>

                  <div>
                    <div className="mb-1 flex items-center justify-between gap-2">
                      <span className="font-medium text-[var(--text-secondary)]">
                        Source Sentences
                      </span>
                      {onInspectKanjiSentences && (
                        <button
                          type="button"
                          onClick={() => onInspectKanjiSentences(detail.character)}
                          className="inline-flex items-center gap-0.5 text-[11px] font-medium text-[var(--accent)] hover:underline cursor-pointer"
                        >
                          View all
                          <ArrowUpRight className="h-3 w-3" />
                        </button>
                      )}
                    </div>
                    <div className="space-y-1.5">
                      {detail.samples.slice(0, 8).map((s, idx) => (
                        <div
                          key={`${s.workUid}-${idx}`}
                          onClick={() => onInspectKanjiSentences?.(detail.character)}
                          className={`rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2 ${
                            onInspectKanjiSentences
                              ? "cursor-pointer transition-colors hover:border-[var(--accent)]/60 hover:bg-[var(--surface-hover)]"
                              : ""
                          }`}
                        >
                          <div className="text-[11px] text-[var(--text-muted)]">
                            {s.workTitle} · {s.logicalDate}
                          </div>
                          <div className="mt-0.5 text-[var(--text-primary)]">{s.sentence}</div>
                        </div>
                      ))}
                    </div>
                  </div>
                </div>
              </div>
            ) : null}
          </div>
        </div>
      )}
    </section>
  );
}
