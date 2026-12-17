import { Plus, Trash2, X } from "lucide-react";
import type { ExtraDataFacetSchema } from "./extraData";
import type {
  FilterCombinator,
  FilterField,
  FilterOperator,
  FilterRule,
} from "./filterEngine";

interface FilterBuilderProps {
  rules: FilterRule[];
  facetSchemas: ExtraDataFacetSchema[];
  onChange: (rules: FilterRule[]) => void;
  onClose: () => void;
}

const BUILTIN_OPTIONS: Array<{
  label: string;
  field: Extract<FilterField, { kind: "builtin" }>["field"];
}> = [
  { label: "Category", field: "category" },
  { label: "Subcategory", field: "subcategory" },
  { label: "Tracking Status", field: "trackingStatus" },
  { label: "Archive Status", field: "status" },
  { label: "Language", field: "language" },
  { label: "Target Characters", field: "characterCountTarget" },
  { label: "Target Units", field: "unitCountTarget" },
];

const OPERATOR_OPTIONS: Array<{ value: FilterOperator; label: string }> = [
  { value: "contains", label: "contains" },
  { value: "equals", label: "equals" },
  { value: "has", label: "exists / present" },
  { value: "gt", label: ">" },
  { value: "gte", label: ">=" },
  { value: "lt", label: "<" },
  { value: "lte", label: "<=" },
];

function serializeField(field: FilterField): string {
  if (field.kind === "tag") return "tag";
  if (field.kind === "builtin") return `builtin:${field.field}`;
  return `extra:${field.key}`;
}

function parseField(raw: string): FilterField {
  if (raw === "tag") return { kind: "tag" };
  if (raw.startsWith("builtin:")) {
    return {
      kind: "builtin",
      field: raw.slice("builtin:".length) as Extract<
        FilterField,
        { kind: "builtin" }
      >["field"],
    };
  }
  return { kind: "extraData", key: raw.slice("extra:".length) };
}

export function FilterBuilder({
  rules,
  facetSchemas,
  onChange,
  onClose,
}: FilterBuilderProps) {
  const addRule = (combinator: FilterCombinator = "AND") => {
    const next: FilterRule = {
      id: crypto.randomUUID(),
      combinator,
      negated: false,
      field: { kind: "builtin", field: "category" },
      operator: "equals",
      value: "Reading",
    };
    onChange([...rules, next]);
  };

  const updateRule = (id: string, patch: Partial<FilterRule>) => {
    onChange(rules.map((r) => (r.id === id ? { ...r, ...patch } : r)));
  };

  const removeRule = (id: string) => {
    onChange(rules.filter((r) => r.id !== id));
  };

  return (
    <div className="absolute right-0 top-full z-30 mt-2 w-[560px] max-w-[92vw] rounded-xl border border-[var(--border-strong)] bg-[var(--bg-elevated)] p-4 shadow-2xl">
      <div className="mb-3 flex items-center justify-between">
        <div>
          <h3 className="text-sm font-semibold text-[var(--text-primary)]">
            Filter Rules (DNF)
          </h3>
          <p className="text-xs text-[var(--text-muted)]">
            AND rules group together; OR starts an alternative match group.
          </p>
        </div>
        <button
          type="button"
          onClick={onClose}
          className="rounded-lg p-1 text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
          aria-label="Close filter builder"
        >
          <X className="h-4 w-4" />
        </button>
      </div>

      {rules.length === 0 ? (
        <div className="rounded-lg border border-dashed border-[var(--border-subtle)] px-3 py-5 text-center text-xs text-[var(--text-muted)]">
          No rules yet. Add a rule to filter by category, tags, or custom facets.
        </div>
      ) : (
        <div className="space-y-2">
          {rules.map((rule, idx) => (
            <div key={rule.id} className="space-y-1.5">
              {idx > 0 && rule.combinator === "OR" && (
                <div className="flex items-center gap-2 py-0.5">
                  <div className="h-px flex-1 bg-[var(--border-subtle)]" />
                  <span className="rounded-full bg-[var(--accent-soft)] px-2 py-0.5 text-[10px] font-semibold text-[var(--accent)]">
                    OR GROUP
                  </span>
                  <div className="h-px flex-1 bg-[var(--border-subtle)]" />
                </div>
              )}
              <div className="flex flex-wrap items-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2">
                {idx > 0 ? (
                  <select
                    value={rule.combinator}
                    onChange={(e) =>
                      updateRule(rule.id, {
                        combinator: e.target.value as FilterCombinator,
                      })
                    }
                    className="rounded border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-1 text-xs font-medium text-[var(--text-primary)]"
                  >
                    <option value="AND">AND</option>
                    <option value="OR">OR</option>
                  </select>
                ) : (
                  <span className="w-12 text-center text-xs font-medium text-[var(--text-muted)]">
                    WHERE
                  </span>
                )}

                <button
                  type="button"
                  onClick={() => updateRule(rule.id, { negated: !rule.negated })}
                  className={`rounded px-2 py-1 text-xs font-semibold ${
                    rule.negated
                      ? "bg-[var(--danger)]/20 text-[var(--danger)]"
                      : "bg-[var(--surface-2)] text-[var(--text-muted)]"
                  }`}
                >
                  {rule.negated ? "NOT" : "IS"}
                </button>

                <select
                  value={serializeField(rule.field)}
                  onChange={(e) =>
                    updateRule(rule.id, { field: parseField(e.target.value) })
                  }
                  className="min-w-[130px] flex-1 rounded border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-1 text-xs text-[var(--text-primary)]"
                >
                  <optgroup label="Built-in Fields">
                    {BUILTIN_OPTIONS.map((opt) => (
                      <option key={opt.field} value={`builtin:${opt.field}`}>
                        {opt.label}
                      </option>
                    ))}
                  </optgroup>
                  <optgroup label="Tags">
                    <option value="tag">Tag Name</option>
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

                <select
                  value={rule.operator}
                  onChange={(e) =>
                    updateRule(rule.id, {
                      operator: e.target.value as FilterOperator,
                    })
                  }
                  className="rounded border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-1 text-xs text-[var(--text-primary)]"
                >
                  {OPERATOR_OPTIONS.map((op) => (
                    <option key={op.value} value={op.value}>
                      {op.label}
                    </option>
                  ))}
                </select>

                {rule.operator !== "has" && (
                  <input
                    type="text"
                    value={rule.value}
                    onChange={(e) => updateRule(rule.id, { value: e.target.value })}
                    placeholder="Value..."
                    className="w-28 rounded border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-1 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)]"
                  />
                )}

                <button
                  type="button"
                  onClick={() => removeRule(rule.id)}
                  className="rounded p-1 text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--danger)]"
                  aria-label="Remove rule"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          ))}
        </div>
      )}

      <div className="mt-3 flex items-center justify-between">
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => addRule("AND")}
            className="inline-flex items-center gap-1 rounded-lg bg-[var(--accent)] px-3 py-1.5 text-xs font-medium text-white hover:bg-[var(--accent-hover)]"
          >
            <Plus className="h-3.5 w-3.5" />
            Add AND Rule
          </button>
          {rules.length > 0 && (
            <button
              type="button"
              onClick={() => addRule("OR")}
              className="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
            >
              <Plus className="h-3.5 w-3.5" />
              Add OR Group
            </button>
          )}
        </div>
        {rules.length > 0 && (
          <button
            type="button"
            onClick={() => onChange([])}
            className="text-xs text-[var(--text-secondary)] hover:text-[var(--danger)]"
          >
            Clear All
          </button>
        )}
      </div>
    </div>
  );
}
