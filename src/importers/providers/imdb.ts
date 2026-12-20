import type { CreateTagInput } from "../../services/types";
import { getMetaContent, parseHtml } from "../html";
import type {
  FetchTextFn,
  MetadataProvider,
  ProposedMetadata,
} from "../types";

const IMDB_GRAPHQL_ENDPOINT = "https://caching.graphql.imdb.com/";
const IMDB_TITLE_QUERY = `
query TitleMetadata($id: ID!) {
    title(id: $id) {
        id
        titleText { text }
        titleType { id text }
        plot { plotText { plainText } }
        primaryImage { url }
        releaseYear { year }
        runtime { seconds }
        genres { genres { text } }
        ratingsSummary { aggregateRating }
        principalCredits {
            category { text }
            credits { name { nameText { text } } }
        }
    }
}`;

export function extractImdbId(input: string): string | null {
  const trimmed = input.trim();
  if (/^tt\d+$/i.test(trimmed)) return trimmed.toLowerCase();
  try {
    const u = new URL(trimmed);
    const match = /\/title\/(tt\d+)/i.exec(u.pathname);
    return match ? match[1].toLowerCase() : null;
  } catch {
    return null;
  }
}

export function parseIso8601Duration(raw: string): string | undefined {
  const match = /^PT(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?$/i.exec(raw.trim());
  if (!match) return undefined;
  const hours = Number.parseInt(match[1] ?? "0", 10);
  const mins = Number.parseInt(match[2] ?? "0", 10);
  const secs = Number.parseInt(match[3] ?? "0", 10);
  const parts: string[] = [];
  if (hours > 0) parts.push(`${hours}h`);
  if (mins > 0) parts.push(`${mins}m`);
  if (secs > 0 && hours === 0 && mins === 0) parts.push(`${secs}s`);
  return parts.length > 0 ? parts.join(" ") : undefined;
}

function formatRuntimeFromSeconds(totalSeconds: number): string | undefined {
  if (!Number.isFinite(totalSeconds) || totalSeconds <= 0) return undefined;
  const totalMinutes = Math.round(totalSeconds / 60);
  const hours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  const parts: string[] = [];
  if (hours > 0) parts.push(`${hours}h`);
  if (minutes > 0) parts.push(`${minutes}m`);
  return parts.length > 0 ? parts.join(" ") : undefined;
}

function inferImdbSubcategory(
  rawType: string,
  genres: string[],
  languageHint: string,
): string {
  const t = rawType.toLowerCase();
  const isAnimation = genres.some((g) => g.toLowerCase() === "animation");
  const isJapanese = languageHint.toLowerCase().includes("japanese") || languageHint.toLowerCase() === "jp" || languageHint.toLowerCase() === "ja";
  if (t.includes("series") || t.includes("episode")) {
    return isAnimation && isJapanese ? "Anime" : "Drama";
  }
  return "Movie";
}

function pushGenreTags(tags: CreateTagInput[], genres: string[]) {
  const seen = new Set(tags.map((t) => t.name.toLowerCase()));
  for (const g of genres) {
    const clean = g.trim();
    if (!clean || seen.has(clean.toLowerCase())) continue;
    seen.add(clean.toLowerCase());
    tags.push({ namespace: "genre", name: clean, color: "" });
  }
}

export function parseImdbDetailHtml(
  html: string,
  sourceUrl: string,
): ProposedMetadata {
  const doc = parseHtml(html);
  const extraData: Record<string, string> = {
    "Source (IMDb)": sourceUrl,
  };
  const tags: CreateTagInput[] = [];
  let title = "";
  let description = "";
  let coverUrl: string | undefined;
  let rawType = "";
  let languageHint = "";
  let genres: string[] = [];

  const supportedTypes = new Set(["Movie", "TVSeries", "TVMiniSeries", "TVEpisode"]);
  const scripts = Array.from(doc.querySelectorAll('script[type="application/ld+json"]'));
  for (const script of scripts) {
    try {
      const json = JSON.parse(script.textContent || "{}") as Record<string, unknown>;
      const typeVal = json["@type"];
      const matchedType =
        typeof typeVal === "string" && supportedTypes.has(typeVal)
          ? typeVal
          : Array.isArray(typeVal)
            ? (typeVal.find((v): v is string => typeof v === "string" && supportedTypes.has(v)) ?? "")
            : "";
      if (!matchedType) continue;

      rawType = matchedType;
      if (typeof json.name === "string") title = json.name.trim();
      if (typeof json.description === "string") description = json.description.trim();
      if (typeof json.image === "string") coverUrl = json.image.trim();
      if (typeof json.inLanguage === "string") languageHint = json.inLanguage;
      if (Array.isArray(json.countryOfOrigin)) {
        const countries = json.countryOfOrigin
          .map((c) => (typeof c === "object" && c && "name" in c ? String((c as { name: unknown }).name) : ""))
          .join(" ");
        if (!languageHint && /japan/i.test(countries)) languageHint = "Japanese";
      }

      if (json.director) {
        const dirs = Array.isArray(json.director) ? json.director : [json.director];
        const names = dirs
          .map((d) => (typeof d === "object" && d && "name" in d ? String((d as { name: unknown }).name).trim() : ""))
          .filter(Boolean);
        if (names.length > 0) extraData["Director"] = names.join(", ");
      }
      if (json.genre) {
        const rawGenres = Array.isArray(json.genre) ? json.genre : [json.genre];
        genres = rawGenres.map((g) => String(g).trim()).filter(Boolean);
        if (genres.length > 0) {
          extraData["Genres"] = genres.join(", ");
          pushGenreTags(tags, genres);
        }
      }
      if (typeof json.duration === "string") {
        const formatted = parseIso8601Duration(json.duration);
        if (formatted) extraData["Total Runtime"] = formatted;
      }
      if (typeof json.datePublished === "string") {
        const yearMatch = /^(\d{4})/.exec(json.datePublished);
        if (yearMatch) extraData["Release Year"] = yearMatch[1];
      }
      const agg = json.aggregateRating as Record<string, unknown> | undefined;
      if (agg && (typeof agg.ratingValue === "number" || typeof agg.ratingValue === "string")) {
        extraData["IMDb Rating"] = String(agg.ratingValue);
      }
      break;
    } catch {
      // skip malformed JSON-LD blocks
    }
  }

  if (!title) {
    title =
      getMetaContent(doc, "og:title")?.replace(/\s*-\s*IMDb\s*$/i, "").trim() ||
      doc.querySelector("h1")?.textContent?.trim() ||
      "";
  }
  if (!description) {
    description = getMetaContent(doc, "og:description")?.trim() || "";
  }
  if (!coverUrl) {
    coverUrl = getMetaContent(doc, "og:image")?.trim() || undefined;
  }

  return {
    provider: "imdb",
    providerLabel: "IMDb",
    sourceKey: "Source (IMDb)",
    sourceUrl,
    title: title || undefined,
    category: "Watching",
    subcategory: inferImdbSubcategory(rawType, genres, languageHint),
    language: /japan/i.test(languageHint) ? "Japanese" : undefined,
    description: description || undefined,
    coverUrl,
    extraData,
    tags,
    units: [],
    fieldSources: {},
  };
}

interface ImdbGraphQlTitle {
  titleText?: { text?: string };
  titleType?: { id?: string; text?: string };
  plot?: { plotText?: { plainText?: string } };
  primaryImage?: { url?: string };
  releaseYear?: { year?: number | string };
  runtime?: { seconds?: number };
  genres?: { genres?: Array<{ text?: string }> };
  ratingsSummary?: { aggregateRating?: number | string | null };
  principalCredits?: Array<{
    category?: { text?: string };
    credits?: Array<{ name?: { nameText?: { text?: string } } }>;
  }>;
}

export function parseImdbGraphQlJson(
  jsonText: string,
  sourceUrl: string,
): ProposedMetadata | null {
  const parsed = JSON.parse(jsonText) as { data?: { title?: ImdbGraphQlTitle | null } };
  const t = parsed.data?.title;
  if (!t) return null;

  const extraData: Record<string, string> = {
    "Source (IMDb)": sourceUrl,
  };
  const genres = (t.genres?.genres ?? [])
    .map((g) => g.text?.trim() ?? "")
    .filter(Boolean);
  const tags: CreateTagInput[] = [];
  if (genres.length > 0) {
    extraData["Genres"] = genres.join(", ");
    pushGenreTags(tags, genres);
  }
  if (t.releaseYear?.year !== undefined) {
    extraData["Release Year"] = String(t.releaseYear.year);
  }
  if (typeof t.runtime?.seconds === "number") {
    const rt = formatRuntimeFromSeconds(t.runtime.seconds);
    if (rt) extraData["Total Runtime"] = rt;
  }
  if (
    t.ratingsSummary?.aggregateRating !== undefined &&
    t.ratingsSummary.aggregateRating !== null
  ) {
    extraData["IMDb Rating"] = String(t.ratingsSummary.aggregateRating);
  }
  const directorGroup = (t.principalCredits ?? []).find((g) =>
    g.category?.text?.toLowerCase().includes("director"),
  );
  const directors = (directorGroup?.credits ?? [])
    .map((c) => c.name?.nameText?.text?.trim() ?? "")
    .filter(Boolean);
  if (directors.length > 0) {
    extraData["Director"] = directors.join(", ");
  }

  return {
    provider: "imdb",
    providerLabel: "IMDb",
    sourceKey: "Source (IMDb)",
    sourceUrl,
    title: t.titleText?.text?.trim() || undefined,
    category: "Watching",
    subcategory: inferImdbSubcategory(t.titleType?.id ?? t.titleType?.text ?? "", genres, ""),
    description: t.plot?.plotText?.plainText?.trim() || undefined,
    coverUrl: t.primaryImage?.url?.trim() || undefined,
    extraData,
    tags,
    units: [],
    fieldSources: {},
  };
}

export const imdbProvider: MetadataProvider = {
  id: "imdb",
  label: "IMDb",
  sourceKey: "Source (IMDb)",
  supportsSearch: false,
  placeholder: "Paste IMDb title URL (e.g. https://www.imdb.com/title/tt0245429/)",
  matchesUrl(url: string) {
    try {
      const u = new URL(url);
      const host = u.hostname.toLowerCase();
      return (
        (host === "imdb.com" || host === "www.imdb.com" || host === "m.imdb.com") &&
        /\/title\/tt\d+/i.test(u.pathname)
      );
    } catch {
      return false;
    }
  },
  async search() {
    return [];
  },
  async fetchDetails(idOrUrl: string, fetchText: FetchTextFn) {
    const id = extractImdbId(idOrUrl);
    if (!id) {
      throw new Error("Paste a valid IMDb title URL or tt-prefixed ID");
    }
    const sourceUrl = `https://www.imdb.com/title/${id}/`;
    let htmlMeta: ProposedMetadata | null = null;
    let htmlErr: unknown = null;

    try {
      const html = await fetchText(sourceUrl, "GET", undefined, {
        "User-Agent":
          "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
        "Accept-Language": "en-US,en;q=0.5",
      });
      htmlMeta = parseImdbDetailHtml(html, sourceUrl);
    } catch (err) {
      htmlErr = err;
    }

    const needsFallback =
      !htmlMeta ||
      !htmlMeta.description ||
      !htmlMeta.coverUrl ||
      Object.keys(htmlMeta.extraData).length <= 1;

    if (needsFallback) {
      try {
        const gqlText = await fetchText(
          IMDB_GRAPHQL_ENDPOINT,
          "POST",
          JSON.stringify({ query: IMDB_TITLE_QUERY, variables: { id } }),
          {
            Accept: "application/graphql+json, application/json",
            "Content-Type": "application/json",
            Origin: "https://www.imdb.com",
            Referer: "https://www.imdb.com/",
            "x-imdb-client-name": "imdb-web-next",
            "x-imdb-user-language": "en-US",
            "x-imdb-user-country": "US",
          },
        );
        const gqlMeta = parseImdbGraphQlJson(gqlText, sourceUrl);
        if (gqlMeta) {
          if (!htmlMeta) return gqlMeta;
          const mergedTags = [...htmlMeta.tags];
          const seen = new Set(mergedTags.map((t) => t.name.toLowerCase()));
          for (const tag of gqlMeta.tags) {
            if (!seen.has(tag.name.toLowerCase())) {
              seen.add(tag.name.toLowerCase());
              mergedTags.push(tag);
            }
          }
          return {
            ...htmlMeta,
            title: htmlMeta.title || gqlMeta.title,
            description: htmlMeta.description || gqlMeta.description,
            coverUrl: htmlMeta.coverUrl || gqlMeta.coverUrl,
            extraData: { ...gqlMeta.extraData, ...htmlMeta.extraData },
            tags: mergedTags,
          };
        }
      } catch {
        // Keep whatever HTML yielded
      }
    }

    if (
      htmlMeta &&
      (htmlMeta.description ||
        htmlMeta.coverUrl ||
        Object.keys(htmlMeta.extraData).length > 1)
    ) {
      return htmlMeta;
    }
    if (htmlErr instanceof Error) {
      throw htmlErr;
    }
    throw new Error("Could not extract metadata from IMDb.");
  },
};
