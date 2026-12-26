export interface SeriesStemResult {
  stem: string;
  volumeLabel: string | null;
}

export interface BookshelfGroupingItemInput {
  title: string;
  suggestedWorkTitle: string;
  suggestedNumberLabel: string;
  matchedWorkUid: string | null;
}

export interface BookshelfGroupingResult {
  isSimilar: boolean;
  suggestedBookshelfName: string;
  matchedWorkUid: string | null;
  volumeLabels: string[];
}

const CJK_CHAR_RE = /[\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff]/;
const LATIN_WORD_CHAR_RE = /[A-Za-z]/;

const KANJI_DIGITS: Record<string, number> = {
  〇: 0,
  零: 0,
  一: 1,
  二: 2,
  三: 3,
  四: 4,
  五: 5,
  六: 6,
  七: 7,
  八: 8,
  九: 9,
};

const KANJI_UNITS: Record<string, number> = {
  十: 10,
  百: 100,
};

function toAsciiDigits(input: string): string {
  return input.replace(/[０-９]/g, (ch) =>
    String.fromCharCode(ch.charCodeAt(0) - 0xfee0),
  );
}

function parseKanjiNumber(raw: string): number | null {
  const s = raw.trim();
  if (!s) return null;
  let total = 0;
  let current = 0;
  let sawAny = false;
  for (const ch of s) {
    if (ch in KANJI_DIGITS) {
      current = current * 10 + KANJI_DIGITS[ch];
      sawAny = true;
    } else if (ch in KANJI_UNITS) {
      const unit = KANJI_UNITS[ch];
      total += (current === 0 ? 1 : current) * unit;
      current = 0;
      sawAny = true;
    } else {
      return null;
    }
  }
  if (!sawAny) return null;
  return total + current;
}

function normalizeVolumeLabel(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "";
  const ascii = toAsciiDigits(trimmed);
  if (/^\d+$/.test(ascii)) {
    return String(Number.parseInt(ascii, 10));
  }
  if (/^\d+\.\d+$/.test(ascii)) {
    const [whole, frac] = ascii.split(".");
    return `${Number.parseInt(whole, 10)}.${frac}`;
  }
  const kanji = parseKanjiNumber(trimmed);
  if (kanji !== null && kanji >= 0) {
    return String(kanji);
  }
  return trimmed;
}

function trimTrailingSeparators(input: string): string {
  let s = input.trim();
  let prev = "";
  while (s !== prev) {
    prev = s;
    s = s.replace(/[\s\u3000\-–—−－:：・/／,、_]+$/u, "").trimEnd();
    // Strip dangling wave dash / tilde unless it closes an earlier matching wave dash
    if (/[〜~～]$/.test(s)) {
      const waveCount = (s.match(/[〜~～]/g) ?? []).length;
      if (waveCount % 2 === 1) {
        s = s.slice(0, -1).trimEnd();
      }
    }
    // Strip dangling unmatched opening bracket at the very end
    if (/[（([［【〈《「『]$/.test(s)) {
      s = s.slice(0, -1).trimEnd();
    }
  }
  return s.trim();
}

function normalizeStemKey(input: string): string {
  return input
    .normalize("NFKC")
    .toLowerCase()
    .replace(/[\s\u3000\-–—−－:：〜~～・/／,、._!?！？「」『』()（）[\]【】〈〉《》]+/g, "");
}

function countEffectivePrefixChars(prefix: string): { isCjk: boolean; length: number } {
  const cleaned = prefix.replace(/[\s\u3000]+/g, "");
  return {
    isCjk: CJK_CHAR_RE.test(cleaned),
    length: Array.from(cleaned).length,
  };
}

function isNonTrivialPrefix(prefix: string): boolean {
  const trimmed = trimTrailingSeparators(prefix);
  if (!trimmed) return false;
  const { isCjk, length } = countEffectivePrefixChars(trimmed);
  return isCjk ? length >= 3 : length >= 5;
}

/**
 * Strips trailing or embedded volume markers (`Vol. 1`, `Volume 02`, `v3`, `#4`,
 * `第1巻`, `第十二巻`, `（1）`, `(2)`, ` 01`, `上`/`中`/`下`, `前編`/`後編`) and
 * trailing punctuation/separators to derive a clean series stem and optional volume label.
 */
export function extractSeriesStem(title: string): SeriesStemResult {
  const original = title.trim();
  if (!original) {
    return { stem: "", volumeLabel: null };
  }

  // 1. Explicit Japanese volume/chapter marker: 第1巻, 第十二巻, 第02話 (trailing or embedded)
  const daiKanMatch =
    /^(.+?)(?:[\s\u3000\-–—−－:：〜~～・/／,、_]*)第\s*([0-9０-９]{1,3}|[〇零一二三四五六七八九十百]+)\s*(?:巻|冊|話)(?:[\s\u3000\-–—−－:：〜~～・/／,、_（([【〈《「『].*)?$/u.exec(
      original,
    );
  if (daiKanMatch) {
    const stem = trimTrailingSeparators(daiKanMatch[1]);
    const vol = normalizeVolumeLabel(daiKanMatch[2]);
    if (stem && vol) {
      return { stem, volumeLabel: vol };
    }
  }

  // 2. Explicit Latin/symbol volume marker: Vol. 1, Volume 02, v3, #4 (trailing or embedded)
  const volMarkerMatch =
    /^(.+?)(?:[\s\u3000\-–—−－:：〜~～・/／,、_]+|[（([【〈《])(?:vol(?:ume)?\.?|v\.?|#)\s*([0-9０-９]{1,3}(?:\.[0-9０-９]+)?)(?:[）)\]】〉》]|(?:[\s\u3000\-–—−－:：〜~～・/／,、_（([【〈《].*)?)$/iu.exec(
      original,
    );
  if (volMarkerMatch) {
    const stem = trimTrailingSeparators(volMarkerMatch[1]);
    const vol = normalizeVolumeLabel(volMarkerMatch[2]);
    if (stem && vol) {
      return { stem, volumeLabel: vol };
    }
  }

  // 3. Trailing numeric/kanji + 巻/冊 without 第 (e.g., 無職転生 1巻, 無職転生12巻)
  const bareKanMatch =
    /^(.+?)(?:[\s\u3000\-–—−－:：〜~～・/／,、_]*)([0-9０-９]{1,3})\s*(?:巻|冊)$/u.exec(
      original,
    ) ??
    /^(.+?)[\s\u3000\-–—−－:：〜~～・/／,、_]+([一二三四五六七八九十百]+)\s*(?:巻|冊)$/u.exec(
      original,
    );
  if (bareKanMatch) {
    const stem = trimTrailingSeparators(bareKanMatch[1]);
    const vol = normalizeVolumeLabel(bareKanMatch[2]);
    if (stem && vol) {
      return { stem, volumeLabel: vol };
    }
  }

  // 4. Bracketed/parenthesized volume number or part: （1）, (2), [03], （上）, (前編)
  const bracketedMatch =
    /^(.+?)(?:[\s\u3000\-–—−－:：〜~～・/／,、_]*)[（([［【〈《]\s*([0-9０-９]{1,3}(?:\.[0-9０-９]+)?|[一二三四五六七八九十]+|上|中|下|前編|後編|中編|前篇|後篇)\s*(?:巻)?\s*[）)\]］】〉》](?:[\s\u3000\-–—−－:：〜~～・/／,、_].*)?$/u.exec(
      original,
    );
  if (bracketedMatch) {
    const stem = trimTrailingSeparators(bracketedMatch[1]);
    const vol = normalizeVolumeLabel(bracketedMatch[2]);
    if (stem && vol) {
      return { stem, volumeLabel: vol };
    }
  }

  // 5. Trailing 上/中/下 or 前編/後編 preceded by whitespace or separator
  const jpPartMatch =
    /^(.+)[\s\u3000\-–—−－:：〜~～・/／,、_]+(上|中|下|前編|後編|中編|前篇|後篇)$/u.exec(
      original,
    );
  if (jpPartMatch) {
    const stem = trimTrailingSeparators(jpPartMatch[1]);
    if (stem) {
      return { stem, volumeLabel: jpPartMatch[2] };
    }
  }

  // 6. Trailing bare number after whitespace/separator (e.g. `無職転生 1`, `Overlord 01`)
  const trailingNumMatch =
    /^(.+)[\s\u3000\-–—−－:：〜~～/／_]+([0-9０-９]{1,3}(?:\.[0-9０-９]+)?)(?:[\s\u3000\-–—−－:：〜~～]+)?$/u.exec(
      original,
    );
  if (trailingNumMatch) {
    const stem = trimTrailingSeparators(trailingNumMatch[1]);
    const vol = normalizeVolumeLabel(trailingNumMatch[2]);
    const parsedInt = Number.parseInt(vol, 10);
    if (stem && vol && Number.isFinite(parsedInt) && parsedInt >= 0 && parsedInt <= 200) {
      return { stem, volumeLabel: vol };
    }
  }

  // 7. Embedded bare number followed by explicit subtitle separator (e.g. `無職転生 1 - サブタイトル`)
  const embeddedNumMatch =
    /^(.+?)[\s\u3000]+([0-9０-９]{1,3})[\s\u3000]*[-–—−－:：〜~～][\s\u3000]*.+$/u.exec(
      original,
    );
  if (embeddedNumMatch) {
    const stem = trimTrailingSeparators(embeddedNumMatch[1]);
    const vol = normalizeVolumeLabel(embeddedNumMatch[2]);
    const parsedInt = Number.parseInt(vol, 10);
    if (stem && vol && Number.isFinite(parsedInt) && parsedInt >= 1 && parsedInt <= 200) {
      return { stem, volumeLabel: vol };
    }
  }

  // 8. Book / Part / 第N部 markers
  const partMatch =
    /^(.+?)(?:[\s\u3000\-–—−－:：〜~～・/／,、_]+)第\s*([0-9０-９]{1,3}|[一二三四五六七八九十]+)\s*部(?:[\s\u3000\-–—−－:：〜~～・/／,、_「『].*)?$/u.exec(
      original,
    ) ??
    /^(.+?)(?:[\s\u3000\-–—−－:：〜~～・/／,、_]+)(?:book|part|pt\.?)\s*([0-9０-９]{1,3})(?:[\s\u3000\-–—−－:：〜~～・/／,、_].*)?$/iu.exec(
      original,
    );
  if (partMatch) {
    const stem = trimTrailingSeparators(partMatch[1]);
    const vol = normalizeVolumeLabel(partMatch[2]);
    if (stem && vol) {
      return { stem, volumeLabel: vol };
    }
  }

  return {
    stem: trimTrailingSeparators(original) || original,
    volumeLabel: null,
  };
}

function longestCommonPrefix(a: string, b: string): string {
  const charsA = Array.from(a.trim());
  const charsB = Array.from(b.trim());
  const limit = Math.min(charsA.length, charsB.length);
  let i = 0;
  while (i < limit) {
    const ca = charsA[i].normalize("NFKC").toLowerCase();
    const cb = charsB[i].normalize("NFKC").toLowerCase();
    if (ca !== cb) break;
    i += 1;
  }
  let raw = charsA.slice(0, i).join("");

  // Avoid splitting a Latin word mid-word (e.g. "Dragon Ball" vs "Dragonfly")
  if (
    i > 0 &&
    LATIN_WORD_CHAR_RE.test(charsA[i - 1]) &&
    ((i < charsA.length && LATIN_WORD_CHAR_RE.test(charsA[i])) ||
      (i < charsB.length && LATIN_WORD_CHAR_RE.test(charsB[i])))
  ) {
    raw = raw.replace(/[A-Za-z]+$/, "");
  }

  // Strip trailing partial volume markers & digits (e.g. `第`, `Vol`, `0`, `#`)
  raw = raw.replace(/(?:[\s\u3000\-–—−－:：〜~～・/／,、_]+(?:vol(?:ume)?\.?|v\.?|book|part|pt\.?|#|第)|第|[0-9０-９]+)$/iu, "");
  return trimTrailingSeparators(raw);
}

/**
 * Ensures every volume label in a grouped batch is non-empty and unique
 * (case-insensitive) so SQLite `UNIQUE(work_id, unit_kind, number_label, title)`
 * constraints never collide.
 */
export function deduplicateVolumeLabels(
  rawLabels: Array<string | null | undefined>,
  reservedLabels: Iterable<string> = [],
): string[] {
  const used = new Set<string>();
  for (const label of reservedLabels) {
    const key = label.trim().toLowerCase();
    if (key) used.add(key);
  }

  return rawLabels.map((raw, idx) => {
    const candidate = (raw ?? "").trim();
    if (candidate && !used.has(candidate.toLowerCase())) {
      used.add(candidate.toLowerCase());
      return candidate;
    }
    let seq = idx + 1;
    while (used.has(String(seq))) {
      seq += 1;
    }
    const fallback = String(seq);
    used.add(fallback);
    return fallback;
  });
}

function inferLabelFromSuffix(title: string, sharedPrefix: string): string | null {
  const trimmedTitle = title.trim();
  const trimmedPrefix = sharedPrefix.trim();
  if (!trimmedPrefix) return null;
  const titleChars = Array.from(trimmedTitle);
  const prefixChars = Array.from(trimmedPrefix);
  if (titleChars.length <= prefixChars.length) return null;

  for (let i = 0; i < prefixChars.length; i += 1) {
    if (
      titleChars[i].normalize("NFKC").toLowerCase() !==
      prefixChars[i].normalize("NFKC").toLowerCase()
    ) {
      return null;
    }
  }

  const suffix = titleChars.slice(prefixChars.length).join("").trim();
  if (!suffix) return null;

  const numMatch =
    /^(?:[\s\u3000\-–—−－:：〜~～・/／,、_（([【〈《]*)(?:vol(?:ume)?\.?|v\.?|book|part|pt\.?|#|第)?\s*([0-9０-９]{1,3}(?:\.[0-9０-９]+)?|[一二三四五六七八九十百]+|上|中|下|前編|後編|中編|前篇|後篇)/iu.exec(
      suffix,
    );
  if (numMatch) {
    const normalized = normalizeVolumeLabel(numMatch[1]);
    if (normalized) return normalized;
  }
  return null;
}

/**
 * Analyzes queued EPUB items to detect whether they belong to the same series/bookshelf,
 * derives a clean shared Bookshelf name, picks a matched existing work when present,
 * and computes deduplicated per-book volume labels.
 */
export function detectBookshelfGrouping(
  items: BookshelfGroupingItemInput[],
): BookshelfGroupingResult {
  if (items.length === 0) {
    return {
      isSimilar: false,
      suggestedBookshelfName: "",
      matchedWorkUid: null,
      volumeLabels: [],
    };
  }

  const extracted = items.map((item) => {
    const fromTitle = extractSeriesStem(item.title);
    const fromWork = extractSeriesStem(item.suggestedWorkTitle);
    const primaryStem =
      fromTitle.volumeLabel !== null && fromTitle.stem
        ? fromTitle.stem
        : fromWork.stem || fromTitle.stem || item.suggestedWorkTitle.trim() || item.title.trim();
    return {
      item,
      fromTitle,
      fromWork,
      primaryStem,
    };
  });

  if (items.length === 1) {
    const only = extracted[0];
    const singleLabel =
      only.fromTitle.volumeLabel ??
      only.fromWork.volumeLabel ??
      (only.item.suggestedNumberLabel.trim() || "1");
    return {
      isSimilar: false,
      suggestedBookshelfName: only.primaryStem,
      matchedWorkUid: only.item.matchedWorkUid?.trim() || null,
      volumeLabels: [singleLabel],
    };
  }

  // 1. Check matchedWorkUid clusters (2+ items matching the same existing work)
  const uidCounts = new Map<string, number>();
  for (const entry of extracted) {
    const uid = entry.item.matchedWorkUid?.trim();
    if (uid) {
      uidCounts.set(uid, (uidCounts.get(uid) ?? 0) + 1);
    }
  }
  let sharedMatchedWorkUid: string | null = null;
  let sharedMatchedCount = 0;
  for (const [uid, count] of uidCounts.entries()) {
    if (count > sharedMatchedCount) {
      sharedMatchedCount = count;
      sharedMatchedWorkUid = uid;
    }
  }
  const hasSharedWorkUid = sharedMatchedCount >= 2;

  // 2. Check shared normalized series stem across title stems and suggestedWorkTitle stems
  const stemGroups = new Map<string, { display: string; itemIndices: Set<number> }>();
  extracted.forEach((entry, idx) => {
    const candidates = [entry.fromTitle.stem, entry.fromWork.stem].filter(Boolean);
    for (const candidate of candidates) {
      const key = normalizeStemKey(candidate);
      if (!key) continue;
      const existing = stemGroups.get(key);
      if (existing) {
        existing.itemIndices.add(idx);
        if (candidate.length < existing.display.length) {
          existing.display = candidate;
        }
      } else {
        stemGroups.set(key, { display: candidate, itemIndices: new Set([idx]) });
      }
    }
  });

  let bestStemDisplay: string | null = null;
  let bestStemCount = 0;
  for (const group of stemGroups.values()) {
    if (group.itemIndices.size > bestStemCount) {
      bestStemCount = group.itemIndices.size;
      bestStemDisplay = group.display;
    }
  }
  const hasSharedStem = bestStemCount >= 2 && bestStemDisplay !== null;

  // 3. Check common non-trivial title prefix across all items or any pair of items
  let bestPrefix: string | null = null;
  let allPrefix = extracted[0].item.title.trim();
  for (let i = 1; i < extracted.length; i += 1) {
    allPrefix = longestCommonPrefix(allPrefix, extracted[i].item.title);
    if (!allPrefix) break;
  }
  if (isNonTrivialPrefix(allPrefix)) {
    bestPrefix = allPrefix;
  } else {
    let bestPairCount = 0;
    for (let i = 0; i < extracted.length; i += 1) {
      for (let j = i + 1; j < extracted.length; j += 1) {
        const prefix = longestCommonPrefix(
          extracted[i].item.title,
          extracted[j].item.title,
        );
        if (!isNonTrivialPrefix(prefix)) continue;
        const prefixKey = normalizeStemKey(prefix);
        let matchCount = 0;
        for (const entry of extracted) {
          if (normalizeStemKey(entry.item.title).startsWith(prefixKey)) {
            matchCount += 1;
          }
        }
        if (
          matchCount > bestPairCount ||
          (matchCount === bestPairCount &&
            bestPrefix !== null &&
            prefix.length > bestPrefix.length) ||
          bestPrefix === null
        ) {
          bestPairCount = matchCount;
          bestPrefix = prefix;
        }
      }
    }
  }
  const hasCommonPrefix = bestPrefix !== null;

  const isSimilar = hasSharedWorkUid || hasSharedStem || hasCommonPrefix;

  let suggestedBookshelfName: string;
  if (hasSharedStem && bestStemDisplay) {
    suggestedBookshelfName = bestStemDisplay;
  } else if (hasCommonPrefix && bestPrefix) {
    suggestedBookshelfName = bestPrefix;
  } else if (hasSharedWorkUid && sharedMatchedWorkUid) {
    const matchedEntry = extracted.find(
      (e) => e.item.matchedWorkUid?.trim() === sharedMatchedWorkUid,
    );
    suggestedBookshelfName =
      matchedEntry?.primaryStem || extracted[0].primaryStem;
  } else {
    suggestedBookshelfName = extracted[0].primaryStem;
  }

  let resolvedMatchedWorkUid: string | null = null;
  if (hasSharedWorkUid) {
    resolvedMatchedWorkUid = sharedMatchedWorkUid;
  } else if (isSimilar && uidCounts.size === 1) {
    resolvedMatchedWorkUid = Array.from(uidCounts.keys())[0] ?? null;
  }

  const rawVolumeLabels = extracted.map((entry) => {
    const explicit =
      entry.fromTitle.volumeLabel ??
      entry.fromWork.volumeLabel ??
      (isSimilar
        ? inferLabelFromSuffix(entry.item.title, suggestedBookshelfName)
        : null);
    if (explicit) return explicit;
    const suggested = entry.item.suggestedNumberLabel.trim();
    return suggested || null;
  });

  const volumeLabels = deduplicateVolumeLabels(rawVolumeLabels);

  return {
    isSimilar,
    suggestedBookshelfName,
    matchedWorkUid: resolvedMatchedWorkUid,
    volumeLabels,
  };
}
