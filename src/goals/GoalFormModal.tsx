import { useState, type FormEvent } from "react";
import { ChevronDown, Loader2, X } from "lucide-react";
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

const ICON_PRESETS: Array<{ value: string; label: string }> = [
  { value: "🎯", label: "🎯 Target" },
  { value: "📚", label: "📚 Books" },
  { value: "📖", label: "📖 Reading" },
  { value: "📺", label: "📺 Watching" },
  { value: "🎧", label: "🎧 Listening" },
  { value: "🎮", label: "🎮 Game" },
  { value: "🃏", label: "🃏 Cards" },
  { value: "🔥", label: "🔥 Streak" },
  { value: "⭐", label: "⭐ Milestone" },
  { value: "🏆", label: "🏆 Trophy" },
  { value: "🌸", label: "🌸 Immersion" },
];

function toLocalDateTimeInput(date: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function defaultStartDateTime(initial?: GoalWithProgress | null, defaultStartDate?: string): string {
  if (initial?.startDateTime) return initial.startDateTime;
  if (initial?.startDate) return `${initial.startDate}T00:00`;
  if (defaultStartDate) return `${defaultStartDate}T00:00`;
  return toLocalDateTimeInput(new Date());
}

function defaultEndDateTime(initial?: GoalWithProgress | null): string {
  if (initial?.endDateTime) return initial.endDateTime;
  if (initial?.endDate) return `${initial.endDate}T23:59`;
  return "";
}

function localTimeZoneName(): string {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || "local time";
  } catch {
    return "local time";
  }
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
  const [mediaType, setMediaType] = useState<string>(initial?.mediaType ?? "");
  const [targetDraft, setTargetDraft] = useState(
    initial ? String(initial.targetValue) : "100",
  );
  const [startDateTime, setStartDateTime] = useState(
    defaultStartDateTime(initial, defaultStartDate),
  );
  const [endDateTime, setEndDateTime] = useState(defaultEndDateTime(initial));
  const [icon, setIcon] = useState<string>(initial?.icon ?? "🎯");
  const [overrideIcon, setOverrideIcon] = useState<string>(initial?.overrideIcon ?? "");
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

  const resolvedIcon = overrideIcon.trim() || icon || "🎯";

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

  const handleSetNow = () => {
    setStartDateTime(toLocalDateTimeInput(new Date()));
  };

  const handleSet24HoursFromNow = () => {
    const dt = new Date(Date.now() + 24 * 60 * 60 * 1000);
    setEndDateTime(toLocalDateTimeInput(dt));
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const targetValue = Number.parseFloat(targetDraft);
    if (!Number.isFinite(targetValue) || targetValue <= 0) {
      setError("Target value must be a positive number.");
      return;
    }
    const startDate = startDateTime.slice(0, 10) || todayIsoDate();
    const endDate = endDateTime.trim() ? endDateTime.slice(0, 10) : null;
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
          endDate,
          easyDays,
          mediaType: mediaType.trim() || null,
          startDateTime: startDateTime.trim() || null,
          endDateTime: endDateTime.trim() || null,
          icon: icon.trim() || null,
          overrideIcon: overrideIcon.trim() || null,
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
        className="flex max-h-[90vh] w-full max-w-xl flex-col overflow-hidden rounded-2xl border border-[var(--border-strong)] bg-[var(--bg-elevated)] shadow-2xl"
      >
        <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-6 py-4">
          <div className="flex items-center gap-2.5">
            <span className="flex h-8 w-8 items-center justify-center rounded-xl bg-[var(--m3-primary-container)] text-base">
              {resolvedIcon}
            </span>
            <h2 className="text-base font-semibold text-[var(--text-primary)]">
              {initial ? "Edit Custom Goal" : "Create Custom Goal"}
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-[var(--text-muted)] hover:bg-[var(--surface-hover)] cursor-pointer"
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
              placeholder="e.g., Read 1M characters in January"
              className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
            />
          </label>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Metric Type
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
                Media Type
              </span>
              <select
                value={mediaType}
                onChange={(e) => setMediaType(e.target.value)}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              >
                <option value="">All Media Types</option>
                <optgroup label="Categories">
                  <option value="Reading">Reading</option>
                  <option value="Watching">Watching</option>
                  <option value="Listening">Listening</option>
                  <option value="Playing">Playing</option>
                </optgroup>
                <optgroup label="Subcategories">
                  <option value="Light Novel">Light Novel</option>
                  <option value="Novel">Novel</option>
                  <option value="Manga">Manga</option>
                  <option value="Visual Novel">Visual Novel</option>
                  <option value="Anime">Anime</option>
                  <option value="Podcast">Podcast</option>
                  <option value="Game">Game</option>
                </optgroup>
              </select>
            </label>
          </div>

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

          <div className="space-y-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3.5">
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <label className="block">
                <div className="mb-1 flex items-center justify-between gap-2">
                  <span className="font-medium text-[var(--text-secondary)]">
                    Start Date &amp; Time
                  </span>
                  <button
                    type="button"
                    onClick={handleSetNow}
                    className="rounded-md border border-[var(--border-subtle)] px-2 py-0.5 text-[10px] font-medium text-[var(--m3-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                  >
                    Now
                  </button>
                </div>
                <input
                  type="datetime-local"
                  required
                  value={startDateTime}
                  onChange={(e) => setStartDateTime(e.target.value)}
                  className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-2 text-xs text-[var(--text-primary)]"
                />
              </label>

              <label className="block">
                <div className="mb-1 flex items-center justify-between gap-2">
                  <span className="font-medium text-[var(--text-secondary)]">
                    End Date &amp; Time
                  </span>
                  <div className="flex items-center gap-1">
                    <button
                      type="button"
                      onClick={handleSet24HoursFromNow}
                      className="rounded-md border border-[var(--border-subtle)] px-2 py-0.5 text-[10px] font-medium text-[var(--m3-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                    >
                      24 hours from now
                    </button>
                    {endDateTime && (
                      <button
                        type="button"
                        onClick={() => setEndDateTime("")}
                        className="rounded-md border border-[var(--border-subtle)] px-1.5 py-0.5 text-[10px] text-[var(--text-muted)] hover:bg-[var(--surface-hover)] cursor-pointer"
                      >
                        Clear
                      </button>
                    )}
                  </div>
                </div>
                <input
                  type="datetime-local"
                  value={endDateTime}
                  onChange={(e) => setEndDateTime(e.target.value)}
                  className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-2 text-xs text-[var(--text-primary)]"
                />
              </label>
            </div>
            <p className="text-[11px] text-[var(--text-muted)]">
              Dates and times use your local timezone ({localTimeZoneName()}). Leave End Date &amp; Time blank for an open-ended goal.
            </p>
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Select an icon:
              </span>
              <div className="flex items-center gap-2">
                <span
                  aria-label="Selected goal icon preview"
                  className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] text-lg"
                >
                  {resolvedIcon}
                </span>
                <select
                  value={icon}
                  onChange={(e) => setIcon(e.target.value)}
                  className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
                >
                  {ICON_PRESETS.map((preset) => (
                    <option key={preset.value} value={preset.value}>
                      {preset.label}
                    </option>
                  ))}
                </select>
              </div>
            </label>

            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Override Icon:
              </span>
              <input
                type="text"
                maxLength={8}
                value={overrideIcon}
                onChange={(e) => setOverrideIcon(e.target.value)}
                placeholder="Any custom emoji (e.g., ⚔️)"
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
          </div>

          <details className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
            <summary className="flex cursor-pointer list-none items-center justify-between gap-2 font-medium text-[var(--text-primary)]">
              <span>Easy Days Multipliers (%)</span>
              <ChevronDown className="h-4 w-4 text-[var(--text-muted)]" />
            </summary>
            <div className="mt-3 space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="text-[11px] text-[var(--text-muted)]">
                  Scale daily required pace by weekday (0% = rest day, 100% = normal, 150% = push day)
                </div>
                <div className="flex gap-1.5">
                  <button
                    type="button"
                    onClick={() => applyPreset(100, 100)}
                    className="rounded border border-[var(--border-subtle)] px-2 py-0.5 text-[11px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                  >
                    Uniform
                  </button>
                  <button
                    type="button"
                    onClick={() => applyPreset(50, 50)}
                    className="rounded border border-[var(--border-subtle)] px-2 py-0.5 text-[11px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                  >
                    Light Weekend
                  </button>
                  <button
                    type="button"
                    onClick={() => applyPreset(150, 150)}
                    className="rounded border border-[var(--border-subtle)] px-2 py-0.5 text-[11px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] cursor-pointer"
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
          </details>
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-[var(--border-subtle)] px-6 py-4">
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border border-[var(--border-subtle)] px-4 py-2 text-xs text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] cursor-pointer"
          >
            Cancel
          </button>
          <button
            type="submit"
            disabled={saving}
            className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--accent)] px-4 py-2 text-xs font-semibold text-white hover:bg-[var(--accent-hover)] disabled:opacity-50 cursor-pointer"
          >
            {saving && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
            {initial ? "Save Changes" : "Create Goal"}
          </button>
        </div>
      </form>
    </div>
  );
}
