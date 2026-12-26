import { getExtraDataEntry } from "../library/extraData";
import {
  getCategoryDefaultMismatch,
  inferDefaultCategoryFromSubcategory,
} from "../library/mediaCategoryDefaults";
import type {
  ApplyMetadataImportInput,
  CreateTagInput,
  MediaCategory,
  ScaffoldUnitInput,
  WorkDetail,
} from "../services/types";
import type { FieldProvenance, ProposedMetadata, ProposedUnit } from "./types";

function resolveProposedCategory(
  proposed: ProposedMetadata,
): MediaCategory | undefined {
  if (proposed.subcategory) {
    const inferred = inferDefaultCategoryFromSubcategory(proposed.subcategory);
    if (inferred) {
      return inferred;
    }
  }
  return proposed.category;
}

export type ScalarFieldId =
  | "title"
  | "category"
  | "description"
  | "cover"
  | "characterCountTarget"
  | "unitCountTarget";

export interface ScalarDiffRow {
  id: ScalarFieldId;
  label: string;
  oldDisplay: string;
  newDisplay: string;
  changed: boolean;
  defaultSelected: boolean;
  provenance: FieldProvenance;
}

export interface ExtraDataDiffRow {
  key: string;
  oldValue?: string;
  newValue: string;
  changed: boolean;
  defaultSelected: boolean;
  provenance: FieldProvenance;
}

export interface TagDiffRow {
  tag: CreateTagInput;
  alreadyPresent: boolean;
  defaultSelected: boolean;
}

export interface UnitDiffRow {
  unit: ProposedUnit;
  alreadyExists: boolean;
  defaultSelected: boolean;
}

export interface MetadataDiffPlan {
  scalars: ScalarDiffRow[];
  extraData: ExtraDataDiffRow[];
  tags: TagDiffRow[];
  units: UnitDiffRow[];
}

export interface DiffSelectionState {
  selectedScalars: Set<ScalarFieldId>;
  selectedExtraKeys: Set<string>;
  selectedTagKeys: Set<string>;
  selectedUnitIndices: Set<number>;
}

export function tagKey(tag: CreateTagInput): string {
  return `${tag.namespace}:${tag.name.trim().toLowerCase()}`;
}

export function computeMetadataDiff(
  existing: WorkDetail | null,
  proposed: ProposedMetadata,
): MetadataDiffPlan {
  const work = existing?.work;
  const scalars: ScalarDiffRow[] = [];

  if (proposed.title) {
    const oldVal = work?.title ?? "";
    const changed = oldVal !== proposed.title;
    scalars.push({
      id: "title",
      label: "Title",
      oldDisplay: oldVal,
      newDisplay: proposed.title,
      changed,
      defaultSelected: !work || (oldVal.trim() === "" && changed),
      provenance: proposed.fieldSources.title ?? "direct",
    });
  }

  const canonicalCategory = resolveProposedCategory(proposed);
  if (canonicalCategory && proposed.subcategory) {
    const oldVal = work ? `${work.category} · ${work.subcategory}` : "";
    const newVal = `${canonicalCategory} · ${proposed.subcategory}`;
    const changed = oldVal !== newVal;
    const workIsUnknownSubcategory = Boolean(
      work &&
        (!work.subcategory.trim() ||
          work.subcategory.trim().toLowerCase() === "unknown"),
    );
    const workHasMismatchedDefault = Boolean(
      work &&
        getCategoryDefaultMismatch(work.category, work.subcategory) ===
          canonicalCategory,
    );
    scalars.push({
      id: "category",
      label: "Category & Subcategory",
      oldDisplay: oldVal,
      newDisplay: newVal,
      changed,
      defaultSelected:
        !work ||
        (changed && (workIsUnknownSubcategory || workHasMismatchedDefault)),
      provenance: proposed.fieldSources.category ?? "direct",
    });
  }

  if (proposed.description) {
    const oldVal = work?.description ?? "";
    const changed = oldVal.trim() !== proposed.description.trim();
    scalars.push({
      id: "description",
      label: "Description",
      oldDisplay: oldVal,
      newDisplay: proposed.description,
      changed,
      defaultSelected: !work || (oldVal.trim() === "" && changed),
      provenance: proposed.fieldSources.description ?? "direct",
    });
  }

  if (proposed.coverUrl) {
    const oldCover = work?.coverBlobSha256 ?? "";
    scalars.push({
      id: "cover",
      label: "Cover Image",
      oldDisplay: oldCover ? "Existing cover" : "",
      newDisplay: "Imported cover",
      changed: true,
      defaultSelected: !work || !oldCover,
      provenance: proposed.fieldSources.cover ?? "direct",
    });
  }

  if (
    typeof proposed.characterCountTarget === "number" &&
    proposed.characterCountTarget > 0
  ) {
    const oldChars = work?.characterCountTarget ?? 0;
    const changed = oldChars !== proposed.characterCountTarget;
    scalars.push({
      id: "characterCountTarget",
      label: "Target Characters",
      oldDisplay: oldChars > 0 ? oldChars.toLocaleString() : "",
      newDisplay: proposed.characterCountTarget.toLocaleString(),
      changed,
      defaultSelected: !work || (oldChars === 0 && changed),
      provenance: proposed.fieldSources.characterCountTarget ?? "direct",
    });
  }

  if (
    typeof proposed.unitCountTarget === "number" &&
    proposed.unitCountTarget > 0
  ) {
    const oldUnits = work?.unitCountTarget ?? 0;
    const changed = oldUnits !== proposed.unitCountTarget;
    scalars.push({
      id: "unitCountTarget",
      label: "Target Units",
      oldDisplay: oldUnits > 0 ? String(oldUnits) : "",
      newDisplay: String(proposed.unitCountTarget),
      changed,
      defaultSelected: !work || (oldUnits === 0 && changed),
      provenance: proposed.fieldSources.unitCountTarget ?? "direct",
    });
  }

  const extraData: ExtraDataDiffRow[] = Object.entries(proposed.extraData).map(
    ([key, newValue]) => {
      const existingEntry = work
        ? getExtraDataEntry(work.extraData, key)
        : undefined;
      const oldValue = existingEntry?.value;
      const changed = oldValue !== newValue;
      return {
        key,
        oldValue,
        newValue,
        changed,
        defaultSelected: changed,
        provenance: proposed.fieldSources[`extra:${key}`] ?? "direct",
      };
    },
  );

  const existingTagKeys = new Set(
    (existing?.tags ?? []).map((t) =>
      `${t.namespace}:${t.name.trim().toLowerCase()}`,
    ),
  );
  const tags: TagDiffRow[] = proposed.tags.map((tag) => {
    const alreadyPresent = existingTagKeys.has(tagKey(tag));
    return {
      tag,
      alreadyPresent,
      defaultSelected: !alreadyPresent,
    };
  });

  const existingUnitsByKey = new Map(
    (existing?.units ?? []).map((u) => {
      const key = u.numberLabel.trim()
        ? `${u.unitKind}:${u.numberLabel.trim()}`
        : `${u.unitKind}::${u.title.trim().toLowerCase()}`;
      return [key, u];
    }),
  );
  const units: UnitDiffRow[] = proposed.units.map((unit) => {
    const key = unit.numberLabel.trim()
      ? `${unit.unitKind}:${unit.numberLabel.trim()}`
      : `${unit.unitKind}::${unit.title.trim().toLowerCase()}`;
    const existingUnit = existingUnitsByKey.get(key);
    const alreadyExists = existingUnit !== undefined;
    const hasNewData =
      !existingUnit ||
      (existingUnit.title.trim() === "" && unit.title.trim() !== "") ||
      (unit.characterCount > 0 &&
        unit.characterCount !== existingUnit.characterCount) ||
      (unit.pageCount > 0 && unit.pageCount !== existingUnit.pageCount) ||
      (unit.durationSeconds > 0 &&
        unit.durationSeconds !== existingUnit.durationSeconds) ||
      (Boolean(unit.coverUrl) && !existingUnit.coverBlobSha256);
    return {
      unit,
      alreadyExists,
      defaultSelected: !alreadyExists || hasNewData,
    };
  });

  return { scalars, extraData, tags, units };
}

export function defaultDiffSelection(plan: MetadataDiffPlan): DiffSelectionState {
  return {
    selectedScalars: new Set(
      plan.scalars.filter((s) => s.defaultSelected).map((s) => s.id),
    ),
    selectedExtraKeys: new Set(
      plan.extraData.filter((e) => e.defaultSelected).map((e) => e.key),
    ),
    selectedTagKeys: new Set(
      plan.tags.filter((t) => t.defaultSelected).map((t) => tagKey(t.tag)),
    ),
    selectedUnitIndices: new Set(
      plan.units
        .filter((u) => u.defaultSelected)
        .map((u) => u.unit.sortIndex),
    ),
  };
}

export function buildApplyImportInput(
  existing: WorkDetail | null,
  proposed: ProposedMetadata,
  selection: DiffSelectionState,
  downloadedCoverSha256: string | null,
  unitCoverShaBySortIndex?: Map<number, string>,
): ApplyMetadataImportInput {
  const extraDataPatch: Record<string, string> = {};
  for (const [k, v] of Object.entries(proposed.extraData)) {
    if (selection.selectedExtraKeys.has(k)) {
      extraDataPatch[k] = v;
    }
  }

  const addTags: CreateTagInput[] = proposed.tags.filter((t) =>
    selection.selectedTagKeys.has(tagKey(t)),
  );

  const scaffoldUnits: ScaffoldUnitInput[] = proposed.units
    .filter((u) => selection.selectedUnitIndices.has(u.sortIndex))
    .map((u) => ({
      unitKind: u.unitKind,
      sortIndex: u.sortIndex,
      numberLabel: u.numberLabel,
      title: u.title,
      characterCount: u.characterCount,
      pageCount: u.pageCount,
      durationSeconds: u.durationSeconds,
      coverBlobSha256: unitCoverShaBySortIndex?.get(u.sortIndex) ?? null,
    }));

  const pick = (id: ScalarFieldId) => selection.selectedScalars.has(id);
  const canonicalCategory = resolveProposedCategory(proposed);

  return {
    workUid: existing?.work.uid ?? null,
    expectedUpdatedAt: existing?.work.updatedAt,
    title: pick("title") ? proposed.title : existing ? undefined : proposed.title,
    category: pick("category") ? canonicalCategory : undefined,
    subcategory: pick("category") ? proposed.subcategory : undefined,
    language: existing ? undefined : (proposed.language ?? "Japanese"),
    description: pick("description") ? proposed.description : undefined,
    coverBlobSha256: pick("cover") ? downloadedCoverSha256 : undefined,
    characterCountTarget: pick("characterCountTarget")
      ? proposed.characterCountTarget
      : undefined,
    unitCountTarget: pick("unitCountTarget")
      ? proposed.unitCountTarget
      : undefined,
    extraDataPatch,
    addTags,
    scaffoldUnits,
  };
}
