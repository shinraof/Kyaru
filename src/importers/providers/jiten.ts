import type {
  MediaCategory,
  UnitKind,
} from "../../services/types";
import { stripHtmlTags } from "../html";
import type {
  FetchTextFn,
  FieldProvenance,
  ImporterSearchHit,
  MetadataProvider,
  ProposedMetadata,
  ProposedUnit,
} from "../types";

export interface JitenDeckRecord {
  deckId: number;
  parentDeckId?: number | null;
  title?: string;
  originalTitle?: string;
  romajiTitle?: string;
  englishTitle?: string;
  mediaType?: number | string;
  description?: string;
  coverName?: string;
  characterCount?: number;
  wordCount?: number;
  uniqueWordCount?: number;
  uniqueKanjiCount?: number;
  difficulty?: number;
  difficultyAlgorithmic?: number;
  releaseDate?: string;
  children?: JitenDeckRecord[];
  subDecks?: JitenDeckRecord[];
}

export interface JitenDetailResponse {
  data?: {
    mainDeck?: JitenDeckRecord;
    subDecks?: JitenDeckRecord[];
  };
  mainDeck?: JitenDeckRecord;
  subDecks?: JitenDeckRecord[];
}

const JITEN_CDN = "https://cdn.jiten.moe";
const JITEN_API = "https://api.jiten.moe/api/media-deck";

export function extractJitenDeckId(input: string): string | null {
  const trimmed = input.trim();
  if (/^\d+$/.test(trimmed)) return trimmed;
  const match = trimmed.match(/jiten\.moe\/decks\/media\/(\d+)/i);
  return match ? match[1] : null;
}

export function jitenCoverUrl(coverName?: string): string | undefined {
  if (!coverName) return undefined;
  const trimmed = coverName.trim();
  if (!trimmed) return undefined;
  if (/^https?:\/\//i.test(trimmed)) return trimmed;
  return `${JITEN_CDN}/${trimmed.replace(/^\/+/, "")}`;
}

function mapJitenMediaType(mediaType: number | string | undefined): {
  category: MediaCategory;
  subcategory: string;
  unitKind: UnitKind;
} {
  const normalized = String(mediaType ?? "").toLowerCase();
  if (normalized === "1" || normalized.includes("anime")) {
    return { category: "Watching", subcategory: "Anime", unitKind: "episode" };
  }
  if (normalized === "2" || normalized.includes("drama")) {
    return { category: "Watching", subcategory: "Drama", unitKind: "episode" };
  }
  if (normalized === "3" || normalized.includes("movie")) {
    return { category: "Watching", subcategory: "Movie", unitKind: "part" };
  }
  if (normalized === "4" || (normalized.includes("novel") && !normalized.includes("visual"))) {
    return { category: "Reading", subcategory: "Novel", unitKind: "volume" };
  }
  if (normalized === "5" || normalized.includes("nonfiction")) {
    return { category: "Reading", subcategory: "NonFiction", unitKind: "volume" };
  }
  if (normalized === "6" || normalized.includes("webnovel")) {
    return { category: "Reading", subcategory: "WebNovel", unitKind: "chapter" };
  }
  if (normalized === "7" || normalized.includes("visual")) {
    return { category: "Playing", subcategory: "Visual Novel", unitKind: "route" };
  }
  if (normalized === "8" || normalized.includes("game")) {
    return { category: "Playing", subcategory: "Videogame", unitKind: "part" };
  }
  if (normalized === "9" || normalized.includes("manga")) {
    return { category: "Reading", subcategory: "Manga", unitKind: "volume" };
  }
  return { category: "Reading", subcategory: "Novel", unitKind: "volume" };
}

function pickTitle(deck: JitenDeckRecord): string {
  return (
    deck.originalTitle?.trim() ||
    deck.title?.trim() ||
    deck.englishTitle?.trim() ||
    deck.romajiTitle?.trim() ||
    `Jiten Deck #${deck.deckId}`
  );
}

export function parseJitenSearchJson(jsonText: string): ImporterSearchHit[] {
  const parsed = JSON.parse(jsonText) as {
    data?: JitenDeckRecord[];
    items?: JitenDeckRecord[];
  } | JitenDeckRecord[];
  const list = Array.isArray(parsed)
    ? parsed
    : (parsed.data ?? parsed.items ?? []);

  return list.map((deck) => {
    const mapped = mapJitenMediaType(deck.mediaType);
    const title = pickTitle(deck);
    const parts: string[] = [mapped.subcategory];
    if (deck.characterCount && deck.characterCount > 0) {
      parts.push(`${deck.characterCount.toLocaleString()} chars`);
    }
    if (typeof deck.difficulty === "number" && deck.difficulty > 0) {
      parts.push(`Diff ${deck.difficulty.toFixed(1)}`);
    }
    return {
      provider: "jiten",
      externalId: String(deck.deckId),
      title,
      subtitle: parts.join(" • "),
      url: `https://jiten.moe/decks/media/${deck.deckId}`,
      coverUrl: jitenCoverUrl(deck.coverName),
      category: mapped.category,
      subcategory: mapped.subcategory,
    };
  });
}

export function parseJitenDetailResponse(
  detailJson: string,
  parentDetailJson?: string,
): ProposedMetadata {
  const raw = JSON.parse(detailJson) as JitenDetailResponse;
  const mainDeck = raw.data?.mainDeck ?? raw.mainDeck ?? (raw as unknown as JitenDeckRecord);
  const children = raw.data?.subDecks ?? raw.subDecks ?? mainDeck.subDecks ?? mainDeck.children ?? [];

  const parentRaw = parentDetailJson
    ? (JSON.parse(parentDetailJson) as JitenDetailResponse)
    : null;
  const parentDeck = parentRaw
    ? (parentRaw.data?.mainDeck ?? parentRaw.mainDeck ?? (parentRaw as unknown as JitenDeckRecord))
    : null;

  const mapped = mapJitenMediaType(mainDeck.mediaType);
  const fieldSources: Record<string, FieldProvenance> = {};
  const extraData: Record<string, string> = {};

  let description = stripHtmlTags(mainDeck.description ?? "");
  if (!description && parentDeck?.description) {
    description = stripHtmlTags(parentDeck.description);
    if (description) {
      fieldSources.description = "entireSeries";
    }
  }

  let coverUrl = jitenCoverUrl(mainDeck.coverName);
  if (!coverUrl && parentDeck?.coverName) {
    coverUrl = jitenCoverUrl(parentDeck.coverName);
    if (coverUrl) {
      fieldSources.cover = "entireSeries";
    }
  }

  const difficulty = mainDeck.difficulty ?? mainDeck.difficultyAlgorithmic;
  if (typeof difficulty === "number" && difficulty > 0) {
    extraData["Jiten Difficulty"] = difficulty.toFixed(1);
  } else if (
    parentDeck &&
    typeof (parentDeck.difficulty ?? parentDeck.difficultyAlgorithmic) === "number"
  ) {
    const pDiff = (parentDeck.difficulty ?? parentDeck.difficultyAlgorithmic)!;
    if (pDiff > 0) {
      extraData["Jiten Difficulty"] = pDiff.toFixed(1);
      fieldSources["extra:Jiten Difficulty"] = "entireSeries";
    }
  }

  if (mainDeck.uniqueWordCount && mainDeck.uniqueWordCount > 0) {
    extraData["Unique Words"] = String(mainDeck.uniqueWordCount);
  }
  if (mainDeck.uniqueKanjiCount && mainDeck.uniqueKanjiCount > 0) {
    extraData["Unique Kanji"] = String(mainDeck.uniqueKanjiCount);
  }
  if (mainDeck.releaseDate) {
    extraData["Release Date"] = mainDeck.releaseDate.slice(0, 10);
  } else if (parentDeck?.releaseDate) {
    extraData["Release Date"] = parentDeck.releaseDate.slice(0, 10);
    fieldSources["extra:Release Date"] = "entireSeries";
  }

  const units: ProposedUnit[] = children.map((child, index) => {
    const num = String(index + 1);
    const childDiff = child.difficulty ?? child.difficultyAlgorithmic;
    return {
      unitKind: mapped.unitKind,
      sortIndex: index + 1,
      numberLabel: num,
      title: pickTitle(child),
      characterCount: Math.max(0, Math.round(child.characterCount ?? 0)),
      pageCount: 0,
      durationSeconds: 0,
      coverUrl: jitenCoverUrl(child.coverName),
      subtitle:
        typeof childDiff === "number" && childDiff > 0
          ? `Diff ${childDiff.toFixed(1)}`
          : undefined,
    };
  });

  const sourceUrl = `https://jiten.moe/decks/media/${mainDeck.deckId}`;
  extraData["Source (Jiten)"] = sourceUrl;

  return {
    provider: "jiten",
    providerLabel: "Jiten.moe",
    sourceKey: "Source (Jiten)",
    sourceUrl,
    title: pickTitle(mainDeck),
    category: mapped.category,
    subcategory: mapped.subcategory,
    language: "Japanese",
    description: description || undefined,
    coverUrl,
    characterCountTarget:
      mainDeck.characterCount && mainDeck.characterCount > 0
        ? Math.round(mainDeck.characterCount)
        : undefined,
    unitCountTarget: units.length > 0 ? units.length : undefined,
    extraData,
    tags: [],
    units,
    fieldSources,
  };
}

export const jitenProvider: MetadataProvider = {
  id: "jiten",
  label: "Jiten.moe",
  sourceKey: "Source (Jiten)",
  supportsSearch: true,
  placeholder: "Search title or paste https://jiten.moe/decks/media/<id>",
  matchesUrl(url: string) {
    return /jiten\.moe\/decks\/media\/\d+/i.test(url);
  },
  async search(query: string, fetchText: FetchTextFn) {
    const url = `${JITEN_API}/get-media-decks?titleFilter=${encodeURIComponent(query.trim())}`;
    const raw = await fetchText(url, "GET");
    return parseJitenSearchJson(raw);
  },
  async fetchDetails(idOrUrl: string, fetchText: FetchTextFn) {
    const deckId = extractJitenDeckId(idOrUrl);
    if (!deckId) {
      throw new Error("Invalid Jiten.moe deck ID or URL");
    }
    const detailJson = await fetchText(`${JITEN_API}/${deckId}/detail`, "GET");
    const parsed = JSON.parse(detailJson) as JitenDetailResponse;
    const mainDeck = parsed.data?.mainDeck ?? parsed.mainDeck;
    let parentJson: string | undefined;
    if (mainDeck?.parentDeckId) {
      try {
        parentJson = await fetchText(
          `${JITEN_API}/${mainDeck.parentDeckId}/detail`,
          "GET",
        );
      } catch {
        // Parent lookup is best-effort enrichment
      }
    }
    return parseJitenDetailResponse(detailJson, parentJson);
  },
};
