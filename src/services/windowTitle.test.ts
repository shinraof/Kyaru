import { describe, expect, it } from "vitest";
import { formatWindowTitle } from "./windowTitle";

describe("formatWindowTitle (Hyprland windowrules.lua invariants)", () => {
  it("returns Kyaru when viewLabel is omitted or blank", () => {
    expect(formatWindowTitle()).toBe("Kyaru");
    expect(formatWindowTitle("   ")).toBe("Kyaru");
  });

  it("prefixes non-empty view labels with Kyaru and never starts with Library", () => {
    const cases = ["Collection", "Library", "Library — Novels", "Re:Zero"];
    for (const label of cases) {
      const title = formatWindowTitle(label);
      expect(title.startsWith("Kyaru")).toBe(true);
      expect(/^Library/i.test(title)).toBe(false);
    }
  });

  it("strips any case-insensitive 'dialog' substring so Hyprland never floats the main window", () => {
    expect(formatWindowTitle("Work Dialog")).toBe("Kyaru — Work");
    expect(formatWindowTitle("dialog")).toBe("Kyaru");
    expect(formatWindowTitle("DIALOG Settings")).toBe("Kyaru — Settings");
    expect(formatWindowTitle("My Dialog Box").toLowerCase()).not.toContain("dialog");
  });
});
