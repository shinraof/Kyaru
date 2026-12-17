import { useEffect, useState, type FormEvent } from "react";
import { Loader2, X } from "lucide-react";
import type {
  AppServices,
  DatePrecision,
  MediaCategory,
  Unit,
  WorkSummary,
} from "../services/types";
import { CATEGORIES, todayIsoDate } from "./formatters";

interface QuickLogModalProps {
  services: AppServices;
  works: WorkSummary[];
  initialWorkUid?: string;
  defaultDate?: string;
  onLogged: () => void;
  onClose: () => void;
}

export function QuickLogModal({
  services,
  works,
  initialWorkUid,
  defaultDate,
  onLogged,
  onClose,
}: QuickLogModalProps) {
  const defaultWork =
    works.find((w) => w.uid === initialWorkUid) ?? works[0] ?? null;

  const [workUid, setWorkUid] = useState(defaultWork?.uid ?? "");
  const [units, setUnits] = useState<Unit[]>([]);
  const [unitUid, setUnitUid] = useState("");
  const [category, setCategory] = useState<MediaCategory>(
    defaultWork?.category ?? "Reading",
  );
  const [precision, setPrecision] = useState<DatePrecision>("day");
  const [date, setDate] = useState(defaultDate || todayIsoDate());
  const [hours, setHours] = useState("0");
  const [minutes, setMinutes] = useState("30");
  const [chars, setChars] = useState("0");
  const [pages, setPages] = useState("0");
  const [cardsMined, setCardsMined] = useState("0");
  const [notes, setNotes] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!workUid) {
      setUnits([]);
      setUnitUid("");
      return;
    }
    const w = works.find((item) => item.uid === workUid);
    if (w) {
      setCategory(w.category);
    }
    let cancelled = false;
    void services
      .getWorkDetail(workUid)
      .then((d) => {
        if (!cancelled) {
          setUnits(d.units);
          setUnitUid("");
        }
      })
      .catch(() => {
        if (!cancelled) setUnits([]);
      });
    return () => {
      cancelled = true;
    };
  }, [workUid, works, services]);

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (!workUid) {
      setError("Please select a work first.");
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      const h = Math.max(0, Number.parseFloat(hours) || 0);
      const m = Math.max(0, Number.parseFloat(minutes) || 0);
      await services.logManualSession({
        workUid,
        unitUid: unitUid || null,
        category,
        date,
        datePrecision: precision,
        durationMinutes: h * 60 + m,
        charactersRead: Math.max(0, Number.parseInt(chars, 10) || 0),
        pagesRead: Math.max(0, Number.parseInt(pages, 10) || 0),
        cardsMined: Math.max(0, Number.parseInt(cardsMined, 10) || 0),
        notes,
      });
      onLogged();
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-sm">
      <form
        onSubmit={(e) => void handleSubmit(e)}
        className="animate-pop-spring m3-card-28 w-full max-w-lg bg-[var(--m3-surface-low)] shadow-2xl"
      >
        <div className="flex items-center justify-between px-6 pt-5 pb-3">
          <h2 className="text-lg font-semibold text-[var(--m3-on-surface)]">
            Log Immersion Session
          </h2>
          <button
            type="button"
            onClick={onClose}
            className="rounded-full p-2 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            aria-label="Close modal"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="space-y-3 p-6 text-xs">
          {error && (
            <div className="rounded-xl border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-3 py-2 text-[var(--danger)]">
              {error}
            </div>
          )}

          <label className="block">
            <span className="mb-1 block font-medium text-[var(--text-secondary)]">
              Work
            </span>
            <select
              value={workUid}
              onChange={(e) => setWorkUid(e.target.value)}
              className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
            >
              {works.length === 0 && <option value="">No works in library</option>}
              {works.map((w) => (
                <option key={w.uid} value={w.uid}>
                  {w.title}
                  {w.variant ? ` (${w.variant})` : ""}
                </option>
              ))}
            </select>
          </label>

          {units.length > 0 && (
            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Unit (Optional)
              </span>
              <select
                value={unitUid}
                onChange={(e) => setUnitUid(e.target.value)}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              >
                <option value="">Whole work / Unspecified</option>
                {units.map((u) => (
                  <option key={u.uid} value={u.uid}>
                    {u.numberLabel ? `#${u.numberLabel} ` : ""}
                    {u.title || u.unitKind}
                  </option>
                ))}
              </select>
            </label>
          )}

          <div>
            <div className="mb-1.5 flex items-center justify-between text-xs">
              <span className="font-medium text-[var(--text-secondary)]">
                Session Category
              </span>
              {(() => {
                const selectedWork = works.find((w) => w.uid === workUid);
                if (selectedWork && selectedWork.category !== category) {
                  return (
                    <span className="rounded-full bg-amber-500/15 px-2 py-0.5 text-[10px] font-medium text-amber-400">
                      Override ({selectedWork.category} → {category})
                    </span>
                  );
                }
                return null;
              })()}
            </div>
            <div className="grid grid-cols-4 gap-2">
              {CATEGORIES.map((cat) => (
                <button
                  key={cat}
                  type="button"
                  onClick={() => setCategory(cat)}
                  className={`rounded-xl border px-2.5 py-2 text-xs font-medium transition cursor-pointer ${
                    category === cat
                      ? "border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]"
                      : "border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  {cat}
                </button>
              ))}
            </div>
          </div>

          <div className="grid grid-cols-2 gap-3">

            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Date Precision
              </span>
              <select
                value={precision}
                onChange={(e) => {
                  const p = e.target.value as DatePrecision;
                  setPrecision(p);
                  if (p === "month") setDate(todayIsoDate().slice(0, 7));
                  else if (p === "year") setDate(todayIsoDate().slice(0, 4));
                  else setDate(todayIsoDate());
                }}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-2 text-sm text-[var(--text-primary)]"
              >
                <option value="day">Day</option>
                <option value="month">Month</option>
                <option value="year">Year</option>
              </select>
            </label>

            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Date
              </span>
              <input
                type={precision === "day" ? "date" : "text"}
                value={date}
                onChange={(e) => setDate(e.target.value)}
                placeholder={precision === "month" ? "YYYY-MM" : "YYYY"}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
          </div>

          <div className="grid grid-cols-2 gap-3 sm:grid-cols-5">
            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Hours
              </span>
              <input
                type="number"
                min={0}
                step="0.5"
                value={hours}
                onChange={(e) => setHours(e.target.value)}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Minutes
              </span>
              <input
                type="number"
                min={0}
                value={minutes}
                onChange={(e) => setMinutes(e.target.value)}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Characters
              </span>
              <input
                type="number"
                min={0}
                value={chars}
                onChange={(e) => setChars(e.target.value)}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Pages
              </span>
              <input
                type="number"
                min={0}
                value={pages}
                onChange={(e) => setPages(e.target.value)}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Mined
              </span>
              <input
                type="number"
                min={0}
                value={cardsMined}
                onChange={(e) => setCardsMined(e.target.value)}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
          </div>

          <label className="block">
            <span className="mb-1 block font-medium text-[var(--text-secondary)]">
              Notes
            </span>
            <input
              type="text"
              value={notes}
              onChange={(e) => setNotes(e.target.value)}
              placeholder="Optional chapter, episode, or session notes"
              className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
            />
          </label>
        </div>

        <div className="flex items-center justify-end gap-2 px-6 py-4">
          <button
            type="button"
            onClick={onClose}
            className="rounded-full px-4 py-2 text-xs font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            Cancel
          </button>
          <button
            type="submit"
            disabled={submitting || !workUid}
            className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-5 py-2 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
          >
            {submitting && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
            Save Session
          </button>
        </div>
      </form>
    </div>
  );
}
