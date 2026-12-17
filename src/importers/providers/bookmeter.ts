import { getMetaContent, parseHtml } from "../html";
import type {
  FetchTextFn,
  ImporterSearchHit,
  MetadataProvider,
  ProposedMetadata,
} from "../types";

export function extractBookmeterId(input: string): string | null {
  const trimmed = input.trim();
  if (/^\d+$/.test(trimmed)) return trimmed;
  const match = trimmed.match(/bookmeter\.com\/books\/(\d+)/i);
  return match ? match[1] : null;
}

export function parseBookmeterSearchHtml(html: string): ImporterSearchHit[] {
  const doc = parseHtml(html);
  const hits: ImporterSearchHit[] = [];
  const seen = new Set<string>();

  const links = Array.from(doc.querySelectorAll('a[href*="/books/"]'));
  for (const link of links) {
    const href = link.getAttribute("href") ?? "";
    const match = href.match(/\/books\/(\d+)/);
    if (!match) continue;
    const id = match[1];
    if (seen.has(id)) continue;

    const card = link.closest(".group__book, .book-list__item, li, article") ?? link;
    const titleEl = card.querySelector(".detail__title a, .detail__title, h3, h2");
    const title = (titleEl?.textContent ?? link.textContent ?? "").trim();
    if (!title) continue;

    seen.add(id);
    const authorEl = card.querySelector(".detail__authors, .detail__author");
    const imgEl = card.querySelector("img");
    const cover = imgEl?.getAttribute("src") ?? imgEl?.getAttribute("data-src") ?? undefined;

    hits.push({
      provider: "bookmeter",
      externalId: id,
      title,
      subtitle: authorEl?.textContent?.trim() || "Book",
      url: `https://bookmeter.com/books/${id}`,
      coverUrl: cover,
      category: "Reading",
      subcategory: "Novel",
    });
  }

  return hits.slice(0, 12);
}

export function parseBookmeterDetailHtml(
  html: string,
  sourceUrl: string,
): ProposedMetadata {
  const doc = parseHtml(html);
  const titleEl = doc.querySelector("h1.inner__title, .header__inner h1, h1");
  const title =
    titleEl?.textContent?.trim() ||
    getMetaContent(doc, "og:title")?.replace(/\s*-\s*読書メーター.*$/, "").trim();

  const coverUrl =
    getMetaContent(doc, "og:image") ||
    doc.querySelector(".group__image img")?.getAttribute("src") ||
    undefined;

  const descEl = doc.querySelector(
    ".bm-details-side__summary, .group__book-description, .book-summary",
  );
  const description =
    descEl?.textContent?.trim() || getMetaContent(doc, "og:description");

  const extraData: Record<string, string> = {
    "Source (Bookmeter)": sourceUrl,
  };

  const authorEl = doc.querySelector(".header__authors a, .detail__authors");
  const author = authorEl?.textContent?.trim();
  if (author) {
    extraData["Author"] = author;
  }

  const sideItems = Array.from(
    doc.querySelectorAll(".bm-details-side__item, .bm-details-side li, dl div"),
  );
  for (const item of sideItems) {
    const text = item.textContent?.replace(/\s+/g, " ").trim() ?? "";
    if (!text) continue;
    const pageMatch = text.match(/(\d[\d,]*)\s*ページ/);
    if (pageMatch) {
      extraData["Pages"] = pageMatch[1].replace(/,/g, "");
    }
    const pubMatch = text.match(/出版社[:：]\s*(.+)$/);
    if (pubMatch) {
      extraData["Publisher"] = pubMatch[1].trim();
    }
    const dateMatch = text.match(/発売日[:：]\s*([\d/.-]+)/);
    if (dateMatch) {
      extraData["Release Date"] = dateMatch[1].replace(/\//g, "-");
    }
  }

  return {
    provider: "bookmeter",
    providerLabel: "Bookmeter",
    sourceKey: "Source (Bookmeter)",
    sourceUrl,
    title: title || undefined,
    category: "Reading",
    subcategory: "Novel",
    language: "Japanese",
    description: description || undefined,
    coverUrl,
    extraData,
    tags: [],
    units: [],
    fieldSources: {},
  };
}

export const bookmeterProvider: MetadataProvider = {
  id: "bookmeter",
  label: "Bookmeter",
  sourceKey: "Source (Bookmeter)",
  supportsSearch: true,
  placeholder: "Search Japanese book or paste https://bookmeter.com/books/<id>",
  matchesUrl(url: string) {
    return /bookmeter\.com\/books\/\d+/i.test(url);
  },
  async search(query: string, fetchText: FetchTextFn) {
    const url = `https://bookmeter.com/search?keyword=${encodeURIComponent(query.trim())}`;
    const html = await fetchText(url, "GET");
    return parseBookmeterSearchHtml(html);
  },
  async fetchDetails(idOrUrl: string, fetchText: FetchTextFn) {
    const id = extractBookmeterId(idOrUrl);
    if (!id) {
      throw new Error("Invalid Bookmeter book ID or URL");
    }
    const sourceUrl = `https://bookmeter.com/books/${id}`;
    const html = await fetchText(sourceUrl, "GET");
    return parseBookmeterDetailHtml(html, sourceUrl);
  },
};
