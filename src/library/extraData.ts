import type { WorkSummary } from "../services/types";

export const LEADING_NUMBER_REGEX = /^[+-]?(?:\d{1,3}(?:,\d{3})+|\d+)(?:\.\d+)?/;

export type FacetValueType = "boolean" | "numeric" | "text";

export interface ExtraDataFacetSchema {
  key: string;
  valueType: FacetValueType;
  sampleCount: number;
}

export function parseLeadingNumber(value: string): number | null {
  const trimmed = value.trim();
  if (!trimmed) {
    return null;
  }
  const match = LEADING_NUMBER_REGEX.exec(trimmed);
  if (!match) {
    return null;
  }
  const normalized = match[0].replace(/,/g, "");
  const num = Number(normalized);
  return Number.isFinite(num) ? num : null;
}

export function getExtraDataEntry(
  extraData: Record<string, string>,
  key: string,
): { key: string; value: string } | undefined {
  if (Object.prototype.hasOwnProperty.call(extraData, key)) {
    return { key, value: extraData[key] };
  }
  const target = key.toLowerCase();
  for (const [k, v] of Object.entries(extraData)) {
    if (k.toLowerCase() === target) {
      return { key: k, value: v };
    }
  }
  return undefined;
}

export function getExtraDataValue(
  extraData: Record<string, string>,
  key: string,
): string | undefined {
  return getExtraDataEntry(extraData, key)?.value;
}

export function inferFacetSchemas(works: WorkSummary[]): ExtraDataFacetSchema[] {
  const buckets = new Map<
    string,
    { displayKey: string; values: string[] }
  >();

  for (const work of works) {
    for (const [rawKey, rawVal] of Object.entries(work.extraData)) {
      const normalizedKey = rawKey.trim().toLowerCase();
      if (!normalizedKey) {
        continue;
      }
      let bucket = buckets.get(normalizedKey);
      if (!bucket) {
        bucket = { displayKey: rawKey.trim(), values: [] };
        buckets.set(normalizedKey, bucket);
      }
      bucket.values.push(rawVal);
    }
  }

  const schemas: ExtraDataFacetSchema[] = [];
  for (const bucket of buckets.values()) {
    const nonEmpty = bucket.values.filter((v) => v.trim().length > 0);
    let valueType: FacetValueType;
    if (nonEmpty.length === 0) {
      valueType = "boolean";
    } else if (nonEmpty.every((v) => parseLeadingNumber(v) !== null)) {
      valueType = "numeric";
    } else {
      valueType = "text";
    }
    schemas.push({
      key: bucket.displayKey,
      valueType,
      sampleCount: bucket.values.length,
    });
  }

  return schemas.sort((a, b) => a.key.localeCompare(b.key));
}

export function resolveEffectiveCharacterTarget(work: {
  characterCountTarget: number;
  extraData: Record<string, string>;
}): number {
  if (work.characterCountTarget > 0) {
    return work.characterCountTarget;
  }
  const raw = getExtraDataValue(work.extraData, "Character count");
  if (!raw) return 0;
  const parsed = parseLeadingNumber(raw);
  return parsed !== null && parsed > 0 ? Math.round(parsed) : 0;
}

export function resolveManualReadingSpeed(
  extraData: Record<string, string>,
): number | null {
  const raw = getExtraDataValue(extraData, "Reading speed");
  if (!raw) return null;
  const parsed = parseLeadingNumber(raw);
  return parsed !== null && parsed > 0 ? parsed : null;
}
