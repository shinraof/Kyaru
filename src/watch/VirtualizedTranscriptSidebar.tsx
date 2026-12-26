import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
  type ReactNode,
} from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDownToLine, Repeat, Search, Sparkles, X } from "lucide-react";
import type {
  SubtitleAnnotationKind,
  SubtitleCue,
  SubtitleTokenAnnotation,
} from "../services/types";

export interface VirtualizedTranscriptSidebarProps {
  cues: SubtitleCue[];
  annotationsByCue: Map<number, SubtitleTokenAnnotation[]>;
  activeCueIndex: number | null;
  searchQuery: string;
  onSearchChange: (q: string) => void;
  selectedRange: { startIdx: number; endIdx: number } | null;
  onCueClick: (cue: SubtitleCue, event: MouseEvent<HTMLDivElement>) => void;
  onTokenClick: (cue: SubtitleCue, token: SubtitleTokenAnnotation) => void;
  onLoopRange: () => void;
  onMineRange: () => void;
  onUpdateLastCardRange: () => void;
  onClearRange: () => void;
  formatTime: (seconds: number) => string;
  lookupSlot?: ReactNode;
  open: boolean;
  onClose: () => void;
}

function annotationStyle(kind: SubtitleAnnotationKind): string {
  switch (kind) {
    case "lapsed_anki":
      return "border-b-2 border-solid border-rose-500/85 text-rose-200 hover:bg-rose-500/15";
    case "lookup_leech":
      return "border-b-2 border-dashed border-amber-400/90 text-amber-200 hover:bg-amber-400/15";
    case "i1_target":
      return "border-b-2 border-dotted border-sky-400/90 text-sky-200 hover:bg-sky-400/15";
  }
}

function annotationTooltip(tok: SubtitleTokenAnnotation): string {
  const head = tok.reading && tok.reading !== tok.headword
    ? `${tok.headword} (${tok.reading})`
    : tok.headword;
  switch (tok.kind) {
    case "lapsed_anki":
      return `${head} — Anki lapsed (${tok.lapses} lapse${tok.lapses === 1 ? "" : "s"}, ${tok.intervalDays}d interval)`;
    case "lookup_leech":
      return `${head} — Lookup leech (${tok.lookupCount} lookups, not in Anki)`;
    case "i1_target":
      return `${head} — i+1 target (${tok.lookupCount} lookup${tok.lookupCount === 1 ? "" : "s"})`;
  }
}

function renderAnnotatedCueText(
  cue: SubtitleCue,
  tokens: SubtitleTokenAnnotation[] | undefined,
  onTokenClick: (cue: SubtitleCue, token: SubtitleTokenAnnotation) => void,
): ReactNode {
  if (!tokens || tokens.length === 0) {
    return cue.text;
  }

  const text = cue.text;
  const sorted = [...tokens]
    .filter(
      (t) =>
        t.startUtf16 >= 0 &&
        t.endUtf16 > t.startUtf16 &&
        t.endUtf16 <= text.length,
    )
    .sort((a, b) => a.startUtf16 - b.startUtf16);

  if (sorted.length === 0) return text;

  const nodes: ReactNode[] = [];
  let cursor = 0;

  for (const tok of sorted) {
    if (tok.startUtf16 < cursor) continue;
    if (tok.startUtf16 > cursor) {
      nodes.push(text.slice(cursor, tok.startUtf16));
    }
    const slice = text.slice(tok.startUtf16, tok.endUtf16);
    const tip = annotationTooltip(tok);
    nodes.push(
      <button
        key={`${cue.index}-${tok.startUtf16}-${tok.endUtf16}-${tok.kind}`}
        type="button"
        data-annotation-kind={tok.kind}
        title={tip}
        aria-label={tip}
        onClick={(e) => {
          e.stopPropagation();
          onTokenClick(cue, tok);
        }}
        className={`inline cursor-pointer rounded-sm px-0.5 text-left transition-colors focus:outline-none focus-visible:ring-1 focus-visible:ring-[var(--m3-primary)] ${annotationStyle(tok.kind)}`}
      >
        {slice}
      </button>,
    );
    cursor = tok.endUtf16;
  }

  if (cursor < text.length) {
    nodes.push(text.slice(cursor));
  }

  return nodes;
}

export function VirtualizedTranscriptSidebar({
  cues,
  annotationsByCue,
  activeCueIndex,
  searchQuery,
  onSearchChange,
  selectedRange,
  onCueClick,
  onTokenClick,
  onLoopRange,
  onMineRange,
  onUpdateLastCardRange,
  onClearRange,
  formatTime,
  lookupSlot,
  open,
  onClose,
}: VirtualizedTranscriptSidebarProps) {
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [autoFollow, setAutoFollow] = useState(true);
  const programmaticScrollRef = useRef(false);

  const filteredCues = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return cues;
    return cues.filter((c) => c.text.toLowerCase().includes(q));
  }, [cues, searchQuery]);

  const activeListIndex = useMemo(() => {
    if (activeCueIndex == null) return -1;
    return filteredCues.findIndex((c) => c.index === activeCueIndex);
  }, [filteredCues, activeCueIndex]);

  const virtualizer = useVirtualizer({
    enabled: open,
    count: filteredCues.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 56,
    overscan: 8,
    measureElement:
      typeof ResizeObserver !== "undefined"
        ? (el) => el.getBoundingClientRect().height
        : undefined,
  });

  // Smooth auto-follow active cue when not manually scrolled away
  useEffect(() => {
    if (!open || !autoFollow || activeListIndex < 0) return;
    programmaticScrollRef.current = true;
    try {
      virtualizer.scrollToIndex(activeListIndex, { align: "center" });
    } catch {
      // jsdom or unmounted scroll element
    }
    const id = window.setTimeout(() => {
      programmaticScrollRef.current = false;
    }, 180);
    return () => window.clearTimeout(id);
  }, [activeListIndex, autoFollow, open, virtualizer]);

  const handleScroll = useCallback(() => {
    if (programmaticScrollRef.current) return;
    if (autoFollow) setAutoFollow(false);
  }, [autoFollow]);

  const handleJumpToCurrent = useCallback(() => {
    setAutoFollow(true);
    if (activeListIndex >= 0) {
      programmaticScrollRef.current = true;
      try {
        virtualizer.scrollToIndex(activeListIndex, { align: "center" });
      } catch {
        // ignore
      }
      window.setTimeout(() => {
        programmaticScrollRef.current = false;
      }, 180);
    }
  }, [activeListIndex, virtualizer]);

  if (!open) return null;

  const virtualItems = virtualizer.getVirtualItems();
  const hasSelection = selectedRange != null;
  const selLo = selectedRange
    ? Math.min(selectedRange.startIdx, selectedRange.endIdx)
    : 0;
  const selHi = selectedRange
    ? Math.max(selectedRange.startIdx, selectedRange.endIdx)
    : 0;

  return (
    <aside
      aria-label="Transcript sidebar"
      className="flex h-full w-80 shrink-0 flex-col border-l border-[var(--m3-outline-variant)]/60 bg-[var(--m3-surface)] lg:w-96"
    >
      {/* Header */}
      <div className="flex items-center justify-between border-b border-[var(--m3-outline-variant)]/50 px-3 py-2.5">
        <div className="flex items-center gap-2">
          <h2 className="text-xs font-semibold uppercase tracking-wider text-[var(--m3-on-surface-variant)]">
            Transcript
          </h2>
          <span className="text-[11px] tabular-nums text-[var(--m3-on-surface-variant)]/70">
            {filteredCues.length}
          </span>
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label="Close transcript sidebar"
          className="rounded-lg p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-container-high)]"
        >
          <X className="h-4 w-4" />
        </button>
      </div>

      {/* Search */}
      <div className="border-b border-[var(--m3-outline-variant)]/40 px-3 py-2">
        <div className="relative">
          <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--m3-on-surface-variant)]" />
          <input
            type="search"
            value={searchQuery}
            onChange={(e) => onSearchChange(e.target.value)}
            placeholder="Search lines…"
            aria-label="Search transcript lines"
            className="w-full rounded-lg border border-[var(--m3-outline-variant)]/60 bg-[var(--m3-surface-container-low)] py-1.5 pl-8 pr-2.5 text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)]/60 focus:border-[var(--m3-primary)] focus:outline-none"
          />
        </div>
      </div>

      {/* Multi-cue Selection Action Bar */}
      {hasSelection && (
        <div
          role="region"
          aria-label="Selected cue range actions"
          className="flex flex-wrap items-center gap-1.5 border-b border-[var(--m3-primary)]/30 bg-[var(--m3-primary)]/10 px-3 py-2 text-[11px]"
        >
          <span className="mr-auto font-medium text-[var(--m3-on-surface)]">
            {selHi - selLo + 1} line{selHi === selLo ? "" : "s"}
          </span>
          <button
            type="button"
            onClick={onLoopRange}
            className="inline-flex items-center gap-1 rounded-md bg-[var(--m3-surface-container-high)] px-2 py-1 font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-primary)]/20"
          >
            <Repeat className="h-3 w-3" />
            Loop Range
          </button>
          <button
            type="button"
            onClick={onMineRange}
            className="inline-flex items-center gap-1 rounded-md bg-[var(--m3-primary)] px-2 py-1 font-medium text-[var(--m3-on-primary)] hover:opacity-90"
          >
            <Sparkles className="h-3 w-3" />
            Mine Range
          </button>
          <button
            type="button"
            onClick={onUpdateLastCardRange}
            className="inline-flex items-center gap-1 rounded-md border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2 py-1 font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-container-high)]"
          >
            Update Last Card
          </button>
          <button
            type="button"
            onClick={onClearRange}
            aria-label="Clear selected range"
            className="rounded-md p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-container-high)]"
          >
            <X className="h-3 w-3" />
          </button>
        </div>
      )}

      {/* Virtualized Cue List */}
      <div className="relative flex-1 overflow-hidden">
        <div
          ref={scrollRef}
          onScroll={handleScroll}
          onWheel={() => {
            if (autoFollow) setAutoFollow(false);
          }}
          className="h-full overflow-y-auto px-2 py-2"
        >
          {filteredCues.length === 0 ? (
            <div className="px-2 py-8 text-center text-xs text-[var(--m3-on-surface-variant)]">
              No subtitle cues found.
            </div>
          ) : (
            <div
              style={{
                height: `${virtualizer.getTotalSize()}px`,
                width: "100%",
                position: "relative",
              }}
            >
              {virtualItems.map((vItem) => {
                const cue = filteredCues[vItem.index];
                if (!cue) return null;
                const isActive = cue.index === activeCueIndex;
                const inRange =
                  hasSelection && cue.index >= selLo && cue.index <= selHi;
                const tokens = annotationsByCue.get(cue.index);

                return (
                  <div
                    key={cue.index}
                    data-index={vItem.index}
                    ref={virtualizer.measureElement}
                    style={{
                      position: "absolute",
                      top: 0,
                      left: 0,
                      width: "100%",
                      transform: `translateY(${vItem.start}px)`,
                    }}
                    className="pb-1"
                  >
                    <div
                      role="button"
                      tabIndex={0}
                      data-cue-index={cue.index}
                      onClick={(e) => onCueClick(cue, e)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter" || e.key === " ") {
                          e.preventDefault();
                          onCueClick(
                            cue,
                            e as unknown as MouseEvent<HTMLDivElement>,
                          );
                        }
                      }}
                      className={`group flex cursor-pointer gap-2.5 rounded-lg px-2.5 py-2 text-left transition-colors ${
                        isActive
                          ? "bg-[var(--m3-primary)]/15 text-[var(--m3-on-surface)] ring-1 ring-[var(--m3-primary)]/40"
                          : inRange
                            ? "bg-[var(--m3-secondary-container)]/50 text-[var(--m3-on-surface)]"
                            : "text-[var(--m3-on-surface)]/90 hover:bg-[var(--m3-surface-container-high)]/70"
                      }`}
                    >
                      <span className="shrink-0 pt-0.5 font-mono text-[10px] tabular-nums text-[var(--m3-on-surface-variant)]">
                        {formatTime(cue.startSeconds)}
                      </span>
                      <span className="flex-1 whitespace-pre-wrap text-[13px] leading-relaxed">
                        {renderAnnotatedCueText(cue, tokens, onTokenClick)}
                      </span>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        {/* Jump to current pill when user manually scrolled away */}
        {!autoFollow && activeListIndex >= 0 && (
          <button
            type="button"
            onClick={handleJumpToCurrent}
            className="absolute bottom-3 left-1/2 inline-flex -translate-x-1/2 items-center gap-1.5 rounded-full border border-[var(--m3-primary)]/50 bg-[var(--m3-surface)]/95 px-3 py-1.5 text-[11px] font-medium text-[var(--m3-primary)] shadow-lg backdrop-blur hover:bg-[var(--m3-primary)]/10"
          >
            <ArrowDownToLine className="h-3.5 w-3.5" />
            Jump to current
          </button>
        )}
      </div>

      {/* Embedded Hachidori Lookup Card slot */}
      {lookupSlot}
    </aside>
  );
}
