import type { HourlyRhythmBin, WeekdayRhythmBin } from "../services/types";
import { formatDuration } from "./formatters";

interface RhythmCardsProps {
  hourly: HourlyRhythmBin[];
  weekday: WeekdayRhythmBin[];
}

export function RhythmCards({ hourly, weekday }: RhythmCardsProps) {
  const maxHourImm = Math.max(1, ...hourly.map((h) => h.immersionSeconds));
  const maxWeekdayImm = Math.max(1, ...weekday.map((w) => w.immersionSeconds));

  return (
    <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
      <section className="m3-card-28 p-6">
        <h2 className="text-base font-semibold text-[var(--m3-on-surface)]">
          Hourly Rhythm (00:00 – 23:00)
        </h2>
        <p className="mb-3 text-xs text-[var(--m3-on-surface-variant)]">
          Total immersion time by local hour of day.
        </p>

        <svg viewBox="0 0 480 120" className="h-32 w-full" role="img" aria-label="Hourly immersion rhythm">
          {hourly.map((bin) => {
            const barH = Math.max(
              bin.immersionSeconds > 0 ? 3 : 1,
              (bin.immersionSeconds / maxHourImm) * 86,
            );
            const x = bin.hour * 19.5 + 8;
            return (
              <g key={bin.hour}>
                <title>
                  {String(bin.hour).padStart(2, "0")}:00 — {formatDuration(bin.immersionSeconds)}
                  {bin.weightedCph > 0 ? ` · ${Math.round(bin.weightedCph).toLocaleString()} cph` : ""}
                </title>
                <rect
                  x={x}
                  y={96 - barH}
                  width={13}
                  height={barH}
                  rx={2}
                  fill={bin.immersionSeconds > 0 ? "var(--accent)" : "var(--surface-2)"}
                />
                {bin.hour % 3 === 0 && (
                  <text
                    x={x + 6.5}
                    y={112}
                    textAnchor="middle"
                    fontSize={9}
                    fill="var(--text-muted)"
                  >
                    {String(bin.hour).padStart(2, "0")}
                  </text>
                )}
              </g>
            );
          })}
        </svg>
      </section>

      <section className="m3-card-28 p-6">
        <h2 className="text-base font-semibold text-[var(--m3-on-surface)]">
          Weekday Rhythm
        </h2>
        <p className="mb-3 text-xs text-[var(--m3-on-surface-variant)]">
          Cumulative immersion distribution across Monday–Sunday.
        </p>

        <div className="space-y-2">
          {weekday.map((bin) => {
            const pct =
              bin.immersionSeconds > 0
                ? Math.max(4, (bin.immersionSeconds / maxWeekdayImm) * 100)
                : 0;
            return (
              <div key={bin.weekdayIndex} className="flex items-center gap-3 text-xs">
                <span className="w-8 font-medium text-[var(--text-secondary)]">
                  {bin.label}
                </span>
                <div className="h-2.5 flex-1 overflow-hidden rounded-full bg-[var(--surface-2)]">
                  <div
                    className="h-full rounded-full bg-[var(--accent)]"
                    style={{ width: `${pct}%` }}
                  />
                </div>
                <span className="w-24 text-right text-[var(--text-muted)]">
                  {formatDuration(bin.immersionSeconds)}
                </span>
              </div>
            );
          })}
        </div>
      </section>
    </div>
  );
}
