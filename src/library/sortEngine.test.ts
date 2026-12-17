import { describe, expect, it } from "vitest";
import type { WorkSummary } from "../services/types";
import { inferFacetSchemas } from "./extraData";
import { applyLibrarySort, type LibrarySortConfig } from "./sortEngine";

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
    ...overrides,
  };
}

describe("applyLibrarySort Schwartzian multi-stage sorting", () => {
  it("pins Ongoing first and Archived last before applying user stages", () => {
    const works = [
      makeWork({ uid: "w1", title: "Alpha", status: "Archived", trackingStatus: "Complete" }),
      makeWork({ uid: "w2", title: "Beta", status: "Active", trackingStatus: "Complete" }),
      makeWork({ uid: "w3", title: "Gamma", status: "Active", trackingStatus: "Ongoing" }),
    ];
    const config: LibrarySortConfig = {
      keepArchivedLast: true,
      keepOngoingFirst: true,
      stages: [{ id: "s1", field: { kind: "builtin", field: "title" }, direction: "asc" }],
    };

    const sorted = applyLibrarySort(works, config, []);
    expect(sorted.map((w) => w.title)).toEqual(["Gamma", "Beta", "Alpha"]);
  });

  it("sorts missing extra_data values last in both ascending and descending directions", () => {
    const works = [
      makeWork({ uid: "w1", title: "No Diff", trackingStatus: "Complete", extraData: {} }),
      makeWork({ uid: "w2", title: "Hard", trackingStatus: "Complete", extraData: { Difficulty: "9" } }),
      makeWork({ uid: "w3", title: "Easy", trackingStatus: "Complete", extraData: { Difficulty: "2" } }),
    ];
    const schemas = inferFacetSchemas(works);

    const asc = applyLibrarySort(
      works,
      {
        keepArchivedLast: false,
        keepOngoingFirst: false,
        stages: [{ id: "s1", field: { kind: "extraData", key: "Difficulty" }, direction: "asc" }],
      },
      schemas,
    );
    expect(asc.map((w) => w.title)).toEqual(["Easy", "Hard", "No Diff"]);

    const desc = applyLibrarySort(
      works,
      {
        keepArchivedLast: false,
        keepOngoingFirst: false,
        stages: [{ id: "s1", field: { kind: "extraData", key: "Difficulty" }, direction: "desc" }],
      },
      schemas,
    );
    expect(desc.map((w) => w.title)).toEqual(["Hard", "Easy", "No Diff"]);
  });

  it("breaks ties by (title, variant)", () => {
    const works = [
      makeWork({ uid: "w1", title: "Re:Zero", variant: "WN", trackingStatus: "Complete" }),
      makeWork({ uid: "w2", title: "Re:Zero", variant: "LN", trackingStatus: "Complete" }),
    ];
    const sorted = applyLibrarySort(
      works,
      { keepArchivedLast: false, keepOngoingFirst: false, stages: [] },
      [],
    );
    expect(sorted.map((w) => w.variant)).toEqual(["LN", "WN"]);
  });
});
