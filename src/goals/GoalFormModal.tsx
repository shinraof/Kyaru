import { useState, type FormEvent } from "react";
import { Loader2, X } from "lucide-react";
import { todayIsoDate } from "../dashboard/formatters";
import type {
  EasyDays,
  GoalInput,
  GoalMetricType,
  GoalWithProgress,
} from "../services/types";

interface GoalFormModalProps {
  initial?: GoalWithProgress | null;
  defaultStartDate?: string;
  onSave: (input: GoalInput, editUid?: string) => Promise<void>;
  onClose: () => void;
}

const DEFAULT_EASY_DAYS: EasyDays = {
  mon: 100,
  tue: 100,
  wed: 100,
  thu: 100,
  fri: 100,
  sat: 100,
  sun: 100,
};

const WEEKDAYS: Array<{ key: keyof EasyDays; label: string }> = [
  { key: "mon", label: "Mon" },
  { key: "tue", label: "Tue" },
  { key: "wed", label: "Wed" },
  { key: "thu", label: "Thu" },
  { key: "fri", label: "Fri" },
  { key: "sat", label: "Sat" },
  { key: "sun", label: "Sun" },
];

function addDaysIso(baseIso: string, days: number): string {
  const [y, m, d] = baseIso.split("-").map(Number);
  const dt = new Date(Date.UTC(y, m - 1, d));
  dt.setUTCDate(dt.getUTCDate() + days);
  return dt.toISOString().slice(0, 10);
}

export function GoalFormModal({
  initial,
  defaultStartDate,
  onSave,
  onClose,
}: GoalFormModalProps) {
  const [name, setName] = useState(initial?.name ?? "");
  const [metricType, setMetricType] = useState<GoalMetricType>(
    initial?.metricType === "custom" ? "immersion_hours" : (initial?.metricType ?? "immersion_hours"),
  );
  const [targetDraft, setTargetDraft] = useState(
    initial ? String(initial.targetValue) : "100",
  );
  const [startDate, setStartDate] = useState(
    initial?.startDate ?? defaultStartDate ?? todayIsoDate(),
  );
  const [endDate, setEndDate] = useState(initial?.endDate ?? "");
  const initialEasy = initial?.easyDays ?? DEFAULT_EASY_DAYS;
  const [easyDrafts, setEasyDrafts] = useState<Record<keyof EasyDays, string>>({
    mon: String(initialEasy.mon),
    tue: String(initialEasy.tue),
    wed: String(initialEasy.wed),
    thu: String(initialEasy.thu),
    fri: String(initialEasy.fri),
    sat: String(initialEasy.sat),
    sun: String(initialEasy.sun),
  });
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const applyPreset = (sat: number, sun: number) => {
    setEasyDrafts({
      mon: "100",
      tue: "100",
      wed: "100",
      thu: "100",
      fri: "100",
      sat: String(sat),
      sun: String(sun),
    });
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const targetValue = Number.parseFloat(targetDraft);
    if (!Number.isFinite(targetValue) || targetValue <= 0) {
      setError("Target value must be a positive number.");
      return;
    }
    const parseWeight = (raw: string) => {
      const n = Number.parseInt(raw, 10);
      return Number.isFinite(n) ? Math.min(200, Math.max(0, n)) : 100;
    };
    const easyDays: EasyDays = {
      mon: parseWeight(easyDrafts.mon),
      tue: parseWeight(easyDrafts.tue),
      wed: parseWeight(easyDrafts.wed),
      thu: parseWeight(easyDrafts.thu),
      fri: parseWeight(easyDrafts.fri),
      sat: parseWeight(easyDrafts.sat),
      sun: parseWeight(easyDrafts.sun),
    };
    setSaving(true);
    setError(null);
    try {
      await onSave(
        {
          name: name.trim(),
          metricType,
          targetValue,
          startDate,
          endDate: endDate.trim() || null,
          easyDays,
        },
        initial?.uid,
      );
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-xs">
      <form
        onSubmit={(e) => void handleSubmit(e)}
        className="flex max-h-[90vh] w-full max-w-lg flex-col overflow-hidden rounded-2xl border border-[var(--border-strong)] bg-[var(--bg-elevated)] shadow-2xl"
      >
        <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-6 py-4">
          <h2 className="text-base font-semibold text-[var(--text-primary)]">
            {initial ? "Edit Goal" : "Create Goal"}
          </h2>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-[var(--text-muted)] hover:bg-[var(--surface-hover)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="space-y-4 overflow-y-auto p-6 text-xs">
          {error && (
            <div className="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-rose-300">
              {error}
            </div>
          )}

          <label className="block">
            <span className="mb-1 block font-medium text-[var(--text-secondary)]">
              Goal Name
            </span>
            <input
              type="text"
              required
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="e.g. 1,000 Immersion Hours by Year End"
              className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
            />
          </label>

          <div className="grid grid-cols-2 gap-3">
            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Metric
              </span>
              <select
                value={metricType}
                onChange={(e) => setMetricType(e.target.value as GoalMetricType)}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              >
                <option value="immersion_hours">Immersion Hours</option>
                <option value="characters">Characters Read</option>
                <option value="cards_mined">Cards Mined</option>
                <option value="works_completed">Works Completed</option>
                <option value="units_completed">Units Completed</option>
              </select>
            </label>

            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Target Value
              </span>
              <input
                type="number"
                min={0.1}
                step="any"
                required
                value={targetDraft}
                onChange={(e) => setTargetDraft(e.target.value)}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
          </div>

          <div className="grid grid-cols-2 gap-3">
            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Start Date
              </span>
              <input
                type="date"
                required
                value={startDate}
                onChange={(e) => setStartDate(e.target.value)}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>

            <label className="block">
              <div className="mb-1 flex items-center justify-between">
                <span className="font-medium text-[var(--text-secondary)]">
                  Deadline (optional)
                </span>
                <div className="flex gap-1 text-[10px]">
                  <button
                    type="button"
                    onClick={() => setEndDate(addDaysIso(startDate, 30))}
                    className="rounded border border-[var(--border-subtle)] px-1.5 py-0.5 text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
                  >
                    +30d
                  </button>
                  <button
                    type="button"
                    onClick={() => setEndDate(addDaysIso(startDate, 90))}
                    className="rounded border border-[var(--border-subtle)] px-1.5 py-0.5 text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
                  >
                    +90d
                  </button>
                  <button
                    type="button"
                    onClick={() => setEndDate(`${startDate.slice(0, 4)}-12-31`)}
                    className="rounded border border-[var(--border-subtle)] px-1.5 py-0.5 text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
                  >
                    Year End
                  </button>
                  {endDate && (
                    <button
                      type="button"
                      onClick={() => setEndDate("")}
                      className="rounded border border-[var(--border-subtle)] px-1.5 py-0.5 text-[var(--text-muted)] hover:bg-[var(--surface-hover)]"
                    >
                      Clear
                    </button>
                  )}
                </div>
              </div>
              <input
                type="date"
                value={endDate}
                onChange={(e) => setEndDate(e.target.value)}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
          </div>

          <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
            <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
              <div>
                <div className="font-medium text-[var(--text-primary)]">
                  Easy Days Multipliers (%)
                </div>
                <div className="text-[11px] text-[var(--text-muted)]">
                  Scale daily required pace by weekday (0% = rest day, 100% = normal, 150% = push day)
                </div>
              </div>
              <div className="flex gap-1.5">
                <button
                  type="button"
                  onClick={() => applyPreset(100, 100)}
                  className="rounded border border-[var(--border-subtle)] px-2 py-0.5 text-[11px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
                >
                  Uniform
                </button>
                <button
                  type="button"
                  onClick={() => applyPreset(50, 50)}
                  className="rounded border border-[var(--border-subtle)] px-2 py-0.5 text-[11px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
                >
                  Light Weekend
                </button>
                <button
                  type="button"
                  onClick={() => applyPreset(150, 150)}
                  className="rounded border border-[var(--border-subtle)] px-2 py-0.5 text-[11px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
                >
                  Heavy Weekend
                </button>
              </div>
            </div>

            <div className="grid grid-cols-7 gap-2">
              {WEEKDAYS.map((wd) => (
                <label key={wd.key} className="flex flex-col items-center gap-1">
                  <span className="text-[11px] font-medium text-[var(--text-secondary)]">
                    {wd.label}
                  </span>
                  <input
                    type="number"
                    min={0}
                    max={200}
                    value={easyDrafts[wd.key]}
                    onChange={(e) =>
                      setEasyDrafts({ ...easyDrafts, [wd.key]: e.target.value })
                    }
                    className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-1.5 py-1 text-center text-xs text-[var(--text-primary)]"
                  />
                </label>
              ))}
            </div>
          </div>
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-[var(--border-subtle)] px-6 py-4">
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border border-[var(--border-subtle)] px-4 py-2 text-xs text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
          >
            Cancel
          </button>
          <button
            type="submit"
            disabled={saving}
            className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--accent)] px-4 py-2 text-xs font-semibold text-white hover:bg-[var(--accent-hover)] disabled:opacity-50"
          >
            {saving && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
            {initial ? "Save Changes" : "Create Goal"}
          </button>
        </div>
      </form>
    </div>
  );
}
