import { describe, expect, it } from "vitest";
import type { MangaPageInfo } from "../../services/types";
import {
  buildMangaPageTelemetryEvents,
  buildMangaSpreads,
  computeMokuroBlockPercentRect,
  computeMokuroFontSizePx,
  findSpreadIndexForPage,
  orderSpreadForDirection,
} from "./mangaLayoutEngine";

describe("mangaLayoutEngine", () => {
  it("builds single, long-strip, and smart RTL/LTR spread pairs", () => {
    const pages = [
      { width: 800, height: 1200 }, // 0 cover
      { width: 800, height: 1200 }, // 1 portrait
      { width: 800, height: 1200 }, // 2 portrait
      { width: 1600, height: 1000 }, // 3 landscape double-page
      { width: 800, height: 1200 }, // 4 portrait
    ];

    expect(buildMangaSpreads(pages, "single", true)).toEqual([
      [0],
      [1],
      [2],
      [3],
      [4],
    ]);
    expect(buildMangaSpreads(pages, "long_strip", true)).toEqual([
      [0],
      [1],
      [2],
      [3],
      [4],
    ]);
    expect(buildMangaSpreads(pages, "spread", true)).toEqual([
      [0],
      [1, 2],
      [3],
      [4],
    ]);
    expect(buildMangaSpreads(pages, "spread", false)).toEqual([
      [0, 1],
      [2],
      [3],
      [4],
    ]);

    expect(findSpreadIndexForPage([[0], [1, 2], [3]], 2)).toBe(1);
    expect(orderSpreadForDirection([1, 2], "rtl")).toEqual([2, 1]);
    expect(orderSpreadForDirection([1, 2], "ltr")).toEqual([1, 2]);
  });

  it("computes clamped Mokuro percentage coordinates and scaled font sizes", () => {
    const rect = computeMokuroBlockPercentRect({ box: [100, 240, 300, 840] }, 800, 1200);
    expect(rect).toEqual({
      leftPct: 12.5,
      topPct: 20,
      widthPct: 25,
      heightPct: 50,
    });

    const clamped = computeMokuroBlockPercentRect({ box: [-50, 900, 1000, 1500] }, 800, 1200);
    expect(clamped).toEqual({
      leftPct: 0,
      topPct: 75,
      widthPct: 100,
      heightPct: 25,
    });

    expect(computeMokuroFontSizePx({ fontSize: 32 }, 400, 800, 1.0)).toBe(16);
    expect(computeMokuroFontSizePx({ fontSize: 12 }, 200, 800, 1.0)).toBe(10);
    expect(computeMokuroFontSizePx({ fontSize: 80 }, 1600, 800, 1.5)).toBe(72);
  });

  it("builds idempotent kyaru:manga telemetry events for OCR pages and image-only pages", () => {
    const ocrPage: MangaPageInfo = {
      index: 2,
      pageNumber: 3,
      fileName: "003.png",
      imageUrl: "kyaru-media://localhost/manga/u1/2",
      width: 800,
      height: 1200,
      charCount: 10,
      cumulativeCharStart: 0,
      cumulativeCharEnd: 10,
      blocks: [
        {
          blockIndex: 0,
          box: [0, 0, 100, 200],
          vertical: true,
          fontSize: 20,
          lines: ["おはよう"],
          text: "おはよう",
          charCount: 4,
        },
        {
          blockIndex: 1,
          box: [120, 0, 220, 200],
          vertical: true,
          fontSize: 20,
          lines: ["   "],
          text: "",
          charCount: 0,
        },
        {
          blockIndex: 2,
          box: [240, 0, 340, 200],
          vertical: true,
          fontSize: 20,
          lines: ["いい天気だね"],
          text: "いい天気だね",
          charCount: 6,
        },
      ],
    };

    const ocrEvents = buildMangaPageTelemetryEvents({
      workUid: "w1",
      unitUid: "u1",
      category: "Reading",
      subcategory: "Manga",
      page: ocrPage,
      nowMs: 1_700_000_000_000,
    });
    expect(ocrEvents).toHaveLength(2);
    expect(ocrEvents[0]).toMatchObject({
      source: "kyaru:manga",
      rawText: "おはよう",
      pagesDelta: 1,
      externalLineId: "u1:p2:b0",
      timestampMs: 1_700_000_000_000,
    });
    expect(ocrEvents[1]).toMatchObject({
      source: "kyaru:manga",
      rawText: "いい天気だね",
      pagesDelta: 0,
      externalLineId: "u1:p2:b2",
      timestampMs: 1_700_000_000_001,
    });

    const imageOnlyEvents = buildMangaPageTelemetryEvents({
      workUid: "w1",
      unitUid: "u1",
      category: "Reading",
      subcategory: "Manga",
      page: { ...ocrPage, index: 4, pageNumber: 5, blocks: [], charCount: 0 },
      nowMs: 1_700_000_010_000,
    });
    expect(imageOnlyEvents).toEqual([
      {
        workUid: "w1",
        unitUid: "u1",
        category: "Reading",
        subcategory: "Manga",
        rawText: "",
        pagesDelta: 1,
        source: "kyaru:manga",
        externalLineId: "u1:p4:page",
        timestampMs: 1_700_000_010_000,
      },
    ]);
  });
});
