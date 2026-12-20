import { describe, expect, it } from "vitest";
import type { Tag, WorkSummary } from "../services/types";
import { inferFacetSchemas } from "./extraData";
import {
  DEFAULT_FILTER_STATE,
  filterWorks,
  type LibraryFilterState,
} from "./filterEngine";

function makeWork(
  overrides: Partial<WorkSummary> & { uid: string; title: string },
): WorkSummary {
  return {
    variant: "",
    category: "Reading",
    subcategory: "Novel",
    status: "Active",
    trackingStatus: "Ongoing",
    language: "Japanese",
    coverBlobSha256: null,
    characterCountTarget: 0,
    unitCountTarget: 0,
    extraData: {},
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
    ...overrides,
  };
}

const tags: Tag[] = [
  { uid: "t-fantasy", namespace: "genre", name: "Fantasy", color: "", updatedAt: 1, updatedByDeviceId: "d" },
  { uid: "t-isekai", namespace: "tag", name: "Isekai", color: "", updatedAt: 1, updatedByDeviceId: "d" },
];

const corpus: WorkSummary[] = [
  makeWork({
    uid: "w1",
    title: "Bookworm",
    category: "Reading",
    subcategory: "Novel",
    trackingStatus: "Ongoing",
    tagUids: ["t-fantasy", "t-isekai"],
    extraData: { Difficulty: "7/10", Cozy: "", Publisher: "TO Books" },
  }),
  makeWork({
    uid: "w2",
    title: "Yotsuba",
    category: "Reading",
    subcategory: "Manga",
    trackingStatus: "Complete",
    tagUids: [],
    extraData: { Difficulty: "3/10", Cozy: "", Publisher: "Kadokawa Shoten" },
  }),
  makeWork({
    uid: "w3",
    title: "Old Dropped VN",
    category: "Playing",
    subcategory: "Visual Novel",
    status: "Archived",
    trackingStatus: "Dropped",
    tagUids: ["t-fantasy"],
    extraData: { Difficulty: "9/10" },
  }),
];

describe("filterWorks true DNF and facet filtering", () => {
  it("hides archived works unless includeArchived is true", () => {
    const schemas = inferFacetSchemas(corpus);
    const active = filterWorks(corpus, DEFAULT_FILTER_STATE, tags, schemas);
    expect(active.map((w) => w.title)).toEqual(["Bookworm", "Yotsuba"]);

    const withArchived = filterWorks(
      corpus,
      { ...DEFAULT_FILTER_STATE, includeArchived: true },
      tags,
      schemas,
    );
    expect(withArchived).toHaveLength(3);
  });

  it("filters by selected tagUids and numeric/boolean extra_data rules with negation", () => {
    const schemas = inferFacetSchemas(corpus);
    const state: LibraryFilterState = {
      searchQuery: "",
      selectedCategories: [],
      selectedTrackingStatuses: [],
      selectedTagUids: ["t-fantasy"],
      includeArchived: true,
      rules: [
        {
          id: "r1",
          combinator: "AND",
          negated: false,
          field: { kind: "extraData", key: "Difficulty" },
          operator: "lte",
          value: "7",
        },
        {
          id: "r2",
          combinator: "AND",
          negated: true,
          field: { kind: "builtin", field: "category" },
          operator: "equals",
          value: "Playing",
        },
      ],
    };

    const result = filterWorks(corpus, state, tags, schemas);
    expect(result.map((w) => w.title)).toEqual(["Bookworm"]);
  });

  it("evaluates true DNF precedence where AND binds tighter than OR: A OR (B AND C)", () => {
    const schemas = inferFacetSchemas(corpus);
    const state: LibraryFilterState = {
      searchQuery: "",
      selectedCategories: [],
      selectedTrackingStatuses: [],
      selectedTagUids: [],
      includeArchived: true,
      rules: [
        {
          id: "rA",
          combinator: "AND",
          negated: false,
          field: { kind: "builtin", field: "subcategory" },
          operator: "equals",
          value: "Manga",
        },
        {
          id: "rB",
          combinator: "OR",
          negated: false,
          field: { kind: "builtin", field: "category" },
          operator: "equals",
          value: "Playing",
        },
        {
          id: "rC",
          combinator: "AND",
          negated: false,
          field: { kind: "extraData", key: "Difficulty" },
          operator: "gte",
          value: "8",
        },
      ],
    };

    const result = filterWorks(corpus, state, tags, schemas);
    expect(result.map((w) => w.title)).toEqual(["Yotsuba", "Old Dropped VN"]);
  });

  it("filters by quick category/status chips and startsWith/endsWith operators", () => {
    const schemas = inferFacetSchemas(corpus);

    const byChips = filterWorks(
      corpus,
      {
        ...DEFAULT_FILTER_STATE,
        includeArchived: true,
        selectedCategories: ["Reading", "Playing"],
        selectedTrackingStatuses: ["Complete", "Dropped"],
      },
      tags,
      schemas,
    );
    expect(byChips.map((w) => w.title)).toEqual(["Yotsuba", "Old Dropped VN"]);

    const byStartsWith = filterWorks(
      corpus,
      {
        ...DEFAULT_FILTER_STATE,
        rules: [
          {
            id: "sw1",
            combinator: "AND",
            negated: false,
            field: { kind: "extraData", key: "Publisher" },
            operator: "startsWith",
            value: "kado",
          },
        ],
      },
      tags,
      schemas,
    );
    expect(byStartsWith.map((w) => w.title)).toEqual(["Yotsuba"]);

    const byEndsWith = filterWorks(
      corpus,
      {
        ...DEFAULT_FILTER_STATE,
        rules: [
          {
            id: "ew1",
            combinator: "AND",
            negated: false,
            field: { kind: "tag" },
            operator: "endsWith",
            value: "kai",
          },
        ],
      },
      tags,
      schemas,
    );
    expect(byEndsWith.map((w) => w.title)).toEqual(["Bookworm"]);
  });
});
