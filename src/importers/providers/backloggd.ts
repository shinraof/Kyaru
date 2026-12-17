import type { CreateTagInput } from "../../services/types";
import { getMetaContent, parseHtml } from "../html";
import type {
  FetchTextFn,
  ImporterSearchHit,
  MetadataProvider,
  ProposedMetadata,
} from "../types";

export function extractBackloggdSlug(input: string): string | null {
  const trimmed = input.trim();
  const match = trimmed.match(/backloggd\.com\/games\/([^/?#]+)/i);
  if (match) return match[1];
  if (/^[a-z0-9][a-z0-9-]*$/i.test(trimmed)) return trimmed;
  return null;
}

export function parseBackloggdSearchHtml(html: string): ImporterSearchHit[] {
  const doc = parseHtml(html);
  const hits: ImporterSearchHit[] = [];
  const seen = new Set<string>();

  const links = Array.from(doc.querySelectorAll('a[href*="/games/"]'));
  for (const link of links) {
    const href = link.getAttribute("href") ?? "";
    const match = href.match(/^\/?games\/([^/?#]+)/);
    if (!match) continue;
    const slug = match[1];
    if (slug === "lib" || seen.has(slug)) continue;

    const card = link.closest(".game-cover, .card, .row, li") ?? link;
    const title =
      card.querySelector(".game-text-centered, h3, h2")?.textContent?.trim() ||
      link.getAttribute("title")?.trim() ||
      link.textContent?.trim() ||
      "";
    if (!title) continue;

    seen.add(slug);
    const img = card.querySelector("img");
    hits.push({
      provider: "backloggd",
      externalId: slug,
      title,
      subtitle: "Videogame",
      url: `https://www.backloggd.com/games/${slug}/`,
      coverUrl: img?.getAttribute("src") ?? undefined,
      category: "Playing",
      subcategory: "Videogame",
    });
  }

  return hits.slice(0, 12);
}

export function parseBackloggdDetailHtml(
  html: string,
  sourceUrl: string,
): ProposedMetadata {
  const doc = parseHtml(html);
  const title =
    doc.querySelector("h1")?.textContent?.trim() ||
    getMetaContent(doc, "og:title")?.replace(/\s*\|\s*Backloggd.*$/i, "").trim();

  const coverUrl = getMetaContent(doc, "og:image");
  const summaryEl = doc.querySelector(
    ".game-summary, #collapseSummary, [data-game-summary]",
  );
  const description =
    summaryEl?.textContent?.trim() || getMetaContent(doc, "og:description");

  const extraData: Record<string, string> = {
    "Source (Backloggd)": sourceUrl,
  };

  const platforms = Array.from(doc.querySelectorAll('a[href*="/platforms/"]'))
    .map((el) => el.textContent?.trim() ?? "")
    .filter(Boolean);
  if (platforms.length > 0) {
    extraData["Platforms"] = Array.from(new Set(platforms)).join(", ");
  }

  const developers = Array.from(doc.querySelectorAll('a[href*="/company/"]'))
    .map((el) => el.textContent?.trim() ?? "")
    .filter(Boolean);
  if (developers.length > 0) {
    extraData["Developer"] = Array.from(new Set(developers)).join(", ");
  }

  const releaseEl = doc.querySelector('a[href*="/released/"], .release-date');
  const releaseText = releaseEl?.textContent?.trim();
  if (releaseText) {
    extraData["Release Date"] = releaseText;
  }

  const genreNames = Array.from(doc.querySelectorAll('a[href*="/genres/"]'))
    .map((el) => el.textContent?.trim() ?? "")
    .filter(Boolean);
  const tags: CreateTagInput[] = Array.from(new Set(genreNames)).map((name) => ({
    namespace: "genre",
    name,
    color: "",
  }));

  return {
    provider: "backloggd",
    providerLabel: "Backloggd",
    sourceKey: "Source (Backloggd)",
    sourceUrl,
    title: title || undefined,
    category: "Playing",
    subcategory: "Videogame",
    language: "Japanese",
    description: description || undefined,
    coverUrl,
    extraData,
    tags,
    units: [],
    fieldSources: {},
  };
}

export const backloggdProvider: MetadataProvider = {
  id: "backloggd",
  label: "Backloggd",
  sourceKey: "Source (Backloggd)",
  supportsSearch: true,
  placeholder: "Search game or paste https://www.backloggd.com/games/<slug>/",
  matchesUrl(url: string) {
    return /backloggd\.com\/games\/[^/?#]+/i.test(url);
  },
  async search(query: string, fetchText: FetchTextFn) {
    const url = `https://www.backloggd.com/search/games/${encodeURIComponent(query.trim())}/`;
    const html = await fetchText(url, "GET");
    return parseBackloggdSearchHtml(html);
  },
  async fetchDetails(idOrUrl: string, fetchText: FetchTextFn) {
    const slug = extractBackloggdSlug(idOrUrl);
    if (!slug) {
      throw new Error("Invalid Backloggd game slug or URL");
    }
    const sourceUrl = `https://www.backloggd.com/games/${slug}/`;
    const html = await fetchText(sourceUrl, "GET");
    return parseBackloggdDetailHtml(html, sourceUrl);
  },
};
