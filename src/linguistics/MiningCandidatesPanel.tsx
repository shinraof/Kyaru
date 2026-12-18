import { ArrowUpRight } from "lucide-react";
import type { MiningCandidateRow } from "../services/types";

interface MiningCandidatesPanelProps {
  candidates: MiningCandidateRow[];
  minLookups: number;
  onMinLookupsChange: (val: number) => void;
  onInspectWord?: (headword: string, reading?: string) => void;
}

export function MiningCandidatesPanel({
  candidates,
  minLookups,
  onMinLookupsChange,
  onInspectWord,
}: MiningCandidatesPanelProps) {
  return (
    <section className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-[var(--text-primary)]">
            Mining Candidates (Lookup Leeches)
          </h2>
          <p className="text-xs text-[var(--text-muted)]">
            High-frequency unmined words ranked by lookup count, corpus occurrences, and global rank
            {onInspectWord ? " · click any word to inspect source sentences" : ""}
          </p>
        </div>

        <label className="flex items-center gap-2 text-xs text-[var(--text-secondary)]">
          <span>Min lookups:</span>
          <select
            value={minLookups}
            onChange={(e) => onMinLookupsChange(Number(e.target.value))}
            className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1 text-xs text-[var(--text-primary)]"
          >
            <option value={1}>1+</option>
            <option value={2}>2+</option>
            <option value={3}>3+</option>
            <option value={5}>5+</option>
          </select>
        </label>
      </div>

      {candidates.length === 0 ? (
        <div className="rounded-xl border border-dashed border-[var(--border-subtle)] py-10 text-center text-xs text-[var(--text-muted)]">
          No unmined lookup candidates match the current filter.
        </div>
      ) : (
        <div className="max-h-[380px] overflow-y-auto">
          <table className="w-full border-collapse text-left text-xs">
            <thead className="sticky top-0 bg-[var(--surface-1)] text-[var(--text-muted)]">
              <tr className="border-b border-[var(--border-subtle)]">
                <th className="py-2 pr-3 font-medium">Word</th>
                <th className="py-2 pr-3 font-medium">POS</th>
                <th className="py-2 pr-3 text-right font-medium">Lookups</th>
                <th className="py-2 pr-3 text-right font-medium">Seen</th>
                <th className="py-2 pr-3 font-medium">Latest Work</th>
                <th className="py-2 font-medium">Context Sentence</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-[var(--border-subtle)]">
              {candidates.map((row) => (
                <tr
                  key={`${row.headword}:${row.reading}`}
                  onClick={() => onInspectWord?.(row.headword, row.reading)}
                  className={`hover:bg-[var(--surface-hover)] ${
                    onInspectWord ? "group cursor-pointer" : ""
                  }`}
                >
                  <td className="py-2.5 pr-3">
                    <div className="inline-flex items-center gap-1 font-semibold text-[var(--text-primary)] group-hover:text-[var(--accent)]">
                      <span>{row.headword}</span>
                      {onInspectWord && (
                        <ArrowUpRight className="h-3 w-3 opacity-0 transition-opacity group-hover:opacity-100" />
                      )}
                    </div>
                    {row.reading && row.reading !== row.headword && (
                      <div className="text-[11px] text-[var(--text-muted)]">
                        {row.reading}
                      </div>
                    )}
                  </td>
                  <td className="py-2.5 pr-3 text-[var(--text-secondary)]">
                    {row.pos || "—"}
                  </td>
                  <td className="py-2.5 pr-3 text-right font-semibold tabular-nums text-[var(--accent)]">
                    {row.lookupCount}
                  </td>
                  <td className="py-2.5 pr-3 text-right tabular-nums text-[var(--text-secondary)]">
                    {row.occurrenceCount}
                  </td>
                  <td className="max-w-[140px] truncate py-2.5 pr-3 text-[var(--text-secondary)]">
                    {row.latestWorkTitle || "—"}
                  </td>
                  <td className="max-w-[340px] truncate py-2.5 text-[var(--text-primary)]">
                    {row.contextSentence || "—"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
