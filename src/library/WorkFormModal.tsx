import { useRef, useState, type ChangeEvent, type FormEvent } from "react";
import { ImagePlus, Plus, Trash2, X } from "lucide-react";
import type {
  AppServices,
  CreateWorkInput,
  MediaCategory,
  Tag,
  TrackingStatus,
  UpdateWorkInput,
  Work,
  WorkStatus,
} from "../services/types";
import { CoverImage } from "./CoverImage";
import { inferDefaultCategoryFromSubcategory } from "./mediaCategoryDefaults";
import { groupByTagNamespace } from "./tagGroups";

interface WorkFormModalProps {
  services: AppServices;
  existing?: { work: Work; tagUids: string[] } | null;
  tags: Tag[];
  onSubmit: (payload: {
    create?: CreateWorkInput;
    update?: UpdateWorkInput;
  }) => Promise<void>;
  onClose: () => void;
}

const CATEGORIES: Array<{ value: MediaCategory; label: string; presets: string[] }> = [
  { value: "Watching", label: "Watching", presets: ["Anime", "Movie", "Drama", "YouTube"] },
  { value: "Listening", label: "Listening", presets: ["Podcast", "Audiobook", "Drama CD"] },
  {
    value: "Reading",
    label: "Reading",
    presets: ["Light Novel", "Novel", "Web Novel", "Manga", "Article"],
  },
  { value: "Playing", label: "Playing", presets: ["Visual Novel", "Video Game", "Game"] },
];
const WORK_STATUSES: WorkStatus[] = ["Active", "Archived"];
const TRACKING_STATUSES: TrackingStatus[] = [
  "Ongoing",
  "Complete",
  "Paused",
  "Dropped",
  "Not Started",
  "Untracked",
];

export function WorkFormModal({
  services,
  existing,
  tags,
  onSubmit,
  onClose,
}: WorkFormModalProps) {
  const [title, setTitle] = useState(existing?.work.title ?? "");
  const [variant, setVariant] = useState(existing?.work.variant ?? "");
  const [coverBlobSha256, setCoverBlobSha256] = useState<string | null>(
    existing?.work.coverBlobSha256 ?? null,
  );
  const [coverUploading, setCoverUploading] = useState(false);
  const coverInputRef = useRef<HTMLInputElement>(null);
  const [category, setCategory] = useState<MediaCategory>(
    existing?.work.category ?? "Reading",
  );
  const [subcategory, setSubcategory] = useState(
    existing?.work.subcategory ?? "Light Novel",
  );
  const [categoryManuallyOverridden, setCategoryManuallyOverridden] = useState<boolean>(
    () => {
      if (!existing) return false;
      const initialDefault = inferDefaultCategoryFromSubcategory(
        existing.work.subcategory,
      );
      return initialDefault !== null && existing.work.category !== initialDefault;
    },
  );
  const [subcategoryTouched, setSubcategoryTouched] = useState<boolean>(
    Boolean(existing),
  );
  const [status, setStatus] = useState<WorkStatus>(
    existing?.work.status ?? "Active",
  );
  const [trackingStatus, setTrackingStatus] = useState<TrackingStatus>(
    existing?.work.trackingStatus ?? "Ongoing",
  );
  const [language, setLanguage] = useState(
    existing?.work.language ?? "Japanese",
  );
  const [description, setDescription] = useState(
    existing?.work.description ?? "",
  );
  const [characterCountTarget, setCharacterCountTarget] = useState(
    String(existing?.work.characterCountTarget ?? 0),
  );
  const [unitCountTarget, setUnitCountTarget] = useState(
    String(existing?.work.unitCountTarget ?? 0),
  );
  const [selectedTagUids, setSelectedTagUids] = useState<string[]>(
    existing?.tagUids ?? [],
  );
  const [extraRows, setExtraRows] = useState<Array<{ key: string; value: string }>>(
    existing
      ? Object.entries(existing.work.extraData).map(([key, value]) => ({
          key,
          value,
        }))
      : [],
  );
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const defaultCategory = inferDefaultCategoryFromSubcategory(subcategory);

  const toggleTag = (uid: string) => {
    setSelectedTagUids((prev) =>
      prev.includes(uid) ? prev.filter((x) => x !== uid) : [...prev, uid],
    );
  };

  const handleCoverFile = async (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    setError(null);
    setCoverUploading(true);
    try {
      const buf = await file.arrayBuffer();
      const sha = await services.uploadCoverBytes(new Uint8Array(buf));
      setCoverBlobSha256(sha);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setCoverUploading(false);
    }
  };

  const handleCategoryChange = (next: MediaCategory) => {
    setCategory(next);
    setCategoryManuallyOverridden(true);
    if (!existing && !subcategoryTouched) {
      const found = CATEGORIES.find((c) => c.value === next);
      if (found && found.presets.length > 0) {
        setSubcategory(found.presets[0]);
      }
    }
  };

  const handleSubcategoryChange = (nextSub: string) => {
    setSubcategory(nextSub);
    setSubcategoryTouched(true);
    if (!categoryManuallyOverridden) {
      const inferred = inferDefaultCategoryFromSubcategory(nextSub);
      if (inferred) {
        setCategory(inferred);
      }
    }
  };

  const handleResetCategoryToDefault = () => {
    if (!defaultCategory) return;
    setCategory(defaultCategory);
    setCategoryManuallyOverridden(false);
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const trimmedTitle = title.trim();
    if (!trimmedTitle) {
      setError("Title is required.");
      return;
    }

    const extraData: Record<string, string> = {};
    const seenLower = new Set<string>();
    for (const row of extraRows) {
      const k = row.key.trim();
      if (!k) continue;
      const lower = k.toLowerCase();
      if (seenLower.has(lower)) {
        setError(`Duplicate facet key "${k}" (keys are case-insensitive).`);
        return;
      }
      seenLower.add(lower);
      extraData[k] = row.value;
    }

    const charTarget = Math.max(0, Number.parseInt(characterCountTarget, 10) || 0);
    const unitTarget = Math.max(0, Number.parseInt(unitCountTarget, 10) || 0);

    setSubmitting(true);
    try {
      if (existing) {
        await onSubmit({
          update: {
            uid: existing.work.uid,
            title: trimmedTitle,
            variant: variant.trim(),
            category,
            subcategory: subcategory.trim() || "Unknown",
            status,
            trackingStatus,
            language: language.trim() || "Japanese",
            description,
            coverBlobSha256,
            characterCountTarget: charTarget,
            unitCountTarget: unitTarget,
            extraData,
            tagUids: selectedTagUids,
            expectedUpdatedAt: existing.work.updatedAt,
          },
        });
      } else {
        await onSubmit({
          create: {
            title: trimmedTitle,
            variant: variant.trim(),
            category,
            subcategory: subcategory.trim() || "Unknown",
            status,
            trackingStatus,
            language: language.trim() || "Japanese",
            description,
            coverBlobSha256,
            characterCountTarget: charTarget,
            unitCountTarget: unitTarget,
            extraData,
            tagUids: selectedTagUids,
          },
        });
      }
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-xs">
      <div className="max-h-[90vh] w-full max-w-2xl overflow-y-auto rounded-2xl border border-[var(--border-strong)] bg-[var(--bg-elevated)] p-6 shadow-2xl">
        <div className="mb-4 flex items-center justify-between">
          <h2 className="text-lg font-semibold text-[var(--text-primary)]">
            {existing ? "Edit Work" : "Add Work"}
          </h2>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
            aria-label="Close modal"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {error && (
          <div className="mb-4 rounded-lg border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-3 py-2 text-xs text-[var(--danger)]">
            {error}
          </div>
        )}

        <form onSubmit={handleSubmit} className="space-y-4">
          <div className="flex items-center gap-4 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
            <CoverImage
              services={services}
              sha256={coverBlobSha256}
              title={title || "Cover"}
              className="h-20 w-14"
            />
            <div className="space-y-1.5">
              <div className="text-xs font-medium text-[var(--text-secondary)]">
                Cover Image
              </div>
              <input
                ref={coverInputRef}
                type="file"
                accept="image/png,image/jpeg,image/webp,image/gif"
                onChange={(e) => void handleCoverFile(e)}
                className="hidden"
              />
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  disabled={coverUploading}
                  onClick={() => coverInputRef.current?.click()}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2.5 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50"
                >
                  <ImagePlus className="h-3.5 w-3.5" />
                  {coverUploading ? "Uploading..." : "Upload Cover"}
                </button>
                {coverBlobSha256 && (
                  <button
                    type="button"
                    disabled={coverUploading}
                    onClick={() => setCoverBlobSha256(null)}
                    className="rounded-lg px-2 py-1.5 text-xs text-[var(--text-muted)] hover:text-[var(--danger)]"
                  >
                    Remove
                  </button>
                )}
              </div>
            </div>
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <label className="sm:col-span-2 block">
              <span className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                Title *
              </span>
              <input
                type="text"
                required
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                placeholder="e.g. 本好きの下剋上"
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)] focus:border-[var(--accent)] focus:outline-none"
              />
            </label>
            <label className="block">
              <span className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                Variant
              </span>
              <input
                type="text"
                value={variant}
                onChange={(e) => setVariant(e.target.value)}
                placeholder="e.g. LN, WN, Manga"
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)] focus:border-[var(--accent)] focus:outline-none"
              />
            </label>
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div className="block">
              <div className="mb-1 flex items-center justify-between gap-2">
                <label
                  htmlFor="work-form-category"
                  className="text-xs font-medium text-[var(--text-secondary)]"
                >
                  Category
                </label>
                {defaultCategory && defaultCategory !== category && (
                  <button
                    type="button"
                    onClick={handleResetCategoryToDefault}
                    className="text-[11px] font-medium text-[var(--accent)] hover:underline cursor-pointer"
                  >
                    Reset to default ({defaultCategory})
                  </button>
                )}
              </div>
              <select
                id="work-form-category"
                value={category}
                onChange={(e) => handleCategoryChange(e.target.value as MediaCategory)}
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              >
                {CATEGORIES.map((c) => (
                  <option key={c.value} value={c.value}>
                    {c.label}
                  </option>
                ))}
              </select>
            </div>
            <div className="block">
              <label className="block">
                <span className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                  Subcategory
                </span>
                <input
                  type="text"
                  value={subcategory}
                  onChange={(e) => handleSubcategoryChange(e.target.value)}
                  placeholder="Light Novel, Visual Novel, Video Game, Anime..."
                  className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
                />
              </label>
              <div className="mt-1.5 flex flex-wrap gap-1">
                {(CATEGORIES.find((c) => c.value === category)?.presets ?? []).map((preset) => (
                  <button
                    key={preset}
                    type="button"
                    onClick={() => handleSubcategoryChange(preset)}
                    className={`rounded-full px-2 py-0.5 text-[10px] font-medium transition-colors cursor-pointer ${
                      subcategory === preset
                        ? "bg-[var(--accent-soft)] text-[var(--accent)]"
                        : "bg-[var(--surface-2)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    {preset}
                  </button>
                ))}
              </div>
            </div>
          </div>

          <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            <label className="block">
              <span className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                Tracking Status
              </span>
              <select
                value={trackingStatus}
                onChange={(e) =>
                  setTrackingStatus(e.target.value as TrackingStatus)
                }
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              >
                {TRACKING_STATUSES.map((s) => (
                  <option key={s} value={s}>
                    {s}
                  </option>
                ))}
              </select>
            </label>
            <label className="block">
              <span className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                Archive Status
              </span>
              <select
                value={status}
                onChange={(e) => setStatus(e.target.value as WorkStatus)}
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              >
                {WORK_STATUSES.map((s) => (
                  <option key={s} value={s}>
                    {s}
                  </option>
                ))}
              </select>
            </label>
            <label className="block">
              <span className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                Target Chars
              </span>
              <input
                type="number"
                min={0}
                value={characterCountTarget}
                onChange={(e) => setCharacterCountTarget(e.target.value)}
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
            <label className="block">
              <span className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                Target Units
              </span>
              <input
                type="number"
                min={0}
                value={unitCountTarget}
                onChange={(e) => setUnitCountTarget(e.target.value)}
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <label className="block">
              <span className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                Language
              </span>
              <input
                type="text"
                value={language}
                onChange={(e) => setLanguage(e.target.value)}
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
            <label className="sm:col-span-2 block">
              <span className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                Description
              </span>
              <textarea
                rows={2}
                value={description}
                onChange={(e) => setDescription(e.target.value)}
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>
          </div>

          {tags.length > 0 && (
            <div className="space-y-2.5">
              {groupByTagNamespace(tags, (t) => t.namespace).map((group) => (
                <div key={group.namespace}>
                  <span className="mb-1.5 block text-xs font-medium text-[var(--text-secondary)]">
                    {group.label}
                  </span>
                  <div className="flex flex-wrap gap-1.5">
                    {group.items.map((tag) => {
                      const active = selectedTagUids.includes(tag.uid);
                      return (
                        <button
                          key={tag.uid}
                          type="button"
                          onClick={() => toggleTag(tag.uid)}
                          className={`rounded-full border px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer ${
                            active
                              ? "border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]"
                              : "border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
                          }`}
                        >
                          {tag.name}
                        </button>
                      );
                    })}
                  </div>
                </div>
              ))}
            </div>
          )}

          <div>
            <div className="mb-1.5 flex items-center justify-between">
              <span className="text-xs font-medium text-[var(--text-secondary)]">
                extra_data Facets (leave value blank for boolean tag)
              </span>
              <button
                type="button"
                onClick={() =>
                  setExtraRows((prev) => [...prev, { key: "", value: "" }])
                }
                className="inline-flex items-center gap-1 rounded px-2 py-1 text-xs font-medium text-[var(--accent)] hover:bg-[var(--accent-soft)]"
              >
                <Plus className="h-3.5 w-3.5" /> Add Facet
              </button>
            </div>
            <div className="space-y-1.5">
              {extraRows.map((row, idx) => (
                <div key={idx} className="flex items-center gap-2">
                  <input
                    type="text"
                    value={row.key}
                    onChange={(e) =>
                      setExtraRows((prev) =>
                        prev.map((r, i) =>
                          i === idx ? { ...r, key: e.target.value } : r,
                        ),
                      )
                    }
                    placeholder="Key (e.g. Difficulty, NSFW)"
                    className="w-1/2 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
                  />
                  <input
                    type="text"
                    value={row.value}
                    onChange={(e) =>
                      setExtraRows((prev) =>
                        prev.map((r, i) =>
                          i === idx ? { ...r, value: e.target.value } : r,
                        ),
                      )
                    }
                    placeholder='Value ("" for boolean flag)'
                    className="w-1/2 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
                  />
                  <button
                    type="button"
                    onClick={() =>
                      setExtraRows((prev) => prev.filter((_, i) => i !== idx))
                    }
                    className="rounded p-1 text-[var(--text-muted)] hover:text-[var(--danger)]"
                    aria-label="Remove facet row"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              ))}
            </div>
          </div>

          <div className="flex justify-end gap-2 pt-2">
            <button
              type="button"
              onClick={onClose}
              className="rounded-lg border border-[var(--border-subtle)] px-4 py-2 text-sm text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={submitting}
              className="rounded-lg bg-[var(--accent)] px-4 py-2 text-sm font-medium text-white hover:bg-[var(--accent-hover)] disabled:opacity-50"
            >
              {submitting ? "Saving..." : existing ? "Save Changes" : "Create Work"}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
