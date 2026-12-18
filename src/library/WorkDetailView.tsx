import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  ArrowLeft,
  BookOpen,
  Clock,
  Download,
  Edit3,
  FolderSync,
  Link2,
  Plus,
  RefreshCw,
  Trash2,
} from "lucide-react";
import { formatDuration, formatWorkSpeed } from "../dashboard/formatters";
import { QuickLogModal } from "../dashboard/QuickLogModal";
import { DiffMergeModal } from "../importers/DiffMergeModal";
import { findRefreshableSource, type ProviderId } from "../importers";
import { MediaAssetBindModal } from "../reader/MediaAssetBindModal";
import {
  formatUnitProgressSummary,
  getMediaBadgeLabel,
  parseUnitReaderProgress,
} from "../reader/progress";
import type {
  AppServices,
  TrackingStatus,
  Unit,
  UnitKind,
  WorkDetail,
  WorkTelemetrySummary,
} from "../services/types";
import { CoverImage } from "./CoverImage";
import { resolveEffectiveCharacterTarget } from "./extraData";
import { toWorkSummary } from "./workSummary";
import { useTheme } from "../theme/ThemeContext";

interface WorkDetailViewProps {
  services: AppServices;
  workUid: string;
  latestDetail?: WorkDetail | null;
  onBack: () => void;
  onEditWork: (detail: WorkDetail) => void;
  onDetailChange: (detail: WorkDetail) => void;
  onWorkDeleted: (workUid: string) => void;
  onTitleChange: (title: string) => void;
  onOpenReader?: (workUid: string, unitUid: string) => void;
}

const UNIT_KINDS: UnitKind[] = ["volume", "chapter", "episode", "route", "part"];
const TRACKING_STATUSES: TrackingStatus[] = [
  "Not Started",
  "Ongoing",
  "Complete",
  "Paused",
  "Dropped",
  "Untracked",
];

function sortUnits(units: Unit[]): Unit[] {
  return [...units].sort(
    (a, b) => a.sortIndex - b.sortIndex || a.uid.localeCompare(b.uid),
  );
}

export function WorkDetailView({
  services,
  workUid,
  latestDetail,
  onBack,
  onEditWork,
  onDetailChange,
  onWorkDeleted,
  onTitleChange,
  onOpenReader,
}: WorkDetailViewProps) {
  const { activateWorkCover, clearWorkCover } = useTheme();
  const [detail, setDetail] = useState<WorkDetail | null>(null);
  const [telemetry, setTelemetry] = useState<WorkTelemetrySummary | null>(null);
  const [showQuickLog, setShowQuickLog] = useState(false);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [bindingUnit, setBindingUnit] = useState<Unit | null>(null);
  const [showRelinkBar, setShowRelinkBar] = useState(false);
  const [relinkFolder, setRelinkFolder] = useState("");
  const [relinkBusy, setRelinkBusy] = useState(false);
  const [relinkMessage, setRelinkMessage] = useState<string | null>(null);

  const [showUnitForm, setShowUnitForm] = useState(false);
  const [editingUnit, setEditingUnit] = useState<Unit | null>(null);
  const [unitKind, setUnitKind] = useState<UnitKind>("volume");
  const [numberLabel, setNumberLabel] = useState("");
  const [unitTitle, setUnitTitle] = useState("");
  const [charCount, setCharCount] = useState("0");
  const [pageCount, setPageCount] = useState("0");
  const [durationSec, setDurationSec] = useState("0");
  const [unitStatus, setUnitStatus] = useState<TrackingStatus>("Not Started");
  const [importModalSource, setImportModalSource] = useState<{
    open: boolean;
    source: { provider: ProviderId; url: string } | null;
  }>({ open: false, source: null });

  const unitsScrollRef = useRef<HTMLDivElement>(null);

  const loadDetail = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const [data, tel] = await Promise.all([
        services.getWorkDetail(workUid),
        services.getWorkTelemetry(workUid).catch(() => null),
      ]);
      setDetail(data);
      setTelemetry(tel);
      onTitleChange(data.work.title);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [services, workUid, onTitleChange]);

  useEffect(() => {
    void loadDetail();
  }, [loadDetail]);

  useEffect(() => {
    if (!detail) return;
    let cancelled = false;
    if (detail.work.coverBlobSha256) {
      void services.loadCoverUrl(detail.work.coverBlobSha256).then((url) => {
        if (!cancelled) {
          activateWorkCover(detail.work.uid, url);
        }
      });
    } else {
      activateWorkCover(detail.work.uid, null);
    }
    return () => {
      cancelled = true;
      clearWorkCover();
    };
  }, [detail, services, activateWorkCover, clearWorkCover]);

  // Synchronize immediately when parent edits work metadata/tags via WorkFormModal.
  useEffect(() => {
    if (latestDetail && latestDetail.work.uid === workUid) {
      setDetail(latestDetail);
      onTitleChange(latestDetail.work.title);
    }
  }, [latestDetail, workUid, onTitleChange]);

  const units = detail?.units ?? [];
  const unitVirtualizer = useVirtualizer({
    count: units.length,
    getScrollElement: () => unitsScrollRef.current,
    estimateSize: () => 46,
    overscan: 10,
  });

  const applyUnitsMutation = (nextUnits: Unit[]) => {
    if (!detail) return;
    const updated: WorkDetail = { ...detail, units: sortUnits(nextUnits) };
    setDetail(updated);
    onDetailChange(updated);
  };

  const openNewUnit = () => {
    const nextIndex = (detail?.units.length ?? 0) + 1;
    setEditingUnit(null);
    setUnitKind("volume");
    setNumberLabel(String(nextIndex));
    setUnitTitle("");
    setCharCount("0");
    setPageCount("0");
    setDurationSec("0");
    setUnitStatus("Not Started");
    setShowUnitForm(true);
  };

  const openEditUnit = (unit: Unit) => {
    setEditingUnit(unit);
    setUnitKind(unit.unitKind);
    setNumberLabel(unit.numberLabel);
    setUnitTitle(unit.title);
    setCharCount(String(unit.characterCount));
    setPageCount(String(unit.pageCount));
    setDurationSec(String(unit.durationSeconds));
    setUnitStatus(unit.trackingStatus);
    setShowUnitForm(true);
  };

  const handleSaveUnit = async (e: FormEvent) => {
    e.preventDefault();
    if (!detail) return;
    setError(null);
    try {
      const saved = await services.upsertUnit({
        uid: editingUnit?.uid,
        workUid: detail.work.uid,
        unitKind,
        sortIndex: editingUnit?.sortIndex ?? detail.units.length + 1,
        numberLabel: numberLabel.trim(),
        title: unitTitle.trim(),
        characterCount: Math.max(0, Number.parseInt(charCount, 10) || 0),
        pageCount: Math.max(0, Number.parseInt(pageCount, 10) || 0),
        durationSeconds: Math.max(0, Number.parseInt(durationSec, 10) || 0),
        trackingStatus: unitStatus,
      });
      setShowUnitForm(false);
      const exists = detail.units.some((u) => u.uid === saved.uid);
      const nextUnits = exists
        ? detail.units.map((u) => (u.uid === saved.uid ? saved : u))
        : [...detail.units, saved];
      applyUnitsMutation(nextUnits);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleUnitStatusChange = async (unit: Unit, nextStatus: TrackingStatus) => {
    if (!detail) return;
    setError(null);
    try {
      const saved = await services.upsertUnit({
        uid: unit.uid,
        workUid: unit.workUid,
        unitKind: unit.unitKind,
        sortIndex: unit.sortIndex,
        numberLabel: unit.numberLabel,
        title: unit.title,
        characterCount: unit.characterCount,
        pageCount: unit.pageCount,
        durationSeconds: unit.durationSeconds,
        trackingStatus: nextStatus,
      });
      applyUnitsMutation(
        detail.units.map((u) => (u.uid === saved.uid ? saved : u)),
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleDeleteUnit = async (unitUid: string) => {
    if (!detail) return;
    setError(null);
    try {
      await services.deleteUnit(unitUid);
      applyUnitsMutation(detail.units.filter((u) => u.uid !== unitUid));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleDeleteWork = async () => {
    if (!detail) return;
    if (!window.confirm(`Delete "${detail.work.title}" and all its units?`)) {
      return;
    }
    try {
      await services.deleteWork(detail.work.uid);
      onWorkDeleted(detail.work.uid);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  if (!detail && loading) {
    return (
      <div className="p-6 text-sm text-[var(--text-secondary)]">
        Loading work details...
      </div>
    );
  }

  if (!detail) {
    return (
      <div className="p-6">
        <button
          type="button"
          onClick={onBack}
          className="mb-4 inline-flex items-center gap-1.5 text-sm text-[var(--accent)] hover:underline"
        >
          <ArrowLeft className="h-4 w-4" /> Back to Collection
        </button>
        <div className="rounded-lg border border-[var(--danger)]/40 bg-[var(--danger)]/10 p-4 text-sm text-[var(--danger)]">
          {error ?? "Work not found."}
        </div>
      </div>
    );
  }

  const { work, tags } = detail;
  const totalUnitChars = units.reduce((acc, u) => acc + u.characterCount, 0);
  const completedUnits = units.filter((u) => u.trackingStatus === "Complete").length;
  const refreshSource = findRefreshableSource(work.extraData);
  const resumeUnit =
    units
      .filter((u) => u.trackingStatus !== "Complete" && u.trackingStatus !== "Dropped")
      .sort((a, b) => {
        const pa = parseUnitReaderProgress(a.readerProgressJson);
        const pb = parseUnitReaderProgress(b.readerProgressJson);
        const ta = Math.max(pa.lastOpenedAt ?? 0, pa.updatedAt ?? 0, a.mediaAssetUri ? a.updatedAt : 0);
        const tb = Math.max(pb.lastOpenedAt ?? 0, pb.updatedAt ?? 0, b.mediaAssetUri ? b.updatedAt : 0);
        return tb - ta || a.sortIndex - b.sortIndex;
      })[0] ?? units[0] ?? null;

  const handleRelinkFolderSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const clean = relinkFolder.trim();
    if (!clean) return;
    setRelinkBusy(true);
    setError(null);
    setRelinkMessage(null);
    try {
      const res = await services.relinkWorkMediaFolder(work.uid, clean);
      setRelinkMessage(
        `Matched ${res.matchedCount} unit(s), skipped ${res.skippedCount}, unmatched ${res.unmatchedUnitUids.length}.`,
      );
      await loadDetail();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRelinkBusy(false);
    }
  };

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto max-w-5xl space-y-6 p-6">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <button
            type="button"
            onClick={onBack}
            className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-sm text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
          >
            <ArrowLeft className="h-4 w-4" />
            Back to Collection
          </button>

          <div className="flex flex-wrap items-center gap-2">
            {resumeUnit && onOpenReader && (
              <button
                type="button"
                onClick={() => onOpenReader(work.uid, resumeUnit.uid)}
                className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--m3-primary)] px-3.5 py-1.5 text-sm font-semibold text-[var(--m3-on-primary)] hover:opacity-90 cursor-pointer"
              >
                <BookOpen className="h-4 w-4" />
                {resumeUnit.mediaAssetUri || resumeUnit.readerProgressJson !== "{}"
                  ? "Continue in Reader"
                  : "Open in Reader"}
              </button>
            )}
            {refreshSource && (
              <button
                type="button"
                onClick={() =>
                  setImportModalSource({
                    open: true,
                    source: {
                      provider: refreshSource.provider.id,
                      url: refreshSource.url,
                    },
                  })
                }
                className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--accent)]/40 bg-[var(--accent-soft)] px-3 py-1.5 text-sm font-medium text-[var(--accent)] hover:bg-[var(--accent)]/25"
              >
                <RefreshCw className="h-4 w-4" />
                Refresh ({refreshSource.provider.label})
              </button>
            )}
            <button
              type="button"
              onClick={() => setShowQuickLog(true)}
              className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--accent)] px-3 py-1.5 text-sm font-medium text-white hover:bg-[var(--accent-hover)]"
            >
              <Clock className="h-4 w-4" />
              Log Session
            </button>
            <button
              type="button"
              onClick={() => setImportModalSource({ open: true, source: null })}
              className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-sm text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
            >
              <Download className="h-4 w-4" />
              Import / Enrich
            </button>
            <button
              type="button"
              onClick={() => onEditWork(detail)}
              className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-sm text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
            >
              <Edit3 className="h-4 w-4" />
              Edit Work
            </button>
            <button
              type="button"
              onClick={handleDeleteWork}
              className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--danger)]/30 bg-[var(--danger)]/10 px-3 py-1.5 text-sm text-[var(--danger)] hover:bg-[var(--danger)]/20"
            >
              <Trash2 className="h-4 w-4" />
              Delete
            </button>
          </div>
        </div>

        {error && (
          <div className="rounded-xl border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-4 py-2.5 text-xs text-[var(--danger)]">
            {error}
          </div>
        )}

        <section className="m3-card-28 p-6">
          <div className="flex flex-wrap items-start justify-between gap-4">
            <div className="flex items-start gap-5">
              <CoverImage
                services={services}
                sha256={work.coverBlobSha256}
                title={work.title}
                className="h-32 w-24 shadow-md"
              />
              <div>
                <div className="flex flex-wrap items-center gap-2">
                <h1 className="text-2xl font-bold tracking-tight text-[var(--m3-on-surface)]">
                  {work.title}
                </h1>
                {work.variant && (
                  <span className="rounded-full bg-[var(--m3-surface-high)] px-2.5 py-0.5 text-xs font-medium text-[var(--m3-on-surface-variant)]">
                    {work.variant}
                  </span>
                )}
              </div>
              <div className="mt-2.5 flex flex-wrap gap-2 text-xs text-[var(--m3-on-surface-variant)]">
                <span className="rounded-full bg-[var(--m3-primary-container)] px-3 py-0.5 font-medium text-[var(--m3-on-primary-container)]">
                  {work.category}
                </span>
                <span className="rounded-full bg-[var(--surface-2)] px-2.5 py-0.5">
                  {work.subcategory}
                </span>
                <span className="rounded-full bg-[var(--surface-2)] px-2.5 py-0.5">
                  {work.trackingStatus}
                </span>
                <span className="rounded-full bg-[var(--surface-2)] px-2.5 py-0.5">
                  {work.language}
                </span>
                {work.status === "Archived" && (
                  <span className="rounded-full bg-[var(--warning)]/20 px-2.5 py-0.5 text-[var(--warning)]">
                    Archived
                  </span>
                )}
              </div>
              </div>
            </div>

            <div className="grid grid-cols-3 gap-4 text-right">
              <div>
                <div className="text-xs text-[var(--text-muted)]">Units</div>
                <div className="text-lg font-semibold text-[var(--text-primary)]">
                  {completedUnits} / {units.length || work.unitCountTarget}
                </div>
              </div>
              <div>
                <div className="text-xs text-[var(--text-muted)]">Unit Chars</div>
                <div className="text-lg font-semibold text-[var(--text-primary)]">
                  {totalUnitChars.toLocaleString()}
                </div>
              </div>
              <div>
                <div className="text-xs text-[var(--text-muted)]">Target Chars</div>
                <div className="text-lg font-semibold text-[var(--text-primary)]">
                  {resolveEffectiveCharacterTarget(work).toLocaleString()}
                </div>
              </div>
            </div>
          </div>

          {work.description && (
            <p className="mt-4 whitespace-pre-wrap text-sm leading-relaxed text-[var(--text-secondary)]">
              {work.description}
            </p>
          )}

          {tags.length > 0 && (
            <div className="mt-4 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] p-3">
              <div className="mb-2 text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                Tags ({tags.length})
              </div>
              <div className="flex flex-wrap gap-1.5">
                {tags.map((tag) => (
                  <span
                    key={tag.uid}
                    className="rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-high)] px-2.5 py-0.5 text-xs text-[var(--m3-on-surface-variant)]"
                  >
                    {tag.namespace}:{tag.name}
                  </span>
                ))}
              </div>
            </div>
          )}

          {telemetry && (
            <div className="mt-4 grid grid-cols-2 gap-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-3.5 text-xs sm:grid-cols-4">
              <div>
                <div className="text-[var(--text-muted)]">Logged Immersion</div>
                <div className="mt-0.5 font-semibold text-[var(--text-primary)]">
                  {formatDuration(
                    telemetry.totalActiveSeconds + telemetry.totalLookupSeconds,
                  )}
                </div>
              </div>
              <div>
                <div className="text-[var(--text-muted)]">Chars Read</div>
                <div className="mt-0.5 font-semibold text-[var(--text-primary)]">
                  {telemetry.totalCharsRead.toLocaleString()}
                  {telemetry.effectiveCharacterTarget > 0
                    ? ` / ${telemetry.effectiveCharacterTarget.toLocaleString()}`
                    : ""}
                </div>
              </div>
              <div>
                <div className="text-[var(--text-muted)]">Reading / Study Speed</div>
                <div className="mt-0.5 font-semibold text-[var(--text-primary)]">
                  {formatWorkSpeed(
                    telemetry.category,
                    telemetry.subcategory,
                    telemetry.effectiveSpeedCph,
                    telemetry.effectiveSpeedPph,
                    telemetry.studyToRuntimeRatio,
                  )}
                </div>
              </div>
              <div>
                <div className="text-[var(--text-muted)]">Estimated Remaining</div>
                <div className="mt-0.5 font-semibold text-[var(--text-primary)]">
                  {telemetry.estimatedHoursRemaining !== null
                    ? `${telemetry.estimatedHoursRemaining.toFixed(1)} hrs`
                    : "—"}
                </div>
              </div>
            </div>
          )}

          {Object.keys(work.extraData).length > 0 && (
            <div className="mt-4 border-t border-[var(--border-subtle)] pt-4">
              <h3 className="mb-2 text-xs font-semibold uppercase tracking-wider text-[var(--text-muted)]">
                Facets & Metadata
              </h3>
              <div className="flex flex-wrap gap-2">
                {Object.entries(work.extraData).map(([k, v]) => (
                  <span
                    key={k}
                    className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1 text-xs"
                  >
                    <span className="font-medium text-[var(--text-primary)]">
                      {k}
                    </span>
                    {v !== "" && (
                      <span className="text-[var(--text-secondary)]">: {v}</span>
                    )}
                  </span>
                ))}
              </div>
            </div>
          )}
        </section>

        <section className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-6">
          <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-base font-semibold text-[var(--text-primary)]">
                Units ({units.length.toLocaleString()})
              </h2>
              <p className="text-xs text-[var(--text-muted)]">
                Track individual volumes, chapters, routes, or episodes under this work.
              </p>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              {units.length > 0 && (
                <button
                  type="button"
                  onClick={() => {
                    setShowRelinkBar((v) => !v);
                    setRelinkMessage(null);
                  }}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                >
                  <FolderSync className="h-3.5 w-3.5" />
                  Relink Folder
                </button>
              )}
              <button
                type="button"
                onClick={openNewUnit}
                className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--accent)] px-3 py-1.5 text-xs font-medium text-white hover:bg-[var(--accent-hover)]"
              >
                <Plus className="h-3.5 w-3.5" />
                Add Unit
              </button>
            </div>
          </div>

          {showRelinkBar && (
            <form
              onSubmit={handleRelinkFolderSubmit}
              className="mb-4 flex flex-wrap items-center gap-2 rounded-xl border border-[var(--border-strong)] bg-[var(--bg-elevated)] p-3"
            >
              <input
                type="text"
                value={relinkFolder}
                onChange={(e) => setRelinkFolder(e.target.value)}
                placeholder="/path/to/series/folder (matches SHA-256 first, then filename/number)"
                className="min-w-[240px] flex-1 rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 font-mono text-xs text-[var(--text-primary)]"
              />
              <button
                type="submit"
                disabled={relinkBusy || !relinkFolder.trim()}
                className="rounded-lg bg-[var(--m3-primary)] px-3 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
              >
                {relinkBusy ? "Scanning..." : "Scan & Relink"}
              </button>
              {relinkMessage && (
                <span className="w-full text-xs text-[var(--m3-primary)]">
                  {relinkMessage}
                </span>
              )}
            </form>
          )}

          {showUnitForm && (
            <form
              onSubmit={handleSaveUnit}
              className="mb-4 grid grid-cols-2 gap-3 rounded-xl border border-[var(--border-strong)] bg-[var(--bg-elevated)] p-4 sm:grid-cols-6"
            >
              <label className="block">
                <span className="mb-1 block text-xs text-[var(--text-secondary)]">Kind</span>
                <select
                  value={unitKind}
                  onChange={(e) => setUnitKind(e.target.value as UnitKind)}
                  className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1.5 text-xs text-[var(--text-primary)]"
                >
                  {UNIT_KINDS.map((k) => (
                    <option key={k} value={k}>
                      {k}
                    </option>
                  ))}
                </select>
              </label>
              <label className="block">
                <span className="mb-1 block text-xs text-[var(--text-secondary)]">Number</span>
                <input
                  type="text"
                  value={numberLabel}
                  onChange={(e) => setNumberLabel(e.target.value)}
                  placeholder="1"
                  className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1.5 text-xs text-[var(--text-primary)]"
                />
              </label>
              <label className="col-span-2 block">
                <span className="mb-1 block text-xs text-[var(--text-secondary)]">Title</span>
                <input
                  type="text"
                  value={unitTitle}
                  onChange={(e) => setUnitTitle(e.target.value)}
                  placeholder="Optional unit title"
                  className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1.5 text-xs text-[var(--text-primary)]"
                />
              </label>
              <label className="block">
                <span className="mb-1 block text-xs text-[var(--text-secondary)]">Chars</span>
                <input
                  type="number"
                  min={0}
                  value={charCount}
                  onChange={(e) => setCharCount(e.target.value)}
                  className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1.5 text-xs text-[var(--text-primary)]"
                />
              </label>
              <label className="block">
                <span className="mb-1 block text-xs text-[var(--text-secondary)]">Status</span>
                <select
                  value={unitStatus}
                  onChange={(e) => setUnitStatus(e.target.value as TrackingStatus)}
                  className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1.5 text-xs text-[var(--text-primary)]"
                >
                  {TRACKING_STATUSES.map((s) => (
                    <option key={s} value={s}>
                      {s}
                    </option>
                  ))}
                </select>
              </label>
              <label className="block">
                <span className="mb-1 block text-xs text-[var(--text-secondary)]">Pages</span>
                <input
                  type="number"
                  min={0}
                  value={pageCount}
                  onChange={(e) => setPageCount(e.target.value)}
                  className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1.5 text-xs text-[var(--text-primary)]"
                />
              </label>
              <label className="block">
                <span className="mb-1 block text-xs text-[var(--text-secondary)]">Duration (s)</span>
                <input
                  type="number"
                  min={0}
                  value={durationSec}
                  onChange={(e) => setDurationSec(e.target.value)}
                  className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1.5 text-xs text-[var(--text-primary)]"
                />
              </label>
              <div className="col-span-2 flex items-end justify-end gap-2 sm:col-span-4">
                <button
                  type="button"
                  onClick={() => setShowUnitForm(false)}
                  className="rounded border border-[var(--border-subtle)] px-3 py-1.5 text-xs text-[var(--text-secondary)]"
                >
                  Cancel
                </button>
                <button
                  type="submit"
                  className="rounded bg-[var(--accent)] px-3 py-1.5 text-xs font-medium text-white hover:bg-[var(--accent-hover)]"
                >
                  {editingUnit ? "Update Unit" : "Save Unit"}
                </button>
              </div>
            </form>
          )}

          {units.length === 0 ? (
            <div className="rounded-xl border border-dashed border-[var(--border-subtle)] py-8 text-center text-sm text-[var(--text-muted)]">
              No units added yet.
            </div>
          ) : (
            <div>
              <div className="grid grid-cols-12 border-b border-[var(--border-subtle)] pb-2 text-xs font-medium text-[var(--text-muted)]">
                <div className="col-span-2 pr-2">Unit</div>
                <div className="col-span-4 pr-2">Title &amp; Media</div>
                <div className="col-span-1 pr-2 text-right">Chars</div>
                <div className="col-span-1 pr-2 text-right">Pages</div>
                <div className="col-span-2 pr-2">Status</div>
                <div className="col-span-2 text-right">Actions</div>
              </div>

              <div
                ref={unitsScrollRef}
                className="max-h-[520px] overflow-y-auto"
              >
                <div
                  style={{
                    height: `${unitVirtualizer.getTotalSize()}px`,
                    width: "100%",
                    position: "relative",
                  }}
                >
                  {unitVirtualizer.getVirtualItems().map((vRow) => {
                    const unit = units[vRow.index];
                    const unitStats = telemetry?.perUnit.find((u) => u.unitUid === unit.uid);
                    const mediaBadge = getMediaBadgeLabel(unit.mediaAssetUri);
                    const progressLabel = formatUnitProgressSummary(
                      parseUnitReaderProgress(unit.readerProgressJson),
                      work.category,
                      work.subcategory,
                    );
                    return (
                      <div
                        key={unit.uid}
                        style={{
                          position: "absolute",
                          top: 0,
                          left: 0,
                          width: "100%",
                          height: `${vRow.size}px`,
                          transform: `translateY(${vRow.start}px)`,
                        }}
                        className="grid grid-cols-12 items-center border-b border-[var(--border-subtle)] text-sm hover:bg-[var(--surface-2)]/50"
                      >
                        <div className="col-span-2 truncate pr-2 text-xs font-medium text-[var(--text-secondary)]">
                          {unit.unitKind} {unit.numberLabel}
                        </div>
                        <div className="col-span-4 flex items-center gap-1.5 overflow-hidden pr-2 text-[var(--text-primary)]">
                          <span className="truncate">{unit.title || "—"}</span>
                          {mediaBadge && (
                            <span className="shrink-0 rounded-full bg-[var(--m3-primary-container)] px-1.5 py-0.5 text-[10px] font-bold uppercase text-[var(--m3-on-primary-container)]">
                              {mediaBadge}
                            </span>
                          )}
                          {progressLabel && (
                            <span className="shrink-0 rounded-full bg-[var(--surface-2)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--m3-primary)]">
                              {progressLabel}
                            </span>
                          )}
                          {unitStats && (unitStats.activeSeconds > 0 || unitStats.charsRead > 0) && (
                            <span className="hidden truncate text-[11px] text-[var(--text-muted)] xl:inline">
                              ({formatDuration(unitStats.activeSeconds + unitStats.lookupSeconds)}
                              {unitStats.charsRead > 0 ? ` · ${unitStats.charsRead.toLocaleString()} ch` : ""}
                              {unitStats.cph > 0 ? ` · ${Math.round(unitStats.cph).toLocaleString()} CPH` : ""})
                            </span>
                          )}
                        </div>
                        <div className="col-span-1 pr-2 text-right tabular-nums text-xs text-[var(--text-secondary)]">
                          {unit.characterCount > 0 ? unit.characterCount.toLocaleString() : "—"}
                        </div>
                        <div className="col-span-1 pr-2 text-right tabular-nums text-xs text-[var(--text-secondary)]">
                          {unit.pageCount > 0 ? unit.pageCount.toLocaleString() : "—"}
                        </div>
                        <div className="col-span-2 pr-2">
                          <select
                            value={unit.trackingStatus}
                            onChange={(e) =>
                              void handleUnitStatusChange(
                                unit,
                                e.target.value as TrackingStatus,
                              )
                            }
                            className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-1 text-xs text-[var(--text-primary)]"
                          >
                            {TRACKING_STATUSES.map((s) => (
                              <option key={s} value={s}>
                                {s}
                              </option>
                            ))}
                          </select>
                        </div>
                        <div className="col-span-2 text-right">
                          <div className="inline-flex items-center gap-0.5">
                            {onOpenReader && (
                              <button
                                type="button"
                                onClick={() => onOpenReader(work.uid, unit.uid)}
                                className="rounded p-1 text-[var(--m3-primary)] hover:bg-[var(--m3-primary-container)] cursor-pointer"
                                aria-label="Open unit in reader"
                                title="Open in Reader"
                              >
                                <BookOpen className="h-3.5 w-3.5" />
                              </button>
                            )}
                            <button
                              type="button"
                              onClick={() => setBindingUnit(unit)}
                              className={`rounded p-1 hover:bg-[var(--surface-hover)] cursor-pointer ${
                                unit.mediaAssetUri
                                  ? "text-[var(--m3-primary)]"
                                  : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                              }`}
                              aria-label="Bind unit media"
                              title={unit.mediaAssetUri ? "Manage Bound Media" : "Bind Media File / URL"}
                            >
                              <Link2 className="h-3.5 w-3.5" />
                            </button>
                            <button
                              type="button"
                              onClick={() => openEditUnit(unit)}
                              className="rounded p-1 text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
                              aria-label="Edit unit"
                            >
                              <Edit3 className="h-3.5 w-3.5" />
                            </button>
                            <button
                              type="button"
                              onClick={() => void handleDeleteUnit(unit.uid)}
                              className="rounded p-1 text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--danger)]"
                              aria-label="Delete unit"
                            >
                              <Trash2 className="h-3.5 w-3.5" />
                            </button>
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            </div>
          )}
        </section>
      </div>
      {importModalSource.open && (
        <DiffMergeModal
          services={services}
          existingDetail={detail}
          initialSource={importModalSource.source}
          onApplied={(updated) => {
            setDetail(updated);
            onDetailChange(updated);
            onTitleChange(updated.work.title);
          }}
          onClose={() => setImportModalSource({ open: false, source: null })}
        />
      )}
      {showQuickLog && detail && (
        <QuickLogModal
          services={services}
          works={[toWorkSummary(detail)]}
          initialWorkUid={detail.work.uid}
          onLogged={() => void loadDetail()}
          onClose={() => setShowQuickLog(false)}
        />
      )}
      {bindingUnit && detail && (
        <MediaAssetBindModal
          services={services}
          work={detail.work}
          unit={bindingUnit}
          onClose={() => setBindingUnit(null)}
          onUnitUpdated={(updatedUnit) => {
            setBindingUnit(updatedUnit);
            const nextDetail: WorkDetail = {
              ...detail,
              units: detail.units.map((u) =>
                u.uid === updatedUnit.uid ? updatedUnit : u,
              ),
            };
            setDetail(nextDetail);
            onDetailChange(nextDetail);
          }}
          onOpenReader={onOpenReader}
        />
      )}
    </div>
  );
}
