import { useEffect, useState } from "react";
import type {
  DailyLookupDensityPoint,
  MediaCategory,
  NoveltyBucketPoint,
} from "../services/types";
import { isClockPacedCategory } from "../dashboard/formatters";

interface NoveltyDensityPanelProps {
  noveltyCurve: NoveltyBucketPoint[];
  lookupDensity: DailyLookupDensityPoint[];
  selectedWorkCategory?: MediaCategory | null;
  bucketChars: 10000 | 25000 | 50000 | 100000;
  onBucketCharsChange: (b: 10000 | 25000 | 50000 | 100000) => void;
}

export function NoveltyDensityPanel({
  noveltyCurve,
  lookupDensity,
  selectedWorkCategory,
  bucketChars,
  onBucketCharsChange,
}: NoveltyDensityPanelProps) {
  const [densityMode, setDensityMode] = useState<"text" | "av">("text");

  useEffect(() => {
    if (isClockPacedCategory(selectedWorkCategory)) {
      setDensityMode("av");
    } else if (selectedWorkCategory !== null && selectedWorkCategory !== undefined) {
      setDensityMode("text");
    } else {
      const hasText = lookupDensity.some((p) => p.textLookupsCount > 0);
      const hasAv = lookupDensity.some((p) => p.avLookupsCount > 0);
      if (!hasText && hasAv) {
        setDensityMode("av");
      }
    }
  }, [selectedWorkCategory, lookupDensity]);

  const maxNovelty = Math.max(
    1,
    ...noveltyCurve.map((p) => p.newWordsPer10kChars),
  );
  const maxDensity = Math.max(
    1,
    ...lookupDensity.map((p) =>
      densityMode === "av" ? p.lookupsPerActiveHour : p.lookupsPer1kChars,
    ),
  );

  return (
    <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
      <section className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
        <div className="mb-4 flex items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-semibold text-[var(--text-primary)]">
              Vocabulary Novelty Curve
            </h2>
            <p className="text-xs text-[var(--text-muted)]">
              New unique words discovered per 10,000 characters
            </p>
          </div>
          <select
            value={bucketChars}
            onChange={(e) =>
              onBucketCharsChange(Number(e.target.value) as 10000 | 25000 | 50000 | 100000)
            }
            className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1 text-xs text-[var(--text-primary)]"
          >
            <option value={10000}>10k buckets</option>
            <option value={25000}>25k buckets</option>
            <option value={50000}>50k buckets</option>
            <option value={100000}>100k buckets</option>
          </select>
        </div>

        {noveltyCurve.length === 0 ? (
          <div className="rounded-xl border border-dashed border-[var(--border-subtle)] py-10 text-center text-xs text-[var(--text-muted)]">
            No tokenized reading history yet.
          </div>
        ) : (
          <div className="flex h-44 items-end gap-1.5 overflow-x-auto pt-4">
            {noveltyCurve.map((pt) => {
              const pct = Math.max(4, Math.round((pt.newWordsPer10kChars / maxNovelty) * 100));
              return (
                <div
                  key={pt.bucketIndex}
                  className="flex min-w-[36px] flex-1 flex-col items-center justify-end gap-1"
                  title={`${pt.label}: ${pt.newWordsCount} new words (${pt.newWordsPer10kChars.toFixed(1)} / 10k chars)`}
                >
                  <span className="text-[10px] tabular-nums text-[var(--text-muted)]">
                    {Math.round(pt.newWordsPer10kChars)}
                  </span>
                  <div
                    style={{ height: `${pct}%` }}
                    className="w-full rounded-t-md bg-[var(--accent)]/80 transition-all hover:bg-[var(--accent)]"
                  />
                  <span className="truncate text-[10px] text-[var(--text-muted)]">
                    {pt.label}
                  </span>
                </div>
              );
            })}
          </div>
        )}
      </section>

      <section className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
        <div className="mb-4 flex items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-semibold text-[var(--text-primary)]">
              Lookup Density Trend
            </h2>
            <p className="text-xs text-[var(--text-muted)]">
              {densityMode === "av"
                ? "Daily audiovisual lookups per active hour (last 60 active days)"
                : "Daily text lookups per 1k characters (last 60 active days)"}
            </p>
          </div>
          <div className="flex rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-0.5 text-[11px]">
            <button
              type="button"
              onClick={() => setDensityMode("text")}
              className={`rounded-md px-2 py-0.5 ${
                densityMode === "text"
                  ? "bg-[var(--accent-soft)] font-medium text-[var(--accent)]"
                  : "text-[var(--text-secondary)]"
              }`}
            >
              /1k chars
            </button>
            <button
              type="button"
              onClick={() => setDensityMode("av")}
              className={`rounded-md px-2 py-0.5 ${
                densityMode === "av"
                  ? "bg-[var(--accent-soft)] font-medium text-[var(--accent)]"
                  : "text-[var(--text-secondary)]"
              }`}
            >
              /AV hr
            </button>
          </div>
        </div>

        {lookupDensity.length === 0 ? (
          <div className="rounded-xl border border-dashed border-[var(--border-subtle)] py-10 text-center text-xs text-[var(--text-muted)]">
            No lookup events recorded yet.
          </div>
        ) : (
          <div className="flex h-44 items-end gap-1 overflow-x-auto pt-4">
            {lookupDensity.map((pt) => {
              const val =
                densityMode === "av" ? pt.lookupsPerActiveHour : pt.lookupsPer1kChars;
              const pct = Math.max(4, Math.round((val / maxDensity) * 100));
              return (
                <div
                  key={pt.date}
                  className="flex min-w-[16px] flex-1 flex-col items-center justify-end gap-1"
                  title={`${pt.date}: ${pt.textLookupsCount} text / ${pt.avLookupsCount} AV lookups · ${pt.lookupsPer1kChars.toFixed(1)} / 1k chars · ${pt.lookupsPerActiveHour.toFixed(1)} / AV hr`}
                >
                  <div
                    style={{ height: `${pct}%` }}
                    className={`w-full rounded-t-sm transition-all ${
                      densityMode === "av"
                        ? "bg-cyan-400/80 hover:bg-cyan-400"
                        : "bg-amber-400/80 hover:bg-amber-400"
                    }`}
                  />
                  <span className="text-[9px] text-[var(--text-muted)]">
                    {pt.date.slice(5)}
                  </span>
                </div>
              );
            })}
          </div>
        )}
      </section>
    </div>
  );
}
