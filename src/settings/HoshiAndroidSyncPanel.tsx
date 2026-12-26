import { useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  Archive,
  BookOpen,
  CheckCircle2,
  Cloud,
  Download,
  FolderOpen,
  FolderSync,
  Loader2,
  RefreshCw,
  Upload,
} from "lucide-react";
import type {
  AppServices,
  GoogleDriveAuthStatus,
  HoshiAndroidConfig,
  HoshiAndroidSyncReport,
  HoshiAndroidTargetKind,
  HoshiSyncDirection,
} from "../services/types";

interface HoshiAndroidSyncPanelProps {
  services: AppServices;
  googleDriveStatus: GoogleDriveAuthStatus;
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
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

const TARGET_OPTIONS: Array<{
  id: HoshiAndroidTargetKind;
  label: string;
  icon: typeof Cloud;
}> = [
  { id: "google_drive", label: "Google Drive", icon: Cloud },
  { id: "local_folder", label: "Folder", icon: FolderSync },
  { id: "backup_archive", label: "Backup (.hoshi / .zip)", icon: Archive },
];

export function HoshiAndroidSyncPanel({
  services,
  googleDriveStatus,
  onDataChanged,
}: HoshiAndroidSyncPanelProps) {
  const isWeb = services.kind === "web";
  const archiveInputRef = useRef<HTMLInputElement | null>(null);
  const [cfg, setCfg] = useState<HoshiAndroidConfig | null>(null);
  const [folderDraft, setFolderDraft] = useState("");
  const [saving, setSaving] = useState(false);
  const [busy, setBusy] = useState<"preview" | "sync" | "export" | "import" | null>(null);
  const [stagedArchive, setStagedArchive] = useState<{
    fileName: string;
    sizeBytes: number;
    base64Bytes: string;
  } | null>(null);
  const [report, setReport] = useState<HoshiAndroidSyncReport | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void services
      .getHoshiAndroidConfig()
      .then((loaded) => {
        if (!cancelled) {
          setCfg(loaded);
          setFolderDraft(loaded.localFolderPath);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [services]);

  if (!cfg) {
    return null;
  }

  const persistConfig = async (overrides: Partial<HoshiAndroidConfig> = {}) => {
    setSaving(true);
    setError(null);
    setNotice(null);
    try {
      const saved = await services.updateHoshiAndroidConfig({
        targetKind: overrides.targetKind ?? cfg.targetKind,
        direction: overrides.direction ?? cfg.direction,
        localFolderPath: overrides.localFolderPath ?? folderDraft,
        importSessions: overrides.importSessions ?? cfg.importSessions,
        exportSessions: overrides.exportSessions ?? cfg.exportSessions,
      });
      setCfg(saved);
      setFolderDraft(saved.localFolderPath);
      setNotice("Hoshi settings saved.");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleChooseFolder = async () => {
    setError(null);
    setNotice(null);
    try {
      const picked = await services.pickLocalFolder(
        "Select Hoshi Reader Sync Folder",
      );
      if (picked && picked.trim().length > 0) {
        await persistConfig({ localFolderPath: picked.trim() });
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const runTargetAction = async (mode: "preview" | "sync") => {
    setBusy(mode);
    setError(null);
    setNotice(null);
    try {
      const req = {
        targetKind: cfg.targetKind,
        direction: cfg.direction,
        localFolderPath: cfg.targetKind === "local_folder" ? folderDraft : undefined,
        importSessions: cfg.importSessions,
        exportSessions: cfg.exportSessions,
      };
      const res =
        mode === "preview"
          ? await services.previewHoshiAndroidSync(req)
          : await services.runHoshiAndroidSync(req);
      setReport(res);
      if (mode === "sync") {
        setCfg((prev) => (prev ? { ...prev, lastSyncAtMs: res.syncedAtMs } : prev));
        setNotice(
          `Synced ${res.matchedBooks} matched book(s) (${res.unitsUpdated} unit update(s), ${res.remoteBooksWritten} remote write(s)).`,
        );
        onDataChanged?.();
      } else {
        setNotice(
          `Preview ready: ${res.matchedBooks} matched, ${res.unmatchedHoshiBooks} unmatched.`,
        );
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(null);
    }
  };

  const handleStageArchive = async (file: File) => {
    setError(null);
    setNotice(null);
    try {
      const buf = new Uint8Array(await file.arrayBuffer());
      setStagedArchive({
        fileName: file.name,
        sizeBytes: buf.byteLength,
        base64Bytes: bytesToBase64(buf),
      });
      setNotice(`Staged ${file.name} (${(buf.byteLength / 1024).toFixed(1)} KB).`);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleImportArchive = async (dryRun: boolean) => {
    if (!stagedArchive) return;
    setBusy(dryRun ? "preview" : "import");
    setError(null);
    setNotice(null);
    try {
      const res = await services.importHoshiAndroidArchive({
        fileName: stagedArchive.fileName,
        base64Bytes: stagedArchive.base64Bytes,
        dryRun,
        importSessions: cfg.importSessions,
      });
      setReport(res);
      if (!dryRun) {
        setNotice(
          `Imported backup progress for ${res.matchedBooks} matched book(s) (${res.sessionsImported} session(s)).`,
        );
        onDataChanged?.();
      } else {
        setNotice(
          `Backup preview ready: ${res.matchedBooks} matched, ${res.unmatchedHoshiBooks} unmatched.`,
        );
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(null);
    }
  };

  const handleExportArchive = async () => {
    setBusy("export");
    setError(null);
    setNotice(null);
    try {
      const res = await services.exportHoshiAndroidArchive({
        includeSessions: cfg.exportSessions,
      });
      const blob = base64ToBlob(res.base64Zip, "application/zip");
      triggerDownload(blob, res.filename);
      setNotice(
        `Exported ${res.bookCount} EPUB progress record(s) to ${res.filename}.`,
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(null);
    }
  };

  const driveMissingHoshiScope =
    googleDriveStatus.connected && googleDriveStatus.hoshiDriveScopeGranted === false;

  return (
    <div className="space-y-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 font-semibold text-[var(--text-primary)]">
          <BookOpen className="h-4 w-4 text-[var(--accent)]" />
          Hoshi Reader (Android)
        </div>
        {cfg.lastSyncAtMs && (
          <span className="text-[10px] text-[var(--text-secondary)]">
            Last sync: {new Date(cfg.lastSyncAtMs).toLocaleString()}
          </span>
        )}
      </div>

      <p className="text-[11px] text-[var(--text-secondary)]">
        Sync reading progress with Hoshi Reader on Android.
      </p>

      {/* Target selector */}
      <div
        className="flex flex-wrap gap-1.5"
        role="group"
        aria-label="Hoshi Android sync target"
      >
        {TARGET_OPTIONS.map((opt) => {
          const Icon = opt.icon;
          const active = cfg.targetKind === opt.id;
          return (
            <button
              key={opt.id}
              type="button"
              aria-pressed={active}
              onClick={() => {
                setCfg({ ...cfg, targetKind: opt.id });
                setReport(null);
                setError(null);
                setNotice(null);
              }}
              className={`inline-flex items-center gap-1.5 rounded-full border px-3 py-1.5 text-[11px] font-medium transition cursor-pointer ${
                active
                  ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                  : "border-[var(--border-subtle)] bg-[var(--surface-2)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              <Icon className="h-3.5 w-3.5" />
              {opt.label}
            </button>
          );
        })}
      </div>

      {/* Direction & Session Options */}
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <label className="block">
          <span className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
            Direction
          </span>
          <select
            value={cfg.direction}
            onChange={(e) =>
              setCfg({ ...cfg, direction: e.target.value as HoshiSyncDirection })
            }
            className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 text-xs text-[var(--text-primary)]"
          >
            <option value="bidirectional">Two-way</option>
            <option value="pull_from_hoshi">Pull</option>
            <option value="push_to_hoshi">Push</option>
          </select>
        </label>

        <div className="flex flex-col justify-end gap-1.5 text-[11px]">
          <label className="flex cursor-pointer items-center gap-2 text-[var(--text-primary)]">
            <input
              type="checkbox"
              checked={cfg.importSessions}
              onChange={(e) =>
                setCfg({ ...cfg, importSessions: e.target.checked })
              }
              className="accent-[var(--accent)]"
            />
            Import sessions
          </label>
          <label className="flex cursor-pointer items-center gap-2 text-[var(--text-primary)]">
            <input
              type="checkbox"
              checked={cfg.exportSessions}
              onChange={(e) =>
                setCfg({ ...cfg, exportSessions: e.target.checked })
              }
              className="accent-[var(--accent)]"
            />
            Export sessions
          </label>
        </div>
      </div>

      {/* Target-specific controls */}
      {cfg.targetKind === "google_drive" && (
        <div className="space-y-2.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] p-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span
              className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[10px] font-semibold ${
                googleDriveStatus.connected && !driveMissingHoshiScope
                  ? "bg-emerald-500/15 text-emerald-300"
                  : "bg-amber-500/15 text-amber-200"
              }`}
            >
              {googleDriveStatus.connected
                ? "Drive connected"
                : "Not signed in"}
            </span>
            <div className="flex flex-wrap gap-2">
              <button
                type="button"
                disabled={busy !== null || !googleDriveStatus.connected}
                onClick={() => void runTargetAction("preview")}
                className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
              >
                {busy === "preview" && <Loader2 className="h-3 w-3 animate-spin" />}
                Preview
              </button>
              <button
                type="button"
                disabled={busy !== null || !googleDriveStatus.connected}
                onClick={() => void runTargetAction("sync")}
                className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-3.5 py-1.5 text-[11px] font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
              >
                {busy === "sync" ? (
                  <Loader2 className="h-3 w-3 animate-spin" />
                ) : (
                  <RefreshCw className="h-3 w-3" />
                )}
                Sync Hoshi Progress
              </button>
            </div>
          </div>
          {driveMissingHoshiScope && (
            <div className="flex items-start gap-1.5 rounded-lg border border-amber-500/40 bg-amber-500/10 px-2.5 py-2 text-[11px] text-amber-200">
              <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span>
                Sign out and sign back in above to grant Hoshi folder access.
              </span>
            </div>
          )}
        </div>
      )}

      {cfg.targetKind === "local_folder" && (
        <div className="space-y-2.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] p-3">
          {isWeb ? (
            <label className="block">
              <span className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                Folder path
              </span>
              <input
                type="text"
                value={folderDraft}
                onChange={(e) => setFolderDraft(e.target.value)}
                placeholder="/home/user/Sync/Hoshi Reader"
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
              />
            </label>
          ) : (
            <div className="space-y-1">
              <span className="block text-[11px] font-medium text-[var(--text-secondary)]">
                Folder path
              </span>
              <div className="flex flex-wrap items-center gap-2">
                <div
                  aria-label="Hoshi sync folder path"
                  title={folderDraft || "No folder selected"}
                  className={`flex min-w-[200px] flex-1 items-center rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 font-mono text-xs ${
                    folderDraft
                      ? "text-[var(--text-primary)]"
                      : "text-[var(--text-secondary)]"
                  }`}
                >
                  <span className="truncate">
                    {folderDraft || "No folder selected"}
                  </span>
                </div>
                <button
                  type="button"
                  disabled={saving}
                  onClick={() => void handleChooseFolder()}
                  className="inline-flex shrink-0 items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
                >
                  {saving ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <FolderOpen className="h-3.5 w-3.5" />
                  )}
                  Choose Folder…
                </button>
              </div>
            </div>
          )}
          <div className="flex flex-wrap gap-2">
            <button
              type="button"
              disabled={saving}
              onClick={() => void persistConfig()}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
            >
              {saving && <Loader2 className="h-3 w-3 animate-spin" />}
              Save
            </button>
            <button
              type="button"
              disabled={busy !== null}
              onClick={() => void runTargetAction("preview")}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
            >
              {busy === "preview" && <Loader2 className="h-3 w-3 animate-spin" />}
              Preview
            </button>
            <button
              type="button"
              disabled={busy !== null}
              onClick={() => void runTargetAction("sync")}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-3.5 py-1.5 text-[11px] font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
            >
              {busy === "sync" ? (
                <Loader2 className="h-3 w-3 animate-spin" />
              ) : (
                <RefreshCw className="h-3 w-3" />
              )}
              Sync Hoshi Progress
            </button>
          </div>
        </div>
      )}

      {cfg.targetKind === "backup_archive" && (
        <div className="space-y-2.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] p-3">
          <input
            ref={archiveInputRef}
            type="file"
            accept=".hoshi,.zip"
            className="hidden"
            aria-label="Choose Hoshi backup archive"
            onChange={(e) => {
              const file = e.target.files?.[0];
              e.target.value = "";
              if (file) void handleStageArchive(file);
            }}
          />
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              disabled={busy !== null}
              onClick={() => archiveInputRef.current?.click()}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
            >
              <Upload className="h-3.5 w-3.5" />
              Choose file
            </button>
            <button
              type="button"
              disabled={busy !== null || !stagedArchive}
              onClick={() => void handleImportArchive(true)}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
            >
              {busy === "preview" && <Loader2 className="h-3 w-3 animate-spin" />}
              Preview
            </button>
            <button
              type="button"
              disabled={busy !== null || !stagedArchive}
              onClick={() => void handleImportArchive(false)}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-3.5 py-1.5 text-[11px] font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
            >
              {busy === "import" && <Loader2 className="h-3 w-3 animate-spin" />}
              Import
            </button>
            <button
              type="button"
              disabled={busy !== null}
              onClick={() => void handleExportArchive()}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
            >
              {busy === "export" ? (
                <Loader2 className="h-3 w-3 animate-spin" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              Export (.zip)
            </button>
          </div>
          {stagedArchive && (
            <div className="text-[11px] text-[var(--text-secondary)]">
              Ready: <span className="font-mono text-[var(--text-primary)]">{stagedArchive.fileName}</span>{" "}
              ({(stagedArchive.sizeBytes / 1024).toFixed(1)} KB)
            </div>
          )}
        </div>
      )}

      {notice && (
        <div className="flex items-center gap-1.5 rounded-xl border border-emerald-500/40 bg-emerald-500/10 px-3 py-2 text-[11px] text-emerald-300">
          <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
          <span>{notice}</span>
        </div>
      )}

      {error && (
        <div className="flex items-center gap-1.5 rounded-xl border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-[11px] text-rose-300">
          <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
          <span>{error}</span>
        </div>
      )}

      {report && (
        <div className="space-y-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] p-3 text-[11px]">
          <div className="flex flex-wrap items-center justify-between gap-2 font-medium text-[var(--text-primary)]">
            <span>
              {report.dryRun ? "Dry-run Preview" : "Sync Report"} ·{" "}
              <code className="font-mono text-[10px] text-[var(--text-secondary)]">
                {report.detectedLayout}
              </code>
            </span>
            <span className="text-[var(--text-secondary)]">
              {report.matchedBooks} matched · {report.unmatchedHoshiBooks} unmatched ·{" "}
              {report.bookmarksPulled} pulled / {report.bookmarksPushed} pushed ·{" "}
              {report.highlightsMerged} highlights · {report.sessionsImported} sess in /{" "}
              {report.sessionsExported} sess out
            </span>
          </div>

          {report.warnings.length > 0 && (
            <ul className="list-disc space-y-0.5 pl-4 text-amber-200">
              {report.warnings.map((w, idx) => (
                <li key={idx}>{w}</li>
              ))}
            </ul>
          )}

          {report.items.length > 0 && (
            <div className="max-h-48 space-y-1 overflow-y-auto pr-1">
              {report.items.map((item) => (
                <div
                  key={`${item.syncKey}-${item.unitUid ?? "unmatched"}`}
                  className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-[var(--surface-1)] px-2.5 py-1.5"
                >
                  <div className="min-w-0">
                    <span
                      className={`font-medium ${
                        item.matched ? "text-[var(--text-primary)]" : "text-amber-200"
                      }`}
                    >
                      {item.hoshiTitle}
                    </span>
                    {item.matched && item.workTitle && (
                      <span className="ml-1.5 text-[10px] text-[var(--text-secondary)]">
                        → {item.workTitle}
                        {item.unitLabel ? ` #${item.unitLabel}` : ""} ({item.matchMethod})
                      </span>
                    )}
                    {!item.matched && item.note && (
                      <span className="ml-1.5 text-[10px] text-amber-300/90">
                        · {item.note}
                      </span>
                    )}
                  </div>
                  {item.matched && (
                    <div className="shrink-0 font-mono text-[10px] text-[var(--text-secondary)]">
                      bm:{item.bookmarkAction} ({item.localCharCount ?? 0} →{" "}
                      {item.mergedCharCount ?? 0}) · hl:+{item.highlightsPulled}/↑
                      {item.highlightsPushed} · sess:+{item.sessionsImported}/↑
                      {item.sessionsExported}
                    </div>
                  )}
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
