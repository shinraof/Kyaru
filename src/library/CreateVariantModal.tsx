import { useState, type FormEvent } from "react";
import { GitBranch, X } from "lucide-react";

interface CreateVariantModalProps {
  workTitle: string;
  existingVariants: string[];
  onConfirm: (variant: string) => Promise<void>;
  onClose: () => void;
}

export function CreateVariantModal({
  workTitle,
  existingVariants,
  onConfirm,
  onClose,
}: CreateVariantModalProps) {
  const [variant, setVariant] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const trimmed = variant.trim();
    if (!trimmed) {
      setError("Enter a variant name.");
      return;
    }
    const lower = trimmed.toLowerCase();
    if (existingVariants.some((v) => v.trim().toLowerCase() === lower)) {
      setError(`A variant named "${trimmed}" already exists for "${workTitle}".`);
      return;
    }
    setSubmitting(true);
    try {
      await onConfirm(trimmed);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-xs">
      <div className="w-full max-w-md rounded-2xl border border-[var(--border-strong)] bg-[var(--bg-elevated)] p-6 shadow-2xl">
        <div className="mb-4 flex items-center justify-between">
          <div className="flex items-center gap-2">
            <GitBranch className="h-4 w-4 text-[var(--m3-primary)]" />
            <h2 className="text-base font-semibold text-[var(--text-primary)]">
              Create Variant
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
          <p className="text-xs text-[var(--text-secondary)]">
            Create a new library entry for &ldquo;{workTitle}&rdquo;. Metadata, cover art, tags, and facets will be copied while units and sessions start empty.
          </p>
          <label className="block">
            <span className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
              Variant Name *
            </span>
            <input
              type="text"
              required
              value={variant}
              onChange={(e) => setVariant(e.target.value)}
              placeholder="e.g. Reread, Manga, Bunko, 2026"
              autoFocus
              className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)] focus:border-[var(--accent)] focus:outline-none"
            />
          </label>

          {error && (
            <div className="rounded-lg border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-3 py-2 text-xs text-[var(--danger)]">
              {error}
            </div>
          )}

          <div className="flex items-center justify-end gap-2 pt-1">
            <button
              type="button"
              onClick={onClose}
              className="rounded-lg border border-[var(--border-subtle)] px-3 py-1.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={submitting}
              className="rounded-lg bg-[var(--accent)] px-4 py-1.5 text-xs font-semibold text-white hover:bg-[var(--accent-hover)] disabled:opacity-50"
            >
              {submitting ? "Creating..." : "Create Variant"}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
