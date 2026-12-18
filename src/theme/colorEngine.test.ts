import { describe, expect, it } from "vitest";
import {
  KYARU_THEME_LIST,
  generateM3Tokens,
  getKyaruThemeTokens,
  hslToHex,
  parseHex,
  resolveThemeTokens,
  rgbToHsl,
} from "./colorEngine";

describe("colorEngine", () => {
  it("exposes only kyaru-light and kyaru-dark themes", () => {
    expect(KYARU_THEME_LIST.map((t) => t.id)).toEqual(["kyaru-light", "kyaru-dark"]);
  });

  it("provides kyaru-light and kyaru-dark themes with valid hex tokens", () => {
    const light = getKyaruThemeTokens("kyaru-light");
    const dark = getKyaruThemeTokens("kyaru-dark");

    for (const value of [...Object.values(light), ...Object.values(dark)]) {
      expect(value).toMatch(/^#[0-9a-f]{6}$/);
    }
    expect(light["--m3-surface-lowest"]).toBe("#ffffff");
    expect(light["--m3-on-primary"]).toBe("#ffffff");
    expect(light["--m3-primary"]).not.toBe(dark["--m3-primary"]);
    expect(dark["--m3-surface-dim"]).not.toBe(dark["--m3-surface"]);
    expect(dark["--m3-surface"]).not.toBe(dark["--m3-surface-highest"]);
  });

  it("generates distinct tonal surface steps from a dynamic cover seed hex", () => {
    const darkTokens = generateM3Tokens({
      seedHex: "#7aa2f7",
      mode: "dark",
    });
    const lightTokens = generateM3Tokens({
      seedHex: "#f472b6",
      mode: "light",
    });

    expect(darkTokens["--m3-primary"]).toMatch(/^#[0-9a-f]{6}$/);
    expect(darkTokens["--m3-surface-dim"]).not.toBe(darkTokens["--m3-surface"]);
    expect(lightTokens["--m3-surface-lowest"]).toBe("#ffffff");
    expect(lightTokens["--m3-on-primary"]).toBe("#ffffff");
  });

  it("resolves noctalia system palette tokens", () => {
    const tokens = resolveThemeTokens("noctalia", {
      source: "noctalia",
      mode: "dark",
      primary: "#bb9af7",
      secondary: "#7dcfff",
      surface: "#1a1b26",
      onSurface: "#c0caf5",
      error: "#f7768e",
    });
    expect(tokens["--m3-on-surface"]).toBe("#c0caf5");
    expect(tokens["--m3-error"]).toBe("#f7768e");
  });

  it("round-trips RGB and HSL within valid bounds", () => {
    const [r, g, b] = parseHex("#7aa2f7");
    const hsl = rgbToHsl(r, g, b);
    expect(hsl.h).toBeGreaterThan(200);
    expect(hsl.h).toBeLessThan(240);
    const hex = hslToHex(hsl.h, hsl.s, hsl.l);
    expect(hex).toMatch(/^#[0-9a-f]{6}$/);
  });
});
