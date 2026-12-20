export interface EpubStripOptions {
  enabled: boolean;
  customPatterns: string[];
}

export interface TitleCleanResult {
  cleaned: string;
  raw: string;
  strippedTags: string[];
}

export interface DerivedEpubTarget {
  suggestedWorkTitle: string;
  suggestedUnitTitle: string;
  suggestedNumberLabel: string;
  suggestedUnitKind: "volume" | "chapter";
}

export const DEFAULT_EPUB_STRIP_OPTIONS: EpubStripOptions = {
  enabled: true,
  customPatterns: [],
};

export const SAMPLE_TAGGED_EPUB_TITLE =
  "転生したらスライムだった件 第12巻【電子特典付き】 (GCノベルズ)";

const OPENING_TO_CLOSING: Record<string, string> = {
  "【": "】",
  "〔": "〕",
  "［": "］",
  "[": "]",
  "(": ")",
  "（": "）",
  "〈": "〉",
  "《": "》",
  "『": "』",
  "「": "」",
};

const CONSERVATIVE_QUOTE_OPENERS = new Set(["『", "「", "〈", "《"]);

const PROTECTED_NON_TAGS = new Set([
  "上",
  "中",
  "下",
  "前",
  "後",
  "前編",
  "後編",
  "前篇",
  "後篇",
  "完",
  "完結",
  "外伝",
  "番外編",
  "特別編",
  "小説",
  "コミック",
  "漫画",
  "原作",
  "続",
]);

const NUMERIC_OR_VOL_RE =
  /^(?:第?\d{1,4}(?:巻|話)?|vol\.?\s*\d{1,4}|#?\d{1,4})$/;

const EXPLICIT_BONUS_OR_STORE_SUBSTRINGS = [
  "電子特典",
  "電子限定",
  "電子書籍限定",
  "電子版",
  "電子書籍",
  "電書",
  "特典付き",
  "特典付",
  "限定特典",
  "店舗特典",
  "書店特典",
  "購入特典",
  "予約特典",
  "早期特典",
  "初回特典",
  "特別特典",
  "巻末特典",
  "デジタル特典",
  "有償特典",
  "特典ss",
  "ss付き",
  "ss付",
  "ショートストーリー付き",
  "小冊子付き",
  "小冊子付",
  "イラスト付き",
  "描き下ろし",
  "書き下ろし",
  "ペーパー付き",
  "おまけ付き",
  "おまけ付",
  "カバー下収録",
  "試し読み",
  "試読",
  "無料版",
  "無料公開",
  "期間限定",
  "合本版",
  "合冊版",
  "分冊版",
  "単話版",
  "連載版",
  "マイクロ版",
  "デジタル版",
  "フルカラー版",
  "モノクロ版",
  "電子単行本",
  "book☆walker",
  "bookwalker",
  "kindle",
  "dmm限定",
  "dmmブックス",
  "dmm電子",
  "楽天kobo",
  "楽天ブックス",
  "booklive",
  "ebookjapan",
  "コミックシーモア",
  "アニメイト特典",
  "メロンブックス特典",
  "ゲーマーズ特典",
  "とらのあな特典",
  "アニメ化記念",
  "フェア",
];

const CONSERVATIVE_QUOTE_TAGS = new Set([
  "単話",
  "合本",
  "分冊",
  "特典",
  "限定版",
  "特装版",
  "新装版",
  "完全版",
]);

const EXACT_PUBLISHERS_IMPRINTS_AND_EDITIONS = new Set([
  "kadokawa",
  "角川",
  "角川書店",
  "富士見書房",
  "エンターブレイン",
  "メディアファクトリー",
  "アスキー・メディアワークス",
  "集英社",
  "shueisha",
  "講談社",
  "kodansha",
  "小学館",
  "shogakukan",
  "白泉社",
  "hakusensha",
  "秋田書店",
  "芳文社",
  "竹書房",
  "一迅社",
  "ichijinsha",
  "新潮社",
  "光文社",
  "文藝春秋",
  "徳間書店",
  "双葉社",
  "扶桑社",
  "幻冬舎",
  "宝島社",
  "早川書房",
  "東京創元社",
  "河出書房新社",
  "sbクリエイティブ",
  "sb creative",
  "オーバーラップ",
  "overlap",
  "ホビージャパン",
  "hobby japan",
  "アルファポリス",
  "alphapolis",
  "アース・スター",
  "アーススター",
  "マイクロマガジン社",
  "フロンティアワークス",
  "リイド社",
  "日本文芸社",
  "中央公論新社",
  "スクウェア・エニックス",
  "square enix",
  "toブックス",
  "to books",
  "ツギクル",
  "ツギクルブックス",
  "mfc",
  "mfブックス",
  "カドカワbooks",
  "電撃の新文芸",
  "電撃コミックスnext",
  "ドラゴンノベルス",
  "gcノベルズ",
  "hjノベルス",
  "mノベルス",
  "dreノベルス",
  "sqexノベル",
  "kcデラックス",
  "kcdx",
  "kc",
  "kdp",
  "kobo",
  "dmm",
  "ebj",
  "cmoa",
  "renta",
  "dlsite",
  "fanza",
  "ピッコマ",
  "piccoma",
  "めちゃコミック",
  "lineマンガ",
  "アニメイト",
  "animate",
  "メロンブックス",
  "melonbooks",
  "ゲーマーズ",
  "gamers",
  "とらのあな",
  "toranoana",
  "ガガガ",
  "gaノベル",
  "ファンタジア",
  "新装版",
  "新装",
  "完全版",
  "愛蔵版",
  "文庫版",
  "普及版",
  "特装版",
  "限定版",
  "通常版",
  "決定版",
  "改訂版",
  "増補版",
  "廉価版",
  "デラックス版",
  "豪華版",
  "デジタル",
  "digital",
  "digital edition",
  "electronic edition",
  "ebook edition",
  "単話",
  "プチキス",
  "特典",
]);

const IMPRINT_SUFFIX_RE =
  /^(?:.{1,24}(?:文庫(?:\s*[a-z0-9]{1,3})?|ノベルズ|ノベルス|ノベル|ブックス|コミックス|新書|選書|books|novels|comics|publishing|publishers|shobo|shoten))$/;

const TRAILING_UNBRACKETED_BONUS_RE =
  /[\s\u3000]+(?:電子(?:書籍)?(?:限定)?特典(?:付き|付)?|電子限定(?:特典(?:付き|付)?)?|BOOK☆WALKER限定(?:特典付き)?|Kindle限定(?:特典付き)?|DMM限定(?:特典付き)?)$/i;

export function normalizeForTagMatch(raw: string): string {
  let out = "";
  let prevSpace = false;
  for (const ch of raw) {
    const code = ch.codePointAt(0) ?? 0;
    const mapped =
      ch === "\u3000" || ch === "\t" || ch === "\n" || ch === "\r"
        ? " "
        : code >= 0xff01 && code <= 0xff5e
          ? String.fromCodePoint(code - 0xfee0)
          : ch;
    if (/\s/.test(mapped)) {
      if (out.length > 0 && !prevSpace) {
        out += " ";
        prevSpace = true;
      }
    } else {
      out += mapped.toLowerCase();
      prevSpace = false;
    }
  }
  return out.trim();
}

function stripCorpAffixes(raw: string): string {
  let s = normalizeForTagMatch(raw);
  for (const prefix of ["株式会社", "有限会社", "合同会社", "(株)", "（株）"]) {
    if (s.startsWith(prefix)) {
      s = s.slice(prefix.length).trim();
    }
  }
  for (const suffix of [
    "株式会社",
    "有限会社",
    "合同会社",
    "co., ltd.",
    "co.,ltd.",
    "inc.",
  ]) {
    if (s.endsWith(suffix)) {
      s = s.slice(0, s.length - suffix.length).trim();
    }
  }
  return s.trim();
}

function matchesBuiltinEpubTag(
  openCh: string,
  inner: string,
  publisherHint?: string | null,
): boolean {
  const trimmed = inner.trim();
  if (!trimmed || [...trimmed].length > 80) {
    return false;
  }
  const norm = normalizeForTagMatch(trimmed);
  if (!norm || PROTECTED_NON_TAGS.has(norm) || NUMERIC_OR_VOL_RE.test(norm)) {
    return false;
  }

  if (publisherHint) {
    const pubClean = stripCorpAffixes(publisherHint);
    const tagClean = stripCorpAffixes(norm);
    if ([...pubClean].length >= 2 && tagClean === pubClean) {
      return true;
    }
  }

  if (EXPLICIT_BONUS_OR_STORE_SUBSTRINGS.some((kw) => norm.includes(kw))) {
    return true;
  }

  if (CONSERVATIVE_QUOTE_OPENERS.has(openCh)) {
    return CONSERVATIVE_QUOTE_TAGS.has(norm);
  }

  if (EXACT_PUBLISHERS_IMPRINTS_AND_EDITIONS.has(norm)) {
    return true;
  }

  return IMPRINT_SUFFIX_RE.test(norm);
}

interface BracketSpan {
  start: number;
  end: number;
  openCh: string;
  full: string;
  inner: string;
}

function scanOuterBracketSpans(s: string): BracketSpan[] {
  const spans: BracketSpan[] = [];
  let i = 0;
  while (i < s.length) {
    const cp = s.codePointAt(i) ?? 0;
    const openCh = String.fromCodePoint(cp);
    const closeCh = OPENING_TO_CLOSING[openCh];
    if (!closeCh) {
      i += openCh.length;
      continue;
    }
    let depth = 1;
    const innerStart = i + openCh.length;
    let j = innerStart;
    let foundInnerEnd = -1;
    let foundSpanEnd = -1;
    while (j < s.length) {
      const innerCp = s.codePointAt(j) ?? 0;
      const ch = String.fromCodePoint(innerCp);
      if (ch === openCh) {
        depth += 1;
      } else if (ch === closeCh) {
        depth -= 1;
        if (depth === 0) {
          foundInnerEnd = j;
          foundSpanEnd = j + ch.length;
          break;
        }
      }
      j += ch.length;
    }
    if (foundSpanEnd >= 0) {
      spans.push({
        start: i,
        end: foundSpanEnd,
        openCh,
        full: s.slice(i, foundSpanEnd),
        inner: s.slice(innerStart, foundInnerEnd),
      });
      i = foundSpanEnd;
    } else {
      i += openCh.length;
    }
  }
  return spans;
}

function removeTextRanges(
  input: string,
  ranges: Array<[number, number]>,
): string {
  if (ranges.length === 0) {
    return input.trim();
  }
  const sorted = [...ranges].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  let out = "";
  let cursor = 0;
  for (const [rawStart, rawEnd] of sorted) {
    const s = Math.max(cursor, Math.min(rawStart, input.length));
    const e = Math.max(s, Math.min(rawEnd, input.length));
    const seg = input.slice(cursor, s);
    if (seg.length > 0) {
      if (
        out.length > 0 &&
        /[\s\u3000]$/.test(out) &&
        /^[\s\u3000]/.test(seg)
      ) {
        out += seg.replace(/^[\s\u3000]+/, "");
      } else {
        out += seg;
      }
    }
    cursor = e;
  }
  if (cursor < input.length) {
    const seg = input.slice(cursor);
    if (out.length > 0 && /[\s\u3000]$/.test(out) && /^[\s\u3000]/.test(seg)) {
      out += seg.replace(/^[\s\u3000]+/, "");
    } else {
      out += seg;
    }
  }
  return out.trim();
}

export function cleanEpubTitle(
  rawTitle: string,
  publisherHint?: string | null,
  options: EpubStripOptions = DEFAULT_EPUB_STRIP_OPTIONS,
): TitleCleanResult {
  const raw = rawTitle.trim();
  if (!raw || !options.enabled) {
    return { cleaned: raw, raw, strippedTags: [] };
  }

  const customRegexes: RegExp[] = [];
  const customLiterals: string[] = [];
  for (const rawPat of options.customPatterns) {
    const trimmed = rawPat.trim();
    if (!trimmed) continue;
    if (trimmed.length > 2 && trimmed.startsWith("/") && trimmed.endsWith("/")) {
      const body = trimmed.slice(1, -1);
      try {
        customRegexes.push(new RegExp(body, "g"));
      } catch {
        // Invalid regex ignored cleanly
      }
    } else {
      customLiterals.push(trimmed);
    }
  }

  const strippedTags: string[] = [];
  let work = raw;

  const spans = scanOuterBracketSpans(work);
  const spanRanges: Array<[number, number]> = [];
  let strippedAtStart = false;
  let strippedAtEnd = false;

  for (const span of spans) {
    const normFull = normalizeForTagMatch(span.full);
    const normInner = normalizeForTagMatch(span.inner);
    const matchesCustom = customLiterals.some((lit) => {
      const normLit = normalizeForTagMatch(lit);
      return Boolean(normLit) && (normFull === normLit || normInner === normLit);
    });
    if (matchesCustom || matchesBuiltinEpubTag(span.openCh, span.inner, publisherHint)) {
      if (span.start === 0) strippedAtStart = true;
      if (span.end === work.length) strippedAtEnd = true;
      spanRanges.push([span.start, span.end]);
      strippedTags.push(span.full);
    }
  }

  if (spanRanges.length > 0) {
    work = removeTextRanges(work, spanRanges);
    if (strippedAtStart) {
      for (const sep of ["-", "－", "/", "／"]) {
        if (work.startsWith(sep)) {
          const rest = work.slice(sep.length);
          if (/^[\s\u3000]/.test(rest)) {
            work = rest.trimStart();
          }
        }
      }
    }
    if (strippedAtEnd) {
      for (const sep of ["-", "－", "/", "／"]) {
        if (work.endsWith(sep)) {
          const rest = work.slice(0, work.length - sep.length);
          if (/[\s\u3000]$/.test(rest)) {
            work = rest.trimEnd();
          }
        }
      }
    }
  }

  for (const re of customRegexes) {
    re.lastIndex = 0;
    const ranges: Array<[number, number]> = [];
    for (const match of work.matchAll(re)) {
      if (match.index === undefined) continue;
      const text = match[0].trim();
      if (!text || match[0].length === 0) continue;
      ranges.push([match.index, match.index + match[0].length]);
      strippedTags.push(text);
    }
    if (ranges.length > 0) {
      work = removeTextRanges(work, ranges);
    }
  }

  for (const lit of customLiterals) {
    const ranges: Array<[number, number]> = [];
    let pos = 0;
    while (pos <= work.length - lit.length) {
      const idx = work.indexOf(lit, pos);
      if (idx < 0) break;
      ranges.push([idx, idx + lit.length]);
      strippedTags.push(lit);
      pos = idx + lit.length;
    }
    if (ranges.length > 0) {
      work = removeTextRanges(work, ranges);
    }
  }

  const trailingMatch = TRAILING_UNBRACKETED_BONUS_RE.exec(work);
  if (trailingMatch && trailingMatch.index !== undefined) {
    const tagText = trailingMatch[0].trim();
    if (tagText) {
      strippedTags.push(tagText);
      work = work.slice(0, trailingMatch.index).trim();
    }
  }

  const finalCleaned = work.trim();
  if (!finalCleaned) {
    return { cleaned: raw, raw, strippedTags: [] };
  }

  return { cleaned: finalCleaned, raw, strippedTags };
}

export function deriveWorkAndUnitFromTitle(
  cleanedTitle: string,
  opfSeries: string | null | undefined,
  opfSeriesIndex: string | null | undefined,
  fileName: string,
  stripOptions: EpubStripOptions = DEFAULT_EPUB_STRIP_OPTIONS,
): DerivedEpubTarget {
  const rawStem = fileName
    .replace(/^.*[\\/]/, "")
    .replace(/\.[^.]+$/, "");
  const cleanedStem = cleanEpubTitle(rawStem, null, stripOptions).cleaned.trim();
  const fallbackStem = cleanedStem || "Untitled EPUB";
  const unitTitle = cleanedTitle.trim() || fallbackStem;

  const trimmedSeries = opfSeries?.trim();
  if (trimmedSeries) {
    const cleanedSeries = cleanEpubTitle(trimmedSeries, null, stripOptions).cleaned.trim();
    const num =
      opfSeriesIndex
        ?.trim()
        .replace(/\.0$/, "")
        .trim() || "1";
    if (cleanedSeries) {
      return {
        suggestedWorkTitle: cleanedSeries,
        suggestedUnitTitle: unitTitle,
        suggestedNumberLabel: num,
        suggestedUnitKind: "volume",
      };
    }
  }

  const kanMatch = /^(.+?)(?:[\s\u3000]*)(?:第\s*)?(\d{1,3})\s*(巻|話)$/.exec(
    unitTitle,
  );
  if (kanMatch) {
    const base = kanMatch[1].trim();
    if (base) {
      return {
        suggestedWorkTitle: base,
        suggestedUnitTitle: unitTitle,
        suggestedNumberLabel: kanMatch[2],
        suggestedUnitKind: kanMatch[3] === "話" ? "chapter" : "volume",
      };
    }
  }

  const parenMatch = /^(.+?)\s*[（(](?:vol\.?\s*)?(\d{1,3})[)）]$/i.exec(
    unitTitle,
  );
  if (parenMatch) {
    const base = parenMatch[1].trim();
    if (base) {
      return {
        suggestedWorkTitle: base,
        suggestedUnitTitle: unitTitle,
        suggestedNumberLabel: parenMatch[2],
        suggestedUnitKind: "volume",
      };
    }
  }

  const trailingNumMatch =
    /^(.+?)[\s\u3000]+(?:vol\.?\s*|#)?(\d{1,3})$/i.exec(unitTitle);
  if (trailingNumMatch) {
    const base = trailingNumMatch[1].trim();
    const parsedNum = Number.parseInt(trailingNumMatch[2], 10);
    if (base && Number.isFinite(parsedNum) && parsedNum >= 1 && parsedNum <= 200) {
      return {
        suggestedWorkTitle: base,
        suggestedUnitTitle: unitTitle,
        suggestedNumberLabel: String(parsedNum),
        suggestedUnitKind: "volume",
      };
    }
  }

  const partMatch = /^(.+?)(?:[\s\u3000]+[（(]?|[（(])(上|中|下)[)）]?$/.exec(
    unitTitle,
  );
  if (partMatch) {
    const base = partMatch[1].trim();
    if (base) {
      return {
        suggestedWorkTitle: base,
        suggestedUnitTitle: unitTitle,
        suggestedNumberLabel: partMatch[2],
        suggestedUnitKind: "volume",
      };
    }
  }

  return {
    suggestedWorkTitle: unitTitle,
    suggestedUnitTitle: unitTitle,
    suggestedNumberLabel: "1",
    suggestedUnitKind: "volume",
  };
}
