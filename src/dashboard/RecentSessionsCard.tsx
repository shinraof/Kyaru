import { useState } from "react";
import { Trash2 } from "lucide-react";
import type { SessionSummary } from "../services/types";
import {
  formatDuration,
  formatPrecisionDate,
  formatSessionSourceLabel,
} from "./formatters";

interface RecentSessionsCardProps {
  sessions: SessionSummary[];
  onDelete: (sessionUid: string) => void;
}

type SourceFilter = "all" | "manual" | "live" | "http";

export function RecentSessionsCard({
  sessions,
  onDelete,
}: RecentSessionsCardProps) {
  const [sourceFilter, setSourceFilter] = useState<SourceFilter>("all");

  const filteredSessions = sessions.filter((s) => {
    if (sourceFilter === "all") return true;
    const src = s.source.toLowerCase();
    if (sourceFilter === "manual") return src === "manual" || src === "csv";
    if (sourceFilter === "live") {
      return (
        src === "live" ||
        src === "event" ||
        src.startsWith("kyaru:") ||
        src.startsWith("reader:") ||
        src.startsWith("player:")
      );
    }
    return (
      src.startsWith("http") ||
      src.includes("kechimochi") ||
      src.startsWith("gsm")
    );
  });

  return (
    <section className="m3-card-28 p-6">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-base font-semibold text-[var(--m3-on-surface)]">
            Recent Sessions ({filteredSessions.length})
          </h2>
          <p className="text-xs text-[var(--m3-on-surface-variant)]">
            Unified MANUAL, GSM, and EPUB reader sessions.
          </p>
        </div>
        <div className="flex flex-wrap gap-1.5 text-[11px]">
          {(
            [
              ["all", "All"],
              ["manual", "Manual"],
              ["live", "Live"],
              ["http", "GSM / HTTP"],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              type="button"
              onClick={() => setSourceFilter(key)}
              className={`rounded-full px-3 py-1 font-medium transition cursor-pointer ${
                sourceFilter === key
                  ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                  : "bg-[var(--m3-surface-high)] text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
              }`}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {filteredSessions.length === 0 ? (
        <div className="py-8 text-center text-xs text-[var(--m3-on-surface-variant)]">
          No sessions match this filter.
        </div>
      ) : (
        <div className="space-y-2.5">
          {filteredSessions.map((s) => (
            <div
              key={s.uid}
              className="m3-card-20 flex flex-wrap items-center justify-between gap-3 px-4 py-3 text-xs"
            >
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-semibold text-[var(--m3-on-surface)]">
                    {s.workTitle}
                  </span>
                  {s.workVariant && (
                    <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                      {s.workVariant}
                    </span>
                  )}
                  {s.unitLabel && (
                    <span className="rounded-full bg-[var(--m3-primary-container)] px-2.5 py-0.5 text-[11px] text-[var(--m3-on-primary-container)]">
                      {s.unitLabel}
                    </span>
                  )}
                  <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                    {s.category} · {s.subcategory} · {formatSessionSourceLabel(s.source)}
                  </span>
                  {s.workCategory !== s.category && (
                    <span className="rounded-full bg-[var(--m3-warning)]/15 px-2 py-0.5 text-[10px] font-medium text-[var(--m3-warning)]">
                      Override ({s.workCategory} → {s.category})
                    </span>
                  )}
                </div>
                {s.notes && (
                  <div className="mt-0.5 truncate text-[var(--m3-on-surface-variant)]">
                    {s.notes}
                  </div>
                )}
              </div>

              <div className="m3-display-num flex items-center gap-4 text-right">
                <div>
                  <div className="font-medium text-[var(--m3-on-surface)]">
                    {formatDuration(s.activeReadingSeconds + s.lookupSeconds)}
                  </div>
                  <div className="text-[11px] text-[var(--m3-on-surface-variant)]">
                    {formatPrecisionDate(s.anchorDate, s.datePrecision)}
                  </div>
                </div>

                <div className="w-24">
                  <div className="font-medium text-[var(--m3-on-surface)]">
                    {s.charactersRead > 0
                      ? `${s.charactersRead.toLocaleString()} ch`
                      : s.pagesRead > 0
                        ? `${s.pagesRead} pg`
                        : "—"}
                  </div>
                  <div className="text-[11px] text-[var(--m3-on-surface-variant)]">
                    {s.cardsMined > 0 ? `${s.cardsMined} mined` : s.subcategory}
                  </div>
                </div>

                <button
                  type="button"
                  onClick={() => onDelete(s.uid)}
                  className="rounded-full p-2 text-[var(--m3-on-surface-variant)] transition hover:bg-[var(--m3-error)]/15 hover:text-[var(--m3-error)] cursor-pointer"
                  aria-label="Delete session"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
