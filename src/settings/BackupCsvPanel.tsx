import { useRef, useState } from "react";
import {
  AlertTriangle,
  Archive,
  CheckCircle2,
  Download,
  FileSpreadsheet,
  Loader2,
  RefreshCw,
  Upload,
} from "lucide-react";
import type {
  ActivityCsvAnalysis,
  ActivityCsvApplyResult,
  AppServices,
  FullBackupExportResponse,
  FullBackupRestoreResult,
  MediaCsvAction,
  MediaCsvAnalysis,
  MediaCsvApplyResult,
  MediaCsvWorkFields,
} from "../services/types";

interface BackupCsvPanelProps {
  services: AppServices;
  onDataChanged?: () => void;
}

function bytesToBase64(bytes: Uint8Array): string {
  const chunk = 8192;
  let bin = "";
  for (let i = 0; i < bytes.length; i += chunk) {
    bin += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(bin);
}

function base64ToBlob(base64: string, mimeType: string): Blob {
  const bin = atob(base64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) {
    bytes[i] = bin.charCodeAt(i);
  }
  return new Blob([bytes], { type: mimeType });
}

function triggerDownload(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  document.body.removeChild(a);
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function formatFieldValue(fields: MediaCsvWorkFields, key: string): string {
  switch (key) {
    case "category":
      return fields.category;
    case "subcategory":
      return fields.subcategory;
    case "status":
      return fields.status;
    case "trackingStatus":
    case "tracking_status":
      return fields.trackingStatus;
    case "language":
      return fields.language;
    case "description":
      return fields.description || "(empty)";
    case "characterCountTarget":
    case "character_count_target":
      return String(fields.characterCountTarget);
    case "unitCountTarget":
    case "unit_count_target":
      return String(fields.unitCountTarget);
    case "tags":
      return fields.tags.join("; ") || "(none)";
    case "extraData":
    case "extra_data":
      return JSON.stringify(fields.extraData);
    default:
      return "";
  }
}

export function BackupCsvPanel({ services, onDataChanged }: BackupCsvPanelProps) {
  const backupInputRef = useRef<HTMLInputElement | null>(null);
  const csvInputRef = useRef<HTMLInputElement | null>(null);

  const [exportingZip, setExportingZip] = useState(false);
  const [lastBackupExport, setLastBackupExport] =
    useState<FullBackupExportResponse | null>(null);
  const [stagedBackup, setStagedBackup] = useState<{
    filename: string;
    sizeBytes: number;
    base64: string;
  } | null>(null);
  const [restoringZip, setRestoringZip] = useState(false);
  const [restoreResult, setRestoreResult] =
    useState<FullBackupRestoreResult | null>(null);

  const [exportingCsv, setExportingCsv] = useState(false);
  const [analyzingCsv, setAnalyzingCsv] = useState(false);
  const [applyingCsv, setApplyingCsv] = useState(false);
  const [csvContent, setCsvContent] = useState<string | null>(null);
  const [csvFilename, setCsvFilename] = useState<string | null>(null);
  const [analysis, setAnalysis] = useState<MediaCsvAnalysis | null>(null);
  const [createSelections, setCreateSelections] = useState<Record<string, boolean>>({});
  const [conflictActions, setConflictActions] = useState<
    Record<string, MediaCsvAction>
  >({});
  const [occStaleError, setOccStaleError] = useState(false);
  const [applyResult, setApplyResult] = useState<MediaCsvApplyResult | null>(null);
  const [activityAnalysis, setActivityAnalysis] =
    useState<ActivityCsvAnalysis | null>(null);
  const [createMissingWorks, setCreateMissingWorks] = useState(true);
  const [activityApplyResult, setActivityApplyResult] =
    useState<ActivityCsvApplyResult | null>(null);

  const [error, setError] = useState<string | null>(null);

  const rowKey = (title: string, variant: string) => `${title}\0${variant}`;

  const isActivityLogCsv = (text: string): boolean => {
    const firstLine = text
      .replace(/^\uFEFF/, "")
      .split(/\r?\n/, 1)[0]
      ?.toLowerCase();
    if (!firstLine) return false;
    const cols = firstLine.split(",").map((c) => c.trim().replace(/^"|"$/g, ""));
    return cols.includes("date") && cols.includes("log name");
  };

  const handleExportZip = async () => {
    setExportingZip(true);
    setError(null);
    try {
      const res = await services.exportFullBackup();
      setLastBackupExport(res);
      triggerDownload(base64ToBlob(res.zipBase64, res.mimeType), res.filename);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setExportingZip(false);
    }
  };

  const handleSelectBackupFile = async (file: File) => {
    setError(null);
    setRestoreResult(null);
    try {
      const buf = new Uint8Array(await file.arrayBuffer());
      setStagedBackup({
        filename: file.name,
        sizeBytes: buf.byteLength,
        base64: bytesToBase64(buf),
      });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleConfirmRestore = async () => {
    if (!stagedBackup) return;
    setRestoringZip(true);
    setError(null);
    try {
      const res = await services.importFullBackup(stagedBackup.base64);
      setRestoreResult(res);
      setStagedBackup(null);
      onDataChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRestoringZip(false);
    }
  };

  const handleExportCsv = async () => {
    setExportingCsv(true);
    setError(null);
    try {
      const res = await services.exportMediaCsv();
      triggerDownload(new Blob([res.content], { type: res.mimeType }), res.filename);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setExportingCsv(false);
    }
  };

  const runCsvAnalyze = async (text: string, filename: string) => {
    setAnalyzingCsv(true);
    setError(null);
    setOccStaleError(false);
    setApplyResult(null);
    setActivityApplyResult(null);
    try {
      setCsvContent(text);
      setCsvFilename(filename);
      if (isActivityLogCsv(text)) {
        setAnalysis(null);
        const res = await services.analyzeActivityCsv(text);
        setActivityAnalysis(res);
      } else {
        setActivityAnalysis(null);
        const res = await services.analyzeMediaCsv(text);
        setAnalysis(res);
        const nextNew: Record<string, boolean> = {};
        for (const r of res.newRows) {
          nextNew[rowKey(r.title, r.variant)] = true;
        }
        setCreateSelections(nextNew);
        const nextConflicts: Record<string, MediaCsvAction> = {};
        for (const c of res.conflicts) {
          nextConflicts[rowKey(c.title, c.variant)] = "merge_non_empty";
        }
        setConflictActions(nextConflicts);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setAnalyzingCsv(false);
    }
  };

  const handleApplyActivityCsv = async () => {
    if (!csvContent || !activityAnalysis) return;
    setApplyingCsv(true);
    setError(null);
    try {
      const res = await services.applyActivityCsv({
        csvContent,
        createMissingWorks,
      });
      setActivityApplyResult(res);
      setActivityAnalysis(null);
      setCsvContent(null);
      onDataChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setApplyingCsv(false);
    }
  };

  const handleApplyCsv = async () => {
    if (!csvContent || !analysis) return;
    setApplyingCsv(true);
    setError(null);
    setOccStaleError(false);
    try {
      const selections = [
        ...analysis.newRows
          .filter((r) => createSelections[rowKey(r.title, r.variant)] !== false)
          .map((r) => ({
            title: r.title,
            variant: r.variant,
            reviewToken: r.reviewToken,
            action: "create" as MediaCsvAction,
          })),
        ...analysis.conflicts.map((c) => ({
          title: c.title,
          variant: c.variant,
          reviewToken: c.reviewToken,
          action: conflictActions[rowKey(c.title, c.variant)] ?? "keep_existing",
        })),
      ];
      const res = await services.applyMediaCsv({ csvContent, selections });
      setApplyResult(res);
      setAnalysis(null);
      setCsvContent(null);
      onDataChanged?.();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(msg);
      if (/concurrent|stale|token|conflict/i.test(msg)) {
        setOccStaleError(true);
      }
    } finally {
      setApplyingCsv(false);
    }
  };

  return (
    <div className="space-y-4 text-xs">
      {error && (
        <div className="space-y-2 rounded-xl border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-3 py-2 text-[var(--danger)]">
          <div>{error}</div>
          {occStaleError && csvContent && csvFilename && (
            <button
              type="button"
              onClick={() => void runCsvAnalyze(csvContent, csvFilename)}
              className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-primary)] px-3 py-1 text-[11px] font-semibold text-[var(--m3-on-primary)] cursor-pointer"
            >
              <RefreshCw className="h-3 w-3" />
              Re-Analyze Latest State
            </button>
          )}
        </div>
      )}

      {/* Atomic Full ZIP Backup & Restore */}
      <div className="space-y-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <div className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
              <Archive className="h-4 w-4 text-[var(--m3-primary)]" />
              Full Backup &amp; Restore (.zip)
            </div>
            <p className="mt-0.5 text-[11px] text-[var(--text-secondary)]">
              Exports your complete library, immersion history, and cover art into a single archive you can restore later.
            </p>
          </div>
          <div className="flex flex-wrap gap-2">
            <button
              type="button"
              disabled={exportingZip}
              onClick={() => void handleExportZip()}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
            >
              {exportingZip ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              Export Full Backup (.zip)
            </button>

            <input
              ref={backupInputRef}
              type="file"
              accept=".zip,application/zip"
              className="hidden"
              onChange={(e) => {
                const f = e.target.files?.[0];
                if (f) void handleSelectBackupFile(f);
                e.currentTarget.value = "";
              }}
            />
            <button
              type="button"
              disabled={restoringZip}
              onClick={() => backupInputRef.current?.click()}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3.5 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
            >
              <Upload className="h-3.5 w-3.5" />
              Import ZIP Backup...
            </button>
          </div>
        </div>

        {lastBackupExport && (
          <div className="flex items-center gap-2 rounded-xl bg-[var(--success)]/10 px-3 py-2 text-[11px] text-[var(--success)]">
            <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
            <span>
              Exported <strong>{lastBackupExport.filename}</strong> (
              {lastBackupExport.worksCount} works, {lastBackupExport.sessionsCount} sessions,{" "}
              {lastBackupExport.coversCount} covers,{" "}
              {(lastBackupExport.byteLength / 1024).toFixed(1)} KiB).
            </span>
          </div>
        )}

        {stagedBackup && (
          <div className="space-y-2 rounded-xl border border-amber-500/40 bg-amber-500/10 p-3">
            <div className="flex items-center gap-2 font-semibold text-amber-300">
              <AlertTriangle className="h-4 w-4 shrink-0" />
              Confirm Full Restore from &ldquo;{stagedBackup.filename}&rdquo; (
              {(stagedBackup.sizeBytes / 1024).toFixed(1)} KiB)
            </div>
            <p className="text-[11px] text-[var(--text-secondary)]">
              Kyaru will automatically save a safety backup of your current data before restoring this archive.
            </p>
            <div className="flex gap-2">
              <button
                type="button"
                disabled={restoringZip}
                onClick={() => void handleConfirmRestore()}
                className="inline-flex items-center gap-1 rounded-full bg-amber-500 px-3.5 py-1 text-xs font-semibold text-black disabled:opacity-50 cursor-pointer"
              >
                {restoringZip && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                Confirm Restore
              </button>
              <button
                type="button"
                disabled={restoringZip}
                onClick={() => setStagedBackup(null)}
                className="rounded-full bg-[var(--surface-2)] px-3.5 py-1 text-xs text-[var(--text-primary)] cursor-pointer"
              >
                Cancel
              </button>
            </div>
          </div>
        )}

        {restoreResult && (
          <div className="flex items-center gap-2 rounded-xl bg-[var(--success)]/10 px-3 py-2 text-[11px] text-[var(--success)]">
            <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
            <span>
              Restored {restoreResult.worksCount} works, {restoreResult.unitsCount} units,{" "}
              {restoreResult.sessionsCount} sessions, and {restoreResult.coversRestored} covers.
              Safety backup saved as{" "}
              <strong className="font-mono">{restoreResult.emergencyBackupFilename}</strong>.
            </span>
          </div>
        )}
      </div>

      {/* Media CSV Import / Export */}
      <div className="space-y-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <div className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
              <FileSpreadsheet className="h-4 w-4 text-[var(--accent)]" />
              Media CSV Import / Export
            </div>
            <p className="mt-0.5 text-[11px] text-[var(--text-secondary)]">
              Export your library to a spreadsheet or import a CSV and review any matching titles before applying changes.
            </p>
          </div>
          <div className="flex flex-wrap gap-2">
            <button
              type="button"
              disabled={exportingCsv}
              onClick={() => void handleExportCsv()}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3.5 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
            >
              {exportingCsv ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              Export Media CSV
            </button>

            <input
              ref={csvInputRef}
              type="file"
              accept=".csv,text/csv"
              className="hidden"
              onChange={(e) => {
                const f = e.target.files?.[0];
                if (f) {
                  void f.text().then((txt) => runCsvAnalyze(txt, f.name));
                }
                e.currentTarget.value = "";
              }}
            />
            <button
              type="button"
              disabled={analyzingCsv}
              onClick={() => csvInputRef.current?.click()}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
            >
              {analyzingCsv ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Upload className="h-3.5 w-3.5" />
              )}
              Analyze CSV Import...
            </button>
          </div>
        </div>

        {activityApplyResult && (
          <div className="flex items-center gap-2 rounded-xl bg-[var(--success)]/10 px-3 py-2 text-[11px] text-[var(--success)]">
            <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
            <span>
              Imported activity logs: {activityApplyResult.importedCount} added,{" "}
              {activityApplyResult.skippedDuplicates} duplicates skipped,{" "}
              {activityApplyResult.createdWorksCount} missing works created
              {activityApplyResult.skippedMissingWorks > 0
                ? `, ${activityApplyResult.skippedMissingWorks} skipped (missing work)`
                : ""}
              .
            </span>
          </div>
        )}

        {activityAnalysis && (
          <div className="space-y-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-semibold text-[var(--text-primary)]">
                  {csvFilename ?? "Activity Log Preview"}
                </span>
                <span className="rounded-full bg-[var(--surface-2)] px-2 py-0.5 text-[11px] text-[var(--text-secondary)]">
                  Kechimochi Activity Log
                </span>
                <span className="rounded-full bg-[var(--success)]/15 px-2 py-0.5 text-[11px] font-medium text-[var(--success)]">
                  {activityAnalysis.importableCount} to import
                </span>
                <span className="rounded-full bg-[var(--surface-2)] px-2 py-0.5 text-[11px] text-[var(--text-secondary)]">
                  {activityAnalysis.duplicateCount} duplicates
                </span>
                {activityAnalysis.missingWorksCount > 0 && (
                  <span className="rounded-full bg-amber-500/15 px-2 py-0.5 text-[11px] font-medium text-amber-400">
                    {activityAnalysis.missingWorksCount} missing works
                  </span>
                )}
              </div>
              <button
                type="button"
                onClick={() => {
                  setActivityAnalysis(null);
                  setCsvContent(null);
                }}
                className="text-[11px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
              >
                Clear
              </button>
            </div>

            {activityAnalysis.missingWorksCount > 0 && (
              <label className="flex cursor-pointer items-center gap-2 text-[11px] text-[var(--text-primary)]">
                <input
                  type="checkbox"
                  checked={createMissingWorks}
                  onChange={(e) => setCreateMissingWorks(e.target.checked)}
                  className="accent-[var(--accent)]"
                />
                <span>
                  Create missing works automatically ({activityAnalysis.missingWorks.slice(0, 3).join(", ")}
                  {activityAnalysis.missingWorks.length > 3 ? ", ..." : ""})
                </span>
              </label>
            )}

            <div className="flex justify-end">
              <button
                type="button"
                disabled={applyingCsv || activityAnalysis.importableCount === 0}
                onClick={() => void handleApplyActivityCsv()}
                className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
              >
                {applyingCsv && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                Import Activity Logs
              </button>
            </div>
          </div>
        )}

        {applyResult && (
          <div className="flex items-center gap-2 rounded-xl bg-[var(--success)]/10 px-3 py-2 text-[11px] text-[var(--success)]">
            <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
            <span>
              Applied CSV cleanly: {applyResult.createdCount} created,{" "}
              {applyResult.mergedCount} merged, {applyResult.overwrittenCount} overwritten,{" "}
              {applyResult.keptCount} kept unchanged.
            </span>
          </div>
        )}

        {analysis && (
          <div className="space-y-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-semibold text-[var(--text-primary)]">
                  {csvFilename ?? "CSV Preview"}
                </span>
                <span className="rounded-full bg-[var(--surface-2)] px-2 py-0.5 text-[11px] text-[var(--text-secondary)]">
                  {analysis.totalRows} rows
                </span>
                <span className="rounded-full bg-[var(--surface-2)] px-2 py-0.5 text-[11px] text-[var(--text-secondary)]">
                  {analysis.unchangedCount} unchanged
                </span>
                <span className="rounded-full bg-[var(--success)]/15 px-2 py-0.5 text-[11px] font-medium text-[var(--success)]">
                  {analysis.newRows.length} new
                </span>
                <span className="rounded-full bg-amber-500/15 px-2 py-0.5 text-[11px] font-medium text-amber-400">
                  {analysis.conflicts.length} modified/conflicts
                </span>
              </div>
              <button
                type="button"
                onClick={() => {
                  setAnalysis(null);
                  setCsvContent(null);
                }}
                className="text-[11px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
              >
                Discard
              </button>
            </div>

            {analysis.newRows.length > 0 && (
              <div className="space-y-1.5">
                <div className="font-semibold text-[var(--text-primary)]">
                  New Works to Create ({analysis.newRows.length})
                </div>
                <div className="max-h-40 space-y-1 overflow-y-auto pr-1">
                  {analysis.newRows.map((r) => {
                    const k = rowKey(r.title, r.variant);
                    const checked = createSelections[k] !== false;
                    return (
                      <label
                        key={k}
                        className="flex cursor-pointer items-center justify-between gap-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-1.5"
                      >
                        <div className="flex items-center gap-2">
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={(e) =>
                              setCreateSelections((prev) => ({
                                ...prev,
                                [k]: e.target.checked,
                              }))
                            }
                            className="accent-[var(--accent)]"
                          />
                          <span className="font-medium text-[var(--text-primary)]">
                            {r.title}
                          </span>
                          {r.variant && (
                            <span className="text-[11px] text-[var(--text-secondary)]">
                              ({r.variant})
                            </span>
                          )}
                        </div>
                        <span className="text-[11px] text-[var(--text-secondary)]">
                          {r.incoming.category} / {r.incoming.subcategory}
                        </span>
                      </label>
                    );
                  })}
                </div>
              </div>
            )}

            {analysis.conflicts.length > 0 && (
              <div className="space-y-2">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="font-semibold text-[var(--text-primary)]">
                    Existing Works with Changes ({analysis.conflicts.length})
                  </div>
                  <div className="flex gap-1.5">
                    {(
                      [
                        { action: "keep_existing", label: "Keep Existing All" },
                        { action: "merge_non_empty", label: "Merge Non-Empty All" },
                        { action: "overwrite", label: "Overwrite All" },
                      ] as Array<{ action: MediaCsvAction; label: string }>
                    ).map((bulk) => (
                      <button
                        key={bulk.action}
                        type="button"
                        onClick={() => {
                          const updated: Record<string, MediaCsvAction> = {};
                          for (const c of analysis.conflicts) {
                            updated[rowKey(c.title, c.variant)] = bulk.action;
                          }
                          setConflictActions(updated);
                        }}
                        className="rounded-full bg-[var(--surface-2)] px-2.5 py-0.5 text-[10px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                      >
                        {bulk.label}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="max-h-56 space-y-2 overflow-y-auto pr-1">
                  {analysis.conflicts.map((c) => {
                    const k = rowKey(c.title, c.variant);
                    const selAction = conflictActions[k] ?? "merge_non_empty";
                    return (
                      <div
                        key={k}
                        className="space-y-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2.5"
                      >
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div>
                            <span className="font-medium text-[var(--text-primary)]">
                              {c.title}
                            </span>
                            {c.variant && (
                              <span className="ml-1.5 text-[11px] text-[var(--text-secondary)]">
                                ({c.variant})
                              </span>
                            )}
                          </div>
                          <select
                            value={selAction}
                            onChange={(e) =>
                              setConflictActions((prev) => ({
                                ...prev,
                                [k]: e.target.value as MediaCsvAction,
                              }))
                            }
                            className="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-1 text-[11px] text-[var(--text-primary)]"
                          >
                            <option value="keep_existing">Keep Existing</option>
                            <option value="merge_non_empty">Merge Non-Empty</option>
                            <option value="overwrite">Overwrite (preserves gsm_sync)</option>
                          </select>
                        </div>

                        <div className="flex flex-wrap gap-1">
                          {c.differingFields.map((f) => (
                            <span
                              key={f}
                              className="rounded bg-[var(--surface-2)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--text-secondary)]"
                            >
                              {f}: {formatFieldValue(c.existing, f)} &rarr;{" "}
                              {formatFieldValue(c.incoming, f)}
                            </span>
                          ))}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            )}

            <div className="flex justify-end pt-1">
              <button
                type="button"
                disabled={
                  applyingCsv ||
                  (analysis.newRows.length === 0 && analysis.conflicts.length === 0)
                }
                onClick={() => void handleApplyCsv()}
                className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
              >
                {applyingCsv && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                Apply Selected CSV Changes
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
