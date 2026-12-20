import { useState, type FormEvent } from "react";
import { Gauge, X } from "lucide-react";

interface ReadingSpeedModalProps {
  workTitle: string;
  currentSpeed: number | null;
  saving?: boolean;
  onSave: (charsPerHour: number | null) => Promise<void>;
  onClose: () => void;
}

const MAX_SPEED_CPH = 5_000_000;

export function ReadingSpeedModal({
  workTitle,
  currentSpeed,
  saving = false,
  onSave,
  onClose,
}: ReadingSpeedModalProps) {
  const [draft, setDraft] = useState(
    currentSpeed !== null && currentSpeed > 0 ? String(Math.round(currentSpeed)) : "",
  );
  const [error, setError] = useState<string | null>(null);

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const trimmed = draft.trim();
    if (!trimmed) {
      try {
        await onSave(null);
        onClose();
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      }
      return;
    }
    const parsed = Number.parseInt(trimmed.replace(/,/g, ""), 10);
    if (!Number.isFinite(parsed) || parsed <= 0 || parsed > MAX_SPEED_CPH) {
      setError(`Enter a positive number between 1 and ${MAX_SPEED_CPH.toLocaleString()} chars/hr.`);
      return;
    }
    try {
      await onSave(parsed);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleReset = async () => {
    setError(null);
    try {
      await onSave(null);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-xs">
      <div className="w-full max-w-md rounded-2xl border border-[var(--border-strong)] bg-[var(--bg-elevated)] p-6 shadow-2xl">
        <div className="mb-4 flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Gauge className="h-4 w-4 text-[var(--m3-primary)]" />
            <h2 className="text-base font-semibold text-[var(--text-primary)]">
              Set Custom Reading Speed
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
            aria-label="Close modal"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <form onSubmit={(e) => void handleSubmit(e)} className="space-y-4">
          <label className="block">
            <span className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
              Reading speed for &ldquo;{workTitle}&rdquo; (chars/hr)
            </span>
            <input
              type="text"
              inputMode="numeric"
              value={draft}
              onChange={(e) => setDraft(e.target.value.replace(/[^\d,]/g, ""))}
              placeholder="e.g. 18000"
              autoFocus
              className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm tabular-nums text-[var(--text-primary)] focus:border-[var(--accent)] focus:outline-none"
            />
            <p className="mt-1.5 text-xs text-[var(--text-muted)]">
              Overrides the automatic speed estimate for this work only. Leave blank to return to automatic calculation.
            </p>
          </label>

          {error && (
            <div className="rounded-lg border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-3 py-2 text-xs text-[var(--danger)]">
              {error}
            </div>
          )}

          <div className="flex items-center justify-between gap-2 pt-1">
            <div>
              {currentSpeed !== null && (
                <button
                  type="button"
                  disabled={saving}
                  onClick={() => void handleReset()}
                  className="rounded-lg border border-[var(--border-subtle)] px-3 py-1.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-50"
                >
                  Reset to Auto
                </button>
              )}
            </div>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={onClose}
                className="rounded-lg border border-[var(--border-subtle)] px-3 py-1.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={saving}
                className="rounded-lg bg-[var(--accent)] px-4 py-1.5 text-xs font-semibold text-white hover:bg-[var(--accent-hover)] disabled:opacity-50"
              >
                {saving ? "Saving..." : "Save"}
              </button>
            </div>
          </div>
        </form>
      </div>
    </div>
  );
}
