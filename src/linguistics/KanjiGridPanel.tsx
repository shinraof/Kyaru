import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowUpRight, Loader2, X } from "lucide-react";
import type {
  AppServices,
  KanjiDetailResponse,
  KanjiGridCell,
  KanjiSortPreset,
} from "../services/types";

interface KanjiGridPanelProps {
  services: AppServices;
  workUid?: string | null;
  cells: KanjiGridCell[];
  sortPreset: KanjiSortPreset;
  onSortChange: (sort: KanjiSortPreset) => void;
  onInspectKanjiSentences?: (character: string) => void;
  onInspectWordSentences?: (headword: string, reading?: string) => void;
}

export const KANJI_TILE_GAP_PX = 6;
export const KANJI_MIN_TILE_PX = 48;
export const KANJI_MAX_TILE_PX = 64;
export const KANJI_DEFAULT_COLS = 10;
export const KANJI_DEFAULT_TILE_PX = 50;
export const KANJI_JLPT_HEADER_HEIGHT_PX = 24;
const KANJI_JLPT_HEADER_TOP_PADDING_PX = 10;

const SCROLL_VIEWPORT_HEIGHT_PX = 340;
const MAX_GLOBAL_RANK = 0xffff;

const JLPT_LEVELS: ReadonlyArray<{ key: number | null; label: string }> = [
  { key: 5, label: "N5" },
  { key: 4, label: "N4" },
  { key: 3, label: "N3" },
  { key: 2, label: "N2" },
  { key: 1, label: "N1" },
  { key: null, label: "Non-JLPT" },
];

type KanjiVirtualRow =
  | {
      kind: "header";
      key: string;
      label: string;
      knownCount: number;
      totalCount: number;
      isFirst: boolean;
    }
  | {
      kind: "tiles";
      key: string;
      cells: KanjiGridCell[];
    };

function compareChar(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

export function sortKanjiCells(
  cells: KanjiGridCell[],
  sortPreset: KanjiSortPreset,
): KanjiGridCell[] {
  const copy = [...cells];
  switch (sortPreset) {
    case "global_frequency":
      copy.sort(
        (a, b) =>
          (a.globalRank ?? MAX_GLOBAL_RANK) - (b.globalRank ?? MAX_GLOBAL_RANK) ||
          b.frequency - a.frequency ||
          compareChar(a.character, b.character),
      );
      break;
    case "codepoint":
      copy.sort((a, b) => compareChar(a.character, b.character));
      break;
    case "jlpt":
      copy.sort((a, b) => {
        const ra = a.jlptLevel != null ? 6 - a.jlptLevel : 99;
        const rb = b.jlptLevel != null ? 6 - b.jlptLevel : 99;
        return (
          ra - rb ||
          (a.globalRank ?? MAX_GLOBAL_RANK) - (b.globalRank ?? MAX_GLOBAL_RANK) ||
          b.frequency - a.frequency ||
          compareChar(a.character, b.character)
        );
      });
      break;
    case "joyo":
      copy.sort(
        (a, b) =>
          (a.joyoGrade ?? 99) - (b.joyoGrade ?? 99) ||
          b.frequency - a.frequency ||
          compareChar(a.character, b.character),
      );
      break;
    case "anki_maturity": {
      const rank = (m: KanjiGridCell["ankiMaturity"]) =>
        m === "mature" ? 0 : m === "learning" ? 1 : 2;
      copy.sort(
        (a, b) =>
          rank(a.ankiMaturity) - rank(b.ankiMaturity) ||
          b.frequency - a.frequency ||
          compareChar(a.character, b.character),
      );
      break;
    }
    default:
      copy.sort(
        (a, b) => b.frequency - a.frequency || compareChar(a.character, b.character),
      );
      break;
  }
  return copy;
}

export interface KanjiGridLayout {
  columns: number;
  tileSize: number;
  gap: number;
  rowStride: number;
}

export function computeKanjiGridLayout(containerWidth: number): KanjiGridLayout {
  if (!Number.isFinite(containerWidth) || containerWidth <= 0) {
    return {
      columns: KANJI_DEFAULT_COLS,
      tileSize: KANJI_DEFAULT_TILE_PX,
      gap: KANJI_TILE_GAP_PX,
      rowStride: KANJI_DEFAULT_TILE_PX + KANJI_TILE_GAP_PX,
    };
  }

  const columns = Math.max(
    1,
    Math.floor((containerWidth + KANJI_TILE_GAP_PX) / (KANJI_MIN_TILE_PX + KANJI_TILE_GAP_PX)),
  );
  const rawTileSize = (containerWidth - (columns - 1) * KANJI_TILE_GAP_PX) / columns;
  const tileSize = Math.max(
    KANJI_MIN_TILE_PX,
    Math.min(KANJI_MAX_TILE_PX, Math.round(rawTileSize)),
  );

  return {
    columns,
    tileSize,
    gap: KANJI_TILE_GAP_PX,
    rowStride: tileSize + KANJI_TILE_GAP_PX,
  };
}

export function KanjiGridPanel({
  services,
  workUid,
  cells,
  sortPreset,
  onSortChange,
  onInspectKanjiSentences,
  onInspectWordSentences,
}: KanjiGridPanelProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const requestSeqRef = useRef(0);
  const [containerWidth, setContainerWidth] = useState(0);
  const [selectedChar, setSelectedChar] = useState<string | null>(null);
  const [detail, setDetail] = useState<KanjiDetailResponse | null>(null);
  const [loadingDetail, setLoadingDetail] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);

  const hasCells = cells.length > 0;

  useLayoutEffect(() => {
    const el = contentRef.current;
    if (!el) return;

    const updateWidth = (nextWidth: number) => {
      const rounded = Math.floor(nextWidth);
      if (rounded > 0) {
        setContainerWidth((prev) => (prev === rounded ? prev : rounded));
      }
    };

    updateWidth(el.clientWidth || el.getBoundingClientRect().width);

    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) {
        const w = entry.contentRect.width || el.clientWidth || el.getBoundingClientRect().width;
        updateWidth(w);
      }
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [hasCells]);

  useLayoutEffect(() => {
    if (scrollRef.current) {
      scrollRef.current.scrollTop = 0;
    }
  }, [sortPreset]);

  const layout = useMemo(() => computeKanjiGridLayout(containerWidth), [containerWidth]);

  const sortedCells = useMemo(
    () => sortKanjiCells(cells, sortPreset),
    [cells, sortPreset],
  );

  const virtualRows = useMemo<KanjiVirtualRow[]>(() => {
    if (sortedCells.length === 0) return [];
    if (sortPreset === "jlpt") {
      const buckets = new Map<number | null, KanjiGridCell[]>();
      for (const cell of sortedCells) {
        const lvl = cell.jlptLevel ?? null;
        const list = buckets.get(lvl);
        if (list) list.push(cell);
        else buckets.set(lvl, [cell]);
      }

      const flattened: KanjiVirtualRow[] = [];
      let firstGroup = true;
      for (const lvl of JLPT_LEVELS) {
        const items = buckets.get(lvl.key);
        if (!items || items.length === 0) continue;
        let knownCount = 0;
        for (const c of items) {
          if (c.ankiMaturity === "mature") knownCount++;
        }
        flattened.push({
          kind: "header",
          key: `hdr-${lvl.label}`,
          label: lvl.label,
          knownCount,
          totalCount: items.length,
          isFirst: firstGroup,
        });
        firstGroup = false;
        for (let i = 0; i < items.length; i += layout.columns) {
          flattened.push({
            kind: "tiles",
            key: `grp-${lvl.label}-${i}`,
            cells: items.slice(i, i + layout.columns),
          });
        }
      }
      return flattened;
    }

    const chunked: KanjiVirtualRow[] = [];
    for (let i = 0; i < sortedCells.length; i += layout.columns) {
      chunked.push({
        kind: "tiles",
        key: `row-${i}`,
        cells: sortedCells.slice(i, i + layout.columns),
      });
    }
    return chunked;
  }, [sortedCells, sortPreset, layout.columns]);

  const getItemKey = useCallback(
    (index: number) =>
      `${sortPreset}-${layout.columns}-${layout.tileSize}-${virtualRows[index]?.key ?? index}`,
    [sortPreset, layout.columns, layout.tileSize, virtualRows],
  );

  const estimateRowSize = useCallback(
    (index: number) => {
      const row = virtualRows[index];
      if (row?.kind === "header") {
        return row.isFirst
          ? KANJI_JLPT_HEADER_HEIGHT_PX
          : KANJI_JLPT_HEADER_HEIGHT_PX + KANJI_JLPT_HEADER_TOP_PADDING_PX;
      }
      return layout.tileSize;
    },
    [virtualRows, layout.tileSize],
  );

  const rowVirtualizer = useVirtualizer({
    enabled: hasCells,
    count: virtualRows.length,
    getScrollElement: () => scrollRef.current,
    getItemKey,
    estimateSize: estimateRowSize,
    gap: layout.gap,
    initialRect: { width: 0, height: SCROLL_VIEWPORT_HEIGHT_PX },
    overscan: 4,
  });

  useEffect(() => {
    if (!selectedChar) return;
    const reqId = ++requestSeqRef.current;
    setLoadingDetail(true);
    setDetailError(null);
    void services
      .getKanjiDetail(selectedChar, workUid)
      .then((res) => {
        if (requestSeqRef.current === reqId) {
          setDetail(res);
        }
      })
      .catch((err) => {
        if (requestSeqRef.current === reqId) {
          setDetailError(err instanceof Error ? err.message : String(err));
        }
      })
      .finally(() => {
        if (requestSeqRef.current === reqId) {
          setLoadingDetail(false);
        }
      });
  }, [services, selectedChar, workUid]);

  const handleInspect = (ch: string) => {
    setSelectedChar(ch);
  };

  const renderTile = (cell: KanjiGridCell, tileHeight: number) => {
    const alpha = (0.12 + cell.zipfIntensity * 0.58).toFixed(2);
    const isSelected = selectedChar === cell.character;
    const dotColor =
      cell.ankiMaturity === "mature"
        ? "bg-emerald-400"
        : cell.ankiMaturity === "learning"
          ? "bg-amber-400"
          : "bg-transparent";
    const jlptText = cell.jlptLevel ? `N${cell.jlptLevel}` : "Non-JLPT";
    const rankText = cell.globalRank ? `Global #${cell.globalRank.toLocaleString()} · ` : "";
    return (
      <button
        key={cell.character}
        type="button"
        onClick={() => void handleInspect(cell.character)}
        title={`${cell.character} · ${rankText}${jlptText} · Seen ${cell.frequency.toLocaleString()}`}
        style={{
          backgroundColor: `color-mix(in srgb, var(--accent) ${Math.round(
            Number(alpha) * 100,
          )}%, transparent)`,
          height: `${tileHeight}px`,
        }}
        className={`relative flex h-full w-full min-h-0 min-w-0 flex-col items-center justify-center rounded-lg border text-base font-medium transition-transform hover:z-10 hover:scale-105 cursor-pointer ${
          isSelected
            ? "border-[var(--accent)] ring-1 ring-[var(--accent)]"
            : "border-[var(--border-subtle)]"
        }`}
      >
        <span className="text-[var(--text-primary)]">{cell.character}</span>
        <span className={`absolute top-1 right-1 h-1.5 w-1.5 rounded-full ${dotColor}`} />
      </button>
    );
  };

  return (
    <section className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-[var(--text-primary)]">
            Kanji Grid ({cells.length.toLocaleString()} unique)
          </h2>
          <p className="text-xs text-[var(--text-muted)]">
            Click any kanji to inspect matching vocabulary and source sentences
          </p>
        </div>

        <div className="m3-connected-group text-xs" role="group" aria-label="Sort kanji">
          {(
            [
              ["global_frequency", "Global Frequency"],
              ["jlpt", "JLPT Level"],
              ["frequency", "Corpus Seen"],
            ] as Array<[KanjiSortPreset, string]>
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              data-active={sortPreset === id}
              onClick={() => onSortChange(id)}
              className="m3-connected-btn px-3 py-1.5 font-medium cursor-pointer"
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {cells.length === 0 ? (
        <div className="rounded-xl border border-dashed border-[var(--border-subtle)] py-10 text-center text-xs text-[var(--text-muted)]">
          No kanji occurrences tokenized yet. Ingest reading events or run NLP backfill.
        </div>
      ) : (
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
          <div
            ref={scrollRef}
            className="h-[340px] overflow-y-auto rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-3 lg:col-span-2"
          >
            <div ref={contentRef} className="w-full">
              <div
                data-testid="kanji-virtual-grid"
                style={{
                  height: `${rowVirtualizer.getTotalSize()}px`,
                  width: "100%",
                  position: "relative",
                }}
              >
                {rowVirtualizer.getVirtualItems().map((vRow) => {
                  const row = virtualRows[vRow.index];
                  if (!row) return null;
                  if (row.kind === "header") {
                    return (
                      <div
                        key={vRow.key}
                        data-testid="kanji-virtual-header"
                        data-row-index={vRow.index}
                        style={{
                          position: "absolute",
                          top: 0,
                          left: 0,
                          width: "100%",
                          height: `${vRow.size}px`,
                          transform: `translateY(${vRow.start}px)`,
                        }}
                        className="flex items-end justify-between gap-2 pb-0.5 text-xs"
                      >
                        <span className="font-semibold text-[var(--text-primary)]">
                          {row.label}
                        </span>
                        <span className="tabular-nums text-[var(--text-muted)]">
                          {row.knownCount} / {row.totalCount} known
                        </span>
                      </div>
                    );
                  }
                  return (
                    <div
                      key={vRow.key}
                      data-testid="kanji-virtual-row"
                      data-row-index={vRow.index}
                      style={{
                        position: "absolute",
                        top: 0,
                        left: 0,
                        width: "100%",
                        height: `${vRow.size}px`,
                        transform: `translateY(${vRow.start}px)`,
                        gridTemplateColumns: `repeat(${layout.columns}, minmax(0, 1fr))`,
                        gridTemplateRows: "minmax(0, 1fr)",
                        columnGap: `${layout.gap}px`,
                      }}
                      className="grid"
                    >
                      {row.cells.map((cell) => renderTile(cell, vRow.size))}
                    </div>
                  );
                })}
              </div>
            </div>
          </div>

          <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-4">
            {!selectedChar ? (
              <div className="flex h-full items-center justify-center text-center text-xs text-[var(--text-muted)]">
                Select a kanji from the grid to inspect matching vocabulary and source sentences.
              </div>
            ) : loadingDetail ? (
              <div className="flex h-full items-center justify-center">
                <Loader2 className="h-5 w-5 animate-spin text-[var(--accent)]" />
              </div>
            ) : detailError ? (
              <div className="flex h-full items-center justify-center text-center text-xs text-rose-400">
                {detailError}
              </div>
            ) : detail ? (
              <div className="flex h-[308px] flex-col">
                <div className="flex items-center justify-between border-b border-[var(--border-subtle)] pb-2">
                  <div className="flex flex-wrap items-baseline gap-2">
                    <span className="text-2xl font-bold text-[var(--text-primary)]">
                      {detail.character}
                    </span>
                    <span className="text-xs text-[var(--text-muted)]">
                      {detail.totalFrequency.toLocaleString()} occurrences
                    </span>
                    <span className="rounded bg-[var(--accent-soft)] px-1.5 py-0.5 text-xs font-medium text-[var(--accent)]">
                      {detail.jlptLevel !== null ? `N${detail.jlptLevel}` : "Non-JLPT"}
                    </span>
                    {detail.globalRank != null && (
                      <span className="rounded bg-[var(--surface-2)] px-1.5 py-0.5 text-xs tabular-nums text-[var(--text-secondary)]">
                        Global #{detail.globalRank.toLocaleString()}
                      </span>
                    )}
                  </div>
                  <button
                    type="button"
                    onClick={() => {
                      setSelectedChar(null);
                      setDetail(null);
                    }}
                    className="rounded p-1 text-[var(--text-muted)] hover:bg-[var(--surface-hover)]"
                  >
                    <X className="h-3.5 w-3.5" />
                  </button>
                </div>

                <div className="mt-2 min-h-0 flex-1 space-y-3 overflow-y-auto pr-1 text-xs">
                  <div>
                    <div className="mb-1 flex items-center justify-between">
                      <span className="font-medium text-[var(--text-secondary)]">Top Words</span>
                      {onInspectWordSentences && (
                        <span className="text-[10px] text-[var(--text-muted)]">
                          Click word for sentences
                        </span>
                      )}
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {detail.words.slice(0, 12).map((w) =>
                        onInspectWordSentences ? (
                          <button
                            key={`${w.headword}:${w.reading}`}
                            type="button"
                            onClick={() => onInspectWordSentences(w.headword, w.reading)}
                            className={`inline-flex items-center gap-1 rounded-md border px-2 py-0.5 transition-colors cursor-pointer ${
                              w.inAnki
                                ? "border-emerald-500/40 bg-emerald-500/10 text-emerald-300 hover:bg-emerald-500/20"
                                : "border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-primary)] hover:border-[var(--accent)]"
                            }`}
                          >
                            <span>
                              {w.headword} ({w.occurrenceCount})
                            </span>
                          </button>
                        ) : (
                          <span
                            key={`${w.headword}:${w.reading}`}
                            className={`rounded-md border px-2 py-0.5 ${
                              w.inAnki
                                ? "border-emerald-500/40 bg-emerald-500/10 text-emerald-300"
                                : "border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-primary)]"
                            }`}
                          >
                            {w.headword} ({w.occurrenceCount})
                          </span>
                        ),
                      )}
                    </div>
                  </div>

                  <div>
                    <div className="mb-1 flex items-center justify-between gap-2">
                      <span className="font-medium text-[var(--text-secondary)]">
                        Source Sentences
                      </span>
                      {onInspectKanjiSentences && (
                        <button
                          type="button"
                          onClick={() => onInspectKanjiSentences(detail.character)}
                          className="inline-flex items-center gap-0.5 text-[11px] font-medium text-[var(--accent)] hover:underline cursor-pointer"
                        >
                          View all
                          <ArrowUpRight className="h-3 w-3" />
                        </button>
                      )}
                    </div>
                    <div className="space-y-1.5">
                      {detail.samples.slice(0, 8).map((s, idx) => (
                        <div
                          key={`${s.workUid}-${idx}`}
                          onClick={() => onInspectKanjiSentences?.(detail.character)}
                          className={`rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2 ${
                            onInspectKanjiSentences
                              ? "cursor-pointer transition-colors hover:border-[var(--accent)]/60 hover:bg-[var(--surface-hover)]"
                              : ""
                          }`}
                        >
                          <div className="text-[11px] text-[var(--text-muted)]">
                            {s.workTitle} · {s.logicalDate}
                          </div>
                          <div className="mt-0.5 text-[var(--text-primary)]">{s.sentence}</div>
                        </div>
                      ))}
                    </div>
                  </div>
                </div>
              </div>
            ) : null}
          </div>
        </div>
      )}
    </section>
  );
}
