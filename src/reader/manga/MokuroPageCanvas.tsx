import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type MouseEvent as ReactMouseEvent,
  type TouchEvent as ReactTouchEvent,
} from "react";
import type {
  DictionaryConfig,
  MangaOcrBlock,
  MangaPageInfo,
} from "../../services/types";
import {
  extractTextAtPoint,
  matchesDictionaryHoverTrigger,
} from "../../dictionary/triggerScan";
import {
  computeMokuroBlockPercentRect,
  computeMokuroFontSizePx,
  type MokuroDisplayMode,
} from "./mangaLayoutEngine";

export interface MokuroLookupTrigger {
  word: string;
  sentence: string;
  blockIndex: number;
  pageIndex: number;
}

export interface MokuroPageCanvasProps {
  page: MangaPageInfo;
  mokuroVisible: boolean;
  mokuroDisplayMode: MokuroDisplayMode;
  mokuroFontScale: number;
  highlightedBlockIndex?: number | null;
  imageClassName?: string;
  containerClassName?: string;
  containerStyle?: CSSProperties;
  eager?: boolean;
  dictionaryConfig?: DictionaryConfig | null;
  onOpenLookup: (payload: MokuroLookupTrigger) => void;
}

export function MokuroPageCanvas({
  page,
  mokuroVisible,
  mokuroDisplayMode,
  mokuroFontScale,
  highlightedBlockIndex = null,
  imageClassName = "",
  containerClassName = "",
  containerStyle,
  eager = false,
  dictionaryConfig = null,
  onOpenLookup,
}: MokuroPageCanvasProps) {
  const wrapperRef = useRef<HTMLDivElement>(null);
  const imgRef = useRef<HTMLImageElement>(null);
  const blockRefs = useRef<Map<number, HTMLDivElement>>(new Map());
  const lastHoverScanRef = useRef<{ key: string; at: number }>({
    key: "",
    at: 0,
  });
  const [renderedWidth, setRenderedWidth] = useState(0);
  const [naturalSize, setNaturalSize] = useState({
    width: page.width,
    height: page.height,
  });
  const [revealedBlockIndex, setRevealedBlockIndex] = useState<number | null>(
    null,
  );
  const [hoveredBlockIndex, setHoveredBlockIndex] = useState<number | null>(
    null,
  );

  useEffect(() => {
    setNaturalSize({ width: page.width, height: page.height });
    setRevealedBlockIndex(null);
    setHoveredBlockIndex(null);
  }, [page.index, page.width, page.height, page.imageUrl]);

  useEffect(() => {
    const el = imgRef.current;
    if (!el) return;
    const updateWidth = () => {
      const rect = el.getBoundingClientRect();
      if (rect.width > 0) {
        setRenderedWidth(rect.width);
      }
    };
    updateWidth();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(updateWidth);
    ro.observe(el);
    return () => ro.disconnect();
  }, [page.imageUrl, page.index]);

  useEffect(() => {
    if (highlightedBlockIndex === null || highlightedBlockIndex === undefined) {
      return;
    }
    const el = blockRefs.current.get(highlightedBlockIndex);
    if (el && typeof el.scrollIntoView === "function") {
      el.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
  }, [highlightedBlockIndex, page.index]);

  const effectiveWidth = naturalSize.width > 0 ? naturalSize.width : page.width;
  const effectiveHeight =
    naturalSize.height > 0 ? naturalSize.height : page.height;

  const canRenderOcr = useMemo(
    () =>
      mokuroVisible &&
      page.blocks.length > 0 &&
      effectiveWidth > 0 &&
      effectiveHeight > 0,
    [mokuroVisible, page.blocks.length, effectiveWidth, effectiveHeight],
  );

  const handleSelectionEnd = (block: MangaOcrBlock) => {
    const selection = window.getSelection();
    const selectedText = selection?.toString().replace(/\s+/g, " ").trim() ?? "";
    if (!selectedText) return;
    onOpenLookup({
      word: selectedText,
      sentence: block.text,
      blockIndex: block.blockIndex,
      pageIndex: page.index,
    });
  };

  const stopBubble = (
    e: ReactMouseEvent<HTMLElement> | ReactTouchEvent<HTMLElement>,
  ) => {
    e.stopPropagation();
  };

  return (
    <div
      ref={wrapperRef}
      data-manga-page-index={page.index}
      className={`relative inline-flex max-h-full max-w-full shrink-0 items-center justify-center select-none ${containerClassName}`}
      style={containerStyle}
    >
      <img
        ref={imgRef}
        src={page.imageUrl}
        alt={`Page ${page.pageNumber}`}
        draggable={false}
        decoding="async"
        loading={eager ? "eager" : "lazy"}
        onLoad={(e) => {
          const img = e.currentTarget;
          if (img.naturalWidth > 0 && img.naturalHeight > 0) {
            setNaturalSize((prev) =>
              prev.width === img.naturalWidth &&
              prev.height === img.naturalHeight
                ? prev
                : { width: img.naturalWidth, height: img.naturalHeight },
            );
          }
          const rect = img.getBoundingClientRect();
          if (rect.width > 0) {
            setRenderedWidth(rect.width);
          }
        }}
        className={`block max-h-full max-w-full object-contain ${imageClassName}`}
      />

      {canRenderOcr && (
        <div
          className="pointer-events-none absolute inset-0 overflow-hidden"
          aria-label={`Mokuro OCR layer for page ${page.pageNumber}`}
        >
          {page.blocks.map((block) => {
            const rect = computeMokuroBlockPercentRect(
              block,
              effectiveWidth,
              effectiveHeight,
            );
            const fontSizePx = computeMokuroFontSizePx(
              block,
              renderedWidth,
              effectiveWidth,
              mokuroFontScale,
            );
            const isHighlighted = highlightedBlockIndex === block.blockIndex;
            const isRevealed =
              revealedBlockIndex === block.blockIndex ||
              hoveredBlockIndex === block.blockIndex ||
              isHighlighted;
            const showOpaqueBubble =
              mokuroDisplayMode === "always" || isRevealed;

            return (
              <div
                key={block.blockIndex}
                ref={(node) => {
                  if (node) {
                    blockRefs.current.set(block.blockIndex, node);
                  } else {
                    blockRefs.current.delete(block.blockIndex);
                  }
                }}
                role="textbox"
                aria-readonly="true"
                aria-label={block.text}
                tabIndex={0}
                data-mokuro-block={block.blockIndex}
                data-display-mode={mokuroDisplayMode}
                data-highlighted={isHighlighted ? "true" : "false"}
                onMouseEnter={() => setHoveredBlockIndex(block.blockIndex)}
                onMouseMove={(e) => {
                  const enabled = dictionaryConfig ? dictionaryConfig.enabled : true;
                  if (!enabled) return;
                  const triggerMode = dictionaryConfig?.triggerMode ?? "shift_hover";
                  if (!matchesDictionaryHoverTrigger(triggerMode, e)) return;
                  const now = Date.now();
                  if (now - lastHoverScanRef.current.at < 120) return;
                  const scanLength = dictionaryConfig?.scanLength ?? 16;
                  const scanned = extractTextAtPoint(
                    e.clientX,
                    e.clientY,
                    scanLength,
                    e.currentTarget,
                  );
                  const word =
                    scanned?.text || block.text.trim().slice(0, scanLength);
                  if (!word) return;
                  const key = `${page.index}:${block.blockIndex}:${word}`;
                  if (lastHoverScanRef.current.key === key) return;
                  lastHoverScanRef.current = { key, at: now };
                  onOpenLookup({
                    word,
                    sentence: block.text,
                    blockIndex: block.blockIndex,
                    pageIndex: page.index,
                  });
                }}
                onMouseLeave={() =>
                  setHoveredBlockIndex((prev) =>
                    prev === block.blockIndex ? null : prev,
                  )
                }
                onFocus={() => setRevealedBlockIndex(block.blockIndex)}
                onBlur={() =>
                  setRevealedBlockIndex((prev) =>
                    prev === block.blockIndex ? null : prev,
                  )
                }
                onPointerDown={(e) => e.stopPropagation()}
                onMouseDown={stopBubble}
                onClick={(e) => {
                  stopBubble(e);
                  if (
                    mokuroDisplayMode !== "always" &&
                    !(window.getSelection()?.toString().trim())
                  ) {
                    setRevealedBlockIndex((prev) =>
                      prev === block.blockIndex ? null : block.blockIndex,
                    );
                  }
                }}
                onDoubleClick={(e) => {
                  stopBubble(e);
                  if (block.text.trim()) {
                    onOpenLookup({
                      word: block.text.trim(),
                      sentence: block.text.trim(),
                      blockIndex: block.blockIndex,
                      pageIndex: page.index,
                    });
                  }
                }}
                onMouseUp={(e) => {
                  stopBubble(e);
                  handleSelectionEnd(block);
                }}
                onTouchEnd={(e) => {
                  stopBubble(e);
                  handleSelectionEnd(block);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    e.stopPropagation();
                    if (block.text.trim()) {
                      onOpenLookup({
                        word: block.text.trim(),
                        sentence: block.text.trim(),
                        blockIndex: block.blockIndex,
                        pageIndex: page.index,
                      });
                    }
                  }
                }}
                className={`mokuro-textbox pointer-events-auto absolute cursor-text overflow-hidden rounded-sm select-text transition-colors duration-100 focus:outline-none ${
                  showOpaqueBubble
                    ? "bg-white/95 text-slate-950 shadow-sm"
                    : mokuroDisplayMode === "outline"
                      ? "border border-dashed border-[var(--m3-primary)]/70 bg-transparent text-transparent"
                      : "bg-transparent text-transparent hover:bg-white/95 hover:text-slate-950"
                } ${
                  isHighlighted
                    ? "z-20 ring-2 ring-[var(--m3-primary)] ring-offset-1"
                    : isRevealed
                      ? "z-10 ring-1 ring-[var(--m3-primary)]/60"
                      : "z-0"
                }`}
                style={{
                  left: `${rect.leftPct}%`,
                  top: `${rect.topPct}%`,
                  width: `${rect.widthPct}%`,
                  height: `${rect.heightPct}%`,
                  fontSize: `${fontSizePx}px`,
                  lineHeight: 1.15,
                  writingMode: block.vertical ? "vertical-rl" : "horizontal-tb",
                  textOrientation: block.vertical ? "mixed" : undefined,
                  padding: "2px",
                  boxSizing: "border-box",
                }}
              >
                {block.lines.length > 0
                  ? block.lines.map((line, lineIdx) => (
                      <span key={lineIdx} className="block whitespace-pre-wrap">
                        {line}
                      </span>
                    ))
                  : block.text}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
