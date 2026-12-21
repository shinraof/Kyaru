import type { DictionaryTriggerMode } from "../services/types";

export interface ModifierKeyState {
  shiftKey: boolean;
  altKey: boolean;
  ctrlKey: boolean;
  metaKey?: boolean;
}

/**
 * Returns true if a pointer hover event satisfies the configured Hachidori
 * lookup trigger mode. `"click"` never triggers on hover.
 */
export function matchesDictionaryHoverTrigger(
  mode: DictionaryTriggerMode,
  keys: ModifierKeyState,
): boolean {
  switch (mode) {
    case "shift_hover":
      return keys.shiftKey;
    case "alt_hover":
      return keys.altKey;
    case "ctrl_hover":
      return keys.ctrlKey || Boolean(keys.metaKey);
    case "hover":
      return true;
    case "click":
      return false;
  }
}

export interface PointTextScan {
  text: string;
  sentence: string;
}

function isInsideFurigana(node: Node): boolean {
  let cur: Node | null = node.parentNode;
  while (cur) {
    if (cur.nodeType === Node.ELEMENT_NODE) {
      const tag = (cur as Element).tagName.toLowerCase();
      if (tag === "rt" || tag === "rp") return true;
    }
    cur = cur.parentNode;
  }
  return false;
}

function extractSentenceAround(fullText: string, offset: number): string {
  const delimiters = /[。！？!?\n]/;
  let start = offset;
  while (start > 0 && !delimiters.test(fullText[start - 1])) {
    start -= 1;
  }
  let end = offset;
  while (end < fullText.length && !delimiters.test(fullText[end])) {
    end += 1;
  }
  if (end < fullText.length && /[。！？!?]/.test(fullText[end])) {
    end += 1;
  }
  return fullText.slice(start, end).replace(/\s+/g, " ").trim();
}

/**
 * Extracts up to `maxChars` of text starting at the DOM caret under `(clientX, clientY)`
 * along with its surrounding sentence context. Skips `<rt>`/`<rp>` furigana nodes.
 */
export function extractTextAtPoint(
  clientX: number,
  clientY: number,
  maxChars: number,
  rootEl?: HTMLElement | null,
): PointTextScan | null {
  if (typeof document === "undefined") return null;

  let textNode: Node | null = null;
  let offset = 0;

  const docAny = document as Document & {
    caretPositionFromPoint?: (
      x: number,
      y: number,
    ) => { offsetNode: Node; offset: number } | null;
    caretRangeFromPoint?: (x: number, y: number) => Range | null;
  };

  if (typeof docAny.caretPositionFromPoint === "function") {
    const pos = docAny.caretPositionFromPoint(clientX, clientY);
    if (pos) {
      textNode = pos.offsetNode;
      offset = pos.offset;
    }
  } else if (typeof docAny.caretRangeFromPoint === "function") {
    const range = docAny.caretRangeFromPoint(clientX, clientY);
    if (range) {
      textNode = range.startContainer;
      offset = range.startOffset;
    }
  }

  if (!textNode || textNode.nodeType !== Node.TEXT_NODE) return null;
  if (rootEl && !rootEl.contains(textNode)) return null;
  if (isInsideFurigana(textNode)) return null;

  const raw = textNode.textContent ?? "";
  if (!raw.trim()) return null;

  const clampedOffset = Math.max(0, Math.min(offset, Math.max(0, raw.length - 1)));
  const cap = Math.max(4, Math.min(64, maxChars || 16));
  const slice = raw
    .slice(clampedOffset, clampedOffset + cap)
    .replace(/^[\s\u3000「」『』（）()【】、。.,!?！？]+/, "")
    .trim();

  if (!slice) return null;

  const blockText =
    (textNode.parentElement?.textContent ?? raw).replace(/\s+/g, " ").trim();
  const sentence = extractSentenceAround(raw, clampedOffset) || blockText;

  return {
    text: slice,
    sentence,
  };
}
