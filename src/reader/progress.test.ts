import { describe, expect, it } from "vitest";
import {
  computePercentComplete,
  formatTimestampSeconds,
  formatUnitProgressSummary,
  getMediaBadgeLabel,
  inferAssetKindFromName,
  inferSurfaceForWorkAndAsset,
  normalizeEpubReaderTheme,
  normalizeFuriganaMode,
  parseUnitReaderProgress,
} from "./progress";

describe("reader progress helpers", () => {
  it("parses empty or malformed JSON safely into default progress", () => {
    expect(parseUnitReaderProgress("{}").percentComplete).toBe(0);
    expect(parseUnitReaderProgress(null).schemaVersion).toBe(1);
    expect(parseUnitReaderProgress("{broken").updatedAt).toBe(0);
  });

  it("formats Hoshi EPUB, Manga, and Video/Audio progress cleanly", () => {
    const epubProgress = parseUnitReaderProgress(
      JSON.stringify({
        schemaVersion: 1,
        activeSurface: "epub",
        percentComplete: 42,
        epub: {
          bookmark: { chapterIndex: 3, progress: 0.42, characterCount: 45200 },
          highlights: [
            {
              id: "hl-1",
              character: 120,
              offset: 4,
              text: "書庫",
              textFurigana: "しょこ",
              color: "purple",
              createdAt: 1700000000000,
            },
          ],
          sasayaki: {
            lastPosition: 184,
            delay: 0,
            rate: 1.0,
            volume: 0.9,
          },
        },
        updatedAt: 1700000000000,
      }),
    );

    expect(computePercentComplete(epubProgress)).toBeCloseTo(42);
    expect(formatUnitProgressSummary(epubProgress, "Reading", "Light Novel")).toBe(
      "Ch.4 · 42%",
    );

    const mangaProgress = parseUnitReaderProgress(
      JSON.stringify({
        schemaVersion: 1,
        activeSurface: "manga",
        percentComplete: 0,
        manga: { currentPage: 56, totalPages: 224 },
      }),
    );
    expect(computePercentComplete(mangaProgress)).toBeCloseTo(25);
    expect(formatUnitProgressSummary(mangaProgress, "Reading", "Manga")).toBe(
      "p.56/224 · 25%",
    );

    const videoProgress = parseUnitReaderProgress(
      JSON.stringify({
        schemaVersion: 1,
        activeSurface: "video",
        percentComplete: 0,
        playback: {
          positionSeconds: 745,
          durationSeconds: 1440,
          playbackRate: 1.25,
        },
      }),
    );
    expect(formatTimestampSeconds(745)).toBe("12:25");
    expect(formatUnitProgressSummary(videoProgress, "Watching", "Anime")).toBe(
      "12:25 / 24:00",
    );
  });

  it("infers surface and media badge labels consistently", () => {
    expect(inferSurfaceForWorkAndAsset("Reading", "Light Novel", null)).toBe("epub");
    expect(inferSurfaceForWorkAndAsset("Reading", "Manga", null)).toBe("manga");
    expect(inferSurfaceForWorkAndAsset("Watching", "Anime", null)).toBe("video");
    expect(inferSurfaceForWorkAndAsset("Listening", "Podcast", null)).toBe("audio");
    expect(inferSurfaceForWorkAndAsset("Playing", "Visual Novel", "video")).toBe(
      "video",
    );

    expect(getMediaBadgeLabel("managed://abc.epub")).toBe("EPUB");
    expect(getMediaBadgeLabel("https://cdn.example.com/stream?id=4")).toBe(
      "STREAM",
    );
    expect(inferAssetKindFromName("/media/ch01.cbz")).toBe("manga");
    expect(inferAssetKindFromName("ep02.mkv")).toBe("video");
    expect(inferAssetKindFromName("audio.m4b")).toBe("audio");
  });

  it("normalizes legacy EPUB reader themes to Kyaru Light/Dark and furigana modes", () => {
    expect(normalizeEpubReaderTheme("kyaru-light", "dark")).toBe("kyaru-light");
    expect(normalizeEpubReaderTheme("paper", "dark")).toBe("kyaru-light");
    expect(normalizeEpubReaderTheme("sepia", "dark")).toBe("kyaru-light");
    expect(normalizeEpubReaderTheme("kyaru-dark", "light")).toBe("kyaru-dark");
    expect(normalizeEpubReaderTheme("night", "light")).toBe("kyaru-dark");
    expect(normalizeEpubReaderTheme("oled", "light")).toBe("kyaru-dark");
    expect(normalizeEpubReaderTheme("auto", "light")).toBe("kyaru-light");
    expect(normalizeEpubReaderTheme("auto", "dark")).toBe("kyaru-dark");
    expect(normalizeEpubReaderTheme(null, "light")).toBe("kyaru-light");
    expect(normalizeEpubReaderTheme(undefined, "dark")).toBe("kyaru-dark");

    expect(normalizeFuriganaMode("visible")).toBe("visible");
    expect(normalizeFuriganaMode("dimmed")).toBe("dimmed");
    expect(normalizeFuriganaMode("hover")).toBe("hover");
    expect(normalizeFuriganaMode("hidden")).toBe("hidden");
    expect(normalizeFuriganaMode("unknown")).toBe("visible");
    expect(normalizeFuriganaMode(null)).toBe("visible");
  });
});
