import { describe, expect, it } from "vitest";
import type { WorkSummary } from "../services/types";
import { inferFacetSchemas } from "./extraData";
import {
  applyLibrarySort,
  buildVirtualLibraryRows,
  getVisibleWorkOrder,
  type LibrarySortConfig,
} from "./sortEngine";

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

  it("breaks ties by (title, variant) with natural numeric ordering", () => {
    const works = [
      makeWork({ uid: "w1", title: "Re:Zero Vol 10", variant: "", trackingStatus: "Complete" }),
      makeWork({ uid: "w2", title: "Re:Zero Vol 2", variant: "WN", trackingStatus: "Complete" }),
      makeWork({ uid: "w3", title: "Re:Zero Vol 2", variant: "LN", trackingStatus: "Complete" }),
    ];
    const sorted = applyLibrarySort(
      works,
      { keepArchivedLast: false, keepOngoingFirst: false, stages: [] },
      [],
    );
    expect(sorted.map((w) => `${w.title}|${w.variant}`)).toEqual([
      "Re:Zero Vol 2|LN",
      "Re:Zero Vol 2|WN",
      "Re:Zero Vol 10|",
    ]);
  });

  it("sorts by activity metrics keeping unlogged works last in both directions", () => {
    const works = [
      makeWork({ uid: "w-none", title: "Unlogged", trackingStatus: "Complete" }),
      makeWork({
        uid: "w-early",
        title: "Early",
        trackingStatus: "Complete",
        firstActivityDate: "2026-01-02",
        lastActivityDate: "2026-02-01",
        loggedSeconds: 1800,
        loggedCharacters: 5000,
        sessionCount: 1,
      }),
      makeWork({
        uid: "w-late",
        title: "Late",
        trackingStatus: "Complete",
        firstActivityDate: "2026-03-01",
        lastActivityDate: "2026-12-01",
        loggedSeconds: 600,
        loggedCharacters: 12000,
        sessionCount: 1,
      }),
    ];

    const byLastDesc = applyLibrarySort(
      works,
      {
        keepArchivedLast: false,
        keepOngoingFirst: false,
        stages: [{ id: "l1", field: { kind: "builtin", field: "lastActivity" }, direction: "desc" }],
      },
      [],
    );
    expect(byLastDesc.map((w) => w.uid)).toEqual(["w-late", "w-early", "w-none"]);

    const byFirstAsc = applyLibrarySort(
      works,
      {
        keepArchivedLast: false,
        keepOngoingFirst: false,
        stages: [{ id: "f1", field: { kind: "builtin", field: "firstActivity" }, direction: "asc" }],
      },
      [],
    );
    expect(byFirstAsc.map((w) => w.uid)).toEqual(["w-early", "w-late", "w-none"]);

    const byTimeDesc = applyLibrarySort(
      works,
      {
        keepArchivedLast: false,
        keepOngoingFirst: false,
        stages: [{ id: "t1", field: { kind: "builtin", field: "loggedSeconds" }, direction: "desc" }],
      },
      [],
    );
    expect(byTimeDesc.map((w) => w.uid)).toEqual(["w-early", "w-late", "w-none"]);

    const byCharsAsc = applyLibrarySort(
      works,
      {
        keepArchivedLast: false,
        keepOngoingFirst: false,
        stages: [{ id: "c1", field: { kind: "builtin", field: "loggedCharacters" }, direction: "asc" }],
      },
      [],
    );
    expect(byCharsAsc.map((w) => w.uid)).toEqual(["w-early", "w-late", "w-none"]);
  });

  it("builds grouped virtual rows and preserves rendered order for Prev/Next navigation", () => {
    const works = [
      makeWork({ uid: "p1", title: "VN 1", category: "Playing" }),
      makeWork({ uid: "r1", title: "Book 1", category: "Reading" }),
      makeWork({ uid: "r2", title: "Book 2", category: "Reading" }),
      makeWork({ uid: "w1", title: "Anime 1", category: "Watching" }),
    ];

    const gridRows = buildVirtualLibraryRows(works, "grid", 2, true);
    expect(
      gridRows.map((r) => {
        if (r.kind === "header") return `H:${r.category}:${r.count}`;
        if (r.kind === "gridRow") return `gridRow:${r.works.length}`;
        return `listItem:${r.work.uid}`;
      }),
    ).toEqual([
      "H:Reading:2",
      "gridRow:2",
      "H:Watching:1",
      "gridRow:1",
      "H:Playing:1",
      "gridRow:1",
    ]);
    expect(getVisibleWorkOrder(gridRows).map((w) => w.uid)).toEqual(["r1", "r2", "w1", "p1"]);
  });
});
