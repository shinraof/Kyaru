import { useCallback, useEffect, useState } from "react";
import { Edit3, Loader2, Plus, Target, Trash2 } from "lucide-react";
import type {
  AppServices,
  GoalInput,
  GoalMetricType,
  GoalWithProgress,
} from "../services/types";
import { GoalFormModal } from "./GoalFormModal";

interface GoalsViewProps {
  services: AppServices;
  refreshNonce?: number;
  embeddedInStats?: boolean;
}

function formatMetricValue(metric: GoalMetricType, val: number): string {
  if (metric === "immersion_hours") {
    return `${val.toFixed(1)}h`;
  }
  return Math.round(val).toLocaleString();
}

function metricLabel(metric: GoalMetricType): string {
  switch (metric) {
    case "immersion_hours":
      return "Immersion Hours";
    case "characters":
      return "Characters";
    case "cards_mined":
      return "Cards Mined";
    case "works_completed":
      return "Works Completed";
    case "units_completed":
      return "Units Completed";
    case "custom":
      return "Custom";
  }
}

export function GoalsView({
  services,
  refreshNonce = 0,
  embeddedInStats = false,
}: GoalsViewProps) {
  const [goals, setGoals] = useState<GoalWithProgress[]>([]);
  const [logicalDate, setLogicalDate] = useState<string>("");
  const [loading, setLoading] = useState(true);
  const [showModal, setShowModal] = useState(false);
  const [editing, setEditing] = useState<GoalWithProgress | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadGoals = useCallback(async () => {
    setError(null);
    try {
      const [res, live] = await Promise.all([
        services.listGoals(),
        services.getLiveStats().catch(() => null),
      ]);
      setGoals(res);
      if (live?.logicalDate) {
        setLogicalDate(live.logicalDate);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [services]);

  useEffect(() => {
    void loadGoals();
  }, [loadGoals, refreshNonce]);

  const handleSave = async (input: GoalInput, editUid?: string) => {
    const updated = editUid
      ? await services.updateGoal(editUid, input)
      : await services.createGoal(input);
    setGoals(updated);
  };

  const handleDelete = async (uid: string) => {
    setError(null);
    try {
      await services.deleteGoal(uid);
      setGoals((prev) => prev.filter((g) => g.uid !== uid));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  if (loading) {
    return (
      <div className="flex h-full items-center justify-center py-16">
        <Loader2 className="h-6 w-6 animate-spin text-[var(--accent)]" />
      </div>
    );
  }

  return (
    <div className={embeddedInStats ? "" : "h-full overflow-y-auto p-6"}>
      <div className={embeddedInStats ? "mx-auto max-w-6xl space-y-5" : "mx-auto max-w-5xl space-y-6"}>
        <div
          className={`flex flex-wrap items-center gap-3 ${
            embeddedInStats ? "justify-end" : "justify-between"
          }`}
        >
          {!embeddedInStats && (
            <div>
              <h1 className="text-2xl font-bold tracking-tight text-[var(--m3-on-surface)]">
                Goals &amp; 30-Day Projections
              </h1>
              <p className="text-xs text-[var(--m3-on-surface-variant)]">
                Deadline pacing with Easy Days weekday weights and rolling 30-day velocity forecasts
              </p>
            </div>
          )}

          <button
            type="button"
            onClick={() => {
              setEditing(null);
              setShowModal(true);
            }}
            className="m3-fab inline-flex items-center gap-1.5 px-4 py-2.5 text-xs font-semibold cursor-pointer"
          >
            <Plus className="h-4 w-4" />
            Add Custom Goal
          </button>
        </div>

        {error && (
          <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-2 text-xs text-rose-300">
            {error}
          </div>
        )}

        {goals.length === 0 ? (
          <div className="flex flex-col items-center justify-center rounded-2xl border border-dashed border-[var(--border-subtle)] bg-[var(--surface-1)] py-16 text-center">
            <Target className="h-8 w-8 text-[var(--text-muted)]" />
            <p className="mt-3 text-sm font-medium text-[var(--text-primary)]">
              No goals configured yet
            </p>
            <p className="mt-1 max-w-sm text-xs text-[var(--text-muted)]">
              Create an immersion hours, character count, or card mining goal with custom media filters and Easy Days weights.
            </p>
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
            {goals.map((g) => {
              const pct = Math.min(100, Math.max(0, g.percentComplete));
              const badgeIcon = g.overrideIcon?.trim() || g.icon?.trim() || "🎯";
              const startLabel = g.startDateTime
                ? g.startDateTime.replace("T", " ")
                : g.startDate;
              const endLabel = g.endDateTime
                ? g.endDateTime.replace("T", " ")
                : (g.endDate ?? "Open-ended");
              return (
                <article
                  key={g.uid}
                  className="m3-card-28 flex flex-col justify-between p-6"
                >
                  <div>
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex items-start gap-3">
                        <span
                          aria-hidden="true"
                          className="flex h-10 w-10 shrink-0 items-center justify-center rounded-2xl bg-[var(--m3-surface-high)] text-lg"
                        >
                          {badgeIcon}
                        </span>
                        <div>
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="inline-block rounded-full bg-[var(--m3-primary-container)] px-3 py-0.5 text-[11px] font-medium text-[var(--m3-on-primary-container)]">
                              {metricLabel(g.metricType)}
                            </span>
                            {g.mediaType && (
                              <span className="inline-block rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                                {g.mediaType}
                              </span>
                            )}
                          </div>
                          <h2 className="mt-2 text-lg font-semibold text-[var(--m3-on-surface)]">
                            {g.name}
                          </h2>
                          <div className="mt-0.5 text-xs text-[var(--m3-on-surface-variant)]">
                            {startLabel} → {endLabel}
                          </div>
                        </div>
                      </div>

                      <div className="flex items-center gap-1">
                        <button
                          type="button"
                          onClick={() => {
                            setEditing(g);
                            setShowModal(true);
                          }}
                          className="rounded-full p-2 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] hover:text-[var(--m3-on-surface)] cursor-pointer"
                          title="Edit goal"
                        >
                          <Edit3 className="h-3.5 w-3.5" />
                        </button>
                        <button
                          type="button"
                          onClick={() => void handleDelete(g.uid)}
                          className="rounded-full p-2 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-error)]/15 hover:text-[var(--m3-error)] cursor-pointer"
                          title="Delete goal"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </button>
                      </div>
                    </div>

                    <div className="mt-4">
                      <div className="mb-2 flex items-baseline justify-between text-xs">
                        <span className="m3-display-num font-semibold text-[var(--m3-on-surface)]">
                          {formatMetricValue(g.metricType, g.achievedTotal)} /{" "}
                          {formatMetricValue(g.metricType, g.targetValue)}
                        </span>
                        <span className="m3-display-num font-semibold text-[var(--m3-primary)]">
                          {pct.toFixed(1)}%
                        </span>
                      </div>
                      {/* M3 Thick Gapped Progress Track */}
                      <div className="flex h-3 w-full items-center gap-1">
                        <div
                          style={{ width: `${Math.max(4, pct)}%` }}
                          className="h-full rounded-full bg-[var(--m3-primary)] transition-all"
                        />
                        {pct < 98 && (
                          <div className="h-2 flex-1 rounded-full bg-[var(--m3-surface-highest)]" />
                        )}
                      </div>
                    </div>

                    <div className="m3-card-12 mt-4 grid grid-cols-3 gap-2 p-3.5 text-xs">
                      <div>
                        <div className="text-[11px] text-[var(--text-muted)]">Today</div>
                        <div className="mt-0.5 font-semibold tabular-nums text-[var(--text-primary)]">
                          {formatMetricValue(g.metricType, g.achievedToday)} /{" "}
                          {formatMetricValue(g.metricType, g.requiredToday)}
                        </div>
                      </div>
                      <div>
                        <div className="text-[11px] text-[var(--text-muted)]">30d Pace</div>
                        <div className="mt-0.5 font-semibold tabular-nums text-[var(--text-primary)]">
                          {formatMetricValue(g.metricType, g.pace30dPerDay)}/d
                        </div>
                      </div>
                      <div>
                        <div className="text-[11px] text-[var(--text-muted)]">Projection</div>
                        <div className="mt-0.5 font-semibold tabular-nums text-[var(--text-primary)]">
                          {g.projectedCompletionDate ?? "—"}
                        </div>
                        {g.daysAheadOrBehind !== null && (
                          <div
                            className={`text-[10px] ${
                              g.daysAheadOrBehind >= 0 ? "text-emerald-400" : "text-amber-400"
                            }`}
                          >
                            {g.daysAheadOrBehind >= 0
                              ? `${g.daysAheadOrBehind}d ahead`
                              : `${Math.abs(g.daysAheadOrBehind)}d behind`}
                          </div>
                        )}
                      </div>
                    </div>
                  </div>
                </article>
              );
            })}
          </div>
        )}
      </div>

      {showModal && (
        <GoalFormModal
          initial={editing}
          defaultStartDate={logicalDate || undefined}
          onSave={handleSave}
          onClose={() => setShowModal(false)}
        />
      )}
    </div>
  );
}
