import { getMetaContent, parseHtml } from "../html";
import type {
  FetchTextFn,
  ImporterSearchHit,
  MetadataProvider,
  ProposedMetadata,
} from "../types";

const BOOKMETER_ORIGIN = "https://bookmeter.com";
const MAX_SEARCH_HITS = 12;
const DEFAULT_SEARCH_LIMIT = 20;

export const BOOKMETER_JSON_HEADERS: Record<string, string> = {
  Accept: "application/json, text/javascript, */*; q=0.01",
  "Accept-Language": "ja,en-US;q=0.9,en;q=0.8",
  "X-Requested-With": "XMLHttpRequest",
};

export const BOOKMETER_HTML_HEADERS: Record<string, string> = {
  Accept: "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
  "Accept-Language": "ja,en-US;q=0.9,en;q=0.8",
};

const PLACEHOLDER_COVER_RE =
  /(?:\/images\/common\/book\.png|\/book_image\/[^/]+\/0\/0\.png|no[_-]?image)/i;

const BOOK_HREF_ID_RE =
  /^(?:https?:\/\/(?:[a-z0-9-]+\.)?bookmeter\.com)?\/books\/(\d+)(?:\/?(?:[?#].*)?)$/i;

const BOOKMETER_OG_TITLE_SUFFIX_RE = /(?:｜[^｜]*)?\s*-\s*読書メーター.*$/;
const BOOKMETER_OG_DESC_PREFIX_RE = /^[\s\S]*?があるので安心。\s*/;
const BOOKMETER_OG_DESC_SUFFIX_RE =
  /\s*読書メーターに投稿された約?[\d,]+件\s*の感想・レビューで本の評判を確認、読書記録を管理することもできます。$/;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function asNonEmptyString(value: unknown): string | undefined {
  if (typeof value !== "string") return undefined;
  const trimmed = value.trim();
  return trimmed ? trimmed : undefined;
}

function asPositiveInt(value: unknown): number | undefined {
  if (typeof value === "number" && Number.isFinite(value) && value > 0) {
    return Math.round(value);
  }
  if (typeof value === "string") {
    const cleaned = value.replace(/,/g, "").trim();
    if (/^\d+$/.test(cleaned)) {
      const parsed = Number.parseInt(cleaned, 10);
      if (parsed > 0) return parsed;
    }
  }
  return undefined;
}

function normalizeBookmeterCoverUrl(
  raw: string | null | undefined,
): string | undefined {
  if (!raw) return undefined;
  const trimmed = raw.trim();
  if (!trimmed || /^data:/i.test(trimmed) || /^javascript:/i.test(trimmed)) {
    return undefined;
  }
  let resolved: string;
  if (trimmed.startsWith("//")) {
    resolved = `https:${trimmed}`;
  } else if (trimmed.startsWith("/")) {
    resolved = `${BOOKMETER_ORIGIN}${trimmed}`;
  } else if (/^https?:\/\//i.test(trimmed)) {
    resolved = trimmed;
  } else {
    return undefined;
  }
  if (PLACEHOLDER_COVER_RE.test(resolved)) {
    return undefined;
  }
  return resolved;
}

function extractCoverFromImg(img: Element | null | undefined): string | undefined {
  if (!img) return undefined;
  const candidates = [
    img.getAttribute("data-src"),
    img.getAttribute("data-original"),
    img.getAttribute("data-lazy-src"),
    img.getAttribute("src"),
  ];
  for (const candidate of candidates) {
    const normalized = normalizeBookmeterCoverUrl(candidate);
    if (normalized) return normalized;
  }
  return undefined;
}

function extractBookIdFromHref(href: string | null | undefined): string | null {
  if (!href) return null;
  const match = href.trim().match(BOOK_HREF_ID_RE);
  return match ? match[1] : null;
}

function extractTitleFromHrefQuery(href: string): string | undefined {
  try {
    const parsed = new URL(href, BOOKMETER_ORIGIN);
    return parsed.searchParams.get("title")?.trim() || undefined;
  } catch {
    return undefined;
  }
}

function formatSearchSubtitle(
  author?: string,
  pageCount?: number,
): string {
  const parts: string[] = [];
  if (author) parts.push(author);
  if (pageCount && pageCount > 0) parts.push(`${pageCount}p`);
  return parts.length > 0 ? parts.join(" · ") : "Book";
}

function extractAuthorsFromJsonItem(item: Record<string, unknown>): string | undefined {
  const names: string[] = [];
  const pushName = (raw: unknown) => {
    const text = asNonEmptyString(raw);
    if (!text) return;
    for (const piece of text.split(",")) {
      const cleaned = piece.trim();
      if (cleaned && !names.includes(cleaned)) {
        names.push(cleaned);
      }
    }
  };

  if (Array.isArray(item.author_and_roles)) {
    for (const entry of item.author_and_roles) {
      if (!isRecord(entry)) continue;
      if (isRecord(entry.author)) {
        pushName(entry.author.name);
      } else {
        pushName(entry.name);
      }
    }
  }

  if (Array.isArray(item.authors)) {
    for (const entry of item.authors) {
      if (typeof entry === "string") {
        pushName(entry);
      } else if (isRecord(entry)) {
        pushName(entry.name ?? (isRecord(entry.author) ? entry.author.name : undefined));
      }
    }
  }

  if (typeof item.author === "string") {
    pushName(item.author);
  } else if (isRecord(item.author)) {
    pushName(item.author.name);
  }

  return names.length > 0 ? names.join(", ") : undefined;
}

function jsonItemToSearchHit(rawItem: unknown): ImporterSearchHit | null {
  if (!isRecord(rawItem)) return null;
  const item = isRecord(rawItem.book) ? { ...rawItem, ...rawItem.book } : rawItem;

  let id: string | null = null;
  if (typeof item.id === "number" && Number.isInteger(item.id) && item.id > 0) {
    id = String(item.id);
  } else if (typeof item.id === "string" && /^\d+$/.test(item.id.trim())) {
    id = item.id.trim();
  }
  if (!id) {
    for (const field of [item.path, item.url, item.href]) {
      if (typeof field === "string") {
        const extracted = extractBookIdFromHref(field);
        if (extracted) {
          id = extracted;
          break;
        }
      }
    }
  }
  if (!id) return null;

  const title =
    asNonEmptyString(item.title) ??
    asNonEmptyString(item.name) ??
    asNonEmptyString(item.book_title);
  if (!title) return null;

  const author = extractAuthorsFromJsonItem(item);
  const pageCount =
    asPositiveInt(item.page) ??
    asPositiveInt(item.pages) ??
    asPositiveInt(item.page_count);
  const coverUrl =
    normalizeBookmeterCoverUrl(asNonEmptyString(item.image_url)) ??
    normalizeBookmeterCoverUrl(asNonEmptyString(item.cover_url)) ??
    normalizeBookmeterCoverUrl(asNonEmptyString(item.coverUrl)) ??
    normalizeBookmeterCoverUrl(asNonEmptyString(item.thumbnail_url)) ??
    normalizeBookmeterCoverUrl(asNonEmptyString(item.thumbnail)) ??
    normalizeBookmeterCoverUrl(asNonEmptyString(item.image));

  return {
    provider: "bookmeter",
    externalId: id,
    title,
    subtitle: formatSearchSubtitle(author, pageCount),
    url: `${BOOKMETER_ORIGIN}/books/${id}`,
    coverUrl,
    category: "Reading",
    subcategory: "Novel",
  };
}

function collectHitsFromJsonValue(
  parsed: unknown,
  hits: ImporterSearchHit[],
  seen: Set<string>,
): void {
  const pushHit = (candidate: unknown) => {
    const hit = jsonItemToSearchHit(candidate);
    if (!hit || seen.has(hit.externalId)) return;
    seen.add(hit.externalId);
    hits.push(hit);
  };

  if (Array.isArray(parsed)) {
    for (const entry of parsed) {
      pushHit(entry);
      if (hits.length >= MAX_SEARCH_HITS) return;
    }
    return;
  }

  if (!isRecord(parsed)) return;

  const arrayContainers: unknown[] = [
    parsed.resources,
    parsed.books,
    parsed.items,
    parsed.results,
  ];
  if (isRecord(parsed.data)) {
    arrayContainers.push(
      parsed.data.resources,
      parsed.data.books,
      parsed.data.items,
      parsed.data.results,
    );
  }

  let foundArray = false;
  for (const container of arrayContainers) {
    if (!Array.isArray(container)) continue;
    foundArray = true;
    for (const entry of container) {
      pushHit(entry);
      if (hits.length >= MAX_SEARCH_HITS) return;
    }
  }

  if (!foundArray) {
    // Handle single-book JSON objects (e.g. data-book="{...}" or JSON-LD Book)
    pushHit(parsed);
  }
}

function tryParseBookmeterJsonPayload(raw: string): {
  isJson: boolean;
  hits: ImporterSearchHit[];
} {
  const trimmed = raw.trim();
  if (!trimmed || (trimmed[0] !== "{" && trimmed[0] !== "[")) {
    return { isJson: false, hits: [] };
  }
  try {
    const parsed: unknown = JSON.parse(trimmed);
    const hits: ImporterSearchHit[] = [];
    const seen = new Set<string>();
    collectHitsFromJsonValue(parsed, hits, seen);
    return { isJson: true, hits: hits.slice(0, MAX_SEARCH_HITS) };
  } catch {
    return { isJson: false, hits: [] };
  }
}

export function extractBookmeterId(input: string): string | null {
  const trimmed = input.trim();
  if (/^\d+$/.test(trimmed)) return trimmed;
  const direct = extractBookIdFromHref(trimmed);
  if (direct) return direct;
  const fallback = trimmed.match(/bookmeter\.com\/books\/(\d+)/i);
  return fallback ? fallback[1] : null;
}

export function normalizeBookmeterQuery(raw: string): string {
  return raw.replace(/[\u3000\s]+/g, " ").trim();
}

export function simplifyBookmeterQuery(raw: string): string | null {
  const normalized = normalizeBookmeterQuery(raw);
  if (!normalized) return null;

  let cleaned = normalized
    .replace(/[【[][^】\]]*[】\]]/g, " ")
    .replace(/[（(][^）)]*[）)]/g, " ")
    .replace(/[〈《][^〉》]*[〉》]/g, " ")
    .replace(/\s+/g, " ")
    .trim();

  // Strip subtitle after common Japanese/Latin subtitle delimiters if a meaningful core precedes it.
  const subSplit = cleaned.split(/\s*(?:―|—|～|〜|：|:|\s-\s)\s*/);
  if (subSplit.length > 1 && subSplit[0].trim().length >= 2) {
    cleaned = subSplit[0].trim();
  }

  // If stripping brackets/subtitles didn't change the query, also try stripping trailing volume markers.
  if (cleaned === normalized) {
    const withoutVol = cleaned
      .replace(/\s*(?:第?\d+\s*巻|\d+\s*$|[上下中]\s*$)/, "")
      .trim();
    if (withoutVol.length >= 2) {
      cleaned = withoutVol;
    }
  }

  cleaned = cleaned.replace(/\s+/g, " ").trim();
  if (cleaned.length < 2 || cleaned === normalized) {
    return null;
  }
  return cleaned;
}

export function parseBookmeterSearchJson(raw: string): ImporterSearchHit[] {
  return tryParseBookmeterJsonPayload(raw).hits;
}

export function extractBookmeterLoadPath(html: string): string | null {
  const doc = parseHtml(html);
  const el =
    doc.querySelector(".react-generic-book-list[data-load-path]") ??
    doc.querySelector('[data-load-path*="/search"]') ??
    doc.querySelector('[data-load-path*="/books"]') ??
    doc.querySelector("[data-load-path]");
  const loadPath = el?.getAttribute("data-load-path")?.trim();
  if (!loadPath) return null;

  try {
    const url = new URL(loadPath, BOOKMETER_ORIGIN);
    if (!/(?:^|\.)bookmeter\.com$/i.test(url.hostname)) {
      return null;
    }
    if (!url.pathname.endsWith(".json") && !url.pathname.startsWith("/api/")) {
      url.pathname = `${url.pathname.replace(/\/+$/, "")}.json`;
    }
    if (!url.searchParams.has("offset")) {
      url.searchParams.set("offset", "0");
    }
    if (!url.searchParams.has("limit")) {
      url.searchParams.set("limit", String(DEFAULT_SEARCH_LIMIT));
    }
    return url.toString();
  } catch {
    return null;
  }
}

function collectUniqueAuthorsFromSelectors(
  container: ParentNode,
  selectors: readonly string[],
): string | undefined {
  const names: string[] = [];
  for (const selector of selectors) {
    const nodes = Array.from(container.querySelectorAll(selector));
    if (nodes.length === 0) continue;
    for (const node of nodes) {
      const text = node.textContent?.trim();
      if (!text) continue;
      for (const piece of text.split(",")) {
        const cleaned = piece.trim();
        if (cleaned && !names.includes(cleaned)) {
          names.push(cleaned);
        }
      }
    }
    if (names.length > 0) break;
  }
  return names.length > 0 ? names.join(", ") : undefined;
}

function extractAuthorsFromElement(container: ParentNode): string | undefined {
  return collectUniqueAuthorsFromSelectors(container, [
    ".detail__authors a",
    ".detail__author a",
    ".header__authors a",
    '[class*="author"] a',
    ".detail__authors",
    ".detail__author",
    '[class*="author"]',
  ]);
}

function extractDetailAuthors(doc: Document): string | undefined {
  return collectUniqueAuthorsFromSelectors(doc, [
    ".header__authors a",
    ".header__authors li",
    ".header__authors",
    ".detail__authors a",
    ".detail__authors",
  ]);
}

function extractPageCountFromElement(container: ParentNode): number | undefined {
  const explicitPageEl = container.querySelector(".detail__page");
  if (explicitPageEl) {
    const text = explicitPageEl.textContent?.replace(/\s+/g, " ").trim();
    const match = text?.match(/(\d[\d,]*)\s*(?:ページ|p\b)?/i);
    if (match) return asPositiveInt(match[1]);
  }
  const fallbackEl = container.querySelector('[class*="page"]');
  const fallbackText = fallbackEl?.textContent?.replace(/\s+/g, " ").trim();
  const fallbackMatch = fallbackText?.match(/(\d[\d,]*)\s*(?:ページ|p\b)/i);
  return fallbackMatch ? asPositiveInt(fallbackMatch[1]) : undefined;
}

function pickBestTitle(
  textTitle: string | undefined,
  altTitle: string | undefined,
  attrTitle: string | undefined,
  queryTitle: string | undefined,
): string | undefined {
  const cleanText = textTitle?.replace(/\s+/g, " ").trim() || undefined;
  const cleanAlt = altTitle?.replace(/\s+/g, " ").trim() || undefined;
  const cleanAttr = attrTitle?.replace(/\s+/g, " ").trim() || undefined;
  const cleanQuery = queryTitle?.replace(/\s+/g, " ").trim() || undefined;

  // Bookmeter truncates long .detail__title text with "…" / "..." while img[alt] keeps the full title.
  if (cleanText && /(?:…|\.{3})$/.test(cleanText)) {
    const prefix = cleanText.replace(/(?:…|\.{3})$/, "").trim();
    if (cleanAlt && cleanAlt.length > cleanText.length && (!prefix || cleanAlt.startsWith(prefix))) {
      return cleanAlt;
    }
    if (cleanAttr && cleanAttr.length > cleanText.length && (!prefix || cleanAttr.startsWith(prefix))) {
      return cleanAttr;
    }
  }

  return cleanText || cleanAttr || cleanAlt || cleanQuery;
}

function findSafeCardForLink(link: Element): Element {
  const candidate = link.closest(
    '.group__book, .book-list__item, [class*="book-list"] > li, li, article, tr',
  );
  if (!candidate) return link;

  // Ensure the container represents a single book card, not a page-level wrapper containing many books.
  const distinctIds = new Set<string>();
  for (const a of Array.from(candidate.querySelectorAll('a[href*="/books/"]'))) {
    const id = extractBookIdFromHref(a.getAttribute("href"));
    if (id) distinctIds.add(id);
    if (distinctIds.size > 1) {
      return link;
    }
  }
  return candidate;
}

export function parseBookmeterSearchHtml(html: string): ImporterSearchHit[] {
  const directJson = tryParseBookmeterJsonPayload(html);
  if (directJson.isJson) {
    return directJson.hits;
  }

  const doc = parseHtml(html);
  const hits: ImporterSearchHit[] = [];
  const seen = new Set<string>();

  // 1) Embedded JSON props / data attributes / JSON scripts.
  const jsonAttrNames = [
    "data-books",
    "data-resources",
    "data-props",
    "data-initial-state",
    "data-book",
  ];
  for (const attr of jsonAttrNames) {
    for (const el of Array.from(doc.querySelectorAll(`[${attr}]`))) {
      const val = el.getAttribute(attr);
      if (!val) continue;
      const parsed = tryParseBookmeterJsonPayload(val);
      if (parsed.isJson) {
        for (const hit of parsed.hits) {
          if (seen.has(hit.externalId)) continue;
          seen.add(hit.externalId);
          hits.push(hit);
          if (hits.length >= MAX_SEARCH_HITS) return hits;
        }
      }
    }
  }

  for (const script of Array.from(
    doc.querySelectorAll('script[type="application/json"], script[type="application/ld+json"]'),
  )) {
    const raw = script.textContent ?? "";
    const parsed = tryParseBookmeterJsonPayload(raw);
    if (parsed.isJson) {
      for (const hit of parsed.hits) {
        if (seen.has(hit.externalId)) continue;
        seen.add(hit.externalId);
        hits.push(hit);
        if (hits.length >= MAX_SEARCH_HITS) return hits;
      }
    }
  }
  if (hits.length > 0) {
    return hits.slice(0, MAX_SEARCH_HITS);
  }

  // 2) Structured Bookmeter HTML list cards.
  const cards = Array.from(
    doc.querySelectorAll(
      'li.group__book, li.book-list__item, .group__book, .book-list__item, li.sidebars.groups.book, .bm-book-lists > li, .book-list li',
    ),
  );
  for (const card of cards) {
    const bookLinks = Array.from(card.querySelectorAll('a[href*="/books/"]'));
    let id: string | null = null;
    let primaryHref = "";
    let primaryLink: Element | null = null;
    for (const a of bookLinks) {
      const candidateHref = a.getAttribute("href") ?? "";
      const candidateId = extractBookIdFromHref(candidateHref);
      if (candidateId) {
        id = candidateId;
        primaryHref = candidateHref;
        primaryLink = a;
        break;
      }
    }
    if (!id || seen.has(id)) continue;

    const titleEl = card.querySelector(
      '.detail__title a, .detail__title, [class*="title"] a, [class*="title"], h3, h2',
    );
    const imgEl =
      card.querySelector("img.cover__image, .book__thumbnail img, .thumbnail__cover img, img");
    const title = pickBestTitle(
      titleEl?.textContent ?? primaryLink?.textContent ?? undefined,
      imgEl?.getAttribute("alt") ?? undefined,
      titleEl?.getAttribute("title") ?? primaryLink?.getAttribute("title") ?? undefined,
      extractTitleFromHrefQuery(primaryHref),
    );
    if (!title) continue;

    seen.add(id);
    const author = extractAuthorsFromElement(card);
    const pageCount = extractPageCountFromElement(card);
    const cover = extractCoverFromImg(imgEl);

    hits.push({
      provider: "bookmeter",
      externalId: id,
      title,
      subtitle: formatSearchSubtitle(author, pageCount),
      url: `${BOOKMETER_ORIGIN}/books/${id}`,
      coverUrl: cover,
      category: "Reading",
      subcategory: "Novel",
    });
    if (hits.length >= MAX_SEARCH_HITS) {
      return hits;
    }
  }
  if (hits.length > 0) {
    return hits.slice(0, MAX_SEARCH_HITS);
  }

  // 3) General fallback: scan all anchors pointing directly to /books/<id>.
  const links = Array.from(doc.querySelectorAll('a[href*="/books/"]'));
  for (const link of links) {
    const href = link.getAttribute("href") ?? "";
    const id = extractBookIdFromHref(href);
    if (!id || seen.has(id)) continue;

    const card = findSafeCardForLink(link);
    const titleEl = card.querySelector(
      '.detail__title a, .detail__title, [class*="title"] a, [class*="title"], h3, h2',
    );
    const imgEl = link.querySelector("img") ?? card.querySelector("img");
    const title = pickBestTitle(
      titleEl?.textContent ?? link.textContent ?? undefined,
      imgEl?.getAttribute("alt") ?? undefined,
      link.getAttribute("title") ?? titleEl?.getAttribute("title") ?? undefined,
      extractTitleFromHrefQuery(href),
    );
    if (!title) continue;

    seen.add(id);
    const author = extractAuthorsFromElement(card);
    const pageCount = extractPageCountFromElement(card);
    const cover = extractCoverFromImg(imgEl);

    hits.push({
      provider: "bookmeter",
      externalId: id,
      title,
      subtitle: formatSearchSubtitle(author, pageCount),
      url: `${BOOKMETER_ORIGIN}/books/${id}`,
      coverUrl: cover,
      category: "Reading",
      subcategory: "Novel",
    });
    if (hits.length >= MAX_SEARCH_HITS) {
      break;
    }
  }

  return hits.slice(0, MAX_SEARCH_HITS);
}

function cleanOgTitle(raw: string | undefined): string | undefined {
  if (!raw) return undefined;
  const cleaned = raw
    .replace(BOOKMETER_OG_TITLE_SUFFIX_RE, "")
    .trim()
    .replace(/^『([\s\S]*)』$/, "$1")
    .trim();
  return cleaned || undefined;
}

function cleanOgDescription(raw: string | undefined): string | undefined {
  if (!raw) return undefined;
  const cleaned = raw
    .replace(BOOKMETER_OG_DESC_PREFIX_RE, "")
    .replace(BOOKMETER_OG_DESC_SUFFIX_RE, "")
    .trim();
  if (!cleaned || /^.*の感想・レビュー一覧です。$/.test(cleaned)) {
    return undefined;
  }
  return cleaned;
}

function normalizeReleaseDate(raw: string): string | undefined {
  const jpMatch = raw.match(/(\d{4})\s*年\s*(\d{1,2})\s*月\s*(\d{1,2})\s*日/);
  if (jpMatch) {
    return `${jpMatch[1]}-${jpMatch[2].padStart(2, "0")}-${jpMatch[3].padStart(2, "0")}`;
  }
  const slashMatch = raw.match(/(\d{4})[/. -](\d{1,2})[/. -](\d{1,2})/);
  if (slashMatch) {
    return `${slashMatch[1]}-${slashMatch[2].padStart(2, "0")}-${slashMatch[3].padStart(2, "0")}`;
  }
  const simpleMatch = raw.match(/([\d/.-]{4,})/);
  if (simpleMatch) {
    return simpleMatch[1].replace(/\//g, "-");
  }
  return undefined;
}

function extractBookJsonLd(doc: Document): Record<string, unknown> | null {
  for (const script of Array.from(
    doc.querySelectorAll('script[type="application/ld+json"]'),
  )) {
    const raw = script.textContent?.trim();
    if (!raw) continue;
    try {
      const parsed: unknown = JSON.parse(raw);
      const candidates = Array.isArray(parsed) ? parsed : [parsed];
      for (const entry of candidates) {
        if (!isRecord(entry)) continue;
        const typeVal = entry["@type"];
        if (
          typeVal === "Book" ||
          (Array.isArray(typeVal) && typeVal.includes("Book"))
        ) {
          return entry;
        }
      }
    } catch {
      // Ignore malformed JSON-LD blocks.
    }
  }
  return null;
}

function inferBookmeterSubcategory(bindingText: string | undefined): string {
  if (!bindingText) return "Novel";
  if (/ライトノベル|ラノベ/i.test(bindingText)) return "Light Novel";
  if (/コミック|マンガ|漫画/i.test(bindingText)) return "Manga";
  return "Novel";
}

export function parseBookmeterDetailHtml(
  html: string,
  sourceUrl: string,
): ProposedMetadata {
  const doc = parseHtml(html);
  const jsonLd = extractBookJsonLd(doc);

  const titleEl = doc.querySelector("h1.inner__title, .header__inner h1, h1");
  const title =
    titleEl?.textContent?.trim() ||
    cleanOgTitle(getMetaContent(doc, "og:title")) ||
    asNonEmptyString(jsonLd?.name) ||
    asNonEmptyString(jsonLd?.headline);

  const coverUrl =
    normalizeBookmeterCoverUrl(getMetaContent(doc, "og:image")) ||
    extractCoverFromImg(
      doc.querySelector("a.image__cover img, .group__image img, .book__thumbnail img"),
    ) ||
    normalizeBookmeterCoverUrl(
      typeof jsonLd?.image === "string"
        ? jsonLd.image
        : isRecord(jsonLd?.image)
          ? asNonEmptyString(jsonLd.image.url)
          : undefined,
    );

  const extraData: Record<string, string> = {
    "Source (Bookmeter)": sourceUrl,
  };

  // Authors (support multiple authors in <ul class="header__authors"> or JSON-LD fallback).
  const author =
    extractDetailAuthors(doc) ||
    (jsonLd ? extractAuthorsFromJsonItem(jsonLd) : undefined);
  if (author) {
    extraData["Author"] = author;
  }

  // Publisher & binding format from modern Bookmeter `.current-book-detail` block.
  const publisherEl = doc.querySelector(".current-book-detail__publisher");
  const publisherFromCurrent = publisherEl?.textContent
    ?.replace(/^出版社[:：]\s*/, "")
    .trim();
  if (publisherFromCurrent) {
    extraData["Publisher"] = publisherFromCurrent;
  }

  const bindingEl = doc.querySelector(".current-book-detail__binding-name");
  const bindingText = bindingEl?.textContent?.replace(/^形式[:：]\s*/, "").trim();
  const subcategory = inferBookmeterSubcategory(bindingText);

  // Extract structured <dt>/<dd> pairs (live Bookmeter uses dt.bm-details-side__title + dd.bm-details-side__item).
  let synopsisFromDl: string | undefined;
  for (const dt of Array.from(doc.querySelectorAll("dt.bm-details-side__title, dl dt"))) {
    const label = dt.textContent?.replace(/\s+/g, " ").trim() ?? "";
    const dd = dt.nextElementSibling?.tagName.toLowerCase() === "dd"
      ? dt.nextElementSibling
      : null;
    if (!dd) continue;

    const ddText = dd.textContent?.replace(/\s+/g, " ").trim() ?? "";
    if (!ddText) continue;

    if (label === "ページ数" && !extraData["Pages"]) {
      const m = ddText.match(/(\d[\d,]*)/);
      if (m) extraData["Pages"] = m[1].replace(/,/g, "");
    } else if (label === "出版社" && !extraData["Publisher"]) {
      extraData["Publisher"] = ddText.replace(/^出版社[:：]\s*/, "").trim();
    } else if ((label === "発売日" || label === "出版日") && !extraData["Release Date"]) {
      const normalizedDate = normalizeReleaseDate(ddText);
      if (normalizedDate) extraData["Release Date"] = normalizedDate;
    } else if (label === "ISBN" && !extraData["ISBN"]) {
      const isbn = ddText.match(/[0-9X-]{10,17}/i);
      if (isbn) extraData["ISBN"] = isbn[0];
    } else if (label === "あらすじ" && !synopsisFromDl) {
      const defaultSummary = dd.querySelector(".book-summary__default");
      const text = (defaultSummary?.textContent ?? ddText)
        .replace(/あらすじ・内容をもっと見る\s*$/, "")
        .trim();
      if (text) synopsisFromDl = text;
    }
  }

  // Legacy / flat side-item scanning for pages, publisher, release date, ISBN.
  const sideItems = Array.from(
    doc.querySelectorAll(
      ".bm-details-side__item, .bm-details-side li, .current-book-detail p, dl div",
    ),
  );
  for (const item of sideItems) {
    const text = item.textContent?.replace(/\s+/g, " ").trim() ?? "";
    if (!text) continue;
    if (!extraData["Pages"]) {
      const pageMatch = text.match(/(\d[\d,]*)\s*ページ/);
      if (pageMatch) {
        extraData["Pages"] = pageMatch[1].replace(/,/g, "");
      }
    }
    if (!extraData["Publisher"]) {
      const pubMatch = text.match(/出版社[:：]\s*(.+)$/);
      if (pubMatch) {
        extraData["Publisher"] = pubMatch[1].trim();
      }
    }
    if (!extraData["Release Date"]) {
      const dateMatch = text.match(/(?:発売日|出版日)[:：]\s*(.+)$/);
      if (dateMatch) {
        const normalizedDate = normalizeReleaseDate(dateMatch[1]);
        if (normalizedDate) extraData["Release Date"] = normalizedDate;
      }
    }
    if (!extraData["ISBN"]) {
      const isbnMatch = text.match(/ISBN[:：]\s*([0-9X-]{10,17})/i);
      if (isbnMatch) {
        extraData["ISBN"] = isbnMatch[1];
      }
    }
  }

  // JSON-LD fallbacks for Pages / Publisher / Release Date / ISBN.
  if (!extraData["Pages"]) {
    const ldPages = asPositiveInt(jsonLd?.numberOfPages);
    if (ldPages) extraData["Pages"] = String(ldPages);
  }
  if (!extraData["Publisher"] && jsonLd?.publisher) {
    const pubName =
      typeof jsonLd.publisher === "string"
        ? asNonEmptyString(jsonLd.publisher)
        : isRecord(jsonLd.publisher)
          ? asNonEmptyString(jsonLd.publisher.name)
          : undefined;
    if (pubName) extraData["Publisher"] = pubName;
  }
  if (!extraData["Release Date"] && typeof jsonLd?.datePublished === "string") {
    const normalizedDate = normalizeReleaseDate(jsonLd.datePublished);
    if (normalizedDate) extraData["Release Date"] = normalizedDate;
  }
  if (!extraData["ISBN"] && typeof jsonLd?.isbn === "string") {
    const isbn = jsonLd.isbn.trim();
    if (isbn) extraData["ISBN"] = isbn;
  }

  // Series link if present.
  const seriesEl = doc.querySelector('.group__series a, .detail__series a, a[href^="/series/"]');
  const seriesName = seriesEl?.textContent?.trim();
  if (seriesName) {
    extraData["Series"] = seriesName;
  }

  // Description priority: explicit synopsis DOM -> <dt>あらすじ</dt> -> cleaned og:description / meta description -> JSON-LD.
  const descEl = doc.querySelector(
    ".book-summary__default, .bm-details-side__summary, .group__book-description, .book-summary",
  );
  const description =
    descEl?.textContent?.trim() ||
    synopsisFromDl ||
    cleanOgDescription(getMetaContent(doc, "og:description")) ||
    cleanOgDescription(getMetaContent(doc, "description")) ||
    asNonEmptyString(jsonLd?.description);

  // Explicit book genre/tag elements (avoiding general navigation links).
  const tags: ProposedMetadata["tags"] = [];
  const seenTags = new Set<string>();
  for (const tagEl of Array.from(
    doc.querySelectorAll(".book-tags a, .detail__genres a, .bm-book-tags a"),
  )) {
    const name = tagEl.textContent?.trim();
    if (!name || seenTags.has(name)) continue;
    seenTags.add(name);
    tags.push({ namespace: "genre", name, color: "" });
  }

  return {
    provider: "bookmeter",
    providerLabel: "Bookmeter",
    sourceKey: "Source (Bookmeter)",
    sourceUrl,
    title: title || undefined,
    category: "Reading",
    subcategory,
    language: "Japanese",
    description: description || undefined,
    coverUrl,
    extraData,
    tags,
    units: [],
    fieldSources: {},
  };
}

async function searchBookmeterForQuery(
  query: string,
  fetchText: FetchTextFn,
  state: { succeeded: boolean; lastError: unknown; triedUrls: Set<string> },
): Promise<ImporterSearchHit[]> {
  const encoded = encodeURIComponent(query);

  const tryJsonEndpoint = async (
    url: string,
  ): Promise<{ ok: boolean; isJson: boolean; hits: ImporterSearchHit[] }> => {
    if (state.triedUrls.has(url)) {
      return { ok: false, isJson: false, hits: [] };
    }
    state.triedUrls.add(url);
    try {
      const raw = await fetchText(url, "GET", undefined, BOOKMETER_JSON_HEADERS);
      state.succeeded = true;
      const parsed = tryParseBookmeterJsonPayload(raw);
      if (parsed.isJson) {
        return { ok: true, isJson: true, hits: parsed.hits };
      }
      // Some proxies or server changes may return HTML even on a .json URL.
      return { ok: true, isJson: false, hits: parseBookmeterSearchHtml(raw) };
    } catch (err) {
      state.lastError = err;
      return { ok: false, isJson: false, hits: [] };
    }
  };

  // 1) Primary Bookmeter JSON search endpoint (default type = japanese_v2).
  const primaryJsonUrl = `${BOOKMETER_ORIGIN}/search.json?keyword=${encoded}&offset=0&limit=${DEFAULT_SEARCH_LIMIT}`;
  const primary = await tryJsonEndpoint(primaryJsonUrl);
  if (primary.hits.length > 0) {
    return primary.hits;
  }

  // 2) Bookmeter's default japanese_v2 omits Kindle and some print titles;
  // when search.json succeeded with 0 hits, try legacy japanese and kindle types.
  if (primary.ok && primary.isJson) {
    for (const searchType of ["japanese", "kindle"] as const) {
      const typedUrl = `${BOOKMETER_ORIGIN}/search.json?type=${searchType}&keyword=${encoded}&offset=0&limit=${DEFAULT_SEARCH_LIMIT}`;
      const typed = await tryJsonEndpoint(typedUrl);
      if (typed.hits.length > 0) {
        return typed.hits;
      }
    }
  }

  // 3) Fallback to Bookmeter HTML search page (handles server-rendered markup and dynamic data-load-path).
  const htmlUrl = `${BOOKMETER_ORIGIN}/search?keyword=${encoded}`;
  if (!state.triedUrls.has(htmlUrl)) {
    state.triedUrls.add(htmlUrl);
    try {
      const html = await fetchText(htmlUrl, "GET", undefined, BOOKMETER_HTML_HEADERS);
      state.succeeded = true;
      const htmlHits = parseBookmeterSearchHtml(html);
      if (htmlHits.length > 0) {
        return htmlHits;
      }

      const loadPathUrl = extractBookmeterLoadPath(html);
      if (loadPathUrl && !state.triedUrls.has(loadPathUrl)) {
        const dynamic = await tryJsonEndpoint(loadPathUrl);
        if (dynamic.hits.length > 0) {
          return dynamic.hits;
        }
      }
    } catch (err) {
      state.lastError = err;
    }
  }

  return [];
}

export const bookmeterProvider: MetadataProvider = {
  id: "bookmeter",
  label: "Bookmeter",
  sourceKey: "Source (Bookmeter)",
  supportsSearch: true,
  placeholder: "Search Japanese book or paste https://bookmeter.com/books/<id>",
  matchesUrl(url: string) {
    return /bookmeter\.com\/books\/\d+(?:\/?(?:[?#].*)?)$/i.test(url.trim());
  },
  async search(query: string, fetchText: FetchTextFn) {
    const normalized = normalizeBookmeterQuery(query);
    if (!normalized) return [];

    const state = {
      succeeded: false,
      lastError: null as unknown,
      triedUrls: new Set<string>(),
    };

    const hits = await searchBookmeterForQuery(normalized, fetchText, state);
    if (hits.length > 0) {
      return hits;
    }

    if (state.succeeded) {
      const simplified = simplifyBookmeterQuery(normalized);
      if (simplified) {
        const fallbackHits = await searchBookmeterForQuery(simplified, fetchText, state);
        if (fallbackHits.length > 0) {
          return fallbackHits;
        }
      }
      return [];
    }

    if (state.lastError) {
      throw state.lastError;
    }
    return [];
  },
  async fetchDetails(idOrUrl: string, fetchText: FetchTextFn) {
    const id = extractBookmeterId(idOrUrl);
    if (!id) {
      throw new Error("Invalid Bookmeter book ID or URL");
    }
    const sourceUrl = `${BOOKMETER_ORIGIN}/books/${id}`;
    const html = await fetchText(sourceUrl, "GET", undefined, BOOKMETER_HTML_HEADERS);
    return parseBookmeterDetailHtml(html, sourceUrl);
  },
};

