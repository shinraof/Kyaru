import { ArrowRight, BookOpen, Sparkles } from "lucide-react";
import type {
  ComprehensionSummary,
  SentenceReadabilityBucket,
} from "../services/types";

interface ComprehensionPanelProps {
  summary: ComprehensionSummary | null;
  loading?: boolean;
  familiarityMinOccurrences: number | null;
  onFamiliarityChange: (val: number | null) => void;
  onDrilldownBucket: (bucket: SentenceReadabilityBucket, workUid?: string | null) => void;
}

export function ComprehensionPanel({
  summary,
  loading,
  familiarityMinOccurrences,
  onFamiliarityChange,
  onDrilldownBucket,
}: ComprehensionPanelProps) {
  if (loading && !summary) {
    return (
      <section className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
        <div className="h-4 w-56 animate-pulse rounded bg-[var(--surface-2)]" />
        <div className="mt-4 h-7 w-full animate-pulse rounded-lg bg-[var(--surface-2)]" />
        <div className="mt-4 grid grid-cols-2 gap-3 sm:grid-cols-4">
          {Array.from({ length: 4 }).map((_, i) => (
            <div key={i} className="h-16 animate-pulse rounded-xl bg-[var(--surface-2)]" />
          ))}
        </div>
      </section>
    );
  }

  if (!summary || summary.totalSentences === 0) {
    return (
      <section className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="text-sm font-semibold text-[var(--text-primary)]">
              Comprehension &amp; i+1 Readability
            </h2>
            <p className="text-xs text-[var(--text-muted)]">
              Store live immersion sentences or import GameSentenceMiner history to measure i+0 / i+1 comprehension across your library.
            </p>
          </div>
        </div>
      </section>
    );
  }

  const tok = Math.max(1, summary.tokenizedSentences);
  const i0W = (summary.i0Count / tok) * 100;
  const i1W = (summary.i1Count / tok) * 100;
  const i23W = (summary.i23Count / tok) * 100;
  const i4W = (summary.i4PlusCount / tok) * 100;

  const buckets: Array<{
    key: SentenceReadabilityBucket;
    label: string;
    subtitle: string;
    count: number;
    pct: number;
    color: string;
  }> = [
    {
      key: "i0",
      label: "i+0 Known",
      subtitle: "100% known words",
      count: summary.i0Count,
      pct: i0W,
      color: "var(--m3-success)",
    },
    {
      key: "i1",
      label: "i+1 Target",
      subtitle: "1 unknown · ideal mining",
      count: summary.i1Count,
      pct: i1W,
      color: "var(--m3-primary)",
    },
    {
      key: "i2_3",
      label: "2–3 Unknown",
      subtitle: "Stretch comprehension",
      count: summary.i23Count,
      pct: i23W,
      color: "var(--m3-warning)",
    },
    {
      key: "i4_plus",
      label: "4+ Unknown",
      subtitle: "Dense / technical lines",
      count: summary.i4PlusCount,
      pct: i4W,
      color: "var(--m3-tertiary)",
    },
  ];

  const trend = summary.dailyTrend.slice(-24);

  return (
    <section className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-[var(--text-primary)]">
            Comprehension &amp; i+1 Readability
          </h2>
          <p className="text-xs text-[var(--text-muted)]">
            Live sentence readability scored against your synced Anki vocabulary ({summary.tokenizedSentences.toLocaleString()} tokenized lines
            {summary.untokenizedSentences > 0
              ? ` · ${summary.untokenizedSentences.toLocaleString()} pending`
              : ""})
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <label className="flex items-center gap-2 text-xs text-[var(--text-secondary)]">
            <span>Known words:</span>
            <select
              value={familiarityMinOccurrences ?? 0}
              onChange={(e) => {
                const v = Number(e.target.value);
                onFamiliarityChange(v > 0 ? v : null);
              }}
              className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1 text-xs text-[var(--text-primary)]"
            >
              <option value={0}>Anki-linked only</option>
              <option value={5}>Anki + seen 5+ (0 lookups)</option>
              <option value={10}>Anki + seen 10+ (0 lookups)</option>
            </select>
          </label>

          {summary.i1Count > 0 && (
            <button
              type="button"
              onClick={() => onDrilldownBucket("i1")}
              className="inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg border border-[var(--m3-primary)]/40 bg-[var(--m3-primary)]/12 px-3 py-1.5 text-xs font-medium text-[var(--m3-primary)] transition-colors hover:bg-[var(--m3-primary)]/20"
            >
              <Sparkles className="h-3.5 w-3.5" />
              Browse {summary.i1Count.toLocaleString()} i+1 Lines
              <ArrowRight className="h-3.5 w-3.5" />
            </button>
          )}
        </div>
      </div>

      {/* Stacked Distribution Bar */}
      <div className="mb-4">
        <div className="mb-1.5 flex items-baseline justify-between text-xs">
          <span className="font-medium text-[var(--text-secondary)]">
            Comprehensible Share (i+0 &amp; i+1)
          </span>
          <span className="font-mono font-semibold tabular-nums text-[var(--text-primary)]">
            {summary.comprehensiblePct.toFixed(1)}% · avg{" "}
            {summary.avgUnknownWords.toFixed(2)} unknown/line
          </span>
        </div>
        <div className="flex h-3 w-full overflow-hidden rounded-full bg-[var(--surface-2)]">
          {buckets.map((b) =>
            b.pct > 0 ? (
              <button
                key={b.key}
                type="button"
                onClick={() => onDrilldownBucket(b.key)}
                title={`${b.label}: ${b.count.toLocaleString()} sentences (${b.pct.toFixed(1)}%) — click to filter`}
                style={{
                  width: `${Math.max(b.pct, 1.5)}%`,
                  backgroundColor: b.color,
                }}
                className="h-full transition-opacity hover:opacity-85"
              />
            ) : null,
          )}
        </div>
      </div>

      {/* Interactive Bucket Strip */}
      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        {buckets.map((b) => (
          <button
            key={b.key}
            type="button"
            onClick={() => onDrilldownBucket(b.key)}
            className="group rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-3 text-left transition-colors hover:border-[var(--m3-primary)]/50"
          >
            <div className="flex items-center justify-between">
              <span className="inline-flex items-center gap-1.5 text-xs font-medium text-[var(--text-secondary)]">
                <span
                  className="h-2 w-2 rounded-full"
                  style={{ backgroundColor: b.color }}
                />
                {b.label}
              </span>
              <span className="font-mono text-xs font-semibold tabular-nums text-[var(--text-muted)] group-hover:text-[var(--text-primary)]">
                {b.pct.toFixed(1)}%
              </span>
            </div>
            <div className="mt-1 font-mono text-lg font-semibold tabular-nums text-[var(--text-primary)]">
              {b.count.toLocaleString()}
            </div>
            <div className="text-[11px] text-[var(--text-muted)]">{b.subtitle}</div>
          </button>
        ))}
      </div>

      {/* Per-Work Readability Table + Daily Trend */}
      <div className="mt-5 grid grid-cols-1 gap-4 xl:grid-cols-3">
        <div className="xl:col-span-2">
          <div className="mb-2 flex items-center gap-1.5 text-xs font-medium text-[var(--text-secondary)]">
            <BookOpen className="h-3.5 w-3.5 text-[var(--text-muted)]" />
            Readability by Work
          </div>
          {summary.byWork.length === 0 ? (
            <div className="rounded-xl border border-dashed border-[var(--border-subtle)] py-6 text-center text-xs text-[var(--text-muted)]">
              No tokenized works yet.
            </div>
          ) : (
            <div className="max-h-[220px] overflow-y-auto rounded-xl border border-[var(--border-subtle)]">
              <table className="w-full border-collapse text-left text-xs">
                <thead className="sticky top-0 bg-[var(--bg-elevated)] text-[var(--text-muted)]">
                  <tr className="border-b border-[var(--border-subtle)]">
                    <th className="px-3 py-2 font-medium">Work</th>
                    <th className="px-3 py-2 text-right font-medium">Lines</th>
                    <th className="px-3 py-2 text-right font-medium">i+0</th>
                    <th className="px-3 py-2 text-right font-medium">i+1</th>
                    <th className="px-3 py-2 text-right font-medium">i+0/+1 %</th>
                    <th className="px-3 py-2 text-right font-medium">Avg Unk</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[var(--border-subtle)]">
                  {summary.byWork.map((w) => (
                    <tr
                      key={w.workUid}
                      onClick={() => onDrilldownBucket("i1", w.workUid)}
                      title="Click to inspect i+1 sentences in this work"
                      className="cursor-pointer transition-colors hover:bg-[var(--surface-hover)]"
                    >
                      <td className="px-3 py-2">
                        <div className="font-medium text-[var(--text-primary)]">
                          {w.workTitle}
                        </div>
                        <div className="text-[10px] text-[var(--text-muted)]">
                          {w.subcategory}
                        </div>
                      </td>
                      <td className="px-3 py-2 text-right font-mono tabular-nums text-[var(--text-secondary)]">
                        {w.tokenizedSentences.toLocaleString()}
                      </td>
                      <td className="px-3 py-2 text-right font-mono tabular-nums text-[var(--text-secondary)]">
                        {w.i0Count.toLocaleString()}
                      </td>
                      <td className="px-3 py-2 text-right font-mono font-semibold tabular-nums text-[var(--m3-primary)]">
                        {w.i1Count.toLocaleString()}
                      </td>
                      <td className="px-3 py-2 text-right font-mono font-semibold tabular-nums text-[var(--text-primary)]">
                        {w.comprehensiblePct.toFixed(1)}%
                      </td>
                      <td className="px-3 py-2 text-right font-mono tabular-nums text-[var(--text-muted)]">
                        {w.avgUnknownWords.toFixed(2)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>

        <div>
          <div className="mb-2 flex items-center justify-between text-xs font-medium text-[var(--text-secondary)]">
            <span>Comprehension Trend</span>
            <span className="font-mono text-[10px] tabular-nums text-[var(--text-muted)]">
              i+0 &amp; i+1 %
            </span>
          </div>
          <div className="flex h-[220px] flex-col justify-between rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-3">
            {trend.length === 0 ? (
              <div className="flex h-full items-center justify-center text-xs text-[var(--text-muted)]">
                Not enough daily sentence data yet.
              </div>
            ) : (
              <>
                <div className="flex flex-1 items-end gap-1 pt-2">
                  {trend.map((pt) => {
                    const heightPct = Math.max(6, Math.min(100, pt.comprehensiblePct));
                    return (
                      <div
                        key={pt.logicalDate}
                        title={`${pt.logicalDate}: ${pt.comprehensiblePct.toFixed(1)}% comprehensible (${pt.i0Count} i+0, ${pt.i1Count} i+1 / ${pt.tokenizedSentences} lines)`}
                        className="flex h-full flex-1 flex-col justify-end"
                      >
                        <div
                          style={{
                            height: `${heightPct}%`,
                            backgroundColor: "var(--m3-primary)",
                          }}
                          className="w-full rounded-t opacity-80 transition-opacity hover:opacity-100"
                        />
                      </div>
                    );
                  })}
                </div>
                <div className="mt-2 flex justify-between border-t border-[var(--border-subtle)] pt-1.5 font-mono text-[10px] tabular-nums text-[var(--text-muted)]">
                  <span>{trend[0]?.logicalDate}</span>
                  <span>{trend[trend.length - 1]?.logicalDate}</span>
                </div>
              </>
            )}
          </div>
        </div>
      </div>
    </section>
  );
}
