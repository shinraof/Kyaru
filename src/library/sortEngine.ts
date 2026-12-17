import type { WorkSummary } from "../services/types";
import {
  getExtraDataValue,
  parseLeadingNumber,
  type ExtraDataFacetSchema,
} from "./extraData";

export type SortDirection = "asc" | "desc";

export type SortField =
  | { kind: "builtin"; field: "title" | "updatedAt" | "createdAt" | "characterCountTarget" | "unitCount" | "trackingStatus" | "category" | "subcategory" }
  | { kind: "extraData"; key: string };

export interface SortStage {
  id: string;
  field: SortField;
  direction: SortDirection;
}

export interface LibrarySortConfig {
  keepArchivedLast: boolean;
  keepOngoingFirst: boolean;
  stages: SortStage[];
}

export const DEFAULT_SORT_CONFIG: LibrarySortConfig = {
  keepArchivedLast: true,
  keepOngoingFirst: true,
  stages: [
    {
      id: "default-updated",
      field: { kind: "builtin", field: "updatedAt" },
      direction: "desc",
    },
  ],
};

type DecoratedKey =
  | { missing: true }
  | { missing: false; num: number }
  | { missing: false; str: string };

function extractStageKey(
  work: WorkSummary,
  stage: SortStage,
  facetTypesByKey: Map<string, ExtraDataFacetSchema["valueType"]>,
): DecoratedKey {
  if (stage.field.kind === "builtin") {
    switch (stage.field.field) {
      case "title":
        return { missing: false, str: work.title };
      case "updatedAt":
        return { missing: false, num: work.updatedAt };
      case "createdAt":
        return { missing: false, num: work.createdAt };
      case "characterCountTarget":
        return work.characterCountTarget > 0
          ? { missing: false, num: work.characterCountTarget }
          : { missing: true };
      case "unitCount":
        return work.unitCount > 0
          ? { missing: false, num: work.unitCount }
          : { missing: true };
      case "trackingStatus":
        return { missing: false, str: work.trackingStatus };
      case "category":
        return { missing: false, str: work.category };
      case "subcategory":
        return work.subcategory
          ? { missing: false, str: work.subcategory }
          : { missing: true };
    }
  }

  const raw = getExtraDataValue(work.extraData, stage.field.key);
  if (raw === undefined) {
    return { missing: true };
  }
  const facetType = facetTypesByKey.get(stage.field.key.trim().toLowerCase());
  if (facetType === "boolean") {
    return { missing: false, num: 1 };
  }
  if (raw.trim() === "") {
    return { missing: true };
  }
  if (facetType === "numeric") {
    const parsed = parseLeadingNumber(raw);
    return parsed !== null ? { missing: false, num: parsed } : { missing: true };
  }
  return { missing: false, str: raw };
}

function compareDecoratedKeys(a: DecoratedKey, b: DecoratedKey, dir: SortDirection): number {
  if (a.missing && b.missing) return 0;
  // Missing values always sort last regardless of asc/desc.
  if (a.missing) return 1;
  if (b.missing) return -1;

  let cmp = 0;
  if ("num" in a && "num" in b) {
    cmp = a.num - b.num;
  } else if ("str" in a && "str" in b) {
    cmp = a.str.localeCompare(b.str, undefined, { sensitivity: "base" });
  }
  return dir === "asc" ? cmp : -cmp;
}

export function applyLibrarySort(
  works: WorkSummary[],
  config: LibrarySortConfig,
  facetSchemas: ExtraDataFacetSchema[],
): WorkSummary[] {
  const facetTypesByKey = new Map<string, ExtraDataFacetSchema["valueType"]>(
    facetSchemas.map((f) => [f.key.trim().toLowerCase(), f.valueType]),
  );

  // Schwartzian transform: precompute pinned tier + stage keys once per work.
  const decorated = works.map((work) => {
    const tierRank =
      config.keepArchivedLast && work.status === "Archived"
        ? 2
        : config.keepOngoingFirst && work.trackingStatus === "Ongoing"
          ? 0
          : 1;
    const keys = config.stages.map((stage) =>
      extractStageKey(work, stage, facetTypesByKey),
    );
    return { work, tierRank, keys };
  });

  decorated.sort((a, b) => {
    if (a.tierRank !== b.tierRank) {
      return a.tierRank - b.tierRank;
    }

    for (let i = 0; i < config.stages.length; i += 1) {
      const cmp = compareDecoratedKeys(
        a.keys[i],
        b.keys[i],
        config.stages[i].direction,
      );
      if (cmp !== 0) {
        return cmp;
      }
    }

    const titleCmp = a.work.title.localeCompare(b.work.title, undefined, {
      sensitivity: "base",
    });
    if (titleCmp !== 0) {
      return titleCmp;
    }
    return a.work.variant.localeCompare(b.work.variant, undefined, {
      sensitivity: "base",
    });
  });

  return decorated.map((d) => d.work);
}
