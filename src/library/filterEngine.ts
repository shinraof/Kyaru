import type { MediaCategory, Tag, TrackingStatus, WorkSummary } from "../services/types";
import {
  getExtraDataEntry,
  parseLeadingNumber,
  type ExtraDataFacetSchema,
} from "./extraData";

export type FilterCombinator = "AND" | "OR";

export type FilterField =
  | {
      kind: "builtin";
      field:
        | "category"
        | "subcategory"
        | "trackingStatus"
        | "status"
        | "language"
        | "characterCountTarget"
        | "unitCountTarget";
    }
  | { kind: "tag" }
  | { kind: "extraData"; key: string };

export type FilterOperator =
  | "equals"
  | "contains"
  | "startsWith"
  | "endsWith"
  | "gt"
  | "gte"
  | "lt"
  | "lte"
  | "has";

export interface FilterRule {
  id: string;
  combinator: FilterCombinator;
  negated: boolean;
  field: FilterField;
  operator: FilterOperator;
  value: string;
}

export interface LibraryFilterState {
  searchQuery: string;
  selectedCategories: MediaCategory[];
  selectedTrackingStatuses: TrackingStatus[];
  selectedTagUids: string[];
  includeArchived: boolean;
  rules: FilterRule[];
}

export const DEFAULT_FILTER_STATE: LibraryFilterState = {
  searchQuery: "",
  selectedCategories: [],
  selectedTrackingStatuses: [],
  selectedTagUids: [],
  includeArchived: false,
  rules: [],
};

function matchesSearch(
  work: WorkSummary,
  normalizedQuery: string,
  tagsByUid: Map<string, Tag>,
): boolean {
  if (!normalizedQuery) {
    return true;
  }

  if (
    work.title.toLowerCase().includes(normalizedQuery) ||
    work.variant.toLowerCase().includes(normalizedQuery) ||
    work.category.toLowerCase().includes(normalizedQuery) ||
    work.subcategory.toLowerCase().includes(normalizedQuery) ||
    work.language.toLowerCase().includes(normalizedQuery)
  ) {
    return true;
  }

  for (const tagUid of work.tagUids) {
    const tag = tagsByUid.get(tagUid);
    if (tag && tag.name.toLowerCase().includes(normalizedQuery)) {
      return true;
    }
  }

  for (const [k, v] of Object.entries(work.extraData)) {
    if (
      k.toLowerCase().includes(normalizedQuery) ||
      v.toLowerCase().includes(normalizedQuery)
    ) {
      return true;
    }
  }

  return false;
}

function compareNumeric(actual: number | null, op: FilterOperator, rawTarget: string): boolean {
  if (actual === null) {
    return false;
  }
  if (op === "has") return true;
  if (op === "contains") return String(actual).includes(rawTarget.trim());
  if (op === "startsWith") return String(actual).startsWith(rawTarget.trim());
  if (op === "endsWith") return String(actual).endsWith(rawTarget.trim());

  const target = parseLeadingNumber(rawTarget);
  if (target === null) {
    return false;
  }
  switch (op) {
    case "equals":
      return actual === target;
    case "gt":
      return actual > target;
    case "gte":
      return actual >= target;
    case "lt":
      return actual < target;
    case "lte":
      return actual <= target;
  }
}

function compareText(actual: string | undefined, op: FilterOperator, rawTarget: string): boolean {
  if (actual === undefined) {
    return false;
  }
  const a = actual.trim().toLowerCase();
  const t = rawTarget.trim().toLowerCase();
  switch (op) {
    case "has":
      return true;
    case "equals":
      return a === t;
    case "contains":
      return a.includes(t);
    case "startsWith":
      return a.startsWith(t);
    case "endsWith":
      return a.endsWith(t);
    case "gt":
    case "gte":
    case "lt":
    case "lte":
      return compareNumeric(parseLeadingNumber(actual), op, rawTarget);
  }
}

function evaluateRule(
  work: WorkSummary,
  rule: FilterRule,
  tagsByUid: Map<string, Tag>,
  facetTypesByKey: Map<string, ExtraDataFacetSchema["valueType"]>,
): boolean {
  let matched = false;

  if (rule.field.kind === "tag") {
    const target = rule.value.trim().toLowerCase();
    matched = work.tagUids.some((uid) => {
      const tag = tagsByUid.get(uid);
      if (!tag) return false;
      const name = tag.name.toLowerCase();
      if (rule.operator === "equals") return name === target;
      if (rule.operator === "startsWith") return name.startsWith(target);
      if (rule.operator === "endsWith") return name.endsWith(target);
      if (rule.operator === "has") return true;
      return name.includes(target);
    });
  } else if (rule.field.kind === "builtin") {
    switch (rule.field.field) {
      case "category":
        matched = compareText(work.category, rule.operator, rule.value);
        break;
      case "subcategory":
        matched = compareText(work.subcategory, rule.operator, rule.value);
        break;
      case "trackingStatus":
        matched = compareText(work.trackingStatus, rule.operator, rule.value);
        break;
      case "status":
        matched = compareText(work.status, rule.operator, rule.value);
        break;
      case "language":
        matched = compareText(work.language, rule.operator, rule.value);
        break;
      case "characterCountTarget":
        matched = compareNumeric(work.characterCountTarget, rule.operator, rule.value);
        break;
      case "unitCountTarget":
        matched = compareNumeric(work.unitCountTarget, rule.operator, rule.value);
        break;
    }
  } else {
    const entry = getExtraDataEntry(work.extraData, rule.field.key);
    if (!entry) {
      matched = false;
    } else if (rule.operator === "has") {
      matched = true;
    } else {
      const inferred = facetTypesByKey.get(rule.field.key.trim().toLowerCase());
      if (inferred === "numeric") {
        matched = compareNumeric(parseLeadingNumber(entry.value), rule.operator, rule.value);
      } else if (inferred === "boolean") {
        matched = true;
      } else {
        matched = compareText(entry.value, rule.operator, rule.value);
      }
    }
  }

  return rule.negated ? !matched : matched;
}

export function filterWorks(
  works: WorkSummary[],
  state: LibraryFilterState,
  tags: Tag[],
  facetSchemas: ExtraDataFacetSchema[],
): WorkSummary[] {
  const tagsByUid = new Map<string, Tag>(tags.map((t) => [t.uid, t]));
  const facetTypesByKey = new Map<string, ExtraDataFacetSchema["valueType"]>(
    facetSchemas.map((f) => [f.key.trim().toLowerCase(), f.valueType]),
  );
  const normalizedQuery = state.searchQuery.trim().toLowerCase();
  const categories = state.selectedCategories ?? [];
  const statuses = state.selectedTrackingStatuses ?? [];

  return works.filter((work) => {
    if (!state.includeArchived && work.status === "Archived") {
      return false;
    }

    if (categories.length > 0 && !categories.includes(work.category)) {
      return false;
    }

    if (statuses.length > 0 && !statuses.includes(work.trackingStatus)) {
      return false;
    }

    if (!matchesSearch(work, normalizedQuery, tagsByUid)) {
      return false;
    }

    for (const reqTagUid of state.selectedTagUids) {
      if (!work.tagUids.includes(reqTagUid)) {
        return false;
      }
    }

    if (state.rules.length === 0) {
      return true;
    }

    // Disjunctive Normal Form (DNF): AND binds tighter than OR -> (R0 && R1) || (R2 && R3).
    let clauseMatch = evaluateRule(work, state.rules[0], tagsByUid, facetTypesByKey);
    for (let i = 1; i < state.rules.length; i += 1) {
      const rule = state.rules[i];
      if (rule.combinator === "OR") {
        if (clauseMatch) return true;
        clauseMatch = evaluateRule(work, rule, tagsByUid, facetTypesByKey);
      } else {
        clauseMatch =
          clauseMatch && evaluateRule(work, rule, tagsByUid, facetTypesByKey);
      }
    }
    return clauseMatch;
  });
}
