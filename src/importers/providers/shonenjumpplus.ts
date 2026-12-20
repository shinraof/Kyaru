import { getMetaContent, parseHtml } from "../html";
import type {
  FetchTextFn,
  MetadataProvider,
  ProposedMetadata,
} from "../types";

export interface ShonenJumpPlusHtmlResult {
  title?: string;
  coverUrl?: string;
  rssUrl?: string;
}

export interface ShonenJumpPlusRssResult {
  description?: string;
  author?: string;
  pubDate?: string;
}

export function parseShonenJumpPlusHtml(
  html: string,
  sourceUrl: string,
): ShonenJumpPlusHtmlResult {
  const doc = parseHtml(html);
  const rawTitle =
    doc
      .querySelector(".series-header-title, h1")
      ?.textContent?.trim() ||
    getMetaContent(doc, "og:title")
      ?.replace(/\s*[-｜|]\s*少年ジャンプ[＋+].*$/, "")
      .trim() ||
    undefined;

  const imgEl = doc.querySelector(".series-header-image-wrapper img, .series-header-image");
  const coverUrl =
    imgEl?.getAttribute("src")?.trim() ||
    imgEl?.getAttribute("data-src")?.trim() ||
    getMetaContent(doc, "og:image")?.trim() ||
    undefined;

  const rawRssHref = doc
    .querySelector('link[rel="alternate"][type="application/rss+xml"]')
    ?.getAttribute("href")
    ?.trim();

  let rssUrl: string | undefined;
  if (rawRssHref) {
    try {
      rssUrl = new URL(rawRssHref, sourceUrl).toString();
    } catch {
      rssUrl = undefined;
    }
  }

  return { title: rawTitle, coverUrl, rssUrl };
}

export function parseShonenJumpPlusRss(xml: string): ShonenJumpPlusRssResult {
  const parser = new DOMParser();
  const doc = parser.parseFromString(xml, "text/xml");
  const description = doc.querySelector("channel > description")?.textContent?.trim() || undefined;
  const author = doc.querySelector("item > author")?.textContent?.trim() || undefined;
  const dates = Array.from(doc.querySelectorAll("item > pubDate"))
    .map((el) => (el.textContent ? new Date(el.textContent.trim()) : null))
    .filter((d): d is Date => d !== null && !Number.isNaN(d.getTime()));

  const pubDate =
    dates.length > 0
      ? new Date(Math.min(...dates.map((d) => d.getTime()))).toISOString().split("T")[0]
      : undefined;

  return { description, author, pubDate };
}

export const shonenjumpplusProvider: MetadataProvider = {
  id: "shonenjumpplus",
  label: "Shonen Jump+",
  sourceKey: "Source (Shonen Jump+)",
  supportsSearch: false,
  placeholder: "Paste Shonen Jump+ URL (e.g. https://shonenjumpplus.com/episode/...)",
  matchesUrl(url: string) {
    try {
      const u = new URL(url);
      if (u.protocol !== "https:" && u.protocol !== "http:") return false;
      const host = u.hostname.toLowerCase();
      return (
        (host === "shonenjumpplus.com" || host === "www.shonenjumpplus.com") &&
        (u.pathname.includes("/episode/") || u.pathname.includes("/volume/"))
      );
    } catch {
      return false;
    }
  },
  async search() {
    return [];
  },
  async fetchDetails(idOrUrl: string, fetchText: FetchTextFn) {
    const url = idOrUrl.trim();
    if (!shonenjumpplusProvider.matchesUrl(url)) {
      throw new Error("Paste a valid shonenjumpplus.com episode or volume URL");
    }
    const html = await fetchText(url, "GET");
    const parsed = parseShonenJumpPlusHtml(html, url);
    const extraData: Record<string, string> = {
      "Source (Shonen Jump+)": url,
    };
    let description: string | undefined;

    if (parsed.rssUrl) {
      try {
        const rssXml = await fetchText(parsed.rssUrl, "GET");
        const rss = parseShonenJumpPlusRss(rssXml);
        description = rss.description;
        if (rss.author) extraData["Author"] = rss.author;
        if (rss.pubDate) extraData["Publication Date"] = rss.pubDate;
      } catch {
        // Keep HTML fields even if RSS fails
      }
    }

    return {
      provider: "shonenjumpplus",
      providerLabel: "Shonen Jump+",
      sourceKey: "Source (Shonen Jump+)",
      sourceUrl: url,
      title: parsed.title,
      category: "Reading",
      subcategory: "Manga",
      language: "Japanese",
      description,
      coverUrl: parsed.coverUrl,
      extraData,
      tags: [],
      units: [],
      fieldSources: {},
    } satisfies ProposedMetadata;
  },
};
