import { describe, expect, it } from "vitest";
import {
  getCategoryDefaultMismatch,
  inferDefaultCategoryFromSubcategory,
} from "./mediaCategoryDefaults";

describe("inferDefaultCategoryFromSubcategory", () => {
  it("classifies Listening types first so Audiobook and Drama CD are not misclassified", () => {
    for (const label of [
      "Podcast",
      "Audiobook",
      "Audio Book",
      "Drama CD",
      "Audio Drama",
      "Radio",
      "ASMR",
      "Music",
      "Anime Song",
    ]) {
      expect(inferDefaultCategoryFromSubcategory(label)).toBe("Listening");
    }
  });

  it("classifies Playing types second so Video Game and Visual Novel always default to Playing", () => {
    for (const label of [
      "Video Game",
      "Videogame",
      "Visual Novel",
      "JRPG",
      "RPG",
      "Eroge",
      "Galge",
      "Otome",
      "Nakige",
      "Game",
      "VN",
      "JP-VN",
      "ADV",
      "VN/ADV",
    ]) {
      expect(inferDefaultCategoryFromSubcategory(label)).toBe("Playing");
    }
  });

  it("classifies Watching types third with word-bounded OVA/ONA/show", () => {
    for (const label of [
      "Anime",
      "Movie",
      "Film",
      "Drama",
      "J-Drama",
      "YouTube",
      "Livestream",
      "Stream",
      "TV",
      "Documentary",
      "Live Action",
      "Live-Action",
      "Video",
      "OVA",
      "Anime (OVA)",
      "ONA",
      "TV Show",
      "Show",
    ]) {
      expect(inferDefaultCategoryFromSubcategory(label)).toBe("Watching");
    }
  });

  it("classifies Reading types fourth with word-bounded LN/WN", () => {
    for (const label of [
      "Book",
      "Light Novel",
      "Web Novel",
      "Webnovel",
      "Novel",
      "Manga",
      "Comic",
      "Manhwa",
      "Manhua",
      "Webtoon",
      "Doujin",
      "Article",
      "Essay",
      "News",
      "Non-Fiction",
      "Nonfiction",
      "Magazine",
      "Textbook",
      "Reader",
      "Graded Reader",
      "LN",
      "JP-LN",
      "WN",
    ]) {
      expect(inferDefaultCategoryFromSubcategory(label)).toBe("Reading");
    }
  });

  it("returns null for empty, Unknown, unrecognized custom labels, and word-boundary false positives", () => {
    for (const label of [
      "",
      "   ",
      "Unknown",
      "unknown",
      "Nova",
      "Oval",
      "Persona",
      "Shower",
      "Showcase",
      "Adventure",
      "Online",
      "Crown",
      "Event",
      "Custom Format",
    ]) {
      expect(inferDefaultCategoryFromSubcategory(label)).toBeNull();
    }
  });

  it("detects mismatches via getCategoryDefaultMismatch", () => {
    expect(getCategoryDefaultMismatch("Watching", "Video Game")).toBe("Playing");
    expect(getCategoryDefaultMismatch("Reading", "Visual Novel")).toBe("Playing");
    expect(getCategoryDefaultMismatch("Playing", "Video Game")).toBeNull();
    expect(getCategoryDefaultMismatch("Reading", "Unknown")).toBeNull();
    expect(getCategoryDefaultMismatch("Watching", "Custom Format")).toBeNull();
  });
});
