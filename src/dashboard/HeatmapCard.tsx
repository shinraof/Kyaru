import { useMemo, useState } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import type { HeatmapCell } from "../services/types";
import { formatDuration } from "./formatters";

type HeatmapMetric = "immersion" | "characters" | "cardsMined" | "lookups";

interface HeatmapCardProps {
  cells: HeatmapCell[];
  year: number;
  minYear?: number;
  maxYear?: number;
  selectedDate?: string | null;
  onYearChange?: (year: number) => void;
  onSelectDate?: (isoDate: string | null) => void;
}

function metricValue(cell: HeatmapCell, metric: HeatmapMetric): number {
  switch (metric) {
    case "immersion":
      return cell.immersionSeconds;
    case "characters":
      return cell.characters;
    case "cardsMined":
      return cell.cardsMined;
    case "lookups":
      return cell.lookupsCount;
  }
}

export function formatCalendarDateLabel(iso: string, includeYear = true): string {
  const parts = iso.split("-").map(Number);
  if (parts.length !== 3 || parts.some((n) => Number.isNaN(n))) return iso;
  const dt = new Date(Date.UTC(parts[0], parts[1] - 1, parts[2]));
  const months = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun",
    "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
  ];
  const base = `${months[dt.getUTCMonth()]} ${dt.getUTCDate()}`;
  return includeYear ? `${base}, ${dt.getUTCFullYear()}` : base;
}

export function HeatmapCard({
  cells,
  year,
  minYear = 2020,
  maxYear = new Date().getFullYear(),
  selectedDate = null,
  onYearChange,
  onSelectDate,
}: HeatmapCardProps) {
  const [metric, setMetric] = useState<HeatmapMetric>("immersion");
  const [hovered, setHovered] = useState<HeatmapCell | null>(null);

  const { daySlots, totalWeeks, maxVal } = useMemo(() => {
    const byDate = new Map<string, HeatmapCell>();
    for (const c of cells) {
      byDate.set(c.logicalDate, c);
    }

    const jan1 = new Date(Date.UTC(year, 0, 1));
    const startOffset = jan1.getUTCDay(); // Sun=0..Sat=6
    const cur = new Date(Date.UTC(year, 0, 1));
    const slots: Array<{
      iso: string;
      weekIdx: number;
      dow: number;
      cell: HeatmapCell;
    }> = [];
    let max = 0;

    while (cur.getUTCFullYear() === year) {
      const iso = cur.toISOString().slice(0, 10);
      const dayOfYear = Math.floor((cur.getTime() - jan1.getTime()) / 86_400_000);
      const weekIdx = Math.floor((startOffset + dayOfYear) / 7);
      const dow = cur.getUTCDay();
      const cell: HeatmapCell = byDate.get(iso) ?? {
        logicalDate: iso,
        immersionSeconds: 0,
        characters: 0,
        cardsMined: 0,
        lookupsCount: 0,
      };
      max = Math.max(max, metricValue(cell, metric));
      slots.push({ iso, weekIdx, dow, cell });
      cur.setUTCDate(cur.getUTCDate() + 1);
    }

    const weeks = slots.length > 0 ? slots[slots.length - 1].weekIdx + 1 : 53;
    return { daySlots: slots, totalWeeks: weeks, maxVal: max };
  }, [cells, year, metric]);

  const heatFills = [
    "var(--m3-surface-high)",
    "color-mix(in srgb, var(--m3-primary) 28%, var(--m3-surface))",
    "color-mix(in srgb, var(--m3-primary) 52%, var(--m3-surface))",
    "color-mix(in srgb, var(--m3-primary) 76%, var(--m3-surface))",
    "var(--m3-primary)",
  ];

  const cellFill = (cell: HeatmapCell): string => {
    const val = metricValue(cell, metric);
    if (val <= 0 || maxVal <= 0) return heatFills[0];
    const ratio = val / maxVal;
    if (ratio >= 0.75) return heatFills[4];
    if (ratio >= 0.5) return heatFills[3];
    if (ratio >= 0.25) return heatFills[2];
    return heatFills[1];
  };

  const cellSize = 13;
  const gap = 3;
  const step = cellSize + gap;
  const svgW = totalWeeks * step + 4;
  const svgH = 7 * step + 4;

  return (
    <section className="m3-card-28 p-5 space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          {onYearChange && (
            <button
              type="button"
              onClick={() => onYearChange(Math.max(minYear, year - 1))}
              disabled={year <= minYear}
              aria-label="Previous year"
              className="inline-flex h-8 w-8 items-center justify-center rounded-xl bg-[var(--m3-surface-high)] text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-highest)] disabled:opacity-35 disabled:cursor-not-allowed cursor-pointer"
            >
              <ChevronLeft className="h-4 w-4" />
            </button>
          )}
          <div>
            <h2 className="text-base font-semibold text-[var(--m3-on-surface)]">
              Heatmap ({year})
            </h2>
            <p className="text-xs text-[var(--m3-on-surface-variant)]">
              {hovered
                ? `${formatCalendarDateLabel(hovered.logicalDate)} — ${formatDuration(hovered.immersionSeconds)} · ${hovered.characters.toLocaleString()} chars · ${hovered.cardsMined} mined`
                : selectedDate
                  ? `Selected ${formatCalendarDateLabel(selectedDate)} — click again to show all of ${year}`
                  : "Click any day to inspect its Activity Mix."}
            </p>
          </div>
          {onYearChange && (
            <button
              type="button"
              onClick={() => onYearChange(Math.min(maxYear, year + 1))}
              disabled={year >= maxYear}
              aria-label="Next year"
              className="inline-flex h-8 w-8 items-center justify-center rounded-xl bg-[var(--m3-surface-high)] text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-highest)] disabled:opacity-35 disabled:cursor-not-allowed cursor-pointer"
            >
              <ChevronRight className="h-4 w-4" />
            </button>
          )}
        </div>

        <div className="m3-connected-group text-xs">
          {(
            [
              ["immersion", "Hours"],
              ["characters", "Chars"],
              ["cardsMined", "Mined"],
              ["lookups", "Lookups"],
            ] as Array<[HeatmapMetric, string]>
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              data-active={metric === id}
              onClick={() => setMetric(id)}
              className="m3-connected-btn px-2.5 py-1 font-medium cursor-pointer"
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      <div className="overflow-x-auto pb-1">
        <svg
          viewBox={`0 0 ${svgW} ${svgH}`}
          className="h-auto w-full min-w-[720px]"
          role="img"
          aria-label={`${year} immersion activity heatmap`}
        >
          {daySlots.map((slot) => {
            const isSelected = selectedDate === slot.iso;
            return (
              <rect
                key={slot.iso}
                x={2 + slot.weekIdx * step}
                y={2 + slot.dow * step}
                width={cellSize}
                height={cellSize}
                rx={3}
                fill={cellFill(slot.cell)}
                stroke={isSelected ? "var(--m3-tertiary)" : undefined}
                strokeWidth={isSelected ? 2 : undefined}
                className="cursor-pointer transition-opacity hover:opacity-80"
                onMouseEnter={() => setHovered(slot.cell)}
                onMouseLeave={() => setHovered(null)}
                onClick={() =>
                  onSelectDate?.(isSelected ? null : slot.iso)
                }
              >
                <title>
                  {`${formatCalendarDateLabel(slot.iso)} · ${formatDuration(slot.cell.immersionSeconds)} · ${slot.cell.characters.toLocaleString()} chars`}
                </title>
              </rect>
            );
          })}
        </svg>
      </div>

      <div className="flex flex-wrap items-center justify-end gap-1.5 text-xs text-[var(--m3-on-surface-variant)]">
        <span>Less</span>
        {heatFills.map((fill, idx) => (
          <span
            key={idx}
            className="inline-block h-3 w-3 rounded-sm"
            style={{ backgroundColor: fill }}
          />
        ))}
        <span>More</span>
      </div>
    </section>
  );
}
