import { useEffect, useMemo, useState, type FormEvent } from "react";
import {
  AlertTriangle,
  ArrowLeftRight,
  ArrowRight,
  Check,
  GitMerge,
  Search,
  X,
} from "lucide-react";
import { formatDuration } from "../dashboard/formatters";
import type {
  AppServices,
  MergeWorksResult,
  WorkSummary,
} from "../services/types";
import { CoverImage } from "./CoverImage";

interface MergeWorkModalProps {
  services: AppServices;
  initialWork: WorkSummary;
  allWorks?: WorkSummary[];
  onMerged: (result: MergeWorksResult) => void;
  onClose: () => void;
}

function formatMediaLabel(work: WorkSummary): string {
  const sub = work.subcategory.trim();
  if (sub && sub.toLowerCase() !== "unknown") {
    return `${work.category} · ${sub}`;
  }
  return work.category;
}

function formatWorkStats(work: WorkSummary): string {
  const parts: string[] = [
    `${work.unitCount} ${work.unitCount === 1 ? "unit" : "units"}`,
    `${work.sessionCount} ${work.sessionCount === 1 ? "session" : "sessions"}`,
  ];
  if (work.loggedSeconds > 0) {
    parts.push(formatDuration(work.loggedSeconds));
  }
  if (work.loggedCharacters > 0) {
    parts.push(`${work.loggedCharacters.toLocaleString()} ch`);
  }
  return parts.join(" · ");
}

function WorkSlotCard({
  services,
  roleLabel,
  tone,
  work,
  placeholder,
}: {
  services: AppServices;
  roleLabel: string;
  tone: "keep" | "remove";
  work: WorkSummary | null;
  placeholder: string;
}) {
  const isKeep = tone === "keep";
  return (
    <div
      data-merge-slot={tone}
      className={`flex min-w-0 flex-1 flex-col gap-2 rounded-2xl border p-3.5 ${
        isKeep
          ? "border-[var(--m3-primary)]/45 bg-[var(--m3-primary-container)]/20"
          : "border-[var(--danger)]/40 bg-[var(--danger)]/5"
      }`}
    >
      <div className="flex items-center justify-between gap-2">
        <span
          className={`inline-flex items-center rounded-full px-2 py-0.5 text-[10px] font-bold uppercase tracking-wider ${
            isKeep
              ? "bg-[var(--m3-primary)] text-[var(--m3-on-primary)]"
              : "bg-[var(--danger)]/20 text-[var(--danger)]"
          }`}
        >
          {roleLabel}
        </span>
        {work?.status === "Archived" && (
          <span className="rounded-full bg-[var(--warning)]/20 px-2 py-0.5 text-[10px] font-semibold text-[var(--warning)]">
            Archived
          </span>
        )}
      </div>

      {work ? (
        <div className="flex min-w-0 items-start gap-3">
          <CoverImage
            services={services}
            sha256={work.coverBlobSha256}
            title={work.title}
            className="h-14 w-10 shrink-0 rounded-lg"
          />
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="truncate text-sm font-semibold text-[var(--text-primary)]">
                {work.title}
              </span>
              {work.variant.trim() && (
                <span className="rounded-full bg-[var(--m3-surface-highest)] px-2 py-0.5 text-[10px] font-medium text-[var(--m3-on-surface-variant)]">
                  {work.variant}
                </span>
              )}
            </div>
            <div className="mt-0.5 text-[11px] text-[var(--text-secondary)]">
              {formatMediaLabel(work)}
            </div>
            <div className="m3-display-num mt-1 truncate text-[11px] text-[var(--text-muted)]">
              {formatWorkStats(work)}
            </div>
          </div>
        </div>
      ) : (
        <div className="flex h-14 items-center justify-center rounded-xl border border-dashed border-[var(--border-subtle)] px-3 text-center text-xs text-[var(--text-muted)]">
          {placeholder}
        </div>
      )}
    </div>
  );
}

export function MergeWorkModal({
  services,
  initialWork,
  allWorks,
  onMerged,
  onClose,
}: MergeWorkModalProps) {
  const [loadedWorks, setLoadedWorks] = useState<WorkSummary[] | null>(
    allWorks ?? null,
  );
  const [loadingWorks, setLoadingWorks] = useState(allWorks === undefined);
  const [searchQuery, setSearchQuery] = useState("");
  const [partnerWorkUid, setPartnerWorkUid] = useState<string | null>(null);
  // When true: initialWork is kept (target) and partnerWork is merged into it & removed (source).
  // When false: partnerWork is kept (target) and initialWork is merged into it & removed (source).
  const [keepInitial, setKeepInitial] = useState(true);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (allWorks !== undefined) {
      setLoadedWorks(allWorks);
      setLoadingWorks(false);
      return;
    }
    let active = true;
    setLoadingWorks(true);
    void services
      .getLibrarySnapshot({ includeArchived: true })
      .then((snap) => {
        if (!active) return;
        setLoadedWorks(snap.works);
      })
      .catch((err) => {
        if (!active) return;
        setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (active) setLoadingWorks(false);
      });
    return () => {
      active = false;
    };
  }, [allWorks, services]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !submitting) {
        onClose();
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [onClose, submitting]);

  const candidates = useMemo(() => {
    const pool = (loadedWorks ?? []).filter((w) => w.uid !== initialWork.uid);
    const q = searchQuery.trim().toLowerCase();
    const filtered = q
      ? pool.filter((w) => {
          const haystack = [
            w.title,
            w.variant,
            w.category,
            w.subcategory,
            w.status,
          ]
            .join(" ")
            .toLowerCase();
          return haystack.includes(q);
        })
      : pool;

    const initialTitleLower = initialWork.title.trim().toLowerCase();
    return [...filtered].sort((a, b) => {
      const aSameTitle = a.title.trim().toLowerCase() === initialTitleLower ? 0 : 1;
      const bSameTitle = b.title.trim().toLowerCase() === initialTitleLower ? 0 : 1;
      if (aSameTitle !== bSameTitle) return aSameTitle - bSameTitle;
      const aSameCat = a.category === initialWork.category ? 0 : 1;
      const bSameCat = b.category === initialWork.category ? 0 : 1;
      if (aSameCat !== bSameCat) return aSameCat - bSameCat;
      return (
        a.title.localeCompare(b.title, undefined, { sensitivity: "base" }) ||
        a.variant.localeCompare(b.variant, undefined, { sensitivity: "base" })
      );
    });
  }, [loadedWorks, initialWork, searchQuery]);

  const partnerWork = useMemo(
    () =>
      partnerWorkUid
        ? (loadedWorks ?? []).find((w) => w.uid === partnerWorkUid) ?? null
        : null,
    [loadedWorks, partnerWorkUid],
  );

  const targetWork: WorkSummary | null = keepInitial ? initialWork : partnerWork;
  const sourceWork: WorkSummary | null = keepInitial ? partnerWork : initialWork;

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (!sourceWork || !targetWork) {
      setError("Select another media entry to merge.");
      return;
    }
    setError(null);
    setSubmitting(true);
    try {
      const result = await services.mergeWorks({
        sourceWorkUid: sourceWork.uid,
        targetWorkUid: targetWork.uid,
      });
      onMerged(result);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-xs"
      role="dialog"
      aria-modal="true"
      aria-labelledby="merge-work-modal-title"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !submitting) {
          onClose();
        }
      }}
    >
      <div className="flex max-h-[90vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border border-[var(--border-strong)] bg-[var(--bg-elevated)] shadow-2xl">
        <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-6 py-4">
          <div className="flex items-center gap-2">
            <GitMerge className="h-4 w-4 text-[var(--m3-primary)]" />
            <h2
              id="merge-work-modal-title"
              className="text-base font-semibold text-[var(--text-primary)]"
            >
              Merge Media Entries
            </h2>
          </div>
          <button
            type="button"
            disabled={submitting}
            onClick={onClose}
            className="rounded-lg p-1.5 text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
            aria-label="Close modal"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <form
          onSubmit={(e) => void handleSubmit(e)}
          className="flex min-h-0 flex-1 flex-col overflow-y-auto px-6 py-4 space-y-4"
        >
          {/* Direction preview + Swap button */}
          <div className="space-y-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs font-semibold uppercase tracking-wider text-[var(--text-muted)]">
                Merge Direction
              </span>
              <button
                type="button"
                onClick={() => setKeepInitial((v) => !v)}
                className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                aria-label="Swap merge direction"
              >
                <ArrowLeftRight className="h-3.5 w-3.5" />
                <span>Swap direction</span>
              </button>
            </div>

            <div className="flex flex-col items-stretch gap-2.5 sm:flex-row sm:items-center">
              <WorkSlotCard
                services={services}
                roleLabel="Merge & Remove"
                tone="remove"
                work={sourceWork}
                placeholder="Select the entry to merge & remove below"
              />
              <div className="flex shrink-0 items-center justify-center text-[var(--text-muted)]">
                <ArrowRight className="h-4 w-4 rotate-90 sm:rotate-0" />
              </div>
              <WorkSlotCard
                services={services}
                roleLabel="Keep"
                tone="keep"
                work={targetWork}
                placeholder="Select the surviving entry below"
              />
            </div>
          </div>

          {/* Second work picker */}
          <div className="space-y-2">
            <label className="block text-xs font-semibold uppercase tracking-wider text-[var(--text-muted)]">
              Select second media entry
            </label>
            <div className="relative flex items-center">
              <Search className="pointer-events-none absolute left-3 h-3.5 w-3.5 text-[var(--text-muted)]" />
              <input
                type="search"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder="Search by title, variant, or category..."
                aria-label="Search media entries to merge"
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] py-2 pl-9 pr-3 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--m3-primary)] focus:outline-none"
              />
            </div>

            <div
              role="listbox"
              aria-label="Media entries available to merge"
              className="max-h-56 space-y-1.5 overflow-y-auto rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2"
            >
              {loadingWorks ? (
                <div className="py-6 text-center text-xs text-[var(--text-muted)]">
                  Loading media entries...
                </div>
              ) : candidates.length === 0 ? (
                <div className="py-6 text-center text-xs text-[var(--text-muted)]">
                  {(loadedWorks?.length ?? 0) < 2
                    ? "Add at least one more media entry before merging."
                    : "No matching media entries found."}
                </div>
              ) : (
                candidates.map((work) => {
                  const selected = partnerWorkUid === work.uid;
                  return (
                    <button
                      key={work.uid}
                      type="button"
                      role="option"
                      aria-selected={selected}
                      onClick={() => setPartnerWorkUid(work.uid)}
                      className={`flex w-full items-center justify-between gap-3 rounded-xl border px-3 py-2 text-left transition-colors cursor-pointer ${
                        selected
                          ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)]/35"
                          : "border-transparent bg-[var(--bg-elevated)] hover:bg-[var(--surface-hover)]"
                      }`}
                    >
                      <div className="flex min-w-0 flex-1 items-center gap-2.5">
                        <CoverImage
                          services={services}
                          sha256={work.coverBlobSha256}
                          title={work.title}
                          className="h-10 w-7 shrink-0 rounded"
                        />
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="truncate text-xs font-semibold text-[var(--text-primary)]">
                              {work.title}
                            </span>
                            {work.variant.trim() && (
                              <span className="rounded-full bg-[var(--m3-surface-highest)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--m3-on-surface-variant)]">
                                {work.variant}
                              </span>
                            )}
                            {work.status === "Archived" && (
                              <span className="rounded-full bg-[var(--warning)]/20 px-1.5 py-0.5 text-[10px] font-semibold text-[var(--warning)]">
                                Archived
                              </span>
                            )}
                          </div>
                          <div className="mt-0.5 flex flex-wrap items-center gap-x-2 text-[11px] text-[var(--text-secondary)]">
                            <span>{formatMediaLabel(work)}</span>
                            <span className="m3-display-num text-[var(--text-muted)]">
                              {formatWorkStats(work)}
                            </span>
                          </div>
                        </div>
                      </div>
                      {selected && (
                        <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-[var(--m3-primary)] text-[var(--m3-on-primary)]">
                          <Check className="h-3 w-3" />
                        </span>
                      )}
                    </button>
                  );
                })
              )}
            </div>
          </div>

          {/* Explanation callout */}
          <div className="flex items-start gap-2.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3 text-xs text-[var(--text-secondary)]">
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-[var(--warning)]" />
            <p className="leading-relaxed">
              {sourceWork && targetWork ? (
                <>
                  All sessions, reading/lookup/mining events, units (merging
                  matching units), milestones, tags, and missing metadata from{" "}
                  <strong className="font-semibold text-[var(--text-primary)]">
                    {sourceWork.title}
                    {sourceWork.variant.trim() ? ` (${sourceWork.variant})` : ""}
                  </strong>{" "}
                  will move into{" "}
                  <strong className="font-semibold text-[var(--text-primary)]">
                    {targetWork.title}
                    {targetWork.variant.trim() ? ` (${targetWork.variant})` : ""}
                  </strong>
                  , and the duplicate entry will be removed. This cannot be undone.
                </>
              ) : (
                "All sessions, reading/lookup/mining events, units (merging matching units), milestones, tags, and missing metadata from the source entry will move into the surviving entry, and the duplicate entry will be removed."
              )}
            </p>
          </div>

          {error && (
            <div className="rounded-lg border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-3 py-2 text-xs text-[var(--danger)]">
              {error}
            </div>
          )}

          <div className="flex items-center justify-end gap-2 border-t border-[var(--border-subtle)] pt-3">
            <button
              type="button"
              disabled={submitting}
              onClick={onClose}
              className="rounded-lg border border-[var(--border-subtle)] px-3.5 py-1.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={!sourceWork || !targetWork || submitting}
              className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-50 cursor-pointer"
            >
              <GitMerge className="h-3.5 w-3.5" />
              <span>{submitting ? "Merging..." : "Merge Entries"}</span>
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
