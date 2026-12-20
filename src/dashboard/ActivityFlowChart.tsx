import { useMemo, useState } from "react";
import type {
  DashboardRangeBucket,
  DashboardRangeResponse,
  RangeBucket,
  RangeGroupBy,
} from "../services/types";
import {
  groupByTagNamespace,
  stripTagNamespacePrefix,
} from "../library/tagGroups";
import { formatDuration } from "./formatters";

interface ActivityFlowChartProps {
  range: DashboardRangeResponse | null;
  bucket: RangeBucket;
  groupBy: RangeGroupBy;
  onBucketChange: (b: RangeBucket) => void;
  onGroupByChange: (g: RangeGroupBy) => void;
}

export const CATEGORY_THEME_COLORS: Record<string, string> = {
  Reading: "var(--m3-primary)",
  Watching: "var(--m3-secondary)",
  Listening: "var(--m3-tertiary)",
  Playing: "var(--m3-success)",
};

const THEME_PALETTE = [
  "var(--m3-primary)",
  "var(--m3-secondary)",
  "var(--m3-tertiary)",
  "var(--m3-success)",
  "color-mix(in srgb, var(--m3-primary) 55%, var(--m3-secondary))",
  "color-mix(in srgb, var(--m3-primary) 55%, var(--m3-tertiary))",
  "var(--m3-error)",
  "color-mix(in srgb, var(--m3-tertiary) 55%, var(--m3-success))",
];

export function ActivityFlowChart({
  range,
  bucket,
  groupBy,
  onBucketChange,
  onGroupByChange,
}: ActivityFlowChartProps) {
  const [metric, setMetric] = useState<"hours" | "chars">("hours");
  const [hovered, setHovered] = useState<DashboardRangeBucket | null>(null);

  const { buckets, seriesKeys, maxTotal } = useMemo(() => {
    const b = range?.buckets ?? [];
    const keys = range?.seriesKeys ?? [];
    let max = 0;
    for (const item of b) {
      const total = metric === "hours" ? item.totalImmersionSeconds : item.totalCharacters;
      const seriesSum = item.series.reduce(
        (sum, s) => sum + (metric === "hours" ? s.immersionSeconds : s.characters),
        0,
      );
      max = Math.max(max, total, seriesSum);
    }
    return { buckets: b, seriesKeys: keys, maxTotal: max };
  }, [range, metric]);

  const colorByKey = useMemo(() => {
    const map = new Map<string, string>();
    let fallbackIdx = 0;
    seriesKeys.forEach((k) => {
      const mapped = CATEGORY_THEME_COLORS[k];
      if (mapped) {
        map.set(k, mapped);
      } else {
        map.set(k, THEME_PALETTE[fallbackIdx % THEME_PALETTE.length]);
        fallbackIdx += 1;
      }
    });
    return map;
  }, [seriesKeys]);

  const seriesLabelByKey = useMemo(() => {
    const map = new Map<string, string>();
    for (const b of buckets) {
      for (const s of b.series) {
        if (!map.has(s.key)) map.set(s.key, s.label);
      }
    }
    return map;
  }, [buckets]);

  return (
    <section className="m3-card-28 p-6">
      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-base font-semibold text-[var(--m3-on-surface)]">
            Activity Flow
          </h2>
          <p className="text-xs text-[var(--m3-on-surface-variant)]">
            {hovered
              ? `${hovered.label}: ${formatDuration(hovered.totalImmersionSeconds)} · ${hovered.totalCharacters.toLocaleString()} chars`
              : "Stacked immersion volume grouped across your library."}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2 text-xs">
          <div className="m3-connected-group">
            {(
              [
                ["day", "Daily"],
                ["week", "Weekly"],
                ["month", "Monthly"],
                ["year", "Yearly"],
              ] as Array<[RangeBucket, string]>
            ).map(([id, label]) => (
              <button
                key={id}
                type="button"
                data-active={bucket === id}
                onClick={() => onBucketChange(id)}
                className="m3-connected-btn px-2.5 py-1 font-medium cursor-pointer"
              >
                {label}
              </button>
            ))}
          </div>

          <select
            value={groupBy}
            onChange={(e) => onGroupByChange(e.target.value as RangeGroupBy)}
            aria-label="Group activity flow by"
            className="rounded-full bg-[var(--m3-surface-high)] px-3.5 py-1.5 text-xs text-[var(--m3-on-surface)] outline-none"
          >
            <option value="category">Group: Category</option>
            <option value="subcategory">Group: Subcategory</option>
            <option value="tag">Group: Tag</option>
            <option value="work">Group: Work</option>
          </select>

          <div className="m3-connected-group">
            <button
              type="button"
              data-active={metric === "hours"}
              onClick={() => setMetric("hours")}
              className="m3-connected-btn px-2.5 py-1 font-medium cursor-pointer"
            >
              Time
            </button>
            <button
              type="button"
              data-active={metric === "chars"}
              onClick={() => setMetric("chars")}
              className="m3-connected-btn px-2.5 py-1 font-medium cursor-pointer"
            >
              Chars
            </button>
          </div>
        </div>
      </div>

      {buckets.length === 0 || maxTotal <= 0 ? (
        <div className="flex h-44 items-center justify-center text-xs text-[var(--text-muted)]">
          No logged activity in this date range yet.
        </div>
      ) : (
        <>
          <div className="overflow-x-auto">
            <svg
              viewBox={`0 0 ${Math.max(400, buckets.length * 28 + 20)} 170`}
              className="h-44 w-full min-w-[400px]"
              role="img"
              aria-label="Activity flow stacked bar chart"
            >
              {buckets.map((b, idx) => {
                const x = idx * 28 + 10;
                const barW = 18;
                let yCursor = 142;
                return (
                  <g
                    key={b.bucketKey}
                    onMouseEnter={() => setHovered(b)}
                    onMouseLeave={() => setHovered(null)}
                    className="cursor-pointer"
                  >
                    {b.series.map((s) => {
                      const val =
                        metric === "hours" ? s.immersionSeconds : s.characters;
                      if (val <= 0) return null;
                      const h = Math.max(2, (val / maxTotal) * 126);
                      yCursor -= h;
                      return (
                        <rect
                          key={s.key}
                          x={x}
                          y={yCursor}
                          width={barW}
                          height={h}
                          rx={2}
                          fill={colorByKey.get(s.key) ?? "var(--m3-primary)"}
                        />
                      );
                    })}
                    {(buckets.length <= 14 || idx % Math.ceil(buckets.length / 10) === 0) && (
                      <text
                        x={x + barW / 2}
                        y={160}
                        textAnchor="middle"
                        fontSize={9}
                        fill="var(--text-muted)"
                      >
                        {b.label.slice(-5)}
                      </text>
                    )}
                  </g>
                );
              })}
            </svg>
          </div>

          {seriesKeys.length > 0 &&
            (groupBy === "tag" ? (
              <div className="mt-3 space-y-1.5 text-xs text-[var(--text-secondary)]">
                {groupByTagNamespace(
                  seriesKeys.slice(0, 10).map((key) => ({
                    key,
                    parsed: stripTagNamespacePrefix(
                      seriesLabelByKey.get(key) ?? key,
                    ),
                  })),
                  (item) => item.parsed.namespace,
                ).map((group) => (
                  <div
                    key={group.namespace}
                    className="flex flex-wrap items-center gap-3"
                  >
                    <span className="text-[10px] font-semibold uppercase tracking-wider text-[var(--text-muted)]">
                      {group.label}:
                    </span>
                    {group.items.map(({ key, parsed }) => (
                      <span
                        key={key}
                        className="inline-flex items-center gap-1.5"
                      >
                        <svg
                          viewBox="0 0 10 10"
                          className="h-2.5 w-2.5 shrink-0"
                          aria-hidden="true"
                        >
                          <rect
                            width="10"
                            height="10"
                            rx="2.5"
                            fill={colorByKey.get(key) ?? "var(--m3-primary)"}
                          />
                        </svg>
                        {parsed.name}
                      </span>
                    ))}
                  </div>
                ))}
              </div>
            ) : (
              <div className="mt-3 flex flex-wrap gap-3 text-xs text-[var(--text-secondary)]">
                {seriesKeys.slice(0, 10).map((key) => (
                  <span key={key} className="inline-flex items-center gap-1.5">
                    <svg
                      viewBox="0 0 10 10"
                      className="h-2.5 w-2.5 shrink-0"
                      aria-hidden="true"
                    >
                      <rect
                        width="10"
                        height="10"
                        rx="2.5"
                        fill={colorByKey.get(key) ?? "var(--m3-primary)"}
                      />
                    </svg>
                    {seriesLabelByKey.get(key) ?? key}
                  </span>
                ))}
              </div>
            ))}
        </>
      )}
    </section>
  );
}
