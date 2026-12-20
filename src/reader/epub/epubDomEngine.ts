import type {
  HoshiHighlight,
  MediaCategory,
  ReadingEventInput,
} from "../../services/types";

export interface TextNodeSpan {
  node: Text;
  startChar: number;
  endChar: number;
  countableIndices: number[];
  countableLengths: number[];
}

export interface SelectionContextResult {
  chapterStartOffset: number;
  charLength: number;
  text: string;
  textFurigana: string | null;
  sentenceContext: string;
  sentenceStartOffset: number;
}

export interface EpubSentenceSlice {
  text: string;
  chapterStartOffset: number;
  charLength: number;
  complete: boolean;
}

const EXCLUDED_CONTAINER_TAGS = new Set([
  "RT",
  "RP",
  "SCRIPT",
  "STYLE",
  "NOSCRIPT",
  "TEMPLATE",
  "SVG",
]);

const BLOCK_BOUNDARY_TAGS = new Set([
  "P",
  "DIV",
  "LI",
  "H1",
  "H2",
  "H3",
  "H4",
  "H5",
  "H6",
  "BLOCKQUOTE",
  "SECTION",
  "ARTICLE",
  "TD",
  "TH",
]);

/**
 * Matches Kyaru Rust `epub::is_hoshi_countable_char` and ttu/Hoshi countable Japanese characters.
 * Excludes whitespace (including ideographic space U+3000), control characters, and ASCII punctuation.
 */
export function isHoshiCountableChar(ch: string): boolean {
  if (!ch) return false;
  if (ch === "\u3000" || ch === "\uFEFF" || /\s/.test(ch)) {
    return false;
  }
  const code = ch.codePointAt(0) ?? 0;
  if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) {
    return false;
  }
  if (
    (code >= 0x30 && code <= 0x39) ||
    (code >= 0x41 && code <= 0x5a) ||
    (code >= 0x61 && code <= 0x7a)
  ) {
    return true;
  }
  if (
    (code >= 0x3001 && code <= 0x303f) ||
    (code >= 0x3040 && code <= 0x309f) ||
    (code >= 0x30a0 && code <= 0x30ff) ||
    (code >= 0x31f0 && code <= 0x31ff) ||
    (code >= 0x3400 && code <= 0x4dbf) ||
    (code >= 0x4e00 && code <= 0x9fff) ||
    (code >= 0xf900 && code <= 0xfaff) ||
    (code >= 0xff01 && code <= 0xff60) ||
    (code >= 0xff65 && code <= 0xff9f) ||
    (code >= 0xffe0 && code <= 0xffe6) ||
    (code >= 0x20000 && code <= 0x2fa1f)
  ) {
    return true;
  }
  return "…‥―—─‼⁉⁇⁈・※".includes(ch);
}

export function countHoshiChars(text: string): number {
  let total = 0;
  for (const ch of text) {
    if (isHoshiCountableChar(ch)) {
      total += 1;
    }
  }
  return total;
}

function isExcludedTextNode(node: Node, stopRoot: HTMLElement): boolean {
  let cur: Node | null = node.parentNode;
  while (cur && cur !== stopRoot) {
    if (cur.nodeType === Node.ELEMENT_NODE) {
      const el = cur as HTMLElement;
      if (
        EXCLUDED_CONTAINER_TAGS.has(el.tagName.toUpperCase()) ||
        el.hasAttribute("data-kyaru-ignore")
      ) {
        return true;
      }
    }
    cur = cur.parentNode;
  }
  return false;
}

export function indexContainerTextOffsets(container: HTMLElement): {
  spans: TextNodeSpan[];
  totalChars: number;
} {
  const spans: TextNodeSpan[] = [];
  let cursorChar = 0;
  const walker = container.ownerDocument.createTreeWalker(
    container,
    NodeFilter.SHOW_TEXT,
  );

  let current = walker.nextNode();
  while (current) {
    const textNode = current as Text;
    if (!isExcludedTextNode(textNode, container)) {
      const data = textNode.data;
      const countableIndices: number[] = [];
      const countableLengths: number[] = [];
      let utf16Pos = 0;
      for (const ch of data) {
        if (isHoshiCountableChar(ch)) {
          countableIndices.push(utf16Pos);
          countableLengths.push(ch.length);
        }
        utf16Pos += ch.length;
      }
      if (countableIndices.length > 0) {
        const startChar = cursorChar;
        const endChar = startChar + countableIndices.length;
        cursorChar = endChar;
        spans.push({
          node: textNode,
          startChar,
          endChar,
          countableIndices,
          countableLengths,
        });
      }
    }
    current = walker.nextNode();
  }

  return { spans, totalChars: cursorChar };
}

export function findDomPointForCharOffset(
  spans: TextNodeSpan[],
  chapterCharOffset: number,
  endEdge = false,
): { node: Text; offset: number } | null {
  if (spans.length === 0) return null;
  if (chapterCharOffset <= 0) {
    return { node: spans[0].node, offset: spans[0].countableIndices[0] ?? 0 };
  }
  const last = spans[spans.length - 1];
  if (chapterCharOffset >= last.endChar) {
    const lastIdx = last.countableIndices.length - 1;
    return {
      node: last.node,
      offset:
        (last.countableIndices[lastIdx] ?? 0) +
        (last.countableLengths[lastIdx] ?? 0),
    };
  }

  // Find span containing or right before target offset
  for (let i = 0; i < spans.length; i += 1) {
    const span = spans[i];
    if (endEdge) {
      if (chapterCharOffset <= span.endChar) {
        if (chapterCharOffset === span.endChar) {
          const lastIdx = span.countableIndices.length - 1;
          return {
            node: span.node,
            offset:
              (span.countableIndices[lastIdx] ?? 0) +
              (span.countableLengths[lastIdx] ?? 0),
          };
        }
        const k = Math.max(0, chapterCharOffset - span.startChar);
        return {
          node: span.node,
          offset: span.countableIndices[k] ?? 0,
        };
      }
    } else if (chapterCharOffset < span.endChar) {
      const k = Math.max(0, chapterCharOffset - span.startChar);
      return {
        node: span.node,
        offset: span.countableIndices[k] ?? 0,
      };
    }
  }

  return {
    node: last.node,
    offset: last.node.data.length,
  };
}

export function findRangeForCharSpan(
  doc: Document,
  spans: TextNodeSpan[],
  chapterStartOffset: number,
  charLength: number,
): Range | null {
  if (spans.length === 0 || charLength <= 0) return null;
  const startPt = findDomPointForCharOffset(spans, chapterStartOffset, false);
  const endPt = findDomPointForCharOffset(
    spans,
    chapterStartOffset + charLength,
    true,
  );
  if (!startPt || !endPt) return null;
  const range = doc.createRange();
  range.setStart(startPt.node, startPt.offset);
  range.setEnd(endPt.node, endPt.offset);
  return range;
}

function getCharOffsetAtDomPoint(
  container: HTMLElement,
  targetContainer: Node,
  targetOffset: number,
  spans: TextNodeSpan[],
): number {
  const probe = container.ownerDocument.createRange();
  probe.setStart(container, 0);
  try {
    probe.setEnd(targetContainer, targetOffset);
  } catch {
    return 0;
  }

  let count = 0;
  for (const span of spans) {
    if (probe.comparePoint(span.node, 0) >= 0) {
      // span.node starts at or after probe end -> stop
      const cmpStart = probe.comparePoint(span.node, 0);
      if (cmpStart > 0) break;
    }
    const len = span.node.data.length;
    if (probe.comparePoint(span.node, len) <= 0) {
      // Target point is past or at end of this text node
      if (span.node === targetContainer) {
        for (let k = 0; k < span.countableIndices.length; k += 1) {
          if (span.countableIndices[k] < targetOffset) {
            count += 1;
          } else {
            break;
          }
        }
        break;
      }
      count += span.countableIndices.length;
    } else {
      // Target point is inside this text node
      for (let k = 0; k < span.countableIndices.length; k += 1) {
        if (span.countableIndices[k] < targetOffset) {
          count += 1;
        } else {
          break;
        }
      }
      break;
    }
  }
  return count;
}

function extractTextAndFuriganaFromNode(
  node: Node,
  range: Range,
  stopRoot: HTMLElement,
): { plain: string; withRuby: string; hasRuby: boolean } {
  let plain = "";
  let withRuby = "";
  let hasRuby = false;

  const walk = (cur: Node) => {
    try {
      if (!range.intersectsNode(cur)) return;
    } catch {
      return;
    }
    if (cur.nodeType === Node.TEXT_NODE) {
      const textNode = cur as Text;
      if (isExcludedTextNode(textNode, stopRoot)) return;
      const start =
        cur === range.startContainer ? Math.max(0, range.startOffset) : 0;
      const end =
        cur === range.endContainer
          ? Math.min(textNode.data.length, range.endOffset)
          : textNode.data.length;
      if (end > start) {
        const seg = textNode.data.slice(start, end);
        plain += seg;
        withRuby += seg;
      }
      return;
    }
    if (cur.nodeType !== Node.ELEMENT_NODE) return;
    const el = cur as HTMLElement;
    const tag = el.tagName.toUpperCase();
    if (EXCLUDED_CONTAINER_TAGS.has(tag) || el.hasAttribute("data-kyaru-ignore")) {
      return;
    }
    if (tag === "RUBY") {
      let pendingBase = "";
      let pendingHadIntersection = false;
      const flushBase = () => {
        if (pendingBase) {
          plain += pendingBase;
          withRuby += pendingBase;
          pendingBase = "";
          pendingHadIntersection = false;
        }
      };
      for (const child of Array.from(el.childNodes)) {
        if (child.nodeType === Node.ELEMENT_NODE) {
          const cTag = (child as HTMLElement).tagName.toUpperCase();
          if (cTag === "RP") continue;
          if (cTag === "RT") {
            const rtVal = (child.textContent ?? "").trim();
            if (pendingHadIntersection && pendingBase) {
              plain += pendingBase;
              if (rtVal) {
                hasRuby = true;
                withRuby += `${pendingBase}[${rtVal}]`;
              } else {
                withRuby += pendingBase;
              }
            }
            pendingBase = "";
            pendingHadIntersection = false;
            continue;
          }
        }
        try {
          if (!range.intersectsNode(child)) continue;
        } catch {
          continue;
        }
        const sub = extractTextAndFuriganaFromNode(child, range, stopRoot);
        if (sub.plain) {
          pendingBase += sub.plain;
          pendingHadIntersection = true;
        }
      }
      flushBase();
      return;
    }
    for (const child of Array.from(el.childNodes)) {
      walk(child);
    }
  };

  walk(node);
  return { plain, withRuby, hasRuby };
}

function findBlockAncestor(node: Node, container: HTMLElement): HTMLElement {
  let cur: Node | null = node;
  while (cur && cur !== container) {
    if (
      cur.nodeType === Node.ELEMENT_NODE &&
      BLOCK_BOUNDARY_TAGS.has((cur as HTMLElement).tagName.toUpperCase())
    ) {
      return cur as HTMLElement;
    }
    cur = cur.parentNode;
  }
  return container;
}

function extractCleanBlockTextWithRange(
  blockEl: HTMLElement,
  selectionRange: Range,
): { fullText: string; selStart: number; selEnd: number } {
  let fullText = "";
  let selStart = -1;
  let selEnd = -1;
  const walker = blockEl.ownerDocument.createTreeWalker(
    blockEl,
    NodeFilter.SHOW_TEXT,
  );
  let cur = walker.nextNode();
  while (cur) {
    const t = cur as Text;
    if (!isExcludedTextNode(t, blockEl)) {
      if (t === selectionRange.startContainer) {
        selStart = fullText.length + selectionRange.startOffset;
      } else if (
        selStart < 0 &&
        selectionRange.comparePoint(t, 0) >= 0 &&
        selectionRange.intersectsNode(t)
      ) {
        selStart = fullText.length;
      }
      if (t === selectionRange.endContainer) {
        selEnd = fullText.length + selectionRange.endOffset;
      }
      fullText += t.data;
    }
    cur = walker.nextNode();
  }
  if (selStart < 0) selStart = 0;
  if (selEnd < selStart) selEnd = Math.min(fullText.length, selStart + 1);
  return { fullText, selStart, selEnd };
}

const SENTENCE_TERMINATORS = new Set([
  "。",
  "！",
  "？",
  "!",
  "?",
  "‼",
  "⁉",
  "⁇",
  "⁈",
]);

const SENTENCE_TAIL_EXTENDERS = new Set([
  ...SENTENCE_TERMINATORS,
  "…",
  "‥",
  "―",
  "—",
  "─",
  "」",
  "』",
  "）",
  ")",
  "】",
  "〉",
  "》",
  "〕",
  "］",
  "]",
  '"',
  "'",
]);

const MAX_SENTENCE_CHARS = 500;

function extractSentenceInfoAroundRange(
  container: HTMLElement,
  range: Range,
  spans?: TextNodeSpan[],
): { sentence: string; sentenceStartOffset: number } {
  const blockEl = findBlockAncestor(range.startContainer, container);
  const { fullText, selStart, selEnd } = extractCleanBlockTextWithRange(
    blockEl,
    range,
  );
  if (!fullText) return { sentence: "", sentenceStartOffset: 0 };

  const blockStartChar = spans
    ? spans.find((sp) => blockEl.contains(sp.node))?.startChar ?? 0
    : 0;

  let left = selStart;
  while (left > 0) {
    const prev = fullText[left - 1];
    if (SENTENCE_TERMINATORS.has(prev) || prev === "\n" || prev === "\r") {
      break;
    }
    left -= 1;
  }
  let right = selEnd;
  while (right < fullText.length) {
    const ch = fullText[right];
    right += 1;
    if (ch === "\n" || ch === "\r") {
      break;
    }
    if (SENTENCE_TERMINATORS.has(ch)) {
      while (right < fullText.length && SENTENCE_TAIL_EXTENDERS.has(fullText[right])) {
        right += 1;
      }
      break;
    }
  }
  const sentence = fullText
    .slice(left, right)
    .replace(/^[\u3000\s]+/, "")
    .trim();
  const sentenceStartOffset =
    blockStartChar + countHoshiChars(fullText.slice(0, left));
  return { sentence, sentenceStartOffset };
}

export function extractSentenceAroundRange(
  container: HTMLElement,
  range: Range,
): string {
  return extractSentenceInfoAroundRange(container, range).sentence;
}

export function extractSelectionContext(
  container: HTMLElement,
  range: Range,
  spans: TextNodeSpan[],
): SelectionContextResult | null {
  if (range.collapsed) return null;
  const chapterStartOffset = getCharOffsetAtDomPoint(
    container,
    range.startContainer,
    range.startOffset,
    spans,
  );
  const chapterEndOffset = getCharOffsetAtDomPoint(
    container,
    range.endContainer,
    range.endOffset,
    spans,
  );
  const charLength = Math.max(0, chapterEndOffset - chapterStartOffset);
  if (charLength === 0) return null;

  const ancestor =
    range.commonAncestorContainer.nodeType === Node.ELEMENT_NODE
      ? range.commonAncestorContainer
      : range.commonAncestorContainer.parentNode ?? container;
  const extracted = extractTextAndFuriganaFromNode(
    ancestor,
    range,
    container,
  );
  const cleanText = extracted.plain.replace(/^[\u3000\s]+/, "").trim();
  if (!cleanText) return null;

  const sentenceInfo = extractSentenceInfoAroundRange(container, range, spans);
  const sentenceContext = sentenceInfo.sentence || cleanText;
  const sentenceStartOffset = sentenceInfo.sentence
    ? sentenceInfo.sentenceStartOffset
    : chapterStartOffset;

  return {
    chapterStartOffset,
    charLength,
    text: cleanText,
    textFurigana: extracted.hasRuby ? extracted.withRuby.trim() : null,
    sentenceContext,
    sentenceStartOffset,
  };
}

export function clearHighlightMarks(container: HTMLElement): void {
  const marks = Array.from(container.querySelectorAll("mark.kyaru-hoshi-hl"));
  for (const mark of marks) {
    const parent = mark.parentNode;
    if (!parent) continue;
    while (mark.firstChild) {
      parent.insertBefore(mark.firstChild, mark);
    }
    parent.removeChild(mark);
    parent.normalize();
  }
}

export function applyHighlightsToContainer(
  container: HTMLElement,
  highlights: HoshiHighlight[],
  cumulativeCharStart: number,
  chapterCharCount: number,
): number {
  clearHighlightMarks(container);
  const chapterEnd = cumulativeCharStart + chapterCharCount;
  const relevant = highlights
    .filter((hl) => {
      const hlLen = Math.max(1, hl.offset || countHoshiChars(hl.text));
      const hlStart = hl.character;
      const hlEnd = hlStart + hlLen;
      return hlEnd > cumulativeCharStart && hlStart < chapterEnd;
    })
    .sort((a, b) => a.character - b.character);

  let applied = 0;
  for (const hl of relevant) {
    const { spans } = indexContainerTextOffsets(container);
    if (spans.length === 0) break;
    const hlLen = Math.max(1, hl.offset || countHoshiChars(hl.text));
    const localStart = Math.max(0, hl.character - cumulativeCharStart);
    const localEnd = Math.min(chapterCharCount, hl.character + hlLen - cumulativeCharStart);
    if (localEnd <= localStart) continue;

    // Collect text node slices matching [localStart, localEnd) before mutating DOM
    const segments: Array<{ node: Text; startUtf16: number; endUtf16: number }> = [];
    for (const span of spans) {
      const overlapStart = Math.max(localStart, span.startChar);
      const overlapEnd = Math.min(localEnd, span.endChar);
      if (overlapEnd <= overlapStart) continue;
      // Do not nest mark inside an already marked highlight
      if (span.node.parentElement?.closest("mark.kyaru-hoshi-hl")) continue;
      const kStart = overlapStart - span.startChar;
      const kEnd = overlapEnd - span.startChar - 1;
      const startUtf16 = span.countableIndices[kStart] ?? 0;
      const endUtf16 =
        (span.countableIndices[kEnd] ?? 0) + (span.countableLengths[kEnd] ?? 0);
      if (endUtf16 > startUtf16) {
        segments.push({ node: span.node, startUtf16, endUtf16 });
      }
    }

    if (segments.length === 0) continue;
    for (const seg of segments) {
      const { node, startUtf16, endUtf16 } = seg;
      const targetNode =
        startUtf16 > 0 ? node.splitText(startUtf16) : node;
      const sliceLen = endUtf16 - startUtf16;
      if (sliceLen < targetNode.data.length) {
        targetNode.splitText(sliceLen);
      }
      const mark = container.ownerDocument.createElement("mark");
      mark.className = "kyaru-hoshi-hl";
      mark.dataset.hlId = hl.id;
      mark.dataset.hlColor = hl.color;
      targetNode.parentNode?.insertBefore(mark, targetNode);
      mark.appendChild(targetNode);
    }
    applied += 1;
  }

  return applied;
}

export function extractTextSliceInRange(
  spans: TextNodeSpan[],
  startChar: number,
  endChar: number,
  maxChars = 600,
): string {
  if (spans.length === 0 || endChar <= startChar) return "";
  let out = "";
  for (const span of spans) {
    const os = Math.max(startChar, span.startChar);
    const oe = Math.min(endChar, span.endChar);
    if (oe <= os) continue;
    const k0 = os - span.startChar;
    const k1 = oe - span.startChar - 1;
    const u0 = span.countableIndices[k0] ?? 0;
    const u1 =
      (span.countableIndices[k1] ?? 0) + (span.countableLengths[k1] ?? 0);
    out += span.node.data.slice(u0, u1);
    if (out.length >= maxChars) {
      return out.slice(0, maxChars);
    }
  }
  return out;
}

export function extractSentencesInCharRange(
  container: HTMLElement,
  spans: TextNodeSpan[],
  startChar: number,
  endChar: number,
): EpubSentenceSlice[] {
  if (spans.length === 0 || endChar <= startChar) return [];

  const results: EpubSentenceSlice[] = [];
  let buf = "";
  let bufStartOffset: number | null = null;
  let bufCountableLen = 0;
  let inTerminatorTail = false;
  let prevBlockEl: HTMLElement | null = null;
  let prevNode: Text | null = null;

  const flush = (complete: boolean) => {
    const text = buf.replace(/^[\u3000\s]+/, "").trim();
    const charLength = countHoshiChars(text);
    if (text.length > 0 && charLength > 0 && bufStartOffset !== null) {
      results.push({
        text,
        chapterStartOffset: bufStartOffset,
        charLength,
        complete,
      });
    }
    buf = "";
    bufStartOffset = null;
    bufCountableLen = 0;
    inTerminatorTail = false;
  };

  for (const span of spans) {
    const os = Math.max(startChar, span.startChar);
    const oe = Math.min(endChar, span.endChar);
    if (oe <= os) continue;

    const curBlockEl = findBlockAncestor(span.node, container);
    if (prevBlockEl && curBlockEl !== prevBlockEl) {
      if (bufCountableLen > 0) flush(true);
    } else if (
      prevNode &&
      prevBlockEl === curBlockEl &&
      curBlockEl.querySelector("br") !== null
    ) {
      try {
        const gapRange = container.ownerDocument.createRange();
        gapRange.setStart(prevNode, prevNode.data.length);
        gapRange.setEnd(span.node, 0);
        if (gapRange.cloneContents().querySelector("br") !== null) {
          if (bufCountableLen > 0) flush(true);
        }
      } catch {
        // Ignore stale range boundaries
      }
    }

    const k0 = os - span.startChar;
    const k1 = oe - span.startChar - 1;
    const u0 = span.countableIndices[k0] ?? 0;
    const u1 =
      (span.countableIndices[k1] ?? 0) + (span.countableLengths[k1] ?? 0);
    const slice = span.node.data.slice(u0, u1);
    let charOffset = os;

    for (const ch of slice) {
      const countable = isHoshiCountableChar(ch);
      if (inTerminatorTail) {
        if (SENTENCE_TAIL_EXTENDERS.has(ch)) {
          if (countable) {
            if (bufStartOffset === null) bufStartOffset = charOffset;
            bufCountableLen += 1;
            charOffset += 1;
          }
          buf += ch;
          if (bufCountableLen >= MAX_SENTENCE_CHARS) flush(true);
          continue;
        }
        flush(true);
      }

      if (ch === "\n" || ch === "\r") {
        if (bufCountableLen > 0) flush(true);
        continue;
      }

      if (SENTENCE_TERMINATORS.has(ch)) {
        if (countable) {
          if (bufStartOffset === null) bufStartOffset = charOffset;
          bufCountableLen += 1;
          charOffset += 1;
        }
        buf += ch;
        inTerminatorTail = true;
        if (bufCountableLen >= MAX_SENTENCE_CHARS) flush(true);
        continue;
      }

      if (countable) {
        if (bufStartOffset === null) bufStartOffset = charOffset;
        buf += ch;
        bufCountableLen += 1;
        charOffset += 1;
        if (bufCountableLen >= MAX_SENTENCE_CHARS) flush(true);
      } else if (bufCountableLen > 0) {
        buf += ch;
      }
    }

    prevBlockEl = curBlockEl;
    prevNode = span.node;
  }

  if (bufCountableLen > 0) {
    const lastTotalEnd = spans[spans.length - 1]?.endChar ?? endChar;
    let isComplete = endChar >= lastTotalEnd;
    if (!isComplete && inTerminatorTail) {
      const nextPt = findDomPointForCharOffset(spans, endChar, false);
      if (!nextPt) {
        isComplete = true;
      } else {
        const nextBlock = findBlockAncestor(nextPt.node, container);
        const nextCh = nextPt.node.data[nextPt.offset] ?? "";
        isComplete =
          (prevBlockEl !== null && nextBlock !== prevBlockEl) ||
          !SENTENCE_TAIL_EXTENDERS.has(nextCh);
      }
    }
    flush(isComplete);
  }

  return results;
}

export function buildEpubSentenceEvents(opts: {
  workUid: string;
  unitUid: string;
  category: MediaCategory;
  subcategory: string;
  chapterIndex: number;
  slices: EpubSentenceSlice[];
  spanStartMs: number;
  spanEndMs: number;
  pagesDelta: number;
}): ReadingEventInput[] {
  const valid = opts.slices.filter((s) => s.charLength > 0 && s.text.length > 0);
  if (valid.length === 0) return [];

  const totalChars = valid.reduce((acc, s) => acc + s.charLength, 0);
  const durationMs = opts.spanEndMs - opts.spanStartMs;
  const pageCredit = Math.max(0, opts.pagesDelta);

  const events: ReadingEventInput[] = [];
  let cumCharsBefore = 0;
  let prevTs = opts.spanStartMs;

  for (let i = 0; i < valid.length; i += 1) {
    const slice = valid[i];
    let ts: number;
    if (durationMs >= valid.length) {
      const rawTs =
        opts.spanStartMs + Math.floor((cumCharsBefore / totalChars) * durationMs);
      const maxAllowedTs = opts.spanEndMs - (valid.length - 1 - i);
      ts =
        i === 0
          ? opts.spanStartMs
          : Math.max(prevTs + 1, Math.min(maxAllowedTs, rawTs));
    } else {
      ts = opts.spanStartMs + i;
    }
    prevTs = ts;
    cumCharsBefore += slice.charLength;

    events.push({
      workUid: opts.workUid,
      unitUid: opts.unitUid,
      category: opts.category,
      subcategory: opts.subcategory,
      rawText: slice.text,
      pagesDelta: i === 0 ? pageCredit : 0,
      source: "kyaru:epub",
      externalLineId: `${opts.unitUid}:ch${opts.chapterIndex}:${slice.chapterStartOffset}`,
      timestampMs: ts,
    });
  }

  return events;
}

