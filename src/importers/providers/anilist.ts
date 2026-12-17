import type { CreateTagInput, MediaCategory } from "../../services/types";
import { stripHtmlTags } from "../html";
import type {
  FetchTextFn,
  ImporterSearchHit,
  MetadataProvider,
  ProposedMetadata,
} from "../types";

const ANILIST_GRAPHQL = "https://graphql.anilist.co";

interface AniListMedia {
  id: number;
  type?: "ANIME" | "MANGA";
  format?: string;
  title?: {
    native?: string | null;
    romaji?: string | null;
    english?: string | null;
  };
  description?: string | null;
  coverImage?: {
    extraLarge?: string | null;
    large?: string | null;
  } | null;
  episodes?: number | null;
  chapters?: number | null;
  volumes?: number | null;
  averageScore?: number | null;
  startDate?: {
    year?: number | null;
    month?: number | null;
    day?: number | null;
  } | null;
  genres?: string[] | null;
  tags?: Array<{
    name?: string;
    isMediaSpoiler?: boolean;
    rank?: number;
  }> | null;
  siteUrl?: string | null;
}

const SEARCH_QUERY = `
query ($search: String!) {
  Page(page: 1, perPage: 12) {
    media(search: $search, sort: SEARCH_MATCH) {
      id
      type
      format
      title { native romaji english }
      coverImage { large }
      episodes
      volumes
      siteUrl
    }
  }
}`;

const DETAIL_QUERY = `
query ($id: Int!) {
  Media(id: $id) {
    id
    type
    format
    title { native romaji english }
    description(asHtml: true)
    coverImage { extraLarge large }
    episodes
    chapters
    volumes
    averageScore
    startDate { year month day }
    genres
    tags { name isMediaSpoiler rank }
    siteUrl
  }
}`;

export function extractAniListId(input: string): number | null {
  const trimmed = input.trim();
  if (/^\d+$/.test(trimmed)) {
    return Number.parseInt(trimmed, 10);
  }
  const match = trimmed.match(/anilist\.co\/(?:anime|manga)\/(\d+)/i);
  return match ? Number.parseInt(match[1], 10) : null;
}

function mapAniListFormat(media: AniListMedia): {
  category: MediaCategory;
  subcategory: string;
} {
  if (media.format === "NOVEL") {
    return { category: "Reading", subcategory: "Light Novel" };
  }
  if (media.type === "MANGA" || media.format === "MANGA" || media.format === "ONE_SHOT") {
    return { category: "Reading", subcategory: "Manga" };
  }
  if (media.format === "MOVIE") {
    return { category: "Watching", subcategory: "Movie" };
  }
  return { category: "Watching", subcategory: "Anime" };
}

function formatAniListDate(d?: AniListMedia["startDate"]): string | undefined {
  if (!d?.year) return undefined;
  const y = String(d.year).padStart(4, "0");
  const m = d.month ? String(d.month).padStart(2, "0") : "01";
  const day = d.day ? String(d.day).padStart(2, "0") : "01";
  return `${y}-${m}-${day}`;
}

export function parseAniListSearchJson(jsonText: string): ImporterSearchHit[] {
  const parsed = JSON.parse(jsonText) as {
    data?: { Page?: { media?: AniListMedia[] } };
  };
  const items = parsed.data?.Page?.media ?? [];
  return items.map((m) => {
    const mapped = mapAniListFormat(m);
    const title =
      m.title?.native?.trim() ||
      m.title?.romaji?.trim() ||
      m.title?.english?.trim() ||
      `AniList #${m.id}`;
    const subParts: string[] = [mapped.subcategory];
    if (m.title?.romaji && m.title.romaji !== title) {
      subParts.push(m.title.romaji);
    }
    return {
      provider: "anilist",
      externalId: String(m.id),
      title,
      subtitle: subParts.join(" • "),
      url:
        m.siteUrl ||
        `https://anilist.co/${m.type === "MANGA" ? "manga" : "anime"}/${m.id}`,
      coverUrl: m.coverImage?.large ?? undefined,
      category: mapped.category,
      subcategory: mapped.subcategory,
    };
  });
}

export function parseAniListDetailJson(jsonText: string): ProposedMetadata {
  const parsed = JSON.parse(jsonText) as {
    data?: { Media?: AniListMedia };
  };
  const m = parsed.data?.Media;
  if (!m) {
    throw new Error("AniList media not found");
  }
  const mapped = mapAniListFormat(m);
  const title =
    m.title?.native?.trim() ||
    m.title?.romaji?.trim() ||
    m.title?.english?.trim() ||
    `AniList #${m.id}`;
  const sourceUrl =
    m.siteUrl ||
    `https://anilist.co/${m.type === "MANGA" ? "manga" : "anime"}/${m.id}`;

  const extraData: Record<string, string> = {
    "Source (AniList)": sourceUrl,
  };
  if (m.title?.romaji) extraData["Romaji Title"] = m.title.romaji;
  if (m.title?.english) extraData["English Title"] = m.title.english;
  const release = formatAniListDate(m.startDate);
  if (release) extraData["Release Date"] = release;
  if (typeof m.averageScore === "number") {
    extraData["AniList Score"] = `${m.averageScore}/100`;
  }

  const tags: CreateTagInput[] = [];
  for (const g of m.genres ?? []) {
    if (g.trim()) {
      tags.push({ namespace: "genre", name: g.trim(), color: "" });
    }
  }
  for (const t of m.tags ?? []) {
    if (t.name && !t.isMediaSpoiler && (t.rank ?? 0) >= 60) {
      tags.push({ namespace: "tag", name: t.name.trim(), color: "" });
    }
  }

  const unitCountTarget =
    mapped.category === "Watching"
      ? (m.episodes ?? undefined)
      : (m.volumes ?? m.chapters ?? undefined);

  return {
    provider: "anilist",
    providerLabel: "AniList",
    sourceKey: "Source (AniList)",
    sourceUrl,
    title,
    category: mapped.category,
    subcategory: mapped.subcategory,
    language: "Japanese",
    description: m.description ? stripHtmlTags(m.description) : undefined,
    coverUrl: m.coverImage?.extraLarge ?? m.coverImage?.large ?? undefined,
    unitCountTarget: unitCountTarget ?? undefined,
    extraData,
    tags,
    units: [],
    fieldSources: {},
  };
}

export const anilistProvider: MetadataProvider = {
  id: "anilist",
  label: "AniList",
  sourceKey: "Source (AniList)",
  supportsSearch: true,
  placeholder: "Search anime, manga, or light novel (or paste anilist.co URL)",
  matchesUrl(url: string) {
    return /anilist\.co\/(?:anime|manga)\/\d+/i.test(url);
  },
  async search(query: string, fetchText: FetchTextFn) {
    const body = JSON.stringify({
      query: SEARCH_QUERY,
      variables: { search: query.trim() },
    });
    const raw = await fetchText(ANILIST_GRAPHQL, "POST", body, {
      "Content-Type": "application/json",
      Accept: "application/json",
    });
    return parseAniListSearchJson(raw);
  },
  async fetchDetails(idOrUrl: string, fetchText: FetchTextFn) {
    const id = extractAniListId(idOrUrl);
    if (!id) {
      throw new Error("Invalid AniList ID or URL");
    }
    const body = JSON.stringify({
      query: DETAIL_QUERY,
      variables: { id },
    });
    const raw = await fetchText(ANILIST_GRAPHQL, "POST", body, {
      "Content-Type": "application/json",
      Accept: "application/json",
    });
    return parseAniListDetailJson(raw);
  },
};
