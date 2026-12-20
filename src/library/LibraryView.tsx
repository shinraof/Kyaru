import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  Archive,
  ArchiveRestore,
  ArrowUpDown,
  BookOpen,
  CheckCircle2,
  Clock,
  Download,
  Filter,
  GitBranch,
  LayoutGrid,
  List,
  Minus,
  Plus,
  Search,
  Trash2,
} from "lucide-react";
import { CATEGORY_THEME_COLORS } from "../dashboard/ActivityFlowChart";
import { formatDuration } from "../dashboard/formatters";
import { QuickLogModal } from "../dashboard/QuickLogModal";
import { DiffMergeModal } from "../importers/DiffMergeModal";
import { EpubImportModal } from "../reader/EpubImportModal";
import { parseUnitReaderProgress } from "../reader/progress";
import type {
  AppServices,
  CreateWorkInput,
  LibraryUiPreferences,
  MediaCategory,
  Tag,
  TagNamespace,
  TrackingStatus,
  UpdateWorkInput,
  WorkDetail,
  WorkSummary,
} from "../services/types";
import { CoverImage } from "./CoverImage";
import { CreateVariantModal } from "./CreateVariantModal";
import { inferFacetSchemas } from "./extraData";
import { FilterBuilder } from "./FilterBuilder";
import {
  DEFAULT_FILTER_STATE,
  filterWorks,
  type LibraryFilterState,
} from "./filterEngine";
import { LibraryContextMenu, type ContextMenuItem } from "./LibraryContextMenu";
import {
  applyLibrarySort,
  buildVirtualLibraryRows,
  DEFAULT_SORT_CONFIG,
  getVisibleWorkOrder,
  normalizeLibrarySortConfig,
  type LibrarySortConfig,
} from "./sortEngine";
import { SortPopover } from "./SortPopover";
import { groupByTagNamespace } from "./tagGroups";
import { WorkDetailView } from "./WorkDetailView";
import { WorkFormModal } from "./WorkFormModal";
import { toWorkSummary } from "./workSummary";

const MIN_GRID_ZOOM = 75;
const MAX_GRID_ZOOM = 150;
const GRID_ZOOM_STEP = 15;

function clampZoom(z: number): number {
  return Math.min(MAX_GRID_ZOOM, Math.max(MIN_GRID_ZOOM, Math.round(z)));
}

function getWorkMediaType(work: WorkSummary): string {
  const sub = work.subcategory.trim();
  if (sub && sub.toLowerCase() !== "unknown") {
    return sub;
  }
  return work.category;
}

function getDistinctVariantLabel(work: WorkSummary, mediaType: string): string {
  const variant = work.variant.trim();
  if (!variant) return "";
  const lower = variant.toLowerCase();
  if (lower === mediaType.toLowerCase() || lower === work.category.toLowerCase()) {
    return "";
  }
  return variant;
}

function getTrackingStatusBadgeClasses(status: TrackingStatus): string {
  switch (status) {
    case "Ongoing":
      return "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]";
    case "Complete":
      return "bg-[var(--m3-success)]/20 text-[var(--m3-success)]";
    case "Paused":
      return "bg-[var(--m3-tertiary-container)] text-[var(--m3-tertiary)]";
    case "Dropped":
      return "bg-[var(--danger)]/20 text-[var(--danger)]";
    default:
      return "bg-[var(--m3-surface-high)] text-[var(--m3-on-surface-variant)]";
  }
}

function renderStatusAndMediaBadges(work: WorkSummary) {
  const mediaType = getWorkMediaType(work);
  const dotColor = CATEGORY_THEME_COLORS[work.category] ?? "var(--m3-primary)";
  return (
    <div className="mt-1 flex flex-wrap items-center gap-1.5 text-[11px]">
      <span
        className={`rounded-full px-2 py-0.5 font-semibold leading-tight ${getTrackingStatusBadgeClasses(
          work.trackingStatus,
        )}`}
      >
        {work.trackingStatus}
      </span>
      <span
        title={`${work.category} · ${mediaType}`}
        className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 font-medium leading-tight text-[var(--m3-on-surface-variant)]"
      >
        <span
          className="h-1.5 w-1.5 shrink-0 rounded-full"
          style={{ backgroundColor: dotColor }}
        />
        <span>{mediaType}</span>
      </span>
      {work.status === "Archived" && (
        <span className="rounded-full bg-[var(--warning)]/20 px-2 py-0.5 font-semibold leading-tight text-[var(--warning)]">
          Archived
        </span>
      )}
    </div>
  );
}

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
  const [gridZoom, setGridZoom] = useState<number>(100);
  const [groupByCategory, setGroupByCategory] = useState(false);
  const [filterState, setFilterState] =
    useState<LibraryFilterState>(DEFAULT_FILTER_STATE);
  const [sortConfig, setSortConfig] =
    useState<LibrarySortConfig>(DEFAULT_SORT_CONFIG);
  const prefsLoadedRef = useRef(false);

  const [showFilterPopover, setShowFilterPopover] = useState(false);
  const [showSortPopover, setShowSortPopover] = useState(false);
  const [showWorkModal, setShowWorkModal] = useState(false);
  const [showImportModal, setShowImportModal] = useState(false);
  const [showEpubImportModal, setShowEpubImportModal] = useState(false);
  const [editingWork, setEditingWork] = useState<WorkDetail | null>(null);
  const [selectedWorkUid, setSelectedWorkUid] = useState<string | null>(null);
  const [latestEditedDetail, setLatestEditedDetail] =
    useState<WorkDetail | null>(null);

  const [contextMenu, setContextMenu] = useState<{
    x: number;
    y: number;
    label: string;
    items: ContextMenuItem[];
  } | null>(null);
  const [quickLogWorkUid, setQuickLogWorkUid] = useState<string | null>(null);
  const [variantSourceDetail, setVariantSourceDetail] =
    useState<WorkDetail | null>(null);

  const filterPopoverRef = useRef<HTMLDivElement>(null);
  const sortPopoverRef = useRef<HTMLDivElement>(null);
  const scrollParentRef = useRef<HTMLDivElement>(null);
  const [gridColumns, setGridColumns] = useState(3);

  useEffect(() => {
    if (!showFilterPopover && !showSortPopover) return;
    const handleMouseDown = (e: MouseEvent) => {
      const target = e.target as Node | null;
      if (!target) return;
      if (showFilterPopover && filterPopoverRef.current?.contains(target)) return;
      if (showSortPopover && sortPopoverRef.current?.contains(target)) return;
      setShowFilterPopover(false);
      setShowSortPopover(false);
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setShowFilterPopover(false);
        setShowSortPopover(false);
      }
    };
    document.addEventListener("mousedown", handleMouseDown);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("mousedown", handleMouseDown);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [showFilterPopover, showSortPopover]);

  const persistPreferences = useCallback(
    (next: LibraryUiPreferences) => {
      if (!prefsLoadedRef.current) return;
      void services.saveLibraryPreferences(next).catch(() => {
        // Non-fatal UI pref persistence failure
      });
    },
    [services],
  );

  useEffect(() => {
    let active = true;
    void services
      .getLibraryPreferences()
      .then((prefs) => {
        if (!active) return;
        setViewMode(prefs.viewMode === "list" ? "list" : "grid");
        setGridZoom(clampZoom(prefs.gridZoom));
        setGroupByCategory(Boolean(prefs.groupByCategory));
        setFilterState((prev) => ({
          ...prev,
          includeArchived: Boolean(prefs.includeArchived),
        }));
        if (prefs.sortConfig) {
          setSortConfig(normalizeLibrarySortConfig(prefs.sortConfig));
        }
      })
      .catch(() => {
        // Fall back to defaults
      })
      .finally(() => {
        if (active) {
          prefsLoadedRef.current = true;
        }
      });
    return () => {
      active = false;
    };
  }, [services]);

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
    const cardMinWidth = Math.round(270 * (gridZoom / 100));
    const cols = Math.max(1, Math.min(6, Math.floor((w + 12) / (cardMinWidth + 12))));
    setGridColumns(cols);
  }, [gridZoom]);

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

  const virtualRows = useMemo(
    () => buildVirtualLibraryRows(displayedWorks, viewMode, gridColumns, groupByCategory),
    [displayedWorks, viewMode, gridColumns, groupByCategory],
  );

  const visibleWorkOrder = useMemo(
    () => getVisibleWorkOrder(virtualRows),
    [virtualRows],
  );

  const tagsByUid = useMemo(
    () => new Map(tags.map((t) => [t.uid, t])),
    [tags],
  );

  const selectedSummary = useMemo(
    () => works.find((w) => w.uid === selectedWorkUid) ?? null,
    [works, selectedWorkUid],
  );

  const siblingVariants = useMemo(() => {
    if (!selectedSummary) return [];
    const targetTitle = selectedSummary.title.trim().toLowerCase();
    return works
      .filter((w) => w.title.trim().toLowerCase() === targetTitle)
      .sort((a, b) =>
        a.variant.localeCompare(b.variant, undefined, { sensitivity: "base", numeric: true }),
      );
  }, [works, selectedSummary]);

  const navigationWorks = useMemo(
    () =>
      visibleWorkOrder.map((w) => ({
        uid: w.uid,
        title: w.title,
        variant: w.variant,
      })),
    [visibleWorkOrder],
  );

  const rowVirtualizer = useVirtualizer({
    count: virtualRows.length,
    getScrollElement: () => scrollParentRef.current,
    getItemKey: (index) => virtualRows[index]?.key ?? index,
    estimateSize: (index) => {
      const row = virtualRows[index];
      if (!row) return 100;
      if (row.kind === "header") return 44;
      if (row.kind === "listItem") return 108;
      return Math.round(248 * (gridZoom / 100));
    },
    overscan: 6,
  });

  useEffect(() => {
    if (!selectedWorkUid) {
      measureColumns();
      rowVirtualizer.measure();
    }
  }, [
    viewMode,
    gridZoom,
    gridColumns,
    groupByCategory,
    virtualRows.length,
    selectedWorkUid,
    measureColumns,
    rowVirtualizer,
  ]);

  const syncSummaryFromDetail = useCallback((detail: WorkDetail) => {
    setWorks((prev) => {
      const prevSummary = prev.find((w) => w.uid === detail.work.uid) ?? null;
      const summary = toWorkSummary(detail, prevSummary);
      return prevSummary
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

  const handleViewModeChange = (next: "grid" | "list") => {
    setViewMode(next);
    persistPreferences({
      viewMode: next,
      gridZoom,
      includeArchived: filterState.includeArchived,
      groupByCategory,
      sortConfig,
    });
  };

  const handleGridZoomChange = (nextZoom: number) => {
    const clamped = clampZoom(nextZoom);
    setGridZoom(clamped);
    persistPreferences({
      viewMode,
      gridZoom: clamped,
      includeArchived: filterState.includeArchived,
      groupByCategory,
      sortConfig,
    });
  };

  const handleIncludeArchivedChange = (next: boolean) => {
    setFilterState((prev) => ({ ...prev, includeArchived: next }));
    persistPreferences({
      viewMode,
      gridZoom,
      includeArchived: next,
      groupByCategory,
      sortConfig,
    });
  };

  const handleGroupByCategoryChange = (next: boolean) => {
    setGroupByCategory(next);
    persistPreferences({
      viewMode,
      gridZoom,
      includeArchived: filterState.includeArchived,
      groupByCategory: next,
      sortConfig,
    });
  };

  const handleSortConfigChange = (next: LibrarySortConfig) => {
    setSortConfig(next);
    persistPreferences({
      viewMode,
      gridZoom,
      includeArchived: filterState.includeArchived,
      groupByCategory,
      sortConfig: next,
    });
  };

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

  const handleCreateTag = async (
    namespace: TagNamespace,
    rawName: string,
  ): Promise<void> => {
    const name = rawName.trim();
    if (!name) return;
    setError(null);
    try {
      const created = await services.createTag({
        namespace,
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
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      throw err;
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

  const toggleCategoryChip = (cat: MediaCategory) => {
    setFilterState((prev) => ({
      ...prev,
      selectedCategories: prev.selectedCategories.includes(cat)
        ? prev.selectedCategories.filter((c) => c !== cat)
        : [...prev.selectedCategories, cat],
    }));
  };

  const toggleStatusChip = (status: TrackingStatus) => {
    setFilterState((prev) => ({
      ...prev,
      selectedTrackingStatuses: prev.selectedTrackingStatuses.includes(status)
        ? prev.selectedTrackingStatuses.filter((s) => s !== status)
        : [...prev.selectedTrackingStatuses, status],
    }));
  };

  const activeFilterCount =
    filterState.selectedCategories.length +
    filterState.selectedTrackingStatuses.length +
    filterState.selectedTagUids.length +
    filterState.rules.length;

  const hasActiveFilters =
    filterState.searchQuery.trim().length > 0 || activeFilterCount > 0;

  const resetActiveFilters = () => {
    setFilterState((prev) => ({
      ...DEFAULT_FILTER_STATE,
      includeArchived: prev.includeArchived,
    }));
  };

  const handleQuickUpdateStatus = async (
    workUid: string,
    patch: { trackingStatus?: TrackingStatus; status?: WorkSummary["status"] },
  ) => {
    setError(null);
    try {
      // Always fetch full WorkDetail so description and tags are preserved.
      const detail = await services.getWorkDetail(workUid);
      const updated = await services.updateWork({
        uid: detail.work.uid,
        title: detail.work.title,
        variant: detail.work.variant,
        category: detail.work.category,
        subcategory: detail.work.subcategory,
        status: patch.status ?? detail.work.status,
        trackingStatus: patch.trackingStatus ?? detail.work.trackingStatus,
        language: detail.work.language,
        description: detail.work.description,
        coverBlobSha256: detail.work.coverBlobSha256,
        characterCountTarget: detail.work.characterCountTarget,
        unitCountTarget: detail.work.unitCountTarget,
        extraData: detail.work.extraData,
        tagUids: detail.tags.map((t) => t.uid),
        expectedUpdatedAt: detail.work.updatedAt,
      });
      syncSummaryFromDetail(updated);
      if (selectedWorkUid === updated.work.uid) {
        setLatestEditedDetail(updated);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleContextOpenReader = async (work: WorkSummary) => {
    if (!onOpenReader) return;
    setError(null);
    try {
      const detail = await services.getWorkDetail(work.uid);
      const resumeUnit =
        detail.units
          .filter((u) => u.trackingStatus !== "Complete" && u.trackingStatus !== "Dropped")
          .sort((a, b) => {
            const pa = parseUnitReaderProgress(a.readerProgressJson);
            const pb = parseUnitReaderProgress(b.readerProgressJson);
            const ta = Math.max(
              pa.lastOpenedAt ?? 0,
              pa.updatedAt ?? 0,
              a.mediaAssetUri ? a.updatedAt : 0,
            );
            const tb = Math.max(
              pb.lastOpenedAt ?? 0,
              pb.updatedAt ?? 0,
              b.mediaAssetUri ? b.updatedAt : 0,
            );
            return tb - ta || a.sortIndex - b.sortIndex;
          })[0] ?? detail.units[0];
      if (resumeUnit) {
        onOpenReader(work.uid, resumeUnit.uid);
      } else {
        setLatestEditedDetail(detail);
        setSelectedWorkUid(work.uid);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleContextCreateVariant = async (work: WorkSummary) => {
    setError(null);
    try {
      const detail = await services.getWorkDetail(work.uid);
      setVariantSourceDetail(detail);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleConfirmVariant = async (variant: string) => {
    if (!variantSourceDetail) return;
    const src = variantSourceDetail;
    const created = await services.createWork({
      title: src.work.title,
      variant,
      category: src.work.category,
      subcategory: src.work.subcategory,
      status: "Active",
      trackingStatus: "Not Started",
      language: src.work.language,
      description: src.work.description,
      coverBlobSha256: src.work.coverBlobSha256,
      characterCountTarget: src.work.characterCountTarget,
      unitCountTarget: src.work.unitCountTarget,
      extraData: { ...src.work.extraData },
      tagUids: src.tags.map((t) => t.uid),
    });
    syncSummaryFromDetail(created);
    setLatestEditedDetail(created);
    setSelectedWorkUid(created.work.uid);
  };

  const handleWorkContextMenu = (
    e: ReactMouseEvent,
    work: WorkSummary,
  ) => {
    e.preventDefault();
    e.stopPropagation();
    const items: ContextMenuItem[] = [];
    if (onOpenReader) {
      items.push({
        id: "open-reader",
        label: "Open in Reader",
        icon: <BookOpen className="h-3.5 w-3.5" />,
        onSelect: () => void handleContextOpenReader(work),
      });
    }
    items.push({
      id: "log-session",
      label: "Log Session",
      icon: <Clock className="h-3.5 w-3.5" />,
      onSelect: () => setQuickLogWorkUid(work.uid),
    });
    if (work.trackingStatus !== "Complete") {
      items.push({
        id: "mark-complete",
        label: "Mark Complete",
        icon: <CheckCircle2 className="h-3.5 w-3.5" />,
        onSelect: () =>
          void handleQuickUpdateStatus(work.uid, { trackingStatus: "Complete" }),
      });
    }
    items.push({
      id: "toggle-archive",
      label: work.status === "Archived" ? "Unarchive" : "Archive",
      icon:
        work.status === "Archived" ? (
          <ArchiveRestore className="h-3.5 w-3.5" />
        ) : (
          <Archive className="h-3.5 w-3.5" />
        ),
      onSelect: () =>
        void handleQuickUpdateStatus(work.uid, {
          status: work.status === "Archived" ? "Active" : "Archived",
        }),
    });
    items.push({
      id: "create-variant",
      label: "Create Variant",
      icon: <GitBranch className="h-3.5 w-3.5" />,
      onSelect: () => void handleContextCreateVariant(work),
    });
    items.push({
      id: "delete",
      label: "Delete",
      icon: <Trash2 className="h-3.5 w-3.5" />,
      danger: true,
      separatorBefore: true,
      onSelect: () => {
        if (!window.confirm(`Delete "${work.title}" and all its units?`)) return;
        void services
          .deleteWork(work.uid)
          .then(() => {
            setWorks((prev) => prev.filter((w) => w.uid !== work.uid));
            if (selectedWorkUid === work.uid) {
              setSelectedWorkUid(null);
            }
          })
          .catch((err) => {
            setError(err instanceof Error ? err.message : String(err));
          });
      },
    });
    setContextMenu({
      x: e.clientX,
      y: e.clientY,
      label: `Actions for ${work.title}`,
      items,
    });
  };

  const handleBackgroundContextMenu = (e: ReactMouseEvent) => {
    const target = e.target as HTMLElement | null;
    if (target?.closest("[data-work-card='true']")) return;
    e.preventDefault();
    setContextMenu({
      x: e.clientX,
      y: e.clientY,
      label: "Collection actions",
      items: [
        {
          id: "add-work",
          label: "Add Work",
          icon: <Plus className="h-3.5 w-3.5" />,
          onSelect: () => {
            setEditingWork(null);
            setShowWorkModal(true);
          },
        },
        {
          id: "import-epub",
          label: "Import EPUB",
          icon: <BookOpen className="h-3.5 w-3.5" />,
          onSelect: () => setShowEpubImportModal(true),
        },
        {
          id: "import-metadata",
          label: "Import Metadata",
          icon: <Download className="h-3.5 w-3.5" />,
          onSelect: () => setShowImportModal(true),
        },
      ],
    });
  };

  const variantExistingNames = useMemo(() => {
    if (!variantSourceDetail) return [];
    const target = variantSourceDetail.work.title.trim().toLowerCase();
    return works
      .filter((w) => w.title.trim().toLowerCase() === target)
      .map((w) => w.variant);
  }, [works, variantSourceDetail]);

  return (
    <div className="h-full w-full">
      {selectedWorkUid && (
        <WorkDetailView
          services={services}
          workUid={selectedWorkUid}
          latestDetail={latestEditedDetail}
          navigationWorks={navigationWorks}
          siblingVariants={siblingVariants}
          onSelectWork={(uid) => {
            setLatestEditedDetail(null);
            setSelectedWorkUid(uid);
          }}
          onVariantCreated={(created) => {
            syncSummaryFromDetail(created);
            setLatestEditedDetail(created);
            setSelectedWorkUid(created.work.uid);
          }}
          onSessionsChanged={() => void refreshLibrary()}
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
      <div className={selectedWorkUid ? "hidden" : "flex h-full flex-col"}>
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
                  onChange={(e) => handleIncludeArchivedChange(e.target.checked)}
                  className="accent-[var(--accent)]"
                />
                Show Archived
              </label>

              <div ref={sortPopoverRef} className="relative">
                <button
                  type="button"
                  onClick={() => {
                    setShowSortPopover((v) => !v);
                    setShowFilterPopover(false);
                  }}
                  className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-2 text-xs font-medium cursor-pointer ${
                    groupByCategory
                      ? "border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]"
                      : "border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
                  }`}
                >
                  <ArrowUpDown className="h-3.5 w-3.5" />
                  Sort
                </button>
                {showSortPopover && (
                  <SortPopover
                    config={sortConfig}
                    facetSchemas={facetSchemas}
                    groupByCategory={groupByCategory}
                    onGroupByCategoryChange={handleGroupByCategoryChange}
                    onChange={handleSortConfigChange}
                    onClose={() => setShowSortPopover(false)}
                  />
                )}
              </div>

              {viewMode === "grid" && (
                <div
                  className="inline-flex items-center rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] text-xs"
                  aria-label="Grid zoom"
                >
                  <button
                    type="button"
                    onClick={() => handleGridZoomChange(gridZoom - GRID_ZOOM_STEP)}
                    disabled={gridZoom <= MIN_GRID_ZOOM}
                    className="rounded-l-xl p-2 text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-40 cursor-pointer"
                    aria-label="Zoom out grid"
                  >
                    <Minus className="h-3.5 w-3.5" />
                  </button>
                  <button
                    type="button"
                    onClick={() => handleGridZoomChange(100)}
                    className="min-w-[44px] px-1.5 py-2 text-center font-medium tabular-nums text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                    title="Reset grid zoom to 100%"
                  >
                    {gridZoom}%
                  </button>
                  <button
                    type="button"
                    onClick={() => handleGridZoomChange(gridZoom + GRID_ZOOM_STEP)}
                    disabled={gridZoom >= MAX_GRID_ZOOM}
                    className="rounded-r-xl p-2 text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-40 cursor-pointer"
                    aria-label="Zoom in grid"
                  >
                    <Plus className="h-3.5 w-3.5" />
                  </button>
                </div>
              )}

              <div className="m3-connected-group">
                <button
                  type="button"
                  data-active={viewMode === "grid"}
                  onClick={() => handleViewModeChange("grid")}
                  className="m3-connected-btn p-1.5 cursor-pointer"
                  aria-label="Grid view"
                >
                  <LayoutGrid className="h-4 w-4" />
                </button>
                <button
                  type="button"
                  data-active={viewMode === "list"}
                  onClick={() => handleViewModeChange("list")}
                  className="m3-connected-btn p-1.5 cursor-pointer"
                  aria-label="List view"
                >
                  <List className="h-4 w-4" />
                </button>
              </div>

              <button
                type="button"
                onClick={() => setShowEpubImportModal(true)}
                className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-surface-high)] px-3.5 py-2 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-highest)] cursor-pointer"
              >
                <BookOpen className="h-3.5 w-3.5" />
                Import EPUB
              </button>

              <div ref={filterPopoverRef} className="relative">
                <button
                  type="button"
                  onClick={() => {
                    setShowFilterPopover((v) => !v);
                    setShowSortPopover(false);
                  }}
                  className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-2 text-xs font-medium cursor-pointer ${
                    activeFilterCount > 0
                      ? "border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]"
                      : "border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
                  }`}
                >
                  <Filter className="h-3.5 w-3.5" />
                  Filters
                  {activeFilterCount > 0 && (
                    <span className="rounded-full bg-[var(--accent)] px-1.5 py-0.2 text-[10px] text-white">
                      {activeFilterCount}
                    </span>
                  )}
                </button>
                {showFilterPopover && (
                  <FilterBuilder
                    selectedCategories={filterState.selectedCategories}
                    selectedTrackingStatuses={filterState.selectedTrackingStatuses}
                    selectedTagUids={filterState.selectedTagUids}
                    tags={tags}
                    rules={filterState.rules}
                    facetSchemas={facetSchemas}
                    hasActiveFilters={hasActiveFilters}
                    onToggleCategory={toggleCategoryChip}
                    onClearCategories={() =>
                      setFilterState((prev) => ({ ...prev, selectedCategories: [] }))
                    }
                    onToggleStatus={toggleStatusChip}
                    onClearStatuses={() =>
                      setFilterState((prev) => ({
                        ...prev,
                        selectedTrackingStatuses: [],
                      }))
                    }
                    onToggleTag={toggleTagPill}
                    onClearNamespaceTags={(namespace) =>
                      setFilterState((prev) => ({
                        ...prev,
                        selectedTagUids: prev.selectedTagUids.filter(
                          (uid) => tagsByUid.get(uid)?.namespace !== namespace,
                        ),
                      }))
                    }
                    onCreateTag={handleCreateTag}
                    onResetAll={resetActiveFilters}
                    onChange={(rules) =>
                      setFilterState((prev) => ({ ...prev, rules }))
                    }
                    onClose={() => setShowFilterPopover(false)}
                  />
                )}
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
        </div>

        {error && (
          <div className="mx-6 mt-4 rounded-xl border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-4 py-2.5 text-xs text-[var(--danger)]">
            {error}
          </div>
        )}

        <div
          ref={scrollParentRef}
          onContextMenu={handleBackgroundContextMenu}
          className="flex-1 overflow-y-auto px-6 py-4"
        >
          {loading ? (
            <div className="py-12 text-center text-sm text-[var(--text-secondary)]">
              Loading collection...
            </div>
          ) : virtualRows.length === 0 ? (
            <div className="mx-auto mt-10 max-w-md rounded-2xl border border-dashed border-[var(--border-strong)] bg-[var(--surface-1)]/50 p-8 text-center">
              <p className="text-sm font-medium text-[var(--text-primary)]">
                {works.length === 0
                  ? "Your collection is empty"
                  : "No works match your current filters"}
              </p>
              <p className="mt-1 text-xs text-[var(--text-muted)]">
                {works.length === 0
                  ? "Add a novel, manga, anime, or game to start tracking immersion."
                  : "Try clearing search terms, category/status chips, tag pills, or DNF filter rules."}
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
                const row = virtualRows[virtualRow.index];
                if (!row) return null;

                if (row.kind === "header") {
                  return (
                    <div
                      key={row.key}
                      style={{
                        position: "absolute",
                        top: 0,
                        left: 0,
                        width: "100%",
                        height: `${virtualRow.size}px`,
                        transform: `translateY(${virtualRow.start}px)`,
                      }}
                      className="flex items-end pb-2"
                    >
                      <div className="flex w-full items-center gap-2 border-b border-[var(--border-subtle)] pb-1.5">
                        <h3 className="text-xs font-bold uppercase tracking-wider text-[var(--m3-primary)]">
                          {row.category}
                        </h3>
                        <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[10px] font-medium tabular-nums text-[var(--m3-on-surface-variant)]">
                          {row.count}
                        </span>
                      </div>
                    </div>
                  );
                }

                if (row.kind === "listItem") {
                  const work = row.work;
                  const mediaType = getWorkMediaType(work);
                  const distinctVariant = getDistinctVariantLabel(work, mediaType);
                  const resolvedTags = work.tagUids
                    .map((tUid) => tagsByUid.get(tUid))
                    .filter((t): t is Tag => Boolean(t));
                  return (
                    <div
                      key={row.key}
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
                        data-work-card="true"
                        onContextMenu={(e) => handleWorkContextMenu(e, work)}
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
                          className="h-14 w-10"
                        />
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-2">
                            <span className="truncate font-semibold text-[var(--text-primary)]">
                              {work.title}
                            </span>
                            {distinctVariant && (
                              <span className="rounded bg-[var(--surface-2)] px-1.5 py-0.5 text-[11px] text-[var(--text-secondary)]">
                                {distinctVariant}
                              </span>
                            )}
                          </div>
                          {renderStatusAndMediaBadges(work)}
                          {resolvedTags.length > 0 && (
                            <div className="mt-1.5 flex max-w-full flex-wrap items-center gap-x-2.5 gap-y-1">
                              {groupByTagNamespace(
                                resolvedTags.slice(0, 6),
                                (t) => t.namespace,
                              ).map((group) => (
                                <div
                                  key={group.namespace}
                                  className="inline-flex flex-wrap items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-2 py-0.5"
                                >
                                  <span className="text-[10px] font-medium text-[var(--text-muted)]">
                                    {group.label}:
                                  </span>
                                  {group.items.map((t) => (
                                    <span
                                      key={t.uid}
                                      className="rounded bg-[var(--m3-surface-high)] px-1.5 py-0.5 text-[10px] text-[var(--m3-on-surface-variant)]"
                                    >
                                      {t.name}
                                    </span>
                                  ))}
                                </div>
                              ))}
                            </div>
                          )}
                        </div>
                        <div className="hidden shrink-0 items-center gap-5 text-right text-xs md:flex">
                          <div>
                            <div className="text-[10px] text-[var(--text-muted)]">
                              First Logged
                            </div>
                            <div className="tabular-nums text-[var(--text-secondary)]">
                              {work.firstActivityDate ?? "—"}
                            </div>
                          </div>
                          <div>
                            <div className="text-[10px] text-[var(--text-muted)]">
                              Last Logged
                            </div>
                            <div className="tabular-nums text-[var(--text-secondary)]">
                              {work.lastActivityDate ?? "—"}
                            </div>
                          </div>
                          <div>
                            <div className="text-[10px] text-[var(--text-muted)]">
                              Time Logged
                            </div>
                            <div className="font-medium tabular-nums text-[var(--text-primary)]">
                              {work.loggedSeconds > 0
                                ? formatDuration(work.loggedSeconds)
                                : "—"}
                            </div>
                          </div>
                        </div>
                        <div className="shrink-0 text-right text-xs text-[var(--text-secondary)]">
                          <div>
                            {work.completedUnitCount}/{work.unitCount || work.unitCountTarget} units
                          </div>
                          <div className="tabular-nums text-[var(--text-muted)]">
                            {(work.totalUnitChars || work.characterCountTarget).toLocaleString()} chars
                          </div>
                        </div>
                      </button>
                    </div>
                  );
                }

                return (
                  <div
                    key={row.key}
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
                    {row.works.map((work) => {
                      const mediaType = getWorkMediaType(work);
                      const distinctVariant = getDistinctVariantLabel(work, mediaType);
                      const resolvedTags = work.tagUids
                        .map((tUid) => tagsByUid.get(tUid))
                        .filter((t): t is Tag => Boolean(t));
                      return (
                        <button
                          key={work.uid}
                          type="button"
                          data-work-card="true"
                          onContextMenu={(e) => handleWorkContextMenu(e, work)}
                          onClick={() => {
                            setLatestEditedDetail(null);
                            setSelectedWorkUid(work.uid);
                          }}
                          className="m3-card-28 m3-interactive-card flex h-full flex-col justify-between gap-2.5 p-4 text-left cursor-pointer overflow-hidden"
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
                                {distinctVariant && (
                                  <span className="shrink-0 rounded bg-[var(--surface-2)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--text-secondary)]">
                                    {distinctVariant}
                                  </span>
                                )}
                              </div>
                              {renderStatusAndMediaBadges(work)}
                            </div>
                          </div>

                          <div className="space-y-2">
                            <div className="max-h-[60px] overflow-y-auto rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1.5">
                              {resolvedTags.length > 0 ? (
                                <div className="space-y-1">
                                  {groupByTagNamespace(
                                    resolvedTags,
                                    (t) => t.namespace,
                                  ).map((group) => (
                                    <div
                                      key={group.namespace}
                                      className="flex flex-wrap items-center gap-1"
                                    >
                                      <span className="text-[9px] font-medium text-[var(--text-muted)]">
                                        {group.label}:
                                      </span>
                                      {group.items.map((t) => (
                                        <span
                                          key={t.uid}
                                          className="rounded-md bg-[var(--m3-surface-high)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--m3-on-surface-variant)]"
                                        >
                                          {t.name}
                                        </span>
                                      ))}
                                    </div>
                                  ))}
                                </div>
                              ) : (
                                <span className="text-[10px] text-[var(--text-muted)]">
                                  No tags
                                </span>
                              )}
                            </div>
                            <div className="flex items-center justify-between gap-2 border-t border-[var(--border-subtle)] pt-2 text-xs text-[var(--text-secondary)]">
                              <span className="truncate">
                                {work.completedUnitCount}/{work.unitCount || work.unitCountTarget} units
                                {work.loggedSeconds > 0 && (
                                  <span className="ml-1.5 text-[var(--m3-primary)] tabular-nums">
                                    · {formatDuration(work.loggedSeconds)}
                                  </span>
                                )}
                              </span>
                              <span className="shrink-0 tabular-nums text-[var(--text-muted)]">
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

      {contextMenu && (
        <LibraryContextMenu
          x={contextMenu.x}
          y={contextMenu.y}
          label={contextMenu.label}
          items={contextMenu.items}
          onClose={() => setContextMenu(null)}
        />
      )}
      {quickLogWorkUid && (
        <QuickLogModal
          services={services}
          works={works}
          initialWorkUid={quickLogWorkUid}
          onLogged={() => void refreshLibrary()}
          onClose={() => setQuickLogWorkUid(null)}
        />
      )}
      {variantSourceDetail && (
        <CreateVariantModal
          workTitle={variantSourceDetail.work.title}
          existingVariants={variantExistingNames}
          onConfirm={handleConfirmVariant}
          onClose={() => setVariantSourceDetail(null)}
        />
      )}
      {showWorkModal && (
        <WorkFormModal
          services={services}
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
      {showEpubImportModal && (
        <EpubImportModal
          services={services}
          existingWorks={works}
          onImported={(results) => {
            for (const item of results) {
              syncSummaryFromDetail(item.work);
            }
          }}
          onOpenReader={
            onOpenReader
              ? (workUid, unitUid) => {
                  setShowEpubImportModal(false);
                  onOpenReader(workUid, unitUid);
                }
              : undefined
          }
          onClose={() => setShowEpubImportModal(false)}
        />
      )}
    </div>
  );
}
