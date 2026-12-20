import { ArrowDown, ArrowUp, Plus, Trash2, X } from "lucide-react";
import type { ExtraDataFacetSchema } from "./extraData";
import type {
  LibrarySortConfig,
  SortDirection,
  SortField,
  SortStage,
} from "./sortEngine";

interface SortPopoverProps {
  config: LibrarySortConfig;
  facetSchemas: ExtraDataFacetSchema[];
  groupByCategory: boolean;
  onGroupByCategoryChange: (next: boolean) => void;
  onChange: (config: LibrarySortConfig) => void;
  onClose: () => void;
}

const BUILTIN_SORT_FIELDS: Array<{
  label: string;
  field: Extract<SortField, { kind: "builtin" }>["field"];
}> = [
  { label: "Recently Updated", field: "updatedAt" },
  { label: "Last Activity", field: "lastActivity" },
  { label: "First Activity", field: "firstActivity" },
  { label: "Time Logged", field: "loggedSeconds" },
  { label: "Chars Logged", field: "loggedCharacters" },
  { label: "Title", field: "title" },
  { label: "Created Date", field: "createdAt" },
  { label: "Target Characters", field: "characterCountTarget" },
  { label: "Unit Count", field: "unitCount" },
  { label: "Tracking Status", field: "trackingStatus" },
  { label: "Category", field: "category" },
  { label: "Subcategory", field: "subcategory" },
];

function serializeSortField(field: SortField): string {
  return field.kind === "builtin"
    ? `builtin:${field.field}`
    : `extra:${field.key}`;
}

function parseSortField(raw: string): SortField {
  if (raw.startsWith("builtin:")) {
    return {
      kind: "builtin",
      field: raw.slice("builtin:".length) as Extract<
        SortField,
        { kind: "builtin" }
      >["field"],
    };
  }
  return { kind: "extraData", key: raw.slice("extra:".length) };
}

export function SortPopover({
  config,
  facetSchemas,
  groupByCategory,
  onGroupByCategoryChange,
  onChange,
  onClose,
}: SortPopoverProps) {
  const addStage = () => {
    const next: SortStage = {
      id: crypto.randomUUID(),
      field: { kind: "builtin", field: "title" },
      direction: "asc",
    };
    onChange({ ...config, stages: [...config.stages, next] });
  };

  const updateStage = (id: string, patch: Partial<SortStage>) => {
    onChange({
      ...config,
      stages: config.stages.map((s) => (s.id === id ? { ...s, ...patch } : s)),
    });
  };

  const removeStage = (id: string) => {
    onChange({
      ...config,
      stages: config.stages.filter((s) => s.id !== id),
    });
  };

  const toggleDir = (id: string, current: SortDirection) => {
    updateStage(id, { direction: current === "asc" ? "desc" : "asc" });
  };

  return (
    <div className="absolute right-0 top-full z-30 mt-2 w-[380px] max-w-[92vw] rounded-xl border border-[var(--border-strong)] bg-[var(--bg-elevated)] p-4 shadow-2xl">
      <div className="mb-3 flex items-center justify-between">
        <h3 className="text-sm font-semibold text-[var(--text-primary)]">
          Multi-Stage Sort
        </h3>
        <button
          type="button"
          onClick={onClose}
          className="rounded-lg p-1 text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
          aria-label="Close sort options"
        >
          <X className="h-4 w-4" />
        </button>
      </div>

      <div className="mb-3 space-y-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2.5">
        <label className="flex cursor-pointer items-center justify-between text-xs text-[var(--text-primary)]">
          <span>Group by category</span>
          <input
            type="checkbox"
            checked={groupByCategory}
            onChange={(e) => onGroupByCategoryChange(e.target.checked)}
            className="accent-[var(--accent)]"
          />
        </label>
        <label className="flex cursor-pointer items-center justify-between text-xs text-[var(--text-primary)]">
          <span>Pin Ongoing works first</span>
          <input
            type="checkbox"
            checked={config.keepOngoingFirst}
            onChange={(e) =>
              onChange({ ...config, keepOngoingFirst: e.target.checked })
            }
            className="accent-[var(--accent)]"
          />
        </label>
        <label className="flex cursor-pointer items-center justify-between text-xs text-[var(--text-primary)]">
          <span>Keep Archived works last</span>
          <input
            type="checkbox"
            checked={config.keepArchivedLast}
            onChange={(e) =>
              onChange({ ...config, keepArchivedLast: e.target.checked })
            }
            className="accent-[var(--accent)]"
          />
        </label>
      </div>

      <div className="space-y-2">
        {config.stages.map((stage, idx) => (
          <div
            key={stage.id}
            className="flex items-center gap-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2"
          >
            <span className="w-5 text-center text-xs font-medium text-[var(--text-muted)]">
              {idx + 1}.
            </span>
            <select
              value={serializeSortField(stage.field)}
              onChange={(e) =>
                updateStage(stage.id, { field: parseSortField(e.target.value) })
              }
              className="flex-1 rounded border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-1 text-xs text-[var(--text-primary)]"
            >
              <optgroup label="Built-in Fields">
                {BUILTIN_SORT_FIELDS.map((opt) => (
                  <option key={opt.field} value={`builtin:${opt.field}`}>
                    {opt.label}
                  </option>
                ))}
              </optgroup>
              {facetSchemas.length > 0 && (
                <optgroup label="extra_data Facets">
                  {facetSchemas.map((f) => (
                    <option key={f.key} value={`extra:${f.key}`}>
                      {f.key} ({f.valueType})
                    </option>
                  ))}
                </optgroup>
              )}
            </select>
            <button
              type="button"
              onClick={() => toggleDir(stage.id, stage.direction)}
              className="inline-flex items-center gap-1 rounded border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-1 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
              title="Toggle direction"
            >
              {stage.direction === "asc" ? (
                <>
                  <ArrowUp className="h-3 w-3" /> Asc
                </>
              ) : (
                <>
                  <ArrowDown className="h-3 w-3" /> Desc
                </>
              )}
            </button>
            <button
              type="button"
              onClick={() => removeStage(stage.id)}
              className="rounded p-1 text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--danger)]"
              aria-label="Remove sort stage"
            >
              <Trash2 className="h-3.5 w-3.5" />
            </button>
          </div>
        ))}
      </div>

      <button
        type="button"
        onClick={addStage}
        className="mt-3 inline-flex items-center gap-1 rounded-lg bg-[var(--accent)] px-3 py-1.5 text-xs font-medium text-white hover:bg-[var(--accent-hover)]"
      >
        <Plus className="h-3.5 w-3.5" />
        Add Sort Stage
      </button>
    </div>
  );
}
