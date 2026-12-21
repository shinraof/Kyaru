import { X } from "lucide-react";
import type { MediaCategory } from "../services/types";
import { CATEGORY_THEME_COLORS } from "./ActivityFlowChart";
import { formatDuration } from "./formatters";

export interface ActivityMixBreakdown {
  Reading: number;
  Playing: number;
  Watching: number;
  Listening: number;
}

interface ActivityMixCardProps {
  mix: ActivityMixBreakdown;
  subtitle: string;
  selectedDate: string | null;
  yearLabel: number;
  loading?: boolean;
  onClearSelectedDate?: () => void;
}

const MIX_CATEGORIES: MediaCategory[] = [
  "Reading",
  "Playing",
  "Watching",
  "Listening",
];

export function ActivityMixCard({
  mix,
  subtitle,
  selectedDate,
  yearLabel,
  loading = false,
  onClearSelectedDate,
}: ActivityMixCardProps) {
  const totalSeconds =
    mix.Reading + mix.Playing + mix.Watching + mix.Listening;
  const size = 188;
  const cx = 94;
  const cy = 94;
  const r = 64;
  const strokeW = 30;
  const circ = 2 * Math.PI * r;

  let offset = 0;
  const segments = MIX_CATEGORIES.map((cat) => {
    const val = mix[cat] ?? 0;
    if (val <= 0 || totalSeconds <= 0) return null;
    const frac = val / totalSeconds;
    const dash = Math.max(1.5, frac * circ);
    const currentOffset = offset;
    offset += frac * circ;
    return {
      cat,
      val,
      pct: Math.round(frac * 100),
      dash,
      offset: currentOffset,
      color: CATEGORY_THEME_COLORS[cat] ?? "var(--m3-primary)",
    };
  }).filter((s): s is NonNullable<typeof s> => s !== null);

  return (
    <section className="m3-card-28 flex flex-col justify-between p-5 space-y-3">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h2 className="text-base font-semibold text-[var(--m3-on-surface)]">
            Activity Mix
          </h2>
          <p className="text-xs text-[var(--m3-on-surface-variant)]">
            {loading ? "Loading day breakdown..." : subtitle}
          </p>
        </div>

        {selectedDate && onClearSelectedDate && (
          <button
            type="button"
            onClick={onClearSelectedDate}
            className="inline-flex h-7 items-center gap-1 rounded-full bg-[var(--m3-surface-high)] px-2.5 text-xs font-semibold text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-highest)] cursor-pointer"
          >
            <span>All {yearLabel}</span>
            <X className="h-3 w-3" />
          </button>
        )}
      </div>

      <svg
        viewBox={`0 0 ${size} ${size}`}
        className="mx-auto h-44 w-44"
        role="img"
        aria-label={`Activity mix for ${subtitle}`}
      >
        <circle
          cx={cx}
          cy={cy}
          r={r}
          fill="none"
          stroke="var(--m3-surface-high)"
          strokeWidth={strokeW}
        />
        {segments.map((seg) => (
          <circle
            key={seg.cat}
            cx={cx}
            cy={cy}
            r={r}
            fill="none"
            stroke={seg.color}
            strokeWidth={strokeW}
            strokeDasharray={`${seg.dash.toFixed(2)} ${circ.toFixed(2)}`}
            strokeDashoffset={(-seg.offset).toFixed(2)}
            transform={`rotate(-90 ${cx} ${cy})`}
          >
            <title>
              {`${seg.cat}: ${formatDuration(seg.val)} (${seg.pct}%)`}
            </title>
          </circle>
        ))}
        {totalSeconds > 0 ? (
          <text
            x={cx}
            y={cy + 5}
            textAnchor="middle"
            fill="var(--m3-on-surface)"
            fontSize={15}
            fontWeight={700}
          >
            {formatDuration(totalSeconds)}
          </text>
        ) : (
          <>
            <text
              x={cx}
              y={cy - 2}
              textAnchor="middle"
              fill="var(--m3-on-surface-variant)"
              fontSize={13}
              fontWeight={600}
            >
              0m
            </text>
            <text
              x={cx}
              y={cy + 15}
              textAnchor="middle"
              fill="var(--m3-on-surface-variant)"
              fontSize={12}
            >
              No activity
            </text>
          </>
        )}
      </svg>

      <div className="grid grid-cols-2 gap-x-3 gap-y-1.5 text-xs">
        {MIX_CATEGORIES.map((cat) => {
          const val = mix[cat] ?? 0;
          const pct = totalSeconds > 0 ? Math.round((val / totalSeconds) * 100) : 0;
          return (
            <div
              key={cat}
              className={`flex items-center justify-between gap-1.5 ${
                val === 0 ? "opacity-45" : ""
              }`}
            >
              <span className="inline-flex min-w-0 items-center gap-1.5">
                <span
                  className="h-2.5 w-2.5 shrink-0 rounded-sm"
                  style={{ backgroundColor: CATEGORY_THEME_COLORS[cat] }}
                />
                <span className="truncate text-[var(--m3-on-surface)]">{cat}</span>
              </span>
              <span className="m3-display-num shrink-0 font-semibold text-[var(--m3-on-surface-variant)]">
                {pct}%
              </span>
            </div>
          );
        })}
      </div>
    </section>
  );
}
