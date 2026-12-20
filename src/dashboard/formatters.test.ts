import { describe, expect, it } from "vitest";
import {
  formatDuration,
  formatPrecisionDate,
  formatSessionSourceLabel,
  formatWorkSpeed,
  shiftIsoDate,
} from "./formatters";

describe("dashboard formatters", () => {
  it("formats durations cleanly across seconds, minutes, and hours", () => {
    expect(formatDuration(45)).toBe("45s");
    expect(formatDuration(900)).toBe("15m");
    expect(formatDuration(5400)).toBe("1h 30m");
  });

  it("formats category and subcategory speeds without blending metrics", () => {
    expect(formatWorkSpeed("Reading", "Light Novel", 14200, 0, 0)).toBe("14,200 cph");
    expect(formatWorkSpeed("Reading", "Manga", 8500, 42, 0)).toBe("42 pph · 8,500 cph");
    expect(formatWorkSpeed("Watching", "Anime", 0, 0, 1.284)).toBe("1.28x study/runtime");
    expect(formatWorkSpeed("Listening", "Podcast", 0, 0, 1.05)).toBe("1.05x study/runtime");
    expect(formatWorkSpeed("Playing", "Visual Novel", 11500, 0, 0)).toBe("11,500 cph");
    expect(formatWorkSpeed("Playing", "Game", 0, 0, 0)).toBe("—");
  });

  it("formats precision dates and shifts ISO dates", () => {
    expect(formatPrecisionDate("2026-12-07", "day")).toBe("2026-12-07");
    expect(formatPrecisionDate("2026-05-01", "month")).toBe("2026-05");
    expect(formatPrecisionDate("2026-01-01", "year")).toBe("2026");
    expect(shiftIsoDate("2026-03-01", -1)).toBe("2026-02-28");
  });

  it("formats user-facing session and sentence source labels", () => {
    expect(formatSessionSourceLabel("kyaru:epub")).toBe("EPUB");
    expect(formatSessionSourceLabel("kyaru:epub:v1")).toBe("EPUB");
    expect(formatSessionSourceLabel("kyaru:manga")).toBe("MANGA");
    expect(formatSessionSourceLabel("kyaru:manga:v1")).toBe("MANGA");
    expect(formatSessionSourceLabel("manual")).toBe("MANUAL");
    expect(formatSessionSourceLabel("csv")).toBe("CSV");
    expect(formatSessionSourceLabel("gsm_import")).toBe("GSM");
    expect(formatSessionSourceLabel("http:telemetry")).toBe("API");
    expect(formatSessionSourceLabel("live")).toBe("LIVE");
    expect(formatSessionSourceLabel("")).toBe("");
    expect(formatSessionSourceLabel("custom")).toBe("CUSTOM");
  });
});
