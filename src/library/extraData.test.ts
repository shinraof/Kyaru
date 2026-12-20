import { describe, expect, it } from "vitest";
import type { WorkSummary } from "../services/types";
import {
  getExtraDataValue,
  inferFacetSchemas,
  parseLeadingNumber,
  resolveEffectiveCharacterTarget,
  resolveManualReadingSpeed,
} from "./extraData";

function makeWork(
  id: number,
  extraData: Record<string, string>,
): WorkSummary {
  return {
    uid: `uid-${id}`,
    title: `Work ${id}`,
    variant: "",
    category: "Reading",
    subcategory: "Novel",
    status: "Active",
    trackingStatus: "Ongoing",
    language: "Japanese",
    coverBlobSha256: null,
    characterCountTarget: 0,
    unitCountTarget: 0,
    extraData,
    createdAt: 1000,
    updatedAt: 1000,
    updatedByDeviceId: "dev",
    tagUids: [],
    unitCount: 0,
    completedUnitCount: 0,
    totalUnitChars: 0,
    firstActivityDate: null,
    lastActivityDate: null,
    loggedSeconds: 0,
    loggedCharacters: 0,
    sessionCount: 0,
  };
}

describe("extraData facet inference and lookup", () => {
  it("parses leading numbers including commas, signs, decimals, and trailing units", () => {
    expect(parseLeadingNumber("1,250 chars")).toBe(1250);
    expect(parseLeadingNumber("7.5/10")).toBe(7.5);
    expect(parseLeadingNumber("-42")).toBe(-42);
    expect(parseLeadingNumber("N/A")).toBeNull();
    expect(parseLeadingNumber("")).toBeNull();
  });

  it("performs case-insensitive key lookup", () => {
    const extra = { Difficulty: "8/10", NSFW: "" };
    expect(getExtraDataValue(extra, "difficulty")).toBe("8/10");
    expect(getExtraDataValue(extra, "nsfw")).toBe("");
    expect(getExtraDataValue(extra, "missing")).toBeUndefined();
  });

  it("infers boolean, numeric, and text facet types across works", () => {
    const works = [
      makeWork(1, { NSFW: "", Difficulty: "7/10", Publisher: "Kadokawa" }),
      makeWork(2, { nsfw: "", Difficulty: "10", Publisher: "Shueisha" }),
    ];
    const schemas = inferFacetSchemas(works);
    const byKey = new Map(schemas.map((s) => [s.key.toLowerCase(), s]));

    expect(byKey.get("nsfw")?.valueType).toBe("boolean");
    expect(byKey.get("difficulty")?.valueType).toBe("numeric");
    expect(byKey.get("publisher")?.valueType).toBe("text");
  });

  it("resolves reserved Character count and Reading speed extra_data overrides", () => {
    expect(
      resolveEffectiveCharacterTarget({
        characterCountTarget: 0,
        extraData: { "character count": "120,500 chars" },
      }),
    ).toBe(120500);
    expect(
      resolveEffectiveCharacterTarget({
        characterCountTarget: 90000,
        extraData: { "Character count": "120,500" },
      }),
    ).toBe(90000);
    expect(resolveManualReadingSpeed({ "reading speed": "18,250 cph" })).toBe(
      18250,
    );
    expect(resolveManualReadingSpeed({ "Reading speed": "0" })).toBeNull();
  });
});
