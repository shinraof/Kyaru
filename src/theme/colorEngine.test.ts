import { describe, expect, it } from "vitest";
import { generateM3Tokens, hslToHex, parseHex, rgbToHsl } from "./colorEngine";

describe("colorEngine", () => {
  it("generates distinct dark tonal surface steps from a seed hex", () => {
    const tokens = generateM3Tokens({
      seedHex: "#7aa2f7",
      mode: "dark",
    });

    expect(tokens["--m3-primary"]).toMatch(/^#[0-9a-f]{6}$/);
    expect(tokens["--m3-surface-dim"]).not.toBe(tokens["--m3-surface"]);
    expect(tokens["--m3-surface"]).not.toBe(tokens["--m3-surface-highest"]);
    expect(tokens["--m3-on-primary"]).toMatch(/^#[0-9a-f]{6}$/);
  });

  it("generates light mode tokens with pure white lowest surface", () => {
    const tokens = generateM3Tokens({
      seedHex: "#f472b6",
      mode: "light",
    });

    expect(tokens["--m3-surface-lowest"]).toBe("#ffffff");
    expect(tokens["--m3-on-primary"]).toBe("#ffffff");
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
