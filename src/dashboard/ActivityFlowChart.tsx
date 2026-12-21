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
import { formatDuration, shiftIsoDate, todayIsoDate } from "./formatters";
import { formatCalendarDateLabel } from "./HeatmapCard";

interface ActivityFlowChartProps {
  range: DashboardRangeResponse | null;
  bucket: RangeBucket;
  groupBy: RangeGroupBy;
  logicalToday?: string;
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

function formatBucketDisplayLabel(
  label: string,
  bucket: RangeBucket,
  todayIso: string,
  includeYear: boolean,
): string {
  if (bucket !== "day" || !/^\d{4}-\d{2}-\d{2}$/.test(label)) {
    return label;
  }
  if (label === todayIso) return "Today";
  if (label === shiftIsoDate(todayIso, -1)) return "Yesterday";
  return formatCalendarDateLabel(label, includeYear);
}

export function ActivityFlowChart({
  range,
  bucket,
  groupBy,
  logicalToday,
  onBucketChange,
  onGroupByChange,
}: ActivityFlowChartProps) {
  const [metric, setMetric] = useState<"hours" | "chars">("hours");
  const [hovered, setHovered] = useState<DashboardRangeBucket | null>(null);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const todayIso = logicalToday || todayIsoDate();

  const { buckets, seriesKeys, maxTotal, maxChars } = useMemo(() => {
    const b = range?.buckets ?? [];
    const keys = range?.seriesKeys ?? [];
    let max = 0;
    let maxC = 0;
    for (const item of b) {
      const total = metric === "hours" ? item.totalImmersionSeconds : item.totalCharacters;
      const seriesSum = item.series.reduce(
        (sum, s) => sum + (metric === "hours" ? s.immersionSeconds : s.characters),
        0,
      );
      max = Math.max(max, total, seriesSum);
      maxC = Math.max(maxC, item.totalCharacters);
    }
    return { buckets: b, seriesKeys: keys, maxTotal: max, maxChars: maxC };
  }, [range, metric]);

  const activeBucket = useMemo(() => {
    if (hovered) return hovered;
    if (selectedKey) {
      const found = buckets.find((b) => b.bucketKey === selectedKey);
      if (found) return found;
    }
    return buckets.length > 0 ? buckets[buckets.length - 1] : null;
  }, [hovered, selectedKey, buckets]);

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

  const charPolylinePoints = useMemo(() => {
    if (bucket !== "day" || metric !== "hours" || maxChars <= 0 || buckets.length < 2) {
      return "";
    }
    return buckets
      .map((b, idx) => {
        const cx = idx * 28 + 19;
        const cy = 142 - Math.round((b.totalCharacters / maxChars) * 122);
        return `${cx},${cy}`;
      })
      .join(" ");
  }, [bucket, metric, maxChars, buckets]);

  return (
    <section className="m3-card-28 p-6 space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-base font-semibold text-[var(--m3-on-surface)]">
            {bucket === "day" ? "Daily Immersion" : "Activity Flow"}
          </h2>
          <p className="text-xs text-[var(--m3-on-surface-variant)]">
            {bucket === "day"
              ? "Click or hover any day to inspect immersion time and total characters."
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

      {activeBucket && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-2xl bg-[var(--m3-surface)] px-3.5 py-2 text-xs">
          <span className="font-semibold text-[var(--m3-on-surface)]">
            {formatBucketDisplayLabel(activeBucket.label, bucket, todayIso, true)}
          </span>
          <div className="m3-display-num flex flex-wrap items-center gap-4">
            <span className="font-semibold text-[var(--m3-primary)]">
              {formatDuration(activeBucket.totalImmersionSeconds)}
            </span>
            <span className="font-semibold text-[var(--m3-tertiary)]">
              {activeBucket.totalCharacters.toLocaleString()} chars
            </span>
          </div>
        </div>
      )}

      {buckets.length === 0 || maxTotal <= 0 ? (
        <div className="flex h-44 items-center justify-center text-xs text-[var(--text-muted)]">
          No logged activity in this date range yet.
        </div>
      ) : (
        <>
          <div className="overflow-x-auto">
            <svg
              viewBox={`0 0 ${Math.max(400, buckets.length * 28 + 20)} 172`}
              className="h-44 w-full min-w-[400px]"
              role="img"
              aria-label="Daily immersion stacked bar chart"
            >
              {buckets.map((b, idx) => {
                const x = idx * 28 + 10;
                const barW = 18;
                let yCursor = 142;
                const axisLabel = formatBucketDisplayLabel(b.label, bucket, todayIso, false);
                const tipLabel = formatBucketDisplayLabel(b.label, bucket, todayIso, true);
                return (
                  <g
                    key={b.bucketKey}
                    onMouseEnter={() => setHovered(b)}
                    onMouseLeave={() => setHovered(null)}
                    onClick={() => setSelectedKey(b.bucketKey)}
                    className="cursor-pointer"
                  >
                    <title>
                      {`${tipLabel}: ${formatDuration(b.totalImmersionSeconds)} · ${b.totalCharacters.toLocaleString()} chars`}
                    </title>
                    <rect x={x - 3} y={14} width={barW + 6} height={128} fill="transparent" />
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
                    {bucket === "day" && metric === "hours" && maxChars > 0 && b.totalCharacters > 0 && (
                      <circle
                        cx={x + barW / 2}
                        cy={142 - Math.round((b.totalCharacters / maxChars) * 122)}
                        r={activeBucket?.bucketKey === b.bucketKey ? 4 : 2.5}
                        fill="var(--m3-tertiary)"
                        stroke="var(--m3-surface-low)"
                        strokeWidth={1.2}
                      />
                    )}
                    {(buckets.length <= 14 || idx % Math.ceil(buckets.length / 10) === 0) && (
                      <text
                        x={x + barW / 2}
                        y={162}
                        textAnchor="middle"
                        fontSize={10}
                        fill="var(--text-muted)"
                      >
                        {axisLabel}
                      </text>
                    )}
                  </g>
                );
              })}
              {charPolylinePoints && (
                <polyline
                  fill="none"
                  stroke="var(--m3-tertiary)"
                  strokeWidth={2}
                  strokeLinejoin="round"
                  strokeLinecap="round"
                  points={charPolylinePoints}
                  pointerEvents="none"
                />
              )}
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
