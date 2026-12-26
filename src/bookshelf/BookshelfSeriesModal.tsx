import { useEffect, useMemo, useState, type FormEvent } from "react";
import { Check, Layers, Loader2, Search, X } from "lucide-react";
import { CoverImage } from "../library/CoverImage";
import {
  detectBookshelfGrouping,
  extractSeriesStem,
} from "../reader/epub/bookshelfGrouping";
import type { AppServices, BookshelfWork } from "../services/types";

export interface BookshelfSeriesLinkedResult {
  targetWorkUid: string;
  seriesTitle: string;
  linkedCount: number;
}

export interface BookshelfSeriesModalProps {
  services: AppServices;
  selectedBooks: BookshelfWork[];
  allBooks: BookshelfWork[];
  onLinked: (result: BookshelfSeriesLinkedResult) => void;
  onClose: () => void;
}

type SeriesLinkMode = "new" | "existing";

function parseVolumeOrderNumber(book: BookshelfWork): number | null {
  const fromTitle = extractSeriesStem(book.title).volumeLabel;
  const candidate = fromTitle ?? book.units[0]?.numberLabel?.trim() ?? "";
  if (!candidate) return null;
  const match = /(\d+(?:\.\d+)?)/.exec(candidate);
  if (!match) return null;
  const parsed = Number.parseFloat(match[1]);
  return Number.isFinite(parsed) ? parsed : null;
}

function compareSelectedBooks(a: BookshelfWork, b: BookshelfWork): number {
  const stemA = extractSeriesStem(a.title).stem.toLowerCase();
  const stemB = extractSeriesStem(b.title).stem.toLowerCase();
  if (stemA && stemA === stemB) {
    const numA = parseVolumeOrderNumber(a);
    const numB = parseVolumeOrderNumber(b);
    if (numA !== null && numB !== null && numA !== numB) {
      return numA - numB;
    }
  }
  return a.title.localeCompare(b.title, "ja", { numeric: true });
}

export function suggestSeriesTitle(books: BookshelfWork[]): string {
  if (books.length === 0) return "";
  const grouping = detectBookshelfGrouping(
    books.map((b) => ({
      title: b.title,
      suggestedWorkTitle: b.title,
      suggestedNumberLabel: b.units[0]?.numberLabel ?? "1",
      matchedWorkUid: null,
    })),
  );
  const candidate = grouping.suggestedBookshelfName.trim();
  if (candidate) return candidate;
  const fallbackStem = extractSeriesStem(books[0].title).stem.trim();
  return fallbackStem || books[0].title.trim();
}

export function BookshelfSeriesModal({
  services,
  selectedBooks,
  allBooks,
  onLinked,
  onClose,
}: BookshelfSeriesModalProps) {
  const orderedBooks = useMemo(
    () => [...selectedBooks].sort(compareSelectedBooks),
    [selectedBooks],
  );

  const selectedUidSet = useMemo(
    () => new Set(orderedBooks.map((b) => b.uid)),
    [orderedBooks],
  );

  const existingCandidates = useMemo(() => {
    return allBooks
      .filter((b) => !selectedUidSet.has(b.uid))
      .sort((a, b) => {
        const aMulti = a.units.length > 1 ? 1 : 0;
        const bMulti = b.units.length > 1 ? 1 : 0;
        if (aMulti !== bMulti) return bMulti - aMulti;
        return a.title.localeCompare(b.title, "ja", { numeric: true });
      });
  }, [allBooks, selectedUidSet]);

  const initialMode: SeriesLinkMode =
    orderedBooks.length === 1 && existingCandidates.length > 0
      ? "existing"
      : "new";

  const [mode, setMode] = useState<SeriesLinkMode>(initialMode);
  const [seriesName, setSeriesName] = useState(() =>
    suggestSeriesTitle(orderedBooks),
  );
  const [coverSourceUid, setCoverSourceUid] = useState<string>(
    () => orderedBooks[0]?.uid ?? "",
  );
  const [existingSearch, setExistingSearch] = useState("");
  const [targetExistingUid, setTargetExistingUid] = useState<string>(
    () => existingCandidates[0]?.uid ?? "",
  );
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !submitting) {
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose, submitting]);

  const filteredExisting = useMemo(() => {
    const q = existingSearch.trim().toLowerCase();
    if (!q) return existingCandidates;
    return existingCandidates.filter((b) => {
      const hay = `${b.title} ${b.variant} ${b.subcategory}`.toLowerCase();
      return hay.includes(q);
    });
  }, [existingCandidates, existingSearch]);

  const selectedExistingTarget = useMemo(
    () =>
      existingCandidates.find((b) => b.uid === targetExistingUid) ??
      filteredExisting[0] ??
      null,
    [existingCandidates, filteredExisting, targetExistingUid],
  );

  const conflictingExistingSeries = useMemo(() => {
    const trimmed = seriesName.trim().toLowerCase();
    if (!trimmed) return null;
    return (
      existingCandidates.find((b) => b.title.trim().toLowerCase() === trimmed) ??
      null
    );
  }, [existingCandidates, seriesName]);

  const selectedCoverBook = useMemo(
    () =>
      orderedBooks.find((b) => b.uid === coverSourceUid) ??
      orderedBooks[0] ??
      null,
    [coverSourceUid, orderedBooks],
  );

  const canSubmit =
    !submitting &&
    orderedBooks.length > 0 &&
    (mode === "new"
      ? Boolean(seriesName.trim()) && !conflictingExistingSeries
      : Boolean(selectedExistingTarget));

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (!canSubmit) return;

    setSubmitting(true);
    setError(null);
    try {
      if (mode === "new") {
        const trimmedName = seriesName.trim();
        const exactNameMatch = orderedBooks.find(
          (b) => b.title.trim().toLowerCase() === trimmedName.toLowerCase(),
        );
        const anchorBook = exactNameMatch ?? orderedBooks[0];
        const chosenCoverSha =
          selectedCoverBook?.coverBlobSha256 ?? anchorBook.coverBlobSha256;

        const anchorDetail = await services.getWorkDetail(anchorBook.uid);

        if (anchorDetail.units.length === 1) {
          const firstUnit = anchorDetail.units[0];
          const needsTitlePreserve =
            !firstUnit.title.trim() &&
            Boolean(anchorDetail.work.title.trim()) &&
            anchorDetail.work.title.trim() !== trimmedName;
          const needsCoverPreserve =
            !firstUnit.coverBlobSha256 &&
            Boolean(anchorDetail.work.coverBlobSha256) &&
            chosenCoverSha !== anchorDetail.work.coverBlobSha256;

          if (needsTitlePreserve || needsCoverPreserve) {
            await services.upsertUnit({
              uid: firstUnit.uid,
              workUid: anchorDetail.work.uid,
              unitKind: firstUnit.unitKind,
              sortIndex: firstUnit.sortIndex,
              numberLabel: firstUnit.numberLabel,
              title: needsTitlePreserve
                ? anchorDetail.work.title.trim()
                : firstUnit.title,
              characterCount: firstUnit.characterCount,
              pageCount: firstUnit.pageCount,
              durationSeconds: firstUnit.durationSeconds,
              coverBlobSha256:
                firstUnit.coverBlobSha256 ?? anchorDetail.work.coverBlobSha256,
              trackingStatus: firstUnit.trackingStatus,
            });
          }
        }

        await services.updateWork({
          uid: anchorDetail.work.uid,
          title: trimmedName,
          variant: anchorDetail.work.variant,
          category: anchorDetail.work.category,
          subcategory: anchorDetail.work.subcategory,
          status: anchorDetail.work.status,
          trackingStatus: anchorDetail.work.trackingStatus,
          language: anchorDetail.work.language,
          description: anchorDetail.work.description,
          coverBlobSha256:
            chosenCoverSha ?? anchorDetail.work.coverBlobSha256,
          characterCountTarget: anchorDetail.work.characterCountTarget,
          unitCountTarget: anchorDetail.work.unitCountTarget,
          extraData: anchorDetail.work.extraData,
          tagUids: anchorDetail.tags.map((t) => t.uid),
        });

        for (const book of orderedBooks) {
          if (book.uid === anchorBook.uid) continue;
          await services.mergeWorks({
            sourceWorkUid: book.uid,
            targetWorkUid: anchorBook.uid,
          });
        }

        onLinked({
          targetWorkUid: anchorBook.uid,
          seriesTitle: trimmedName,
          linkedCount: orderedBooks.length,
        });
      } else {
        if (!selectedExistingTarget) return;
        for (const book of orderedBooks) {
          await services.mergeWorks({
            sourceWorkUid: book.uid,
            targetWorkUid: selectedExistingTarget.uid,
          });
        }
        onLinked({
          targetWorkUid: selectedExistingTarget.uid,
          seriesTitle: selectedExistingTarget.title,
          linkedCount: orderedBooks.length,
        });
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-xs"
      onClick={(e) => {
        if (e.target === e.currentTarget && !submitting) {
          onClose();
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="bookshelf-series-modal-title"
        className="flex max-h-[88vh] w-full max-w-xl flex-col overflow-hidden rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] shadow-xl"
      >
        <div className="flex items-center justify-between gap-3 border-b border-[var(--border-subtle)] px-5 py-4">
          <div className="flex items-center gap-2.5">
            <Layers className="h-4 w-4 text-[var(--m3-primary)]" />
            <div>
              <h2
                id="bookshelf-series-modal-title"
                className="text-base font-semibold text-[var(--m3-on-surface)]"
              >
                Link to Series
              </h2>
              <p className="text-xs text-[var(--m3-on-surface-variant)] tabular-nums">
                {orderedBooks.length === 1
                  ? `1 book selected`
                  : `${orderedBooks.length} books selected`}
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            disabled={submitting}
            aria-label="Close link to series modal"
            className="rounded-full p-1.5 text-[var(--m3-on-surface-variant)] transition hover:bg-[var(--m3-surface-high)] disabled:opacity-40 cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <form
          onSubmit={(e) => void handleSubmit(e)}
          className="flex min-h-0 flex-1 flex-col"
        >
          <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-5 py-4">
            {/* Mode Switch */}
            <div
              className="grid grid-cols-2 gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-1 text-xs"
              role="tablist"
              aria-label="Series linking mode"
            >
              <button
                type="button"
                role="tab"
                aria-selected={mode === "new"}
                onClick={() => {
                  setMode("new");
                  setError(null);
                }}
                className={`h-8 rounded-full font-medium transition cursor-pointer ${
                  mode === "new"
                    ? "bg-[var(--m3-primary)] text-[var(--m3-on-primary)]"
                    : "text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                }`}
              >
                New Series
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={mode === "existing"}
                disabled={existingCandidates.length === 0}
                onClick={() => {
                  setMode("existing");
                  setError(null);
                }}
                className={`h-8 rounded-full font-medium transition disabled:cursor-not-allowed disabled:opacity-40 cursor-pointer ${
                  mode === "existing"
                    ? "bg-[var(--m3-primary)] text-[var(--m3-on-primary)]"
                    : "text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                }`}
              >
                Existing Series
              </button>
            </div>

            {mode === "new" ? (
              <div className="space-y-4">
                <div className="space-y-1.5">
                  <label
                    htmlFor="bookshelf-series-name"
                    className="block text-xs font-medium text-[var(--m3-on-surface)]"
                  >
                    Series Name
                  </label>
                  <input
                    id="bookshelf-series-name"
                    type="text"
                    value={seriesName}
                    onChange={(e) => setSeriesName(e.target.value)}
                    placeholder="Enter series title..."
                    className="h-10 w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3.5 text-sm text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
                  />
                  {conflictingExistingSeries && (
                    <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface-variant)]">
                      <span>
                        A shelf entry named &ldquo;
                        {conflictingExistingSeries.title}&rdquo; already exists.
                      </span>
                      <button
                        type="button"
                        onClick={() => {
                          setTargetExistingUid(conflictingExistingSeries.uid);
                          setMode("existing");
                        }}
                        className="font-semibold text-[var(--m3-primary)] hover:underline cursor-pointer"
                      >
                        Add to existing instead
                      </button>
                    </div>
                  )}
                </div>

                {/* Series Cover Picker */}
                <div className="space-y-2">
                  <p className="text-xs font-medium text-[var(--m3-on-surface)]">
                    Series Cover
                  </p>
                  <div className="flex gap-2.5 overflow-x-auto pb-1">
                    {orderedBooks.map((book, idx) => {
                      const isChosen = selectedCoverBook?.uid === book.uid;
                      return (
                        <button
                          key={book.uid}
                          type="button"
                          aria-pressed={isChosen}
                          aria-label={`Use cover from ${book.title}`}
                          onClick={() => setCoverSourceUid(book.uid)}
                          className={`relative flex w-16 shrink-0 flex-col items-center gap-1 rounded-xl p-1 transition cursor-pointer ${
                            isChosen
                              ? "ring-2 ring-[var(--m3-primary)] bg-[var(--m3-primary-container)]/35"
                              : "border border-[var(--border-subtle)] hover:bg-[var(--m3-surface-low)]"
                          }`}
                        >
                          <CoverImage
                            services={services}
                            sha256={book.coverBlobSha256}
                            title={book.title}
                            className="h-20 w-14 rounded-lg"
                          />
                          {isChosen && (
                            <span className="absolute right-1.5 top-1.5 flex h-4 w-4 items-center justify-center rounded-full bg-[var(--m3-primary)] text-[var(--m3-on-primary)]">
                              <Check className="h-2.5 w-2.5" />
                            </span>
                          )}
                          <span className="w-full truncate text-center text-[10px] font-medium tabular-nums text-[var(--m3-on-surface-variant)]">
                            #{idx + 1}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                {/* Ordered Volumes Preview */}
                <div className="space-y-2">
                  <div className="flex items-center justify-between">
                    <p className="text-xs font-medium text-[var(--m3-on-surface)]">
                      Volumes to link
                    </p>
                    <span className="text-xs tabular-nums text-[var(--m3-on-surface-variant)]">
                      {orderedBooks.reduce(
                        (sum, b) => sum + Math.max(1, b.units.length),
                        0,
                      )}{" "}
                      total
                    </span>
                  </div>
                  <div className="divide-y divide-[var(--border-subtle)] rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)]">
                    {orderedBooks.map((book, idx) => (
                      <div
                        key={book.uid}
                        className="flex items-center justify-between gap-3 px-3.5 py-2.5 text-xs"
                      >
                        <div className="flex min-w-0 items-center gap-2.5">
                          <span className="w-10 shrink-0 font-semibold tabular-nums text-[var(--m3-primary)]">
                            Vol. {idx + 1}
                          </span>
                          <span className="truncate font-medium text-[var(--m3-on-surface)]">
                            {book.title}
                          </span>
                        </div>
                        <span className="shrink-0 tabular-nums text-[var(--m3-on-surface-variant)]">
                          {book.units.length > 1
                            ? `${book.units.length} vols`
                            : book.subcategory}
                        </span>
                      </div>
                    ))}
                  </div>
                </div>
              </div>
            ) : (
              <div className="space-y-3">
                <div className="relative flex items-center">
                  <Search className="pointer-events-none absolute left-3 h-3.5 w-3.5 text-[var(--m3-on-surface-variant)]" />
                  <input
                    type="search"
                    value={existingSearch}
                    onChange={(e) => setExistingSearch(e.target.value)}
                    aria-label="Search existing series"
                    placeholder="Search existing series or books..."
                    className="h-9 w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] pl-9 pr-3 text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
                  />
                </div>

                {filteredExisting.length === 0 ? (
                  <p className="py-6 text-center text-xs text-[var(--m3-on-surface-variant)]">
                    No matching bookshelf entries found.
                  </p>
                ) : (
                  <div
                    role="listbox"
                    aria-label="Existing series"
                    className="max-h-56 divide-y divide-[var(--border-subtle)] overflow-y-auto rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)]"
                  >
                    {filteredExisting.map((candidate) => {
                      const isTarget =
                        selectedExistingTarget?.uid === candidate.uid;
                      return (
                        <button
                          key={candidate.uid}
                          type="button"
                          role="option"
                          aria-selected={isTarget}
                          onClick={() => setTargetExistingUid(candidate.uid)}
                          className={`flex w-full items-center gap-3 px-3.5 py-2.5 text-left transition cursor-pointer ${
                            isTarget
                              ? "bg-[var(--m3-primary-container)]/50"
                              : "hover:bg-[var(--m3-surface-high)]/60"
                          }`}
                        >
                          <CoverImage
                            services={services}
                            sha256={candidate.coverBlobSha256}
                            title={candidate.title}
                            className="h-12 w-8 shrink-0 rounded-md"
                          />
                          <div className="min-w-0 flex-1">
                            <p className="truncate text-sm font-medium text-[var(--m3-on-surface)]">
                              {candidate.title}
                            </p>
                            <p className="text-xs tabular-nums text-[var(--m3-on-surface-variant)]">
                              {candidate.subcategory} ·{" "}
                              {candidate.units.length === 1
                                ? "1 book"
                                : `${candidate.units.length} vols`}
                            </p>
                          </div>
                          {isTarget && (
                            <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-[var(--m3-primary)] text-[var(--m3-on-primary)]">
                              <Check className="h-3 w-3" />
                            </span>
                          )}
                        </button>
                      );
                    })}
                  </div>
                )}

                <div className="space-y-1.5">
                  <p className="text-xs font-medium text-[var(--m3-on-surface-variant)]">
                    Books to add ({orderedBooks.length})
                  </p>
                  <div className="divide-y divide-[var(--border-subtle)] rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)]">
                    {orderedBooks.map((book) => (
                      <div
                        key={book.uid}
                        className="flex items-center justify-between gap-2 px-3.5 py-2 text-xs"
                      >
                        <span className="truncate font-medium text-[var(--m3-on-surface)]">
                          {book.title}
                        </span>
                        <span className="shrink-0 tabular-nums text-[var(--m3-on-surface-variant)]">
                          {book.units.length === 1
                            ? "1 book"
                            : `${book.units.length} vols`}
                        </span>
                      </div>
                    ))}
                  </div>
                </div>
              </div>
            )}

            {error && (
              <div className="rounded-xl bg-[var(--m3-error)]/15 px-3.5 py-2.5 text-xs text-[var(--m3-error)]">
                {error}
              </div>
            )}
          </div>

          <div className="flex items-center justify-end gap-2 border-t border-[var(--border-subtle)] px-5 py-3.5">
            <button
              type="button"
              onClick={onClose}
              disabled={submitting}
              className="h-9 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-4 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={!canSubmit}
              className="inline-flex h-9 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
            >
              {submitting ? (
                <>
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  <span>Linking...</span>
                </>
              ) : mode === "new" ? (
                <span>Create Series</span>
              ) : (
                <span>Add to Series</span>
              )}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
