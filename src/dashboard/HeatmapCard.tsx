import { useMemo, useState } from "react";
import type { HeatmapCell } from "../services/types";
import { formatDuration } from "./formatters";

type HeatmapMetric = "immersion" | "characters" | "cardsMined" | "lookups";

interface HeatmapCardProps {
  cells: HeatmapCell[];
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

export function HeatmapCard({ cells }: HeatmapCardProps) {
  const [metric, setMetric] = useState<HeatmapMetric>("immersion");
  const [hovered, setHovered] = useState<HeatmapCell | null>(null);

  const { columns, maxVal } = useMemo(() => {
    if (cells.length === 0) {
      return { columns: [] as Array<Array<HeatmapCell | null>>, maxVal: 0 };
    }
    const firstDate = new Date(`${cells[0].logicalDate}T00:00:00Z`);
    const leadingBlanks = (firstDate.getUTCDay() + 6) % 7; // Mon=0..Sun=6
    const padded: Array<HeatmapCell | null> = [
      ...Array.from({ length: leadingBlanks }, () => null),
      ...cells,
    ];
    const cols: Array<Array<HeatmapCell | null>> = [];
    for (let i = 0; i < padded.length; i += 7) {
      cols.push(padded.slice(i, i + 7));
    }
    let max = 0;
    for (const c of cells) {
      max = Math.max(max, metricValue(c, metric));
    }
    return { columns: cols, maxVal: max };
  }, [cells, metric]);

  const cellFill = (cell: HeatmapCell | null): string => {
    if (!cell) return "transparent";
    const val = metricValue(cell, metric);
    if (val <= 0 || maxVal <= 0) return "var(--surface-2)";
    const ratio = val / maxVal;
    if (ratio >= 0.75) return "var(--accent)";
    if (ratio >= 0.5) return "color-mix(in srgb, var(--accent) 72%, var(--surface-2))";
    if (ratio >= 0.25) return "color-mix(in srgb, var(--accent) 48%, var(--surface-2))";
    return "color-mix(in srgb, var(--accent) 26%, var(--surface-2))";
  };

  return (
    <section className="m3-card-28 p-6">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-base font-semibold text-[var(--m3-on-surface)]">
            365-Day Activity Heatmap
          </h2>
          <p className="text-xs text-[var(--m3-on-surface-variant)]">
            {hovered
              ? `${hovered.logicalDate} — ${formatDuration(hovered.immersionSeconds)} · ${hovered.characters.toLocaleString()} chars · ${hovered.cardsMined} mined · ${hovered.lookupsCount} lookups`
              : "Hover a day to inspect immersion breakdown."}
          </p>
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
          viewBox={`0 0 ${Math.max(1, columns.length) * 14 + 4} 102`}
          className="h-28 w-full min-w-[680px]"
          role="img"
          aria-label="365-day immersion activity heatmap"
        >
          {columns.map((col, colIdx) =>
            col.map((cell, rowIdx) => (
              <rect
                key={`${colIdx}-${rowIdx}`}
                x={colIdx * 14 + 2}
                y={rowIdx * 14 + 2}
                width={11}
                height={11}
                rx={2.5}
                fill={cellFill(cell)}
                className={cell ? "cursor-pointer transition-opacity hover:opacity-80" : ""}
                onMouseEnter={() => {
                  if (cell) setHovered(cell);
                }}
                onMouseLeave={() => setHovered(null)}
              />
            )),
          )}
        </svg>
      </div>
    </section>
  );
}
