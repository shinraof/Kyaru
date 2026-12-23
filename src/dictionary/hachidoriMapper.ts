import type {
  DictionaryDefinitionGroup,
  DictionaryEntry,
  DictionaryFrequency,
  DictionaryLookupResponse,
  DictionaryPitchAccent,
} from "../services/types";

function collectStructuredText(node: unknown, out: string[]): void {
  if (node === null || node === undefined) return;
  if (typeof node === "string") {
    out.push(node);
    return;
  }
  if (Array.isArray(node)) {
    for (const item of node) {
      collectStructuredText(item, out);
    }
    return;
  }
  if (typeof node === "object") {
    const obj = node as Record<string, unknown>;
    const tag = typeof obj.tag === "string" ? obj.tag.toLowerCase() : "";
    if (tag === "br") {
      out.push("\n");
      return;
    }
    if (tag === "rt" || tag === "rp") {
      // Skip furigana reading annotations when flattening definition glosses
      return;
    }
    const type = typeof obj.type === "string" ? obj.type : "";
    if (type === "text" && typeof obj.text === "string") {
      out.push(obj.text);
      return;
    }
    if (obj.content !== undefined) {
      const beforeLen = out.length;
      collectStructuredText(obj.content, out);
      if (
        type !== "structured-content" &&
        out.length > beforeLen &&
        (tag === "li" ||
          tag === "ul" ||
          tag === "ol" ||
          tag === "div" ||
          tag === "p" ||
          tag === "tr" ||
          tag === "table")
      ) {
        out.push("\n");
      }
    }
  }
}

/**
 * Parses a Hachidori `glossary` string (Yomitan structured-content JSON or
 * plain text) into clean, deduplicated single-line gloss strings with ruby
 * (`<rt>`/`<rp>`) readings stripped.
 */
export function parseHachidoriStructuredGlossary(raw: string): string[] {
  let parsed: unknown = raw;
  const trimmed = String(raw ?? "").trim();
  if (!trimmed) return [];
  if (trimmed.startsWith("[") || trimmed.startsWith("{")) {
    try {
      parsed = JSON.parse(trimmed);
    } catch {
      parsed = raw;
    }
  }

  const pieces: string[] = [];
  collectStructuredText(parsed, pieces);
  const combined = pieces.join("");
  const seen = new Set<string>();
  const out: string[] = [];
  for (const line of combined.split(/\r?\n/)) {
    const clean = line.replace(/\s+/g, " ").trim();
    if (clean && !seen.has(clean)) {
      seen.add(clean);
      out.push(clean);
    }
  }
  return out;
}

function splitTagString(raw: unknown): string[] {
  if (typeof raw !== "string") return [];
  return raw
    .split(/\s+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

/**
 * Converts a Hachidori `hd_lookup_result` payload into Kyaru's unified
 * `DictionaryLookupResponse`.
 */
export function mapHachidoriLookupResult(
  query: string,
  payload: unknown,
): DictionaryLookupResponse {
  const cleanQuery = String(query ?? "");
  const obj = payload && typeof payload === "object" ? (payload as Record<string, unknown>) : {};
  const rawResults = Array.isArray(obj.results) ? obj.results : [];

  let matchedLength = 0;
  const entries: DictionaryEntry[] = [];

  for (const rawItem of rawResults.slice(0, 12)) {
    if (!rawItem || typeof rawItem !== "object") continue;
    const item = rawItem as Record<string, unknown>;
    const term = item.term && typeof item.term === "object"
      ? (item.term as Record<string, unknown>)
      : null;
    if (!term) continue;

    const headword = typeof term.expression === "string" ? term.expression.trim() : "";
    if (!headword) continue;

    const matched = typeof item.matched === "string" ? item.matched : "";
    if (matchedLength === 0 && matched.length > 0) {
      matchedLength = matched.length;
    }

    const reading = typeof term.reading === "string" ? term.reading.trim() : "";
    const traceRaw = Array.isArray(item.trace) ? item.trace : [];
    const deinflectionTrace = traceRaw
      .map((step) =>
        step && typeof step === "object"
          ? String((step as { name?: unknown }).name ?? "").trim()
          : "",
      )
      .filter(Boolean);

    const tagSet = new Set<string>();
    const definitions: DictionaryDefinitionGroup[] = [];
    const glossariesRaw = Array.isArray(term.glossaries) ? term.glossaries : [];
    for (const g of glossariesRaw) {
      if (!g || typeof g !== "object") continue;
      const gObj = g as Record<string, unknown>;
      const dictionary =
        typeof gObj.dictionary === "string" && gObj.dictionary.trim()
          ? gObj.dictionary.trim()
          : "Dictionary";
      const defTags = splitTagString(gObj.definitionTags);
      for (const t of splitTagString(gObj.termTags)) {
        tagSet.add(t);
      }
      const glosses = parseHachidoriStructuredGlossary(
        typeof gObj.glossary === "string" ? gObj.glossary : String(gObj.glossary ?? ""),
      );
      if (glosses.length > 0) {
        definitions.push({ dictionary, tags: defTags, glosses });
      }
    }

    const pitchAccents: DictionaryPitchAccent[] = [];
    const pitchesRaw = Array.isArray(term.pitches) ? term.pitches : [];
    for (const group of pitchesRaw) {
      if (!group || typeof group !== "object") continue;
      const gr = group as Record<string, unknown>;
      const dictionary =
        typeof gr.dictionary === "string" && gr.dictionary.trim()
          ? gr.dictionary.trim()
          : "Pitch";
      const items = Array.isArray(gr.pitches) ? gr.pitches : [];
      const positions: number[] = [];
      for (const p of items) {
        if (p && typeof p === "object") {
          const pos = (p as { position?: unknown }).position;
          if (typeof pos === "number" && Number.isFinite(pos) && !positions.includes(pos)) {
            positions.push(pos);
          }
        }
      }
      if (positions.length > 0) {
        pitchAccents.push({ dictionary, positions });
      }
    }

    const frequencies: DictionaryFrequency[] = [];
    const freqsRaw = Array.isArray(term.frequencies) ? term.frequencies : [];
    for (const group of freqsRaw) {
      if (!group || typeof group !== "object") continue;
      const gr = group as Record<string, unknown>;
      const dictionary =
        typeof gr.dictionary === "string" && gr.dictionary.trim()
          ? gr.dictionary.trim()
          : "Freq";
      const items = Array.isArray(gr.frequencies) ? gr.frequencies : [];
      for (const f of items) {
        if (!f || typeof f !== "object") continue;
        const fObj = f as Record<string, unknown>;
        const disp =
          typeof fObj.displayValue === "string" && fObj.displayValue.trim()
            ? fObj.displayValue.trim()
            : typeof fObj.value === "number" && Number.isFinite(fObj.value)
              ? `#${fObj.value}`
              : null;
        if (disp) {
          frequencies.push({ dictionary, displayValue: disp });
        }
      }
    }

    entries.push({
      headword,
      reading,
      deinflectionTrace,
      tags: [...tagSet],
      pitchAccents,
      frequencies,
      definitions,
    });
  }

  return {
    query: cleanQuery,
    matchedLength,
    entries,
  };
}
