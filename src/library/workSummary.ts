import type { WorkDetail, WorkSummary } from "../services/types";

export function toWorkSummary(detail: WorkDetail, prev?: WorkSummary | null): WorkSummary {
  const { description: _description, ...rest } = detail.work;
  void _description;

  let completedUnitCount = 0;
  let totalUnitChars = 0;
  for (const unit of detail.units) {
    if (unit.trackingStatus === "Complete") {
      completedUnitCount += 1;
    }
    totalUnitChars += unit.characterCount;
  }

  return {
    ...rest,
    tagUids: detail.tags.map((t) => t.uid),
    unitCount: detail.units.length,
    completedUnitCount,
    totalUnitChars,
    firstActivityDate: prev?.firstActivityDate ?? null,
    lastActivityDate: prev?.lastActivityDate ?? null,
    loggedSeconds: prev?.loggedSeconds ?? 0,
    loggedCharacters: prev?.loggedCharacters ?? 0,
    sessionCount: prev?.sessionCount ?? 0,
  };
}
