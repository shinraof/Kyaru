import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  ArrowUpDown,
  Download,
  Filter,
  LayoutGrid,
  List,
  Plus,
  Search,
  Tag as TagIcon,
} from "lucide-react";
import { DiffMergeModal } from "../importers/DiffMergeModal";
import type {
  AppServices,
  CreateWorkInput,
  Tag,
  TagNamespace,
  UpdateWorkInput,
  WorkDetail,
  WorkSummary,
} from "../services/types";
import { inferFacetSchemas } from "./extraData";
import {
  DEFAULT_FILTER_STATE,
  filterWorks,
  type LibraryFilterState,
} from "./filterEngine";
import { FilterBuilder } from "./FilterBuilder";
import {
  applyLibrarySort,
  DEFAULT_SORT_CONFIG,
  type LibrarySortConfig,
} from "./sortEngine";
import { SortPopover } from "./SortPopover";
import { CoverImage } from "./CoverImage";
import { WorkDetailView } from "./WorkDetailView";
import { WorkFormModal } from "./WorkFormModal";
import { toWorkSummary } from "./workSummary";

interface LibraryViewProps {
  services: AppServices;
  onTitleChange: (label: string) => void;
  externalOpenWorkUid?: string | null;
  onExternalWorkHandled?: () => void;
  refreshNonce?: number;
  onOpenReader?: (workUid: string, unitUid: string) => void;
}

export function LibraryView({
  services,
  onTitleChange,
  externalOpenWorkUid = null,
  onExternalWorkHandled,
  refreshNonce = 0,
  onOpenReader,
}: LibraryViewProps) {
  const [works, setWorks] = useState<WorkSummary[]>([]);
  const [tags, setTags] = useState<Tag[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [viewMode, setViewMode] = useState<"grid" | "list">("grid");
  const [filterState, setFilterState] =
    useState<LibraryFilterState>(DEFAULT_FILTER_STATE);
  const [sortConfig, setSortConfig] =
    useState<LibrarySortConfig>(DEFAULT_SORT_CONFIG);

  const [showFilterPopover, setShowFilterPopover] = useState(false);
  const [showSortPopover, setShowSortPopover] = useState(false);
  const [showWorkModal, setShowWorkModal] = useState(false);
  const [showImportModal, setShowImportModal] = useState(false);
  const [editingWork, setEditingWork] = useState<WorkDetail | null>(null);
  const [selectedWorkUid, setSelectedWorkUid] = useState<string | null>(null);
  const [latestEditedDetail, setLatestEditedDetail] =
    useState<WorkDetail | null>(null);

  const [showTagCreator, setShowTagCreator] = useState(false);
  const [newTagName, setNewTagName] = useState("");
  const [newTagNamespace, setNewTagNamespace] = useState<TagNamespace>("tag");

  const scrollParentRef = useRef<HTMLDivElement>(null);
  const [gridColumns, setGridColumns] = useState(3);

  const refreshLibrary = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const snap = await services.getLibrarySnapshot({ includeArchived: true });
      setWorks(snap.works);
      setTags(snap.tags);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [services]);

  useEffect(() => {
    void refreshLibrary();
  }, [refreshLibrary, refreshNonce]);

  useEffect(() => {
    if (externalOpenWorkUid) {
      setLatestEditedDetail(null);
      setSelectedWorkUid(externalOpenWorkUid);
      onExternalWorkHandled?.();
    }
  }, [externalOpenWorkUid, onExternalWorkHandled]);

  useEffect(() => {
    if (!selectedWorkUid) {
      onTitleChange("Collection");
    }
  }, [selectedWorkUid, onTitleChange]);

  const measureColumns = useCallback(() => {
    const el = scrollParentRef.current;
    if (!el) return;
    const w = el.clientWidth;
    if (w <= 0) return;
    if (w >= 1120) setGridColumns(4);
    else if (w >= 780) setGridColumns(3);
    else if (w >= 500) setGridColumns(2);
    else setGridColumns(1);
  }, []);

  useEffect(() => {
    const el = scrollParentRef.current;
    if (!el) return;
    measureColumns();
    const ro = new ResizeObserver(measureColumns);
    ro.observe(el);
    return () => ro.disconnect();
  }, [measureColumns]);

  const facetSchemas = useMemo(() => inferFacetSchemas(works), [works]);

  const displayedWorks = useMemo(() => {
    const filtered = filterWorks(works, filterState, tags, facetSchemas);
    return applyLibrarySort(filtered, sortConfig, facetSchemas);
  }, [works, filterState, tags, facetSchemas, sortConfig]);

  const tagsByUid = useMemo(
    () => new Map(tags.map((t) => [t.uid, t])),
    [tags],
  );

  const rowCount =
    viewMode === "list"
      ? displayedWorks.length
      : Math.ceil(displayedWorks.length / gridColumns);

  const rowVirtualizer = useVirtualizer({
    count: rowCount,
    getScrollElement: () => scrollParentRef.current,
    estimateSize: () => (viewMode === "list" ? 96 : 244),
    overscan: 6,
  });

  useEffect(() => {
    if (!selectedWorkUid) {
      measureColumns();
      rowVirtualizer.measure();
    }
  }, [viewMode, gridColumns, selectedWorkUid, measureColumns, rowVirtualizer]);

  const syncSummaryFromDetail = useCallback((detail: WorkDetail) => {
    const summary = toWorkSummary(detail);
    setWorks((prev) => {
      const exists = prev.some((w) => w.uid === summary.uid);
      return exists
        ? prev.map((w) => (w.uid === summary.uid ? summary : w))
        : [summary, ...prev];
    });
    if (detail.tags.length > 0) {
      setTags((prev) => {
        const byUid = new Map(prev.map((t) => [t.uid, t]));
        let changed = false;
        for (const t of detail.tags) {
          if (!byUid.has(t.uid)) {
            byUid.set(t.uid, t);
            changed = true;
          }
        }
        if (!changed) return prev;
        return Array.from(byUid.values()).sort(
          (a, b) =>
            a.namespace.localeCompare(b.namespace) ||
            a.name.localeCompare(b.name, undefined, { sensitivity: "base" }),
        );
      });
    }
  }, []);

  const handleWorkSubmit = async (payload: {
    create?: CreateWorkInput;
    update?: UpdateWorkInput;
  }) => {
    if (payload.create) {
      const created = await services.createWork(payload.create);
      syncSummaryFromDetail(created);
    } else if (payload.update) {
      const updated = await services.updateWork(payload.update);
      syncSummaryFromDetail(updated);
      setLatestEditedDetail(updated);
    }
  };

  const handleCreateTag = async (e: FormEvent) => {
    e.preventDefault();
    const name = newTagName.trim();
    if (!name) return;
    setError(null);
    try {
      const created = await services.createTag({
        namespace: newTagNamespace,
        name,
        color: "",
      });
      setTags((prev) =>
        [...prev, created].sort(
          (a, b) =>
            a.namespace.localeCompare(b.namespace) ||
            a.name.localeCompare(b.name, undefined, { sensitivity: "base" }),
        ),
      );
      setNewTagName("");
      setShowTagCreator(false);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const toggleTagPill = (tagUid: string) => {
    setFilterState((prev) => ({
      ...prev,
      selectedTagUids: prev.selectedTagUids.includes(tagUid)
        ? prev.selectedTagUids.filter((id) => id !== tagUid)
        : [...prev.selectedTagUids, tagUid],
    }));
  };

  return (
    <div className="h-full w-full">
      {selectedWorkUid && (
        <WorkDetailView
          services={services}
          workUid={selectedWorkUid}
          latestDetail={latestEditedDetail}
          onBack={() => setSelectedWorkUid(null)}
          onEditWork={(detail) => {
            setEditingWork(detail);
            setShowWorkModal(true);
          }}
          onDetailChange={syncSummaryFromDetail}
          onWorkDeleted={(deletedUid) => {
            setWorks((prev) => prev.filter((w) => w.uid !== deletedUid));
            setSelectedWorkUid(null);
          }}
          onTitleChange={onTitleChange}
          onOpenReader={onOpenReader}
        />
      )}

      {/* Keep collection pane mounted (hidden while in detail view) so scroll position and ResizeObserver persist */}
      <div
        className={
          selectedWorkUid ? "hidden" : "flex h-full flex-col"
        }
      >
        <div className="bg-[var(--m3-surface-lowest)] px-6 py-4">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="relative min-w-[240px] max-w-md flex-1">
              <Search className="pointer-events-none absolute left-3.5 top-1/2 h-4 w-4 -translate-y-1/2 text-[var(--m3-on-surface-variant)]" />
              <input
                type="search"
                value={filterState.searchQuery}
                onChange={(e) =>
                  setFilterState((prev) => ({
                    ...prev,
                    searchQuery: e.target.value,
                  }))
                }
                placeholder="Search titles, variants, tags, or facets..."
                className="w-full rounded-full bg-[var(--m3-surface-high)] py-2.5 pl-10 pr-4 text-sm text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:outline-none focus:ring-2 focus:ring-[var(--m3-primary)]"
              />
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <label className="inline-flex cursor-pointer items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-xs text-[var(--text-secondary)]">
                <input
                  type="checkbox"
                  checked={filterState.includeArchived}
                  onChange={(e) =>
                    setFilterState((prev) => ({
                      ...prev,
                      includeArchived: e.target.checked,
                    }))
                  }
                  className="accent-[var(--accent)]"
                />
                Show Archived
              </label>

              <div className="relative">
                <button
                  type="button"
                  onClick={() => {
                    setShowFilterPopover((v) => !v);
                    setShowSortPopover(false);
                  }}
                  className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-2 text-xs font-medium ${
                    filterState.rules.length > 0
                      ? "border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]"
                      : "border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
                  }`}
                >
                  <Filter className="h-3.5 w-3.5" />
                  Filters
                  {filterState.rules.length > 0 && (
                    <span className="rounded-full bg-[var(--accent)] px-1.5 py-0.2 text-[10px] text-white">
                      {filterState.rules.length}
                    </span>
                  )}
                </button>
                {showFilterPopover && (
                  <FilterBuilder
                    rules={filterState.rules}
                    facetSchemas={facetSchemas}
                    onChange={(rules) =>
                      setFilterState((prev) => ({ ...prev, rules }))
                    }
                    onClose={() => setShowFilterPopover(false)}
                  />
                )}
              </div>

              <div className="relative">
                <button
                  type="button"
                  onClick={() => {
                    setShowSortPopover((v) => !v);
                    setShowFilterPopover(false);
                  }}
                  className="inline-flex items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
                >
                  <ArrowUpDown className="h-3.5 w-3.5" />
                  Sort
                </button>
                {showSortPopover && (
                  <SortPopover
                    config={sortConfig}
                    facetSchemas={facetSchemas}
                    onChange={setSortConfig}
                    onClose={() => setShowSortPopover(false)}
                  />
                )}
              </div>

              <div className="m3-connected-group">
                <button
                  type="button"
                  data-active={viewMode === "grid"}
                  onClick={() => setViewMode("grid")}
                  className="m3-connected-btn p-1.5 cursor-pointer"
                  aria-label="Grid view"
                >
                  <LayoutGrid className="h-4 w-4" />
                </button>
                <button
                  type="button"
                  data-active={viewMode === "list"}
                  onClick={() => setViewMode("list")}
                  className="m3-connected-btn p-1.5 cursor-pointer"
                  aria-label="List view"
                >
                  <List className="h-4 w-4" />
                </button>
              </div>

              <button
                type="button"
                onClick={() => setShowImportModal(true)}
                className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-surface-high)] px-3.5 py-2 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-highest)] cursor-pointer"
              >
                <Download className="h-3.5 w-3.5" />
                Import
              </button>

              <button
                type="button"
                onClick={() => {
                  setEditingWork(null);
                  setShowWorkModal(true);
                }}
                className="m3-fab inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold cursor-pointer"
              >
                <Plus className="h-4 w-4" />
                Add Work
              </button>
            </div>
          </div>

          <div className="mt-3 flex flex-wrap items-center gap-1.5">
            <span className="inline-flex items-center gap-1 text-xs text-[var(--text-muted)]">
              <TagIcon className="h-3.5 w-3.5" />
              Tags:
            </span>
            {tags.map((tag) => {
              const active = filterState.selectedTagUids.includes(tag.uid);
              return (
                <button
                  key={tag.uid}
                  type="button"
                  onClick={() => toggleTagPill(tag.uid)}
                  className={`rounded-full border px-2.5 py-0.5 text-xs transition-colors ${
                    active
                      ? "border-[var(--accent)] bg-[var(--accent-soft)] font-medium text-[var(--accent)]"
                      : "border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
                  }`}
                >
                  {tag.namespace}:{tag.name}
                </button>
              );
            })}
            {!showTagCreator ? (
              <button
                type="button"
                onClick={() => setShowTagCreator(true)}
                className="inline-flex items-center gap-1 rounded-full border border-dashed border-[var(--border-strong)] px-2.5 py-0.5 text-xs text-[var(--text-muted)] hover:text-[var(--text-primary)]"
              >
                <Plus className="h-3 w-3" /> New Tag
              </button>
            ) : (
              <form onSubmit={handleCreateTag} className="inline-flex items-center gap-1">
                <select
                  value={newTagNamespace}
                  onChange={(e) =>
                    setNewTagNamespace(e.target.value as TagNamespace)
                  }
                  className="rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-1.5 py-0.5 text-xs text-[var(--text-primary)]"
                >
                  <option value="genre">genre</option>
                  <option value="tag">tag</option>
                  <option value="custom">custom</option>
                </select>
                <input
                  type="text"
                  value={newTagName}
                  onChange={(e) => setNewTagName(e.target.value)}
                  placeholder="Tag name"
                  autoFocus
                  className="w-28 rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-0.5 text-xs text-[var(--text-primary)]"
                />
                <button
                  type="submit"
                  className="rounded bg-[var(--accent)] px-2 py-0.5 text-xs text-white"
                >
                  Add
                </button>
                <button
                  type="button"
                  onClick={() => setShowTagCreator(false)}
                  className="px-1 text-xs text-[var(--text-muted)]"
                >
                  Cancel
                </button>
              </form>
            )}
          </div>
        </div>

        {error && (
          <div className="mx-6 mt-4 rounded-xl border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-4 py-2.5 text-xs text-[var(--danger)]">
            {error}
          </div>
        )}

        <div ref={scrollParentRef} className="flex-1 overflow-y-auto px-6 py-4">
          {loading ? (
            <div className="py-12 text-center text-sm text-[var(--text-secondary)]">
              Loading collection...
            </div>
          ) : displayedWorks.length === 0 ? (
            <div className="mx-auto mt-10 max-w-md rounded-2xl border border-dashed border-[var(--border-strong)] bg-[var(--surface-1)]/50 p-8 text-center">
              <p className="text-sm font-medium text-[var(--text-primary)]">
                {works.length === 0
                  ? "Your collection is empty"
                  : "No works match your current filters"}
              </p>
              <p className="mt-1 text-xs text-[var(--text-muted)]">
                {works.length === 0
                  ? "Add a novel, manga, anime, or game to start tracking immersion."
                  : "Try clearing search terms, tag pills, or DNF filter rules."}
              </p>
            </div>
          ) : (
            <div
              style={{
                height: `${rowVirtualizer.getTotalSize()}px`,
                width: "100%",
                position: "relative",
              }}
            >
              {rowVirtualizer.getVirtualItems().map((virtualRow) => {
                if (viewMode === "list") {
                  const work = displayedWorks[virtualRow.index];
                  const resolvedTags = work.tagUids
                    .map((tUid) => tagsByUid.get(tUid))
                    .filter((t): t is Tag => Boolean(t));
                  return (
                    <div
                      key={work.uid}
                      style={{
                        position: "absolute",
                        top: 0,
                        left: 0,
                        width: "100%",
                        height: `${virtualRow.size}px`,
                        transform: `translateY(${virtualRow.start}px)`,
                      }}
                      className="pb-2"
                    >
                      <button
                        type="button"
                        onClick={() => {
                          setLatestEditedDetail(null);
                          setSelectedWorkUid(work.uid);
                        }}
                        className="m3-card-20 m3-interactive-card flex h-full w-full items-center justify-between gap-4 px-4 text-left cursor-pointer"
                      >
                        <CoverImage
                          services={services}
                          sha256={work.coverBlobSha256}
                          title={work.title}
                          className="h-12 w-9"
                        />
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-2">
                            <span className="truncate font-semibold text-[var(--text-primary)]">
                              {work.title}
                            </span>
                            {work.variant && (
                              <span className="rounded bg-[var(--surface-2)] px-1.5 py-0.5 text-[11px] text-[var(--text-secondary)]">
                                {work.variant}
                              </span>
                            )}
                          </div>
                          <div className="mt-0.5 flex flex-wrap items-center gap-2 text-xs text-[var(--text-muted)]">
                            <span className="font-medium text-[var(--m3-primary)]">
                              {work.category}
                            </span>
                            {work.subcategory && (
                              <>
                                <span>•</span>
                                <span>{work.subcategory}</span>
                              </>
                            )}
                            <span>•</span>
                            <span>{work.trackingStatus}</span>
                          </div>
                          {resolvedTags.length > 0 && (
                            <div className="mt-1.5 inline-flex max-w-full flex-wrap items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-2 py-0.5">
                              {resolvedTags.map((t) => (
                                <span
                                  key={t.uid}
                                  className="rounded bg-[var(--m3-surface-high)] px-1.5 py-0.5 text-[10px] text-[var(--m3-on-surface-variant)]"
                                >
                                  {t.name}
                                </span>
                              ))}
                            </div>
                          )}
                        </div>
                        <div className="shrink-0 text-right text-xs text-[var(--text-secondary)]">
                          <div>
                            {work.completedUnitCount}/{work.unitCount || work.unitCountTarget} units
                          </div>
                          <div className="text-[var(--text-muted)]">
                            {(work.totalUnitChars || work.characterCountTarget).toLocaleString()} chars
                          </div>
                        </div>
                      </button>
                    </div>
                  );
                }

                const startIdx = virtualRow.index * gridColumns;
                const rowWorks = displayedWorks.slice(startIdx, startIdx + gridColumns);
                return (
                  <div
                    key={virtualRow.index}
                    style={{
                      position: "absolute",
                      top: 0,
                      left: 0,
                      width: "100%",
                      height: `${virtualRow.size}px`,
                      transform: `translateY(${virtualRow.start}px)`,
                      gridTemplateColumns: `repeat(${gridColumns}, minmax(0, 1fr))`,
                    }}
                    className="grid gap-3 pb-3"
                  >
                    {rowWorks.map((work) => {
                      const resolvedTags = work.tagUids
                        .map((tUid) => tagsByUid.get(tUid))
                        .filter((t): t is Tag => Boolean(t));
                      return (
                        <button
                          key={work.uid}
                          type="button"
                          onClick={() => {
                            setLatestEditedDetail(null);
                            setSelectedWorkUid(work.uid);
                          }}
                          className="m3-card-28 m3-interactive-card flex h-full flex-col justify-between gap-2.5 p-4 text-left cursor-pointer"
                        >
                          <div className="flex items-start gap-3">
                            <CoverImage
                              services={services}
                              sha256={work.coverBlobSha256}
                              title={work.title}
                              className="h-20 w-14 shrink-0"
                            />
                            <div className="min-w-0 flex-1">
                              <div className="flex items-start justify-between gap-2">
                                <h3 className="line-clamp-2 text-sm font-semibold text-[var(--text-primary)]">
                                  {work.title}
                                </h3>
                                {work.variant && (
                                  <span className="shrink-0 rounded bg-[var(--surface-2)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--text-secondary)]">
                                    {work.variant}
                                  </span>
                                )}
                              </div>
                              <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-[11px] text-[var(--text-secondary)]">
                                <span className="font-medium text-[var(--m3-primary)]">
                                  {work.category}
                                </span>
                                {work.subcategory && (
                                  <>
                                    <span className="text-[var(--text-muted)]">·</span>
                                    <span>{work.subcategory}</span>
                                  </>
                                )}
                                <span className="text-[var(--text-muted)]">·</span>
                                <span>{work.trackingStatus}</span>
                              </div>
                            </div>
                          </div>

                          <div className="space-y-2">
                            <div className="max-h-[68px] overflow-y-auto rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1.5">
                              {resolvedTags.length > 0 ? (
                                <div className="flex flex-wrap gap-1">
                                  {resolvedTags.map((t) => (
                                    <span
                                      key={t.uid}
                                      className="rounded-md bg-[var(--m3-surface-high)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--m3-on-surface-variant)]"
                                    >
                                      {t.name}
                                    </span>
                                  ))}
                                </div>
                              ) : (
                                <span className="text-[10px] text-[var(--text-muted)]">
                                  No tags
                                </span>
                              )}
                            </div>
                            <div className="flex items-center justify-between border-t border-[var(--border-subtle)] pt-2 text-xs text-[var(--text-secondary)]">
                              <span>
                                {work.completedUnitCount}/{work.unitCount || work.unitCountTarget} units
                              </span>
                              <span className="tabular-nums text-[var(--text-muted)]">
                                {(work.totalUnitChars || work.characterCountTarget).toLocaleString()} chars
                              </span>
                            </div>
                          </div>
                        </button>
                      );
                    })}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>

      {showWorkModal && (
        <WorkFormModal
          existing={
            editingWork
              ? {
                  work: editingWork.work,
                  tagUids: editingWork.tags.map((t) => t.uid),
                }
              : null
          }
          tags={tags}
          onSubmit={handleWorkSubmit}
          onClose={() => {
            setShowWorkModal(false);
            setEditingWork(null);
          }}
        />
      )}
      {showImportModal && (
        <DiffMergeModal
          services={services}
          onApplied={syncSummaryFromDetail}
          onClose={() => setShowImportModal(false)}
        />
      )}
    </div>
  );
}
