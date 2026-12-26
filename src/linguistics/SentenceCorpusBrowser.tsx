import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  BookmarkCheck,
  Check,
  Copy,
  Database,
  Download,
  FolderInput,
  Loader2,
  MessageSquareText,
  RotateCcw,
  Search,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { formatSessionSourceLabel } from "../dashboard/formatters";
import type {
  AppServices,
  MediaCategory,
  SentenceExportFormat,
  SentenceReadabilityBucket,
  SentenceRecord,
  SentenceSearchMode,
  SentenceSearchRequest,
  SentenceSearchResponse,
  SentenceSortBy,
  SentenceSourceFilter,
  Unit,
  WorkSummary,
} from "../services/types";

export interface SentenceExplorerDeepLink {
  query?: string;
  category?: MediaCategory | "all";
  subcategory?: string;
  workUid?: string;
  unitUid?: string;
  kanjiChar?: string;
  wordHeadword?: string;
  wordReading?: string;
  readabilityBucket?: "all" | SentenceReadabilityBucket;
  nonce: number;
}

export interface SentenceCorpusBrowserProps {
  services: AppServices;
  works: WorkSummary[];
  selectedWorkUid?: string;
  onSelectWorkUid?: (workUid: string) => void;
  familiarityMinOccurrences: number | null;
  onFamiliarityChange: (val: number | null) => void;
  deepLink: SentenceExplorerDeepLink | null;
  refreshTick: number;
  onOpenSentenceContext: (sentence: SentenceRecord) => void;
  onOpenGsmImport: () => void;
  onOpenCleanup: () => void;
  onCorpusChanged: () => void;
}

const PAGE_SIZE = 100;

const MEDIA_CATEGORIES: Array<{ value: MediaCategory | "all"; label: string }> = [
  { value: "all", label: "All Media" },
  { value: "Reading", label: "Reading" },
  { value: "Playing", label: "Playing" },
  { value: "Watching", label: "Watching" },
  { value: "Listening", label: "Listening" },
];

const SEARCH_MODE_LABELS: Record<SentenceSearchMode, string> = {
  browse: "",
  fts5_trigram: "FTS5 trigram",
  kanji_index: "Kanji index",
  substring_word: "Word & substring",
  hybrid: "FTS5 + kanji/word",
};

function formatClock(tsMs: number): string {
  const d = new Date(tsMs);
  if (Number.isNaN(d.getTime())) return "";
  return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

function triggerDownload(filename: string, mimeType: string, content: string) {
  const blob = new Blob([content], { type: mimeType });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(url);
}

function escapeRegExp(str: string): string {
  return str.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function renderHighlightedSentence(
  text: string,
  highlightTerms: string[],
): React.ReactNode {
  const uniqueTerms = Array.from(
    new Set(
      highlightTerms
        .flatMap((t) => t.split(/[\s\u3000]+/))
        .map((t) => t.trim())
        .filter((t) => t.length > 0),
    ),
  ).sort((a, b) => b.length - a.length);

  if (uniqueTerms.length === 0) return text;

  const pattern = new RegExp(`(${uniqueTerms.map(escapeRegExp).join("|")})`, "g");
  const parts = text.split(pattern);
  if (parts.length === 1) return text;

  const termSet = new Set(uniqueTerms);
  return parts.map((part, idx) =>
    termSet.has(part) ? (
      <mark
        key={idx}
        className="rounded-sm bg-[var(--m3-primary)]/25 px-0.5 text-[var(--text-primary)]"
      >
        {part}
      </mark>
    ) : (
      <span key={idx}>{part}</span>
    ),
  );
}

export function SentenceCorpusBrowser({
  services,
  works,
  selectedWorkUid,
  onSelectWorkUid,
  familiarityMinOccurrences,
  onFamiliarityChange,
  deepLink,
  refreshTick,
  onOpenSentenceContext,
  onOpenGsmImport,
  onOpenCleanup,
  onCorpusChanged,
}: SentenceCorpusBrowserProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const requestSeqRef = useRef(0);
  const exportMenuRef = useRef<HTMLDivElement>(null);
  const lastAppliedDeepLinkNonceRef = useRef<number | null>(
    deepLink?.nonce ?? null,
  );

  // Instant search state (initialized from deepLink on mount to avoid double-fetch)
  const [queryInput, setQueryInput] = useState(() => deepLink?.query ?? "");
  const [debouncedQuery, setDebouncedQuery] = useState(() =>
    (deepLink?.query ?? "").trim(),
  );

  // Media filter state
  const [categoryFilter, setCategoryFilter] = useState<MediaCategory | "all">(
    () => deepLink?.category ?? "all",
  );
  const [subcategoryFilter, setSubcategoryFilter] = useState<string>(
    () => deepLink?.subcategory || "all",
  );
  const [localWorkUid, setLocalWorkUid] = useState<string>(
    () => deepLink?.workUid ?? "",
  );
  const [unitFilter, setUnitFilter] = useState<string>(
    () => deepLink?.unitUid ?? "",
  );
  const [availableUnits, setAvailableUnits] = useState<Unit[]>([]);
  const [sourceFilter, setSourceFilter] = useState<SentenceSourceFilter>("all");

  // Linguistic & date filter state
  const [kanjiFilter, setKanjiFilter] = useState<string | null>(
    () => deepLink?.kanjiChar || null,
  );
  const [wordFilter, setWordFilter] = useState<{
    headword: string;
    reading?: string;
  } | null>(() =>
    !deepLink?.kanjiChar && deepLink?.wordHeadword
      ? { headword: deepLink.wordHeadword, reading: deepLink.wordReading }
      : null,
  );
  const [dateFrom, setDateFrom] = useState("");
  const [dateTo, setDateTo] = useState("");
  const [minedFilter, setMinedFilter] = useState<"all" | "mined" | "unmined">("all");
  const [readabilityBucket, setReadabilityBucket] = useState<
    "all" | SentenceReadabilityBucket
  >(() => deepLink?.readabilityBucket ?? "all");
  const [sortBy, setSortBy] = useState<SentenceSortBy>("newest");

  // Results & pagination state
  const [loading, setLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [response, setResponse] = useState<SentenceSearchResponse | null>(null);
  const [items, setItems] = useState<SentenceRecord[]>([]);

  // Bulk & utility state
  const [selectedUids, setSelectedUids] = useState<Set<string>>(new Set());
  const [reassignWorkUid, setReassignWorkUid] = useState("");
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const [bulkBusy, setBulkBusy] = useState(false);
  const [exportMenuOpen, setExportMenuOpen] = useState(false);
  const [exportStatus, setExportStatus] = useState<string | null>(null);
  const [copiedUid, setCopiedUid] = useState<string | null>(null);

  const effectiveWorkUid =
    selectedWorkUid !== undefined ? selectedWorkUid : localWorkUid;

  const updateWorkUid = useCallback(
    (nextUid: string) => {
      if (onSelectWorkUid) {
        onSelectWorkUid(nextUid);
      } else {
        setLocalWorkUid(nextUid);
      }
      setUnitFilter("");
    },
    [onSelectWorkUid],
  );

  // Derived media filter lists
  const availableSubcategories = useMemo(() => {
    const subs = new Set<string>();
    for (const w of works) {
      if (categoryFilter !== "all" && w.category !== categoryFilter) continue;
      const trimmed = w.subcategory.trim();
      if (trimmed) subs.add(trimmed);
    }
    return Array.from(subs).sort((a, b) => a.localeCompare(b));
  }, [works, categoryFilter]);

  const filteredWorks = useMemo(() => {
    return works.filter((w) => {
      if (categoryFilter !== "all" && w.category !== categoryFilter) return false;
      if (
        subcategoryFilter !== "all" &&
        w.subcategory.trim().toLowerCase() !== subcategoryFilter.toLowerCase()
      ) {
        return false;
      }
      return true;
    });
  }, [works, categoryFilter, subcategoryFilter]);

  // Reset subcategory/work when parent media category narrows them out
  // (skip while works list is still loading so initial/deep-link filters stay intact)
  useEffect(() => {
    if (works.length === 0) return;
    if (
      subcategoryFilter !== "all" &&
      !availableSubcategories.some(
        (s) => s.toLowerCase() === subcategoryFilter.toLowerCase(),
      )
    ) {
      setSubcategoryFilter("all");
    }
  }, [works.length, availableSubcategories, subcategoryFilter]);

  useEffect(() => {
    if (works.length === 0) return;
    if (
      effectiveWorkUid &&
      !filteredWorks.some((w) => w.uid === effectiveWorkUid)
    ) {
      updateWorkUid("");
    }
  }, [works.length, effectiveWorkUid, filteredWorks, updateWorkUid]);

  // Load units whenever a specific work is selected
  useEffect(() => {
    if (!effectiveWorkUid) {
      setAvailableUnits([]);
      setUnitFilter("");
      return;
    }
    let cancelled = false;
    void services
      .getWorkDetail(effectiveWorkUid)
      .then((detail) => {
        if (!cancelled) {
          setAvailableUnits(detail.units ?? []);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setAvailableUnits([]);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [services, effectiveWorkUid]);

  // Keyboard shortcut: `/` focuses FTS5 instant search; `Escape` closes export menu
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (
        e.key === "/" &&
        !e.ctrlKey &&
        !e.metaKey &&
        !e.altKey &&
        document.activeElement?.tagName !== "INPUT" &&
        document.activeElement?.tagName !== "TEXTAREA" &&
        document.activeElement?.tagName !== "SELECT"
      ) {
        e.preventDefault();
        searchInputRef.current?.focus();
      } else if (e.key === "Escape") {
        setExportMenuOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  // Close export popover on outside click
  useEffect(() => {
    if (!exportMenuOpen) return;
    const onPointerDown = (e: MouseEvent) => {
      if (
        exportMenuRef.current &&
        !exportMenuRef.current.contains(e.target as Node)
      ) {
        setExportMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    return () => document.removeEventListener("mousedown", onPointerDown);
  }, [exportMenuOpen]);

  // Apply subsequent deep links from ComprehensionPanel or SentenceContextDrawer
  // (initial deepLink on mount was already applied directly in useState initializers)
  useEffect(() => {
    if (!deepLink || lastAppliedDeepLinkNonceRef.current === deepLink.nonce) {
      return;
    }
    lastAppliedDeepLinkNonceRef.current = deepLink.nonce;
    if (deepLink.query !== undefined) {
      setQueryInput(deepLink.query);
      setDebouncedQuery(deepLink.query.trim());
    }
    if (deepLink.category !== undefined) {
      setCategoryFilter(deepLink.category);
    }
    if (deepLink.subcategory !== undefined) {
      setSubcategoryFilter(deepLink.subcategory || "all");
    }
    if (deepLink.workUid !== undefined) {
      updateWorkUid(deepLink.workUid);
    }
    if (deepLink.unitUid !== undefined) {
      setUnitFilter(deepLink.unitUid);
    }
    if (deepLink.kanjiChar !== undefined) {
      setKanjiFilter(deepLink.kanjiChar || null);
      if (deepLink.kanjiChar) setWordFilter(null);
    }
    if (deepLink.wordHeadword !== undefined) {
      setWordFilter(
        deepLink.wordHeadword
          ? { headword: deepLink.wordHeadword, reading: deepLink.wordReading }
          : null,
      );
      if (deepLink.wordHeadword) setKanjiFilter(null);
    }
    if (deepLink.readabilityBucket !== undefined) {
      setReadabilityBucket(deepLink.readabilityBucket);
    }
  }, [deepLink, updateWorkUid]);

  // Fast 120ms instant search debounce
  useEffect(() => {
    const trimmed = queryInput.trim();
    if (trimmed === debouncedQuery) return;
    const id = setTimeout(() => setDebouncedQuery(trimmed), 120);
    return () => clearTimeout(id);
  }, [queryInput, debouncedQuery]);

  const buildFilter = useCallback(
    (offset = 0, includeSummary = offset === 0): SentenceSearchRequest => ({
      query: debouncedQuery || null,
      category: categoryFilter !== "all" ? categoryFilter : null,
      subcategory: subcategoryFilter !== "all" ? subcategoryFilter : null,
      workUid: effectiveWorkUid || null,
      unitUid: unitFilter || null,
      source: sourceFilter !== "all" ? sourceFilter : null,
      dateFrom: dateFrom || null,
      dateTo: dateTo || null,
      minedFilter,
      readabilityBucket,
      kanjiChar: kanjiFilter,
      wordHeadword: wordFilter?.headword ?? null,
      wordReading: wordFilter?.reading ?? null,
      familiarityMinOccurrences,
      sortBy,
      limit: PAGE_SIZE,
      offset,
      includeSummary,
    }),
    [
      debouncedQuery,
      categoryFilter,
      subcategoryFilter,
      effectiveWorkUid,
      unitFilter,
      sourceFilter,
      dateFrom,
      dateTo,
      minedFilter,
      readabilityBucket,
      kanjiFilter,
      wordFilter,
      familiarityMinOccurrences,
      sortBy,
    ],
  );

  const loadSentences = useCallback(async () => {
    const seq = ++requestSeqRef.current;
    setLoading(true);
    setError(null);
    try {
      const res = await services.searchSentences(buildFilter(0, true));
      if (requestSeqRef.current !== seq) return;
      setResponse(res);
      setItems(res.items);
      setSelectedUids(new Set());
      setConfirmingDelete(false);
    } catch (err) {
      if (requestSeqRef.current !== seq) return;
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      if (requestSeqRef.current === seq) {
        setLoading(false);
      }
    }
  }, [services, buildFilter]);

  useEffect(() => {
    void loadSentences();
  }, [loadSentences, refreshTick]);

  const handleLoadMore = async () => {
    if (loadingMore || !response || items.length >= response.totalCount) return;
    const seq = requestSeqRef.current;
    setLoadingMore(true);
    setError(null);
    try {
      const res = await services.searchSentences(buildFilter(items.length, false));
      if (requestSeqRef.current !== seq) return;
      // Preserve page-0 summary strip totals since includeSummary: false skips summary_sql.
      setResponse((prev) =>
        prev
          ? {
              ...prev,
              totalCount:
                res.items.length === 0
                  ? Math.min(prev.totalCount, items.length)
                  : prev.totalCount,
              searchMode: res.searchMode ?? prev.searchMode,
              items: res.items,
            }
          : res,
      );
      setItems((prev) => {
        const seen = new Set(prev.map((i) => i.uid));
        const next = res.items.filter((i) => !seen.has(i.uid));
        return [...prev, ...next];
      });
    } catch (err) {
      if (requestSeqRef.current !== seq) return;
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      if (requestSeqRef.current === seq) {
        setLoadingMore(false);
      }
    }
  };

  const hasActiveFilters = Boolean(
    queryInput.trim() ||
      categoryFilter !== "all" ||
      subcategoryFilter !== "all" ||
      effectiveWorkUid ||
      unitFilter ||
      sourceFilter !== "all" ||
      dateFrom ||
      dateTo ||
      minedFilter !== "all" ||
      readabilityBucket !== "all" ||
      kanjiFilter ||
      wordFilter,
  );

  const handleResetFilters = () => {
    setQueryInput("");
    setDebouncedQuery("");
    setCategoryFilter("all");
    setSubcategoryFilter("all");
    updateWorkUid("");
    setUnitFilter("");
    setSourceFilter("all");
    setDateFrom("");
    setDateTo("");
    setMinedFilter("all");
    setReadabilityBucket("all");
    setKanjiFilter(null);
    setWordFilter(null);
    setSortBy("newest");
  };

  const rowVirtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 88,
    overscan: 8,
  });

  const toggleSelect = (uid: string) => {
    setSelectedUids((prev) => {
      const next = new Set(prev);
      if (next.has(uid)) next.delete(uid);
      else next.add(uid);
      return next;
    });
    setConfirmingDelete(false);
  };

  const toggleSelectAllVisible = () => {
    if (selectedUids.size === items.length && items.length > 0) {
      setSelectedUids(new Set());
    } else {
      setSelectedUids(new Set(items.map((i) => i.uid)));
    }
    setConfirmingDelete(false);
  };

  const handleBulkDelete = async () => {
    if (selectedUids.size === 0) return;
    setBulkBusy(true);
    setError(null);
    try {
      await services.bulkModifySentences({
        action: "delete",
        sentenceUids: Array.from(selectedUids),
      });
      setSelectedUids(new Set());
      setConfirmingDelete(false);
      // onCorpusChanged bumps refreshTick, which triggers loadSentences once.
      onCorpusChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBulkBusy(false);
    }
  };

  const handleBulkReassign = async () => {
    if (selectedUids.size === 0 || !reassignWorkUid) return;
    setBulkBusy(true);
    setError(null);
    try {
      await services.bulkModifySentences({
        action: "reassign_work",
        sentenceUids: Array.from(selectedUids),
        targetWorkUid: reassignWorkUid,
      });
      setSelectedUids(new Set());
      setReassignWorkUid("");
      // onCorpusChanged bumps refreshTick, which triggers loadSentences once.
      onCorpusChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBulkBusy(false);
    }
  };

  const handleExport = async (format: SentenceExportFormat) => {
    setExportMenuOpen(false);
    setExportStatus(null);
    try {
      const res = await services.exportSentences({
        filter: buildFilter(0, false),
        selectedUids: selectedUids.size > 0 ? Array.from(selectedUids) : null,
        format,
      });
      triggerDownload(res.filename, res.mimeType, res.content);
      setExportStatus(`Exported ${res.rowCount.toLocaleString()} lines (${res.filename})`);
      setTimeout(() => setExportStatus(null), 4000);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleCopy = async (uid: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedUid(uid);
      setTimeout(() => setCopiedUid((cur) => (cur === uid ? null : cur)), 1500);
    } catch {
      // Clipboard may be unavailable
    }
  };

  const i1Pct =
    response && response.totalCount > 0
      ? (response.i1Count / response.totalCount) * 100
      : 0;

  const highlightTerms = useMemo(
    () =>
      [debouncedQuery, wordFilter?.headword ?? "", kanjiFilter ?? ""].filter(
        Boolean,
      ),
    [debouncedQuery, wordFilter, kanjiFilter],
  );

  const searchModeLabel =
    debouncedQuery && response?.searchMode
      ? SEARCH_MODE_LABELS[response.searchMode]
      : "";

  const hasMore = Boolean(response && items.length < response.totalCount);

  return (
    <section className="space-y-4">
      {/* Unified FTS5 Search & Media Filter Control Bar */}
      <div className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4 space-y-3">
        {/* Row 1: Instant FTS5 Search + Primary Actions */}
        <div className="flex flex-wrap items-center gap-2.5">
          <div className="relative min-w-[260px] flex-1">
            {loading && response ? (
              <Loader2 className="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 animate-spin text-[var(--m3-primary)]" />
            ) : (
              <Search className="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-[var(--text-muted)]" />
            )}
            <input
              ref={searchInputRef}
              type="text"
              value={queryInput}
              onChange={(e) => setQueryInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape" && queryInput) {
                  e.stopPropagation();
                  setQueryInput("");
                  setDebouncedQuery("");
                }
              }}
              placeholder="Search Japanese sentences (space-separated terms, kanji, or phrases)…  /"
              aria-label="Search Japanese immersion sentences"
              className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] py-2 pr-9 pl-9 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--m3-primary)] focus:outline-none"
            />
            {queryInput && (
              <button
                type="button"
                aria-label="Clear search query"
                onClick={() => {
                  setQueryInput("");
                  setDebouncedQuery("");
                  searchInputRef.current?.focus();
                }}
                className="absolute top-1/2 right-2.5 -translate-y-1/2 rounded p-0.5 text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            )}
          </div>

          <button
            type="button"
            onClick={onOpenGsmImport}
            className="inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-2 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
          >
            <Database className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
            Import gsm.db
          </button>

          <button
            type="button"
            onClick={onOpenCleanup}
            className="inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-2 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
          >
            <Sparkles className="h-3.5 w-3.5 text-[var(--m3-warning)]" />
            Cleanup
          </button>

          <div ref={exportMenuRef} className="relative">
            <button
              type="button"
              onClick={() => setExportMenuOpen((v) => !v)}
              className="inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-2 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
            >
              <Download className="h-3.5 w-3.5" />
              Export {selectedUids.size > 0 ? `(${selectedUids.size})` : ""}
            </button>
            {exportMenuOpen && (
              <div className="absolute right-0 z-20 mt-1.5 w-48 rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-1 shadow-xl">
                <button
                  type="button"
                  onClick={() => void handleExport("csv")}
                  className="block w-full rounded-lg px-3 py-1.5 text-left text-xs text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                >
                  CSV Spreadsheet (.csv)
                </button>
                <button
                  type="button"
                  onClick={() => void handleExport("jsonl")}
                  className="block w-full rounded-lg px-3 py-1.5 text-left text-xs text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                >
                  JSON Lines (.jsonl)
                </button>
                <button
                  type="button"
                  onClick={() => void handleExport("anki_tsv")}
                  className="block w-full rounded-lg px-3 py-1.5 text-left text-xs text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                >
                  Anki-Ready TSV (.tsv)
                </button>
              </div>
            )}
          </div>
        </div>

        {/* Row 2: Media Filters (Category Segmented Buttons + Subcategory + Work + Unit + Source) */}
        <div className="flex flex-wrap items-center gap-2 border-t border-[var(--border-subtle)] pt-3 text-xs">
          <div
            role="group"
            aria-label="Filter by media category"
            className="inline-flex items-center rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-0.5"
          >
            {MEDIA_CATEGORIES.map((cat) => {
              const active = categoryFilter === cat.value;
              return (
                <button
                  key={cat.value}
                  type="button"
                  onClick={() => setCategoryFilter(cat.value)}
                  className={`whitespace-nowrap shrink-0 rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer ${
                    active
                      ? "bg-[var(--m3-primary)] text-[var(--m3-on-primary)]"
                      : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  {cat.label}
                </button>
              );
            })}
          </div>

          <select
            aria-label="Filter by subcategory"
            value={subcategoryFilter}
            onChange={(e) => setSubcategoryFilter(e.target.value)}
            className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
          >
            <option value="all">Subcategory: All</option>
            {availableSubcategories.map((sub) => (
              <option key={sub} value={sub}>
                {sub}
              </option>
            ))}
          </select>

          <select
            aria-label="Filter by media work"
            value={effectiveWorkUid}
            onChange={(e) => updateWorkUid(e.target.value)}
            className="max-w-[220px] rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
          >
            <option value="">Work: All ({filteredWorks.length})</option>
            {filteredWorks.map((w) => (
              <option key={w.uid} value={w.uid}>
                {w.title}
              </option>
            ))}
          </select>

          {effectiveWorkUid && availableUnits.length > 0 && (
            <select
              aria-label="Filter by volume or episode"
              value={unitFilter}
              onChange={(e) => setUnitFilter(e.target.value)}
              className="max-w-[180px] rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
            >
              <option value="">Unit: All ({availableUnits.length})</option>
              {availableUnits.map((u) => (
                <option key={u.uid} value={u.uid}>
                  {u.numberLabel ? `#${u.numberLabel}` : ""}{" "}
                  {u.title || u.unitKind}
                </option>
              ))}
            </select>
          )}

          <select
            aria-label="Filter by capture source"
            value={sourceFilter}
            onChange={(e) => setSourceFilter(e.target.value as SentenceSourceFilter)}
            className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
          >
            <option value="all">Source: All</option>
            <option value="kyaru:video">Video Player</option>
            <option value="kyaru:epub">EPUB Reader</option>
            <option value="kyaru:manga">Manga Reader</option>
            <option value="live">Live API</option>
            <option value="gsm_import">GSM Import</option>
            <option value="manual">Manual</option>
          </select>
        </div>

        {/* Row 3: Linguistic, Date & Sort Controls */}
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <select
            aria-label="Filter by sentence readability"
            value={readabilityBucket}
            onChange={(e) =>
              setReadabilityBucket(e.target.value as "all" | SentenceReadabilityBucket)
            }
            className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
          >
            <option value="all">Readability: All</option>
            <option value="i0">i+0 (100% Known)</option>
            <option value="i1">i+1 (1 Unknown · Mining)</option>
            <option value="i2_3">2–3 Unknown</option>
            <option value="i4_plus">4+ Unknown</option>
            <option value="untokenized">Pending Tokenization</option>
          </select>

          <select
            aria-label="Filter by Anki mining status"
            value={minedFilter}
            onChange={(e) =>
              setMinedFilter(e.target.value as "all" | "mined" | "unmined")
            }
            className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
          >
            <option value="all">Anki: All</option>
            <option value="mined">Mined Only</option>
            <option value="unmined">Unmined Only</option>
          </select>

          <select
            aria-label="Known word definition"
            value={familiarityMinOccurrences ?? 0}
            onChange={(e) => {
              const v = Number(e.target.value);
              onFamiliarityChange(v > 0 ? v : null);
            }}
            className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
          >
            <option value={0}>Known: Anki only</option>
            <option value={5}>Known: Anki + 5+ seen</option>
            <option value={10}>Known: Anki + 10+ seen</option>
          </select>

          <select
            aria-label="Sort sentences"
            value={sortBy}
            onChange={(e) => setSortBy(e.target.value as SentenceSortBy)}
            className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
          >
            <option value="newest">Sort: Newest</option>
            <option value="oldest">Sort: Oldest</option>
            <option value="i1_first">Sort: i+1 First</option>
            <option value="easiest">Sort: Easiest First</option>
            <option value="longest">Sort: Longest First</option>
          </select>

          <div className="flex items-center gap-1.5 text-[var(--text-muted)]">
            <input
              type="date"
              value={dateFrom}
              onChange={(e) => setDateFrom(e.target.value)}
              aria-label="Start date"
              className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2 py-1 font-mono text-[11px] tabular-nums text-[var(--text-primary)]"
            />
            <span>–</span>
            <input
              type="date"
              value={dateTo}
              onChange={(e) => setDateTo(e.target.value)}
              aria-label="End date"
              className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2 py-1 font-mono text-[11px] tabular-nums text-[var(--text-primary)]"
            />
          </div>

          {kanjiFilter && (
            <button
              type="button"
              onClick={() => setKanjiFilter(null)}
              className="inline-flex items-center gap-1 rounded-md border border-[var(--m3-primary)]/40 bg-[var(--m3-primary)]/12 px-2 py-1 text-[11px] font-medium text-[var(--m3-primary)] cursor-pointer"
            >
              Kanji: {kanjiFilter}
              <X className="h-3 w-3" />
            </button>
          )}

          {wordFilter && (
            <button
              type="button"
              onClick={() => setWordFilter(null)}
              className="inline-flex items-center gap-1 rounded-md border border-[var(--m3-primary)]/40 bg-[var(--m3-primary)]/12 px-2 py-1 text-[11px] font-medium text-[var(--m3-primary)] cursor-pointer"
            >
              Word: {wordFilter.headword}
              <X className="h-3 w-3" />
            </button>
          )}

          {hasActiveFilters && (
            <button
              type="button"
              onClick={handleResetFilters}
              className="ml-auto inline-flex items-center gap-1 whitespace-nowrap rounded-md px-2 py-1 text-xs text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)] cursor-pointer"
            >
              <RotateCcw className="h-3 w-3" />
              Reset filters
            </button>
          )}
        </div>
      </div>

      {/* Compact Tabular Summary Strip */}
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3.5">
          <div className="text-[11px] text-[var(--text-muted)]">Matching Sentences</div>
          <div className="mt-0.5 font-mono text-lg font-semibold tabular-nums text-[var(--text-primary)]">
            {(response?.totalCount ?? 0).toLocaleString()}
          </div>
        </div>
        <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3.5">
          <div className="text-[11px] text-[var(--text-muted)]">Characters</div>
          <div className="mt-0.5 font-mono text-lg font-semibold tabular-nums text-[var(--text-primary)]">
            {(response?.totalChars ?? 0).toLocaleString()}
          </div>
        </div>
        <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3.5">
          <div className="text-[11px] text-[var(--text-muted)]">Mined Lines</div>
          <div className="mt-0.5 font-mono text-lg font-semibold tabular-nums text-[var(--m3-success)]">
            {(response?.minedCount ?? 0).toLocaleString()}
          </div>
        </div>
        <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3.5">
          <div className="text-[11px] text-[var(--text-muted)]">i+1 Rate</div>
          <div className="mt-0.5 font-mono text-lg font-semibold tabular-nums text-[var(--m3-primary)]">
            {i1Pct.toFixed(1)}%{" "}
            <span className="text-xs font-normal text-[var(--text-muted)]">
              ({(response?.i1Count ?? 0).toLocaleString()})
            </span>
          </div>
        </div>
      </div>

      {exportStatus && (
        <div className="rounded-xl border border-[var(--m3-success)]/30 bg-[var(--m3-success)]/10 px-4 py-2 text-xs text-[var(--text-primary)]">
          {exportStatus}
        </div>
      )}

      {error && (
        <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-2 text-xs text-rose-300">
          {error}
        </div>
      )}

      {/* Contextual Bulk Action Bar */}
      {selectedUids.size > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[var(--m3-primary)]/40 bg-[var(--m3-primary)]/10 px-4 py-2.5 text-xs">
          <div className="flex items-center gap-3">
            <span className="font-mono font-semibold tabular-nums text-[var(--text-primary)]">
              {selectedUids.size.toLocaleString()} selected
            </span>
            <button
              type="button"
              onClick={() => setSelectedUids(new Set())}
              className="text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
            >
              Clear
            </button>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <div className="flex items-center gap-1.5">
              <select
                value={reassignWorkUid}
                onChange={(e) => setReassignWorkUid(e.target.value)}
                className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2 py-1 text-xs text-[var(--text-primary)]"
              >
                <option value="">Reassign to work…</option>
                {works.map((w) => (
                  <option key={w.uid} value={w.uid}>
                    {w.title}
                  </option>
                ))}
              </select>
              <button
                type="button"
                disabled={!reassignWorkUid || bulkBusy}
                onClick={() => void handleBulkReassign()}
                className="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-45 cursor-pointer"
              >
                <FolderInput className="h-3.5 w-3.5" />
                Move
              </button>
            </div>

            {confirmingDelete ? (
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  disabled={bulkBusy}
                  onClick={() => void handleBulkDelete()}
                  className="inline-flex items-center gap-1 rounded-lg bg-rose-600 px-2.5 py-1 text-xs font-medium text-white hover:bg-rose-500 disabled:opacity-50 cursor-pointer"
                >
                  {bulkBusy && <Loader2 className="h-3 w-3 animate-spin" />}
                  Confirm Delete ({selectedUids.size})
                </button>
                <button
                  type="button"
                  onClick={() => setConfirmingDelete(false)}
                  className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2 py-1 text-xs text-[var(--text-secondary)] cursor-pointer"
                >
                  Cancel
                </button>
              </div>
            ) : (
              <button
                type="button"
                onClick={() => setConfirmingDelete(true)}
                className="inline-flex items-center gap-1 rounded-lg border border-rose-500/40 bg-rose-500/15 px-2.5 py-1 text-xs font-medium text-rose-300 hover:bg-rose-500/25 cursor-pointer"
              >
                <Trash2 className="h-3.5 w-3.5" />
                Delete Selected
              </button>
            )}
          </div>
        </div>
      )}

      {/* Virtualized Sentence Corpus Ledger */}
      <div className="overflow-hidden rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)]">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-4 py-2 text-xs text-[var(--text-muted)]">
          <label className="flex items-center gap-2 cursor-pointer">
            <input
              type="checkbox"
              checked={items.length > 0 && selectedUids.size === items.length}
              onChange={toggleSelectAllVisible}
              className="rounded border-[var(--border-subtle)]"
            />
            <span className="text-[var(--text-secondary)] font-medium">
              Sentence Corpus
            </span>
            <span aria-hidden="true">·</span>
            <span className="font-mono tabular-nums">
              {items.length.toLocaleString()} shown
              {response && response.totalCount > items.length
                ? ` of ${response.totalCount.toLocaleString()}`
                : ""}
            </span>
            {searchModeLabel && (
              <>
                <span aria-hidden="true">·</span>
                <span className="text-[var(--m3-primary)]">{searchModeLabel}</span>
              </>
            )}
          </label>
          <span>Select any sentence for ±2 surrounding session lines</span>
        </div>

        {loading && !response ? (
          <div className="space-y-2 p-4">
            {Array.from({ length: 6 }).map((_, i) => (
              <div
                key={i}
                className="h-16 animate-pulse rounded-lg bg-[var(--surface-2)]"
              />
            ))}
          </div>
        ) : items.length === 0 ? (
          <div className="px-6 py-14 text-center">
            <MessageSquareText className="mx-auto h-7 w-7 text-[var(--text-muted)]" />
            <h3 className="mt-2.5 text-sm font-semibold text-[var(--text-primary)]">
              No sentences match the active filters
            </h3>
            <p className="mx-auto mt-1 max-w-md text-xs text-[var(--text-muted)]">
              {hasActiveFilters
                ? "Try broadening your search query or clearing the media and readability filters."
                : "Live immersion lines posted via Kyaru's HTTP API appear here automatically, or you can import your existing GameSentenceMiner history."}
            </p>
            <div className="mt-4 flex items-center justify-center gap-2">
              {hasActiveFilters && (
                <button
                  type="button"
                  onClick={handleResetFilters}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3.5 py-2 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                >
                  <RotateCcw className="h-3.5 w-3.5" />
                  Reset filters
                </button>
              )}
              <button
                type="button"
                onClick={onOpenGsmImport}
                className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--m3-primary)] px-3.5 py-2 text-xs font-medium text-[var(--m3-on-primary)] hover:opacity-90 cursor-pointer"
              >
                <Database className="h-3.5 w-3.5" />
                Import GameSentenceMiner gsm.db
              </button>
            </div>
          </div>
        ) : (
          <>
            <div ref={scrollRef} className="h-[480px] overflow-y-auto">
              <div
                style={{
                  height: `${rowVirtualizer.getTotalSize()}px`,
                  width: "100%",
                  position: "relative",
                }}
              >
                {rowVirtualizer.getVirtualItems().map((vRow) => {
                  const s = items[vRow.index];
                  if (!s) return null;
                  const checked = selectedUids.has(s.uid);
                  const bucketColor =
                    s.readabilityBucket === "i0"
                      ? "var(--m3-success)"
                      : s.readabilityBucket === "i1"
                        ? "var(--m3-primary)"
                        : s.readabilityBucket === "i2_3"
                          ? "var(--m3-warning)"
                          : "var(--text-muted)";

                  return (
                    <div
                      key={s.uid}
                      data-index={vRow.index}
                      ref={rowVirtualizer.measureElement}
                      style={{
                        position: "absolute",
                        top: 0,
                        left: 0,
                        width: "100%",
                        transform: `translateY(${vRow.start}px)`,
                      }}
                      className={`border-b border-[var(--border-subtle)] px-4 py-3 transition-colors ${
                        checked
                          ? "bg-[var(--m3-primary)]/8"
                          : "hover:bg-[var(--surface-hover)]"
                      }`}
                    >
                      <div className="flex items-start gap-3">
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => toggleSelect(s.uid)}
                          aria-label={`Select sentence from ${s.workTitle}`}
                          className="mt-1 rounded border-[var(--border-subtle)]"
                        />

                        <div className="min-w-0 flex-1">
                          <button
                            type="button"
                            onClick={() => onOpenSentenceContext(s)}
                            className="block w-full text-left text-[15px] leading-relaxed text-[var(--text-primary)] hover:text-[var(--m3-primary)] cursor-pointer"
                          >
                            {renderHighlightedSentence(s.rawText, highlightTerms)}
                          </button>

                          {/* Clean unboxed inline metadata with typographic separators */}
                          <div className="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-[var(--text-muted)]">
                            <button
                              type="button"
                              onClick={() => updateWorkUid(s.workUid)}
                              title="Filter corpus to this work"
                              className="font-medium text-[var(--text-secondary)] hover:text-[var(--m3-primary)] hover:underline cursor-pointer"
                            >
                              {s.workTitle}
                            </button>
                            {s.unitLabel && (
                              <>
                                <span aria-hidden="true">·</span>
                                <span className="font-mono tabular-nums">
                                  {s.unitLabel}
                                </span>
                              </>
                            )}
                            {s.workSubcategory && (
                              <>
                                <span aria-hidden="true">·</span>
                                <span>{s.workSubcategory}</span>
                              </>
                            )}
                            <span aria-hidden="true">·</span>
                            <span className="font-mono tabular-nums">
                              {s.logicalDate} {formatClock(s.timestampMs)}
                            </span>
                            <span aria-hidden="true">·</span>
                            <span className="font-mono tabular-nums">
                              {s.cleanedCharCount} chars
                            </span>
                            <span aria-hidden="true">·</span>
                            <span
                              style={{ color: bucketColor }}
                              className="font-mono font-semibold"
                            >
                              {s.readabilityBucket === "i0"
                                ? "i+0"
                                : s.readabilityBucket === "i1"
                                  ? "i+1"
                                  : s.readabilityBucket === "untokenized"
                                    ? "pending"
                                    : `${s.unknownWordCount} unk`}
                            </span>
                            {s.isMined && (
                              <>
                                <span aria-hidden="true">·</span>
                                <span
                                  title={
                                    s.ankiNoteIds.length > 0
                                      ? `Anki Note: ${s.ankiNoteIds.join(", ")}`
                                      : "Mined"
                                  }
                                  className="inline-flex items-center gap-1 font-medium text-[var(--m3-success)]"
                                >
                                  <BookmarkCheck className="h-3 w-3" />
                                  Mined
                                </span>
                              </>
                            )}
                            {(s.source === "gsm_import" ||
                              s.source === "manual" ||
                              s.source.startsWith("kyaru:video") ||
                              s.source.startsWith("kyaru:epub") ||
                              s.source.startsWith("kyaru:manga")) && (
                              <>
                                <span aria-hidden="true">·</span>
                                <span>{formatSessionSourceLabel(s.source)}</span>
                              </>
                            )}
                            {s.unknownWords.length > 0 && (
                              <>
                                <span aria-hidden="true">·</span>
                                <span className="inline-flex flex-wrap items-center gap-1.5">
                                  {s.unknownWords.slice(0, 4).map((w) => (
                                    <button
                                      key={`${w.headword}:${w.reading}`}
                                      type="button"
                                      onClick={(e) => {
                                        e.stopPropagation();
                                        setWordFilter({
                                          headword: w.headword,
                                          reading: w.reading,
                                        });
                                        setKanjiFilter(null);
                                      }}
                                      title={`${w.headword} (${w.reading || w.pos}) · ${w.lookupCount} lookups · ${w.occurrenceCount} seen — click to filter`}
                                      className="text-[11px] font-medium text-[var(--text-secondary)] underline decoration-[var(--border-subtle)] underline-offset-2 hover:text-[var(--m3-primary)] hover:decoration-[var(--m3-primary)] cursor-pointer"
                                    >
                                      {w.headword}
                                    </button>
                                  ))}
                                </span>
                              </>
                            )}
                          </div>
                        </div>

                        <button
                          type="button"
                          onClick={() => void handleCopy(s.uid, s.rawText)}
                          title="Copy sentence"
                          aria-label="Copy sentence"
                          className="shrink-0 rounded p-1.5 text-[var(--text-muted)] hover:bg-[var(--bg-elevated)] hover:text-[var(--text-primary)] cursor-pointer"
                        >
                          {copiedUid === s.uid ? (
                            <Check className="h-3.5 w-3.5 text-[var(--m3-success)]" />
                          ) : (
                            <Copy className="h-3.5 w-3.5" />
                          )}
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>

            {hasMore && (
              <div className="flex items-center justify-between border-t border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-4 py-2.5 text-xs">
                <span className="font-mono tabular-nums text-[var(--text-muted)]">
                  Showing {items.length.toLocaleString()} of{" "}
                  {(response?.totalCount ?? 0).toLocaleString()} sentences
                </span>
                <button
                  type="button"
                  disabled={loadingMore}
                  onClick={() => void handleLoadMore()}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
                >
                  {loadingMore && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                  Load more ({Math.min(PAGE_SIZE, (response?.totalCount ?? 0) - items.length)})
                </button>
              </div>
            )}
          </>
        )}
      </div>
    </section>
  );
}
