import { describe, expect, it } from "vitest";
import { matchesDictionaryHoverTrigger } from "./triggerScan";

describe("matchesDictionaryHoverTrigger", () => {
  it("matches each modifier mode accurately and disables hover for click mode", () => {
    expect(
      matchesDictionaryHoverTrigger("shift_hover", {
        shiftKey: true,
        altKey: false,
        ctrlKey: false,
      }),
    ).toBe(true);
    expect(
      matchesDictionaryHoverTrigger("shift_hover", {
        shiftKey: false,
        altKey: true,
        ctrlKey: false,
      }),
    ).toBe(false);

    expect(
      matchesDictionaryHoverTrigger("alt_hover", {
        shiftKey: false,
        altKey: true,
        ctrlKey: false,
      }),
    ).toBe(true);

    expect(
      matchesDictionaryHoverTrigger("ctrl_hover", {
        shiftKey: false,
        altKey: false,
        ctrlKey: true,
      }),
    ).toBe(true);
    expect(
      matchesDictionaryHoverTrigger("ctrl_hover", {
        shiftKey: false,
        altKey: false,
        ctrlKey: false,
        metaKey: true,
      }),
    ).toBe(true);

    expect(
      matchesDictionaryHoverTrigger("hover", {
        shiftKey: false,
        altKey: false,
        ctrlKey: false,
      }),
    ).toBe(true);

    expect(
      matchesDictionaryHoverTrigger("click", {
        shiftKey: true,
        altKey: true,
        ctrlKey: true,
      }),
    ).toBe(false);
  });
});
