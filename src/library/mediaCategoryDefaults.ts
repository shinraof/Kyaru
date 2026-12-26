import type { MediaCategory } from "../services/types";

const LISTENING_SUBSTRINGS = [
  "podcast",
  "audiobook",
  "drama cd",
  "audio",
  "radio",
  "asmr",
  "music",
  "song",
] as const;

const PLAYING_SUBSTRINGS = [
  "visual novel",
  "video game",
  "videogame",
  "jrpg",
  "rpg",
  "eroge",
  "galge",
  "otome",
  "nakige",
  "game",
] as const;

const PLAYING_WORDS = ["vn", "adv"] as const;

const WATCHING_SUBSTRINGS = [
  "anime",
  "movie",
  "film",
  "drama",
  "youtube",
  "livestream",
  "stream",
  "tv",
  "documentary",
  "live action",
  "live-action",
  "video",
] as const;

const WATCHING_WORDS = ["ova", "ona", "show"] as const;

const READING_SUBSTRINGS = [
  "book",
  "light novel",
  "web novel",
  "webnovel",
  "novel",
  "manga",
  "comic",
  "manhwa",
  "manhua",
  "webtoon",
  "doujin",
  "article",
  "essay",
  "news",
  "non-fiction",
  "nonfiction",
  "magazine",
  "textbook",
  "reader",
  "graded reader",
] as const;

const READING_WORDS = ["ln", "wn"] as const;

function containsAnySubstring(
  haystack: string,
  needles: readonly string[],
): boolean {
  return needles.some((needle) => haystack.includes(needle));
}

function containsAnyAsciiWord(
  tokens: ReadonlySet<string>,
  words: readonly string[],
): boolean {
  return words.some((word) => tokens.has(word));
}

/**
 * Mirrors Rust `MediaCategory::infer_default_from_subcategory` exactly:
 * - Listening first (so "Audiobook" -> Listening and "Drama CD" -> Listening)
 * - Playing second (so "Video Game" & "Visual Novel" -> Playing)
 * - Watching third
 * - Reading fourth
 * - Returns `null` for empty, `"Unknown"`, or unrecognized custom labels.
 */
export function inferDefaultCategoryFromSubcategory(
  subcategory: string,
): MediaCategory | null {
  const lower = subcategory.trim().toLowerCase();
  if (!lower || lower === "unknown") {
    return null;
  }

  if (containsAnySubstring(lower, LISTENING_SUBSTRINGS)) {
    return "Listening";
  }

  const tokens = new Set(lower.split(/[^a-z0-9]+/).filter(Boolean));

  if (
    containsAnySubstring(lower, PLAYING_SUBSTRINGS) ||
    containsAnyAsciiWord(tokens, PLAYING_WORDS)
  ) {
    return "Playing";
  }

  if (
    containsAnySubstring(lower, WATCHING_SUBSTRINGS) ||
    containsAnyAsciiWord(tokens, WATCHING_WORDS)
  ) {
    return "Watching";
  }

  if (
    containsAnySubstring(lower, READING_SUBSTRINGS) ||
    containsAnyAsciiWord(tokens, READING_WORDS)
  ) {
    return "Reading";
  }

  return null;
}

/**
 * Returns the canonical default category when `subcategory` has a known default
 * that differs from `category`, or `null` when aligned or unrecognized.
 */
export function getCategoryDefaultMismatch(
  category: MediaCategory,
  subcategory: string,
): MediaCategory | null {
  const defaultCategory = inferDefaultCategoryFromSubcategory(subcategory);
  if (!defaultCategory || defaultCategory === category) {
    return null;
  }
  return defaultCategory;
}
