import { describe, expect, it } from "vitest";
import {
  mapHachidoriLookupResult,
  parseHachidoriStructuredGlossary,
} from "./hachidoriMapper";

describe("parseHachidoriStructuredGlossary", () => {
  it("flattens plain text lines and deduplicates entries", () => {
    expect(parseHachidoriStructuredGlossary("apple\nfruit\napple\n  red   fruit  ")).toEqual([
      "apple",
      "fruit",
      "red fruit",
    ]);
  });

  it("flattens Yomitan structured-content JSON, strips ruby <rt>/<rp>, and breaks blocks", () => {
    const raw = JSON.stringify([
      {
        type: "structured-content",
        content: [
          {
            tag: "ul",
            content: [
              {
                tag: "li",
                content: [
                  {
                    tag: "ruby",
                    content: [
                      "食べる",
                      { tag: "rp", content: "(" },
                      { tag: "rt", content: "たべる" },
                      { tag: "rp", content: ")" },
                    ],
                  },
                  " — to eat",
                ],
              },
              {
                tag: "li",
                content: ["to consume", { tag: "br" }, "to live on"],
              },
            ],
          },
          { tag: "div", content: "to consume" },
          { tag: "p", content: [{ type: "text", text: "colloquial sense" }] },
        ],
      },
    ]);

    expect(parseHachidoriStructuredGlossary(raw)).toEqual([
      "食べる — to eat",
      "to consume",
      "to live on",
      "colloquial sense",
    ]);
  });

  it("falls back to raw text when JSON-looking string is invalid JSON", () => {
    expect(parseHachidoriStructuredGlossary("{not valid json")).toEqual(["{not valid json"]);
    expect(parseHachidoriStructuredGlossary("   ")).toEqual([]);
  });
});

describe("mapHachidoriLookupResult", () => {
  it("maps Hachidori hd_lookup_result entries with deinflection trace, pitch accents, and frequencies", () => {
    const res = mapHachidoriLookupResult("食べていた", {
      results: [
        {
          matched: "食べていた",
          trace: [{ name: "past" }, { name: "progressive" }, { name: "" }],
          term: {
            expression: "食べる",
            reading: "たべる",
            glossaries: [
              {
                dictionary: "JMdict",
                definitionTags: "v1 vt",
                termTags: "ichi1 news1",
                glossary: JSON.stringify([{ tag: "li", content: "to eat" }]),
              },
            ],
            pitches: [
              {
                dictionary: "Kanjium",
                pitches: [{ position: 2 }, { position: 2 }, { position: 0 }],
              },
            ],
            frequencies: [
              {
                dictionary: "JPDB",
                frequencies: [{ displayValue: "142㋕" }, { value: 210 }],
              },
            ],
          },
        },
        // Malformed items should be skipped cleanly
        null,
        { term: { expression: "   " } },
      ],
    });

    expect(res).toEqual({
      query: "食べていた",
      matchedLength: 5,
      entries: [
        {
          headword: "食べる",
          reading: "たべる",
          deinflectionTrace: ["past", "progressive"],
          tags: ["ichi1", "news1"],
          pitchAccents: [{ dictionary: "Kanjium", positions: [2, 0] }],
          frequencies: [
            { dictionary: "JPDB", displayValue: "142㋕" },
            { dictionary: "JPDB", displayValue: "#210" },
          ],
          definitions: [{ dictionary: "JMdict", tags: ["v1", "vt"], glosses: ["to eat"] }],
        },
      ],
    });
  });
});
