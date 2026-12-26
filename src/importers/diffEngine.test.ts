import { describe, expect, it } from "vitest";
import type { WorkDetail } from "../services/types";
import {
  buildApplyImportInput,
  computeMetadataDiff,
  defaultDiffSelection,
} from "./diffEngine";
import type { ProposedMetadata } from "./types";

const existingWork: WorkDetail = {
  work: {
    uid: "w-1",
    title: "Kino no Tabi",
    variant: "LN",
    category: "Reading",
    subcategory: "Novel",
    status: "Active",
    trackingStatus: "Ongoing",
    language: "Japanese",
    description: "",
    coverBlobSha256: null,
    characterCountTarget: 0,
    unitCountTarget: 0,
    extraData: { gsm_sync: "scene-1", Difficulty: "6/10" },
    createdAt: 100,
    updatedAt: 500,
    updatedByDeviceId: "dev",
  },
  tags: [
    {
      uid: "t-1",
      namespace: "genre",
      name: "Adventure",
      color: "",
      updatedAt: 100,
      updatedByDeviceId: "dev",
    },
  ],
  units: [
    {
      uid: "u-1",
      workUid: "w-1",
      unitKind: "volume",
      sortIndex: 1,
      numberLabel: "1",
      title: "Vol 1",
      characterCount: 60000,
      pageCount: 0,
      durationSeconds: 0,
      coverBlobSha256: null,
      trackingStatus: "Complete",
      mediaAssetUri: null,
      mediaAssetSha256: null,
      readerProgressJson: "{}",
      createdAt: 100,
      updatedAt: 100,
      updatedByDeviceId: "dev",
    },
  ],
};

const proposed: ProposedMetadata = {
  provider: "jiten",
  providerLabel: "Jiten.moe",
  sourceKey: "Source (Jiten)",
  sourceUrl: "https://jiten.moe/decks/media/10",
  title: "キノの旅",
  category: "Reading",
  subcategory: "Novel",
  language: "Japanese",
  description: "Series synopsis",
  coverUrl: "https://cdn.jiten.moe/10/cover.jpg",
  characterCountTarget: 150000,
  unitCountTarget: 2,
  extraData: {
    Difficulty: "5/10",
    "Source (Jiten)": "https://jiten.moe/decks/media/10",
  },
  tags: [
    { namespace: "genre", name: "Adventure", color: "" },
    { namespace: "tag", name: "Philosophical", color: "" },
  ],
  units: [
    {
      unitKind: "volume",
      sortIndex: 1,
      numberLabel: "1",
      title: "Vol 1",
      characterCount: 70000,
      pageCount: 0,
      durationSeconds: 0,
    },
    {
      unitKind: "volume",
      sortIndex: 2,
      numberLabel: "2",
      title: "Vol 2",
      characterCount: 80000,
      pageCount: 0,
      durationSeconds: 0,
    },
  ],
  fieldSources: {
    description: "entireSeries",
    cover: "entireSeries",
  },
};

describe("diffEngine computeMetadataDiff and buildApplyImportInput", () => {
  it("selects missing fields and changed extra_data by default while keeping existing title unselected", () => {
    const plan = computeMetadataDiff(existingWork, proposed);
    const sel = defaultDiffSelection(plan);

    // Existing title is non-empty so it is not overwritten unless checked by user.
    expect(sel.selectedScalars.has("title")).toBe(false);
    // Empty description, missing cover, and zero targets are selected by default.
    expect(sel.selectedScalars.has("description")).toBe(true);
    expect(sel.selectedScalars.has("cover")).toBe(true);
    expect(sel.selectedScalars.has("characterCountTarget")).toBe(true);

    // Provenance badges propagate.
    const descRow = plan.scalars.find((s) => s.id === "description");
    expect(descRow?.provenance).toBe("entireSeries");

    // Existing tag is marked alreadyPresent and unselected; new tag is selected.
    expect(plan.tags[0].alreadyPresent).toBe(true);
    expect(sel.selectedTagKeys.has("genre:adventure")).toBe(false);
    expect(sel.selectedTagKeys.has("tag:philosophical")).toBe(true);

    // Existing unit is flagged as alreadyExists.
    expect(plan.units[0].alreadyExists).toBe(true);
    expect(plan.units[1].alreadyExists).toBe(false);

    const unitCovers = new Map<number, string>([[2, "c".repeat(64)]]);
    const applyInput = buildApplyImportInput(
      existingWork,
      proposed,
      sel,
      "b".repeat(64),
      unitCovers,
    );
    expect(applyInput.workUid).toBe("w-1");
    expect(applyInput.expectedUpdatedAt).toBe(500);
    expect(applyInput.title).toBeUndefined();
    expect(applyInput.description).toBe("Series synopsis");
    expect(applyInput.coverBlobSha256).toBe("b".repeat(64));
    expect(applyInput.addTags.map((t) => t.name)).toEqual(["Philosophical"]);
    expect(applyInput.scaffoldUnits).toHaveLength(2);
    expect(applyInput.scaffoldUnits[1].coverBlobSha256).toBe("c".repeat(64));
  });

  it("leaves unchanged existing units unselected by default", () => {
    const unchangedProposed: ProposedMetadata = {
      ...proposed,
      units: [
        {
          unitKind: "volume",
          sortIndex: 1,
          numberLabel: "1",
          title: "Vol 1",
          characterCount: 60000,
          pageCount: 0,
          durationSeconds: 0,
        },
      ],
    };
    const plan = computeMetadataDiff(existingWork, unchangedProposed);
    const sel = defaultDiffSelection(plan);
    expect(plan.units[0].alreadyExists).toBe(true);
    expect(plan.units[0].defaultSelected).toBe(false);
    expect(sel.selectedUnitIndices.size).toBe(0);
  });

  it("normalizes proposed category from subcategory and surfaces mismatched existing work category", () => {
    const misclassifiedGame: WorkDetail = {
      ...existingWork,
      work: {
        ...existingWork.work,
        category: "Watching",
        subcategory: "Video Game",
      },
    };
    const incomingGame: ProposedMetadata = {
      ...proposed,
      category: "Watching",
      subcategory: "Video Game",
      units: [],
    };

    const plan = computeMetadataDiff(misclassifiedGame, incomingGame);
    const catRow = plan.scalars.find((s) => s.id === "category");
    expect(catRow).toBeDefined();
    expect(catRow?.oldDisplay).toBe("Watching · Video Game");
    expect(catRow?.newDisplay).toBe("Playing · Video Game");
    expect(catRow?.changed).toBe(true);
    expect(catRow?.defaultSelected).toBe(true);

    const sel = defaultDiffSelection(plan);
    expect(sel.selectedScalars.has("category")).toBe(true);

    const applyInput = buildApplyImportInput(
      misclassifiedGame,
      incomingGame,
      sel,
      null,
    );
    expect(applyInput.category).toBe("Playing");
    expect(applyInput.subcategory).toBe("Video Game");

    // User can uncheck the category row to preserve their existing category override.
    sel.selectedScalars.delete("category");
    const uncheckedInput = buildApplyImportInput(
      misclassifiedGame,
      incomingGame,
      sel,
      null,
    );
    expect(uncheckedInput.category).toBeUndefined();
    expect(uncheckedInput.subcategory).toBeUndefined();
  });
});
