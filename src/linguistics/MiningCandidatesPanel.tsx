import { useState } from "react";
import { ArrowUpRight, Copy, Search, X } from "lucide-react";
import { DictionaryPopup } from "../dictionary/DictionaryPopup";
import type { AppServices, MiningCandidateRow } from "../services/types";

interface MiningCandidatesPanelProps {
  services?: AppServices;
  candidates: MiningCandidateRow[];
  minLookups: number;
  onMinLookupsChange: (val: number) => void;
  onInspectWord?: (headword: string, reading?: string) => void;
}

export function MiningCandidatesPanel({
  services,
  candidates,
  minLookups,
  onMinLookupsChange,
  onInspectWord,
}: MiningCandidatesPanelProps) {
  const [lookupTarget, setLookupTarget] = useState<MiningCandidateRow | null>(null);
  const [copiedWord, setCopiedWord] = useState<string | null>(null);

  const handleCopyWord = (word: string) => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(word).catch(() => {});
    }
    setCopiedWord(word);
    window.setTimeout(() => {
      setCopiedWord((cur) => (cur === word ? null : cur));
    }, 1800);
  };

  return (
    <section className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-[var(--text-primary)]">
            Mining Candidates (Lookup Leeches)
          </h2>
          <p className="text-xs text-[var(--text-muted)]">
            High-frequency unmined words ranked by lookup count, corpus occurrences, and global rank
            {onInspectWord ? " · click any word to inspect sentences or open Hachidori popup dictionary" : ""}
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

      {lookupTarget && services && (
        <DictionaryPopup
          services={services}
          recordTelemetry={false}
          context={{
            query: lookupTarget.headword,
            sourceTitle: lookupTarget.latestWorkTitle || undefined,
          }}
          onClose={() => setLookupTarget(null)}
        />
      )}

      {lookupTarget && !services && (
        <div
          role="region"
          aria-label="Popup dictionary lookup"
          className="mb-4 rounded-2xl border border-[var(--accent)]/40 bg-[var(--bg-elevated)] p-4 text-xs space-y-2.5"
        >
          <div className="flex flex-wrap items-start justify-between gap-2">
            <div className="flex flex-wrap items-baseline gap-2.5">
              <span
                className="text-lg font-bold text-[var(--text-primary)]"
                data-lookup-term={lookupTarget.headword}
                data-lookup-reading={lookupTarget.reading}
              >
                {lookupTarget.headword}
              </span>
              {lookupTarget.reading && lookupTarget.reading !== lookupTarget.headword && (
                <span className="text-xs text-[var(--text-muted)]">{lookupTarget.reading}</span>
              )}
              <span className="rounded-full bg-[var(--accent-soft)] px-2.5 py-0.5 text-xs font-semibold text-[var(--accent)]">
                Popup Dictionary
              </span>
            </div>
            <button
              type="button"
              onClick={() => setLookupTarget(null)}
              aria-label="Close popup dictionary lookup"
              className="rounded-full p-1 text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)] cursor-pointer"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-[var(--text-muted)]">
              Latest work: <strong className="text-[var(--text-primary)]">{lookupTarget.latestWorkTitle || "—"}</strong> · Lookups: <strong className="text-[var(--text-primary)]">{lookupTarget.lookupCount}</strong>
            </span>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={() => handleCopyWord(lookupTarget.headword)}
                className="inline-flex h-8 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
              >
                <Copy className="h-3.5 w-3.5" />
                <span>{copiedWord === lookupTarget.headword ? "Copied" : "Copy Word"}</span>
              </button>
              {onInspectWord && (
                <button
                  type="button"
                  onClick={() => onInspectWord(lookupTarget.headword, lookupTarget.reading)}
                  className="inline-flex h-8 items-center gap-1.5 rounded-full bg-[var(--accent)] px-3.5 text-xs font-semibold text-white hover:opacity-90 cursor-pointer"
                >
                  <ArrowUpRight className="h-3.5 w-3.5" />
                  <span>Source Sentences</span>
                </button>
              )}
            </div>
          </div>
        </div>
      )}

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
                    <div className="flex items-center gap-1.5">
                      <span
                        data-lookup-term={row.headword}
                        data-lookup-reading={row.reading}
                        className="inline-flex items-center gap-1 font-semibold text-[var(--text-primary)] group-hover:text-[var(--accent)]"
                      >
                        <span>{row.headword}</span>
                        {onInspectWord && (
                          <ArrowUpRight className="h-3 w-3 opacity-0 transition-opacity group-hover:opacity-100" />
                        )}
                      </span>
                      <button
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          setLookupTarget(row);
                        }}
                        title="Look up in popup dictionary"
                        aria-label={`Look up ${row.headword} in popup dictionary`}
                        className="rounded-full p-1 text-[var(--text-muted)] opacity-70 hover:bg-[var(--bg-elevated)] hover:text-[var(--accent)] hover:opacity-100 cursor-pointer"
                      >
                        <Search className="h-3 w-3" />
                      </button>
                    </div>
                    {row.reading && row.reading !== row.headword && (
                      <div className="text-xs text-[var(--text-muted)]">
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
