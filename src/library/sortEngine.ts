import type {
  LibrarySortConfig,
  LibrarySortDirection,
  LibrarySortField,
  LibrarySortStage,
  MediaCategory,
  TrackingStatus,
  WorkSummary,
} from "../services/types";
import {
  getExtraDataValue,
  parseLeadingNumber,
  type ExtraDataFacetSchema,
} from "./extraData";

export type { LibrarySortConfig };
export type SortDirection = LibrarySortDirection;
export type SortField = LibrarySortField;
export type SortStage = LibrarySortStage;

export const CATEGORY_GROUP_ORDER: MediaCategory[] = [
  "Reading",
  "Watching",
  "Listening",
  "Playing",
];

const CATEGORY_RANK: Record<MediaCategory, number> = {
  Reading: 0,
  Watching: 1,
  Listening: 2,
  Playing: 3,
};

const TRACKING_STATUS_RANK: Record<TrackingStatus, number> = {
  Ongoing: 0,
  "Not Started": 1,
  Paused: 2,
  Complete: 3,
  Dropped: 4,
  Untracked: 5,
};

const VALID_BUILTIN_FIELDS = new Set([
  "title",
  "updatedAt",
  "createdAt",
  "lastActivity",
  "firstActivity",
  "loggedSeconds",
  "loggedCharacters",
  "characterCountTarget",
  "unitCount",
  "trackingStatus",
  "category",
  "subcategory",
]);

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

export function normalizeLibrarySortConfig(raw: unknown): LibrarySortConfig {
  if (!raw || typeof raw !== "object") {
    return DEFAULT_SORT_CONFIG;
  }
  const obj = raw as Partial<LibrarySortConfig>;
  const keepArchivedLast =
    typeof obj.keepArchivedLast === "boolean"
      ? obj.keepArchivedLast
      : DEFAULT_SORT_CONFIG.keepArchivedLast;
  const keepOngoingFirst =
    typeof obj.keepOngoingFirst === "boolean"
      ? obj.keepOngoingFirst
      : DEFAULT_SORT_CONFIG.keepOngoingFirst;
  if (!Array.isArray(obj.stages)) {
    return { ...DEFAULT_SORT_CONFIG, keepArchivedLast, keepOngoingFirst };
  }
  const validStages: SortStage[] = [];
  for (const s of obj.stages) {
    if (!s || typeof s !== "object") continue;
    const dir: SortDirection = s.direction === "asc" ? "asc" : "desc";
    const field = s.field;
    if (!field || typeof field !== "object") continue;
    if (field.kind === "builtin" && VALID_BUILTIN_FIELDS.has(field.field)) {
      validStages.push({
        id: typeof s.id === "string" && s.id ? s.id : crypto.randomUUID(),
        field,
        direction: dir,
      });
    } else if (field.kind === "extraData" && typeof field.key === "string" && field.key.trim()) {
      validStages.push({
        id: typeof s.id === "string" && s.id ? s.id : crypto.randomUUID(),
        field: { kind: "extraData", key: field.key },
        direction: dir,
      });
    }
  }
  return {
    keepArchivedLast,
    keepOngoingFirst,
    stages: validStages,
  };
}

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
      case "lastActivity":
        return work.lastActivityDate
          ? { missing: false, str: work.lastActivityDate }
          : { missing: true };
      case "firstActivity":
        return work.firstActivityDate
          ? { missing: false, str: work.firstActivityDate }
          : { missing: true };
      case "loggedSeconds":
        return work.sessionCount > 0
          ? { missing: false, num: work.loggedSeconds }
          : { missing: true };
      case "loggedCharacters":
        return work.loggedCharacters > 0
          ? { missing: false, num: work.loggedCharacters }
          : { missing: true };
      case "characterCountTarget":
        return work.characterCountTarget > 0
          ? { missing: false, num: work.characterCountTarget }
          : { missing: true };
      case "unitCount":
        return work.unitCount > 0
          ? { missing: false, num: work.unitCount }
          : { missing: true };
      case "trackingStatus":
        return { missing: false, num: TRACKING_STATUS_RANK[work.trackingStatus] ?? 99 };
      case "category":
        return { missing: false, num: CATEGORY_RANK[work.category] ?? 99 };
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
    cmp = a.str.localeCompare(b.str, undefined, { sensitivity: "base", numeric: true });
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
      numeric: true,
    });
    if (titleCmp !== 0) {
      return titleCmp;
    }
    return a.work.variant.localeCompare(b.work.variant, undefined, {
      sensitivity: "base",
      numeric: true,
    });
  });

  return decorated.map((d) => d.work);
}

export type LibraryVirtualRow =
  | { kind: "header"; category: MediaCategory; count: number; key: string }
  | { kind: "listItem"; work: WorkSummary; key: string }
  | { kind: "gridRow"; works: WorkSummary[]; key: string };

export function buildVirtualLibraryRows(
  works: WorkSummary[],
  viewMode: "poster" | "grid" | "list",
  gridColumns: number,
  groupByCategory: boolean,
): LibraryVirtualRow[] {
  const safeCols = Math.max(1, gridColumns);

  const pushWorks = (out: LibraryVirtualRow[], list: WorkSummary[], keyPrefix: string) => {
    if (viewMode === "list") {
      for (const work of list) {
        out.push({ kind: "listItem", work, key: `${keyPrefix}:item:${work.uid}` });
      }
      return;
    }
    for (let i = 0; i < list.length; i += safeCols) {
      const slice = list.slice(i, i + safeCols);
      out.push({
        kind: "gridRow",
        works: slice,
        key: `${keyPrefix}:row:${i}:${slice[0].uid}`,
      });
    }
  };

  if (!groupByCategory) {
    const out: LibraryVirtualRow[] = [];
    pushWorks(out, works, "all");
    return out;
  }

  const buckets = new Map<MediaCategory, WorkSummary[]>();
  for (const w of works) {
    const list = buckets.get(w.category);
    if (list) list.push(w);
    else buckets.set(w.category, [w]);
  }

  const out: LibraryVirtualRow[] = [];
  for (const category of CATEGORY_GROUP_ORDER) {
    const bucket = buckets.get(category);
    if (!bucket || bucket.length === 0) continue;
    out.push({
      kind: "header",
      category,
      count: bucket.length,
      key: `hdr:${category}`,
    });
    pushWorks(out, bucket, category);
  }
  return out;
}

export function getVisibleWorkOrder(rows: LibraryVirtualRow[]): WorkSummary[] {
  const ordered: WorkSummary[] = [];
  for (const row of rows) {
    if (row.kind === "listItem") {
      ordered.push(row.work);
    } else if (row.kind === "gridRow") {
      ordered.push(...row.works);
    }
  }
  return ordered;
}
