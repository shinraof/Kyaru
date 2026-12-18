import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Cloud,
  CloudOff,
  FolderSync,
  GitMerge,
  Loader2,
  RefreshCw,
  ShieldAlert,
  Wifi,
} from "lucide-react";
import type {
  AppServices,
  SyncConfig,
  SyncConfigUpdate,
  SyncConflict,
  SyncConnectionTestResult,
  SyncRunResult,
  SyncStatus,
  SyncTransportKind,
} from "../services/types";

interface SyncSettingsPanelProps {
  services: AppServices;
  onStatusChange?: (status: SyncStatus) => void;
  onDataChanged?: () => void;
}

function configToUpdate(cfg: SyncConfig): SyncConfigUpdate {
  return {
    enabled: cfg.enabled,
    transportKind: cfg.transportKind,
    profileId: cfg.profileId || "default",
    localFolderPath: cfg.localFolderPath,
    endpointUrl: cfg.endpointUrl,
    bucket: cfg.bucket,
    region: cfg.region || "auto",
    prefix: cfg.prefix,
    username: cfg.username,
    secret: null,
    forcePathStyle: cfg.forcePathStyle,
    autoSyncIntervalMinutes: cfg.autoSyncIntervalMinutes,
  };
}

function formatValue(val: unknown): string {
  if (val === null || val === undefined) return "(empty)";
  if (typeof val === "string") return val.length > 0 ? val : "(empty string)";
  return JSON.stringify(val);
}

function stateBadgeInfo(state: SyncStatus["state"]): {
  label: string;
  classes: string;
} {
  switch (state) {
    case "clean":
      return {
        label: "Up to date",
        classes: "border-[var(--success)]/40 bg-[var(--success)]/15 text-[var(--success)]",
      };
    case "dirty":
      return {
        label: "Unsynced changes",
        classes: "border-[var(--accent)]/40 bg-[var(--accent)]/15 text-[var(--accent)]",
      };
    case "syncing":
      return {
        label: "Syncing",
        classes: "border-[var(--m3-primary)]/40 bg-[var(--m3-primary)]/15 text-[var(--m3-primary)]",
      };
    case "conflict":
      return {
        label: "Conflict paused",
        classes: "border-amber-500/40 bg-amber-500/15 text-amber-400",
      };
    case "incompatible_remote":
      return {
        label: "Incompatible remote",
        classes: "border-[var(--danger)]/40 bg-[var(--danger)]/15 text-[var(--danger)]",
      };
    case "error":
      return {
        label: "Sync error",
        classes: "border-[var(--danger)]/40 bg-[var(--danger)]/15 text-[var(--danger)]",
      };
    default:
      return {
        label: "Not configured",
        classes: "border-[var(--border-subtle)] bg-[var(--surface-2)] text-[var(--text-secondary)]",
      };
  }
}

export function SyncSettingsPanel({
  services,
  onStatusChange,
  onDataChanged,
}: SyncSettingsPanelProps) {
  const [status, setStatus] = useState<SyncStatus | null>(null);
  const [draft, setDraft] = useState<SyncConfigUpdate | null>(null);
  const [conflicts, setConflicts] = useState<SyncConflict[]>([]);
  const [secretInput, setSecretInput] = useState("");
  const [clearSavedSecret, setClearSavedSecret] = useState(false);

  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [resolvingId, setResolvingId] = useState<string | null>(null);
  const [recovering, setRecovering] = useState(false);
  const [confirmRecovery, setConfirmRecovery] = useState<
    "replace_local" | "force_publish" | null
  >(null);

  const [renameDrafts, setRenameDrafts] = useState<
    Record<string, { targetWorkUid: string; newVariant: string }>
  >({});
  const [testResult, setTestResult] = useState<SyncConnectionTestResult | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const applyLoadedState = useCallback(
    (nextStatus: SyncStatus, nextConflicts: SyncConflict[], resetDraft: boolean) => {
      setStatus(nextStatus);
      onStatusChange?.(nextStatus);
      setConflicts(nextConflicts);
      if (resetDraft) {
        setDraft(configToUpdate(nextStatus.config));
        setSecretInput("");
        setClearSavedSecret(false);
      }
      setRenameDrafts((prev) => {
        const next: Record<string, { targetWorkUid: string; newVariant: string }> = {
          ...prev,
        };
        for (const c of nextConflicts) {
          if (c.duplicateCandidates && !next[c.id]) {
            next[c.id] = {
              targetWorkUid: c.duplicateCandidates.remoteWorkUid,
              newVariant: c.duplicateCandidates.variant
                ? `${c.duplicateCandidates.variant} (2)`
                : "Alt",
            };
          }
        }
        return next;
      });
    },
    [onStatusChange],
  );

  const refreshAll = useCallback(
    async (resetDraft = false) => {
      const [s, c] = await Promise.all([
        services.getSyncStatus(),
        services.getSyncConflicts(),
      ]);
      applyLoadedState(s, c, resetDraft);
    },
    [services, applyLoadedState],
  );

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    Promise.all([services.getSyncStatus(), services.getSyncConflicts()])
      .then(([s, c]) => {
        if (!cancelled) {
          applyLoadedState(s, c, true);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [services, applyLoadedState]);

  const buildEffectiveUpdate = (): SyncConfigUpdate | null => {
    if (!draft) return null;
    return {
      ...draft,
      secret: clearSavedSecret ? "" : secretInput.length > 0 ? secretInput : null,
    };
  };

  const handleSaveConfig = async () => {
    const payload = buildEffectiveUpdate();
    if (!payload) return;
    setSaving(true);
    setError(null);
    setNotice(null);
    try {
      const nextStatus = await services.updateSyncConfig(payload);
      const nextConflicts = await services.getSyncConflicts();
      applyLoadedState(nextStatus, nextConflicts, true);
      setNotice("Sync configuration saved.");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleTestConnection = async () => {
    const payload = buildEffectiveUpdate();
    if (!payload) return;
    setTesting(true);
    setError(null);
    setTestResult(null);
    try {
      const res = await services.testSyncConnection(payload);
      setTestResult(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setTesting(false);
    }
  };

  const applySyncRunResult = (res: SyncRunResult, verb: string) => {
    applyLoadedState(res.status, res.conflicts, false);
    if (res.conflicts.length > 0) {
      setNotice(
        `Sync paused: ${res.conflicts.length} conflict${res.conflicts.length === 1 ? "" : "s"} require review before updating SQLite.`,
      );
    } else {
      const parts: string[] = [];
      if (res.pulledChunks > 0) parts.push(`${res.pulledChunks} chunk(s) pulled`);
      if (res.pushedGeneration !== null) parts.push(`pushed gen #${res.pushedGeneration}`);
      if (res.pushedChunks > 0) parts.push(`${res.pushedChunks} chunk(s) uploaded`);
      setNotice(
        parts.length > 0 ? `${verb}: ${parts.join(", ")}.` : `${verb}: already converged.`,
      );
      onDataChanged?.();
    }
  };

  const handleRunSync = async () => {
    setSyncing(true);
    setError(null);
    setNotice(null);
    try {
      const res = await services.runSync();
      applySyncRunResult(res, "Sync finished");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      void refreshAll(false).catch(() => {});
    } finally {
      setSyncing(false);
    }
  };

  const handleResolveConflict = async (
    conflictId: string,
    resolution: Parameters<AppServices["resolveSyncConflict"]>[0]["resolution"],
  ) => {
    setResolvingId(conflictId);
    setError(null);
    setNotice(null);
    try {
      const res = await services.resolveSyncConflict({ conflictId, resolution });
      applySyncRunResult(res, "Conflict resolved & synced");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setResolvingId(null);
    }
  };

  const handleRecoveryAction = async (mode: "replace_local" | "force_publish") => {
    setRecovering(true);
    setError(null);
    setNotice(null);
    try {
      const res =
        mode === "replace_local"
          ? await services.replaceLocalFromRemote()
          : await services.forcePublishLocal();
      setConfirmRecovery(null);
      applySyncRunResult(
        res,
        mode === "replace_local"
          ? "Local library replaced from remote (emergency backup created)"
          : "Local library force-published to remote (emergency backup created)",
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRecovering(false);
    }
  };

  if (loading || !status || !draft) {
    return (
      <div className="flex items-center justify-center gap-2 p-8 text-xs text-[var(--text-secondary)]">
        <Loader2 className="h-4 w-4 animate-spin" />
        Loading sync state...
      </div>
    );
  }

  const badge = stateBadgeInfo(status.state);
  const savedBaseline = configToUpdate(status.config);
  const hasUnsavedConfig =
    clearSavedSecret ||
    secretInput.length > 0 ||
    draft.enabled !== savedBaseline.enabled ||
    draft.transportKind !== savedBaseline.transportKind ||
    draft.profileId.trim() !== savedBaseline.profileId.trim() ||
    draft.localFolderPath.trim() !== savedBaseline.localFolderPath.trim() ||
    draft.endpointUrl.trim() !== savedBaseline.endpointUrl.trim() ||
    draft.bucket.trim() !== savedBaseline.bucket.trim() ||
    draft.region.trim() !== savedBaseline.region.trim() ||
    draft.prefix.trim() !== savedBaseline.prefix.trim() ||
    draft.username.trim() !== savedBaseline.username.trim() ||
    draft.forcePathStyle !== savedBaseline.forcePathStyle ||
    draft.autoSyncIntervalMinutes !== savedBaseline.autoSyncIntervalMinutes;
  const canRunSync =
    status.config.enabled &&
    status.config.transportKind !== "disabled" &&
    !hasUnsavedConfig &&
    !syncing &&
    conflicts.length === 0;

  return (
    <div className="space-y-4 text-xs">
      {error && (
        <div className="rounded-xl border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-3 py-2 text-[var(--danger)]">
          {error}
        </div>
      )}
      {notice && (
        <div className="rounded-xl border border-[var(--success)]/40 bg-[var(--success)]/10 px-3 py-2 text-[var(--success)]">
          {notice}
        </div>
      )}

      {/* Status & Quick Actions Banner */}
      <div className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="space-y-1">
            <div className="flex items-center gap-2">
              {status.config.enabled && status.config.transportKind !== "disabled" ? (
                <Cloud className="h-4 w-4 text-[var(--m3-primary)]" />
              ) : (
                <CloudOff className="h-4 w-4 text-[var(--text-secondary)]" />
              )}
              <span className="text-sm font-semibold text-[var(--text-primary)]">
                3-Way Multi-Device Sync
              </span>
              <span
                className={`rounded-full border px-2.5 py-0.5 text-[11px] font-medium ${badge.classes}`}
              >
                {badge.label}
              </span>
            </div>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-[var(--text-secondary)]">
              <span>
                Remote generation:{" "}
                <strong className="font-mono text-[var(--text-primary)]">
                  {status.remoteGeneration !== null ? `#${status.remoteGeneration}` : "none"}
                </strong>
              </span>
              <span>
                Last synced:{" "}
                <strong className="text-[var(--text-primary)]">
                  {status.lastSyncAtMs
                    ? new Date(status.lastSyncAtMs).toLocaleString()
                    : "Never"}
                </strong>
              </span>
              {status.pendingConflictsCount > 0 && (
                <span className="font-medium text-amber-400">
                  {status.pendingConflictsCount} pending conflict(s)
                </span>
              )}
            </div>
          </div>

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => void handleTestConnection()}
              disabled={testing || draft.transportKind === "disabled"}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3.5 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
            >
              {testing ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Wifi className="h-3.5 w-3.5" />
              )}
              Test Connection
            </button>
            <button
              type="button"
              onClick={() => void handleRunSync()}
              disabled={!canRunSync}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
            >
              {syncing ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <RefreshCw className="h-3.5 w-3.5" />
              )}
              Sync Now
            </button>
          </div>
        </div>

        {hasUnsavedConfig && (
          <p className="mt-2 rounded-lg border border-amber-500/30 bg-amber-500/10 px-2.5 py-1.5 text-[11px] text-amber-300">
            Save configuration changes below before running Sync Now.
          </p>
        )}

        {status.lastError && (
          <p className="mt-2 rounded-lg bg-[var(--danger)]/10 px-2.5 py-1.5 text-[11px] text-[var(--danger)]">
            Last error: {status.lastError}
          </p>
        )}

        {testResult && (
          <div className="mt-2 flex items-center gap-2 rounded-lg bg-[var(--success)]/10 px-2.5 py-1.5 text-[11px] text-[var(--success)]">
            <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
            <span>
              {testResult.message} ({testResult.remoteFilesCount} remote files visible)
            </span>
          </div>
        )}
      </div>

      {/* Pending Conflict Queue */}
      {conflicts.length > 0 && (
        <div className="space-y-3 rounded-2xl border border-amber-500/40 bg-amber-500/10 p-4">
          <div className="flex items-center gap-2 text-sm font-semibold text-amber-300">
            <AlertTriangle className="h-4 w-4 shrink-0" />
            Resolve {conflicts.length} Sync Conflict{conflicts.length === 1 ? "" : "s"}
          </div>
          <p className="text-[11px] text-[var(--text-secondary)]">
            Kyaru paused before updating SQLite. Resolve each item below; any live edits made
            locally in the meantime will rebase cleanly afterward.
          </p>

          <div className="space-y-2.5">
            {conflicts.map((c) => {
              const busy = resolvingId === c.id;
              const dup = c.duplicateCandidates;
              const rDraft = renameDrafts[c.id];
              return (
                <div
                  key={c.id}
                  className="space-y-2.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-3"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div>
                      <span className="font-semibold text-[var(--text-primary)]">
                        {c.workTitle}
                      </span>
                      {c.workVariant && (
                        <span className="ml-1.5 text-[var(--text-secondary)]">
                          ({c.workVariant})
                        </span>
                      )}
                      {c.fieldOrKey && (
                        <span className="ml-2 rounded-md bg-[var(--surface-2)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--text-secondary)]">
                          {c.fieldOrKey}
                        </span>
                      )}
                    </div>
                    <span className="rounded-full bg-[var(--surface-2)] px-2 py-0.5 font-mono text-[10px] uppercase text-[var(--text-secondary)]">
                      {c.kind.replace(/_/g, " ")}
                    </span>
                  </div>

                  {(c.kind === "media_field" || c.kind === "extra_data_entry") && (
                    <>
                      <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                        <div className="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2">
                          <div className="mb-0.5 text-[10px] font-semibold uppercase text-[var(--text-secondary)]">
                            This Device (Local)
                          </div>
                          <div className="break-words text-[11px] text-[var(--text-primary)]">
                            {formatValue(c.localValue)}
                          </div>
                        </div>
                        <div className="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2">
                          <div className="mb-0.5 text-[10px] font-semibold uppercase text-[var(--text-secondary)]">
                            Remote Device
                          </div>
                          <div className="break-words text-[11px] text-[var(--text-primary)]">
                            {formatValue(c.remoteValue)}
                          </div>
                        </div>
                      </div>
                      <div className="flex flex-wrap gap-2">
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() =>
                            void handleResolveConflict(c.id, { action: "keep_local" })
                          }
                          className="rounded-full bg-[var(--surface-2)] px-3 py-1 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
                        >
                          Keep Local
                        </button>
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() =>
                            void handleResolveConflict(c.id, { action: "keep_remote" })
                          }
                          className="rounded-full bg-[var(--m3-primary)] px-3 py-1 text-[11px] font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
                        >
                          Keep Remote
                        </button>
                      </div>
                    </>
                  )}

                  {c.kind === "delete_vs_update" && (
                    <>
                      <p className="text-[11px] text-[var(--text-secondary)]">
                        Deleted on{" "}
                        <strong className="text-[var(--text-primary)]">
                          {c.deletedOn ?? "one device"}
                        </strong>{" "}
                        while modified on the other device ({c.entityKind}).
                      </p>
                      <div className="flex flex-wrap gap-2">
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() =>
                            void handleResolveConflict(c.id, { action: "respect_delete" })
                          }
                          className="rounded-full border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-3 py-1 text-[11px] font-medium text-[var(--danger)] disabled:opacity-50 cursor-pointer"
                        >
                          Respect Delete
                        </button>
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() =>
                            void handleResolveConflict(c.id, { action: "restore" })
                          }
                          className="rounded-full bg-[var(--m3-primary)] px-3 py-1 text-[11px] font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
                        >
                          Restore Item
                        </button>
                      </div>
                    </>
                  )}

                  {c.kind === "duplicate_work_identity" && dup && (
                    <div className="space-y-2.5">
                      <p className="text-[11px] text-[var(--text-secondary)]">
                        Two separate works share &ldquo;{dup.title}&rdquo;{" "}
                        {dup.variant ? `(variant "${dup.variant}")` : "(default variant)"}:
                        Local has <strong>{dup.localUnitsCount}</strong> units /{" "}
                        <strong>{dup.localSessionsCount}</strong> sessions; Remote has{" "}
                        <strong>{dup.remoteUnitsCount}</strong> units /{" "}
                        <strong>{dup.remoteSessionsCount}</strong> sessions.
                      </p>
                      <div className="flex flex-wrap gap-2">
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() =>
                            void handleResolveConflict(c.id, {
                              action: "merge_histories",
                              canonicalWorkUid: dup.localWorkUid,
                            })
                          }
                          className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-primary)] px-3 py-1 text-[11px] font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
                        >
                          <GitMerge className="h-3 w-3" />
                          Merge Histories (Keep Local ID)
                        </button>
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() =>
                            void handleResolveConflict(c.id, {
                              action: "merge_histories",
                              canonicalWorkUid: dup.remoteWorkUid,
                            })
                          }
                          className="inline-flex items-center gap-1 rounded-full bg-[var(--surface-2)] px-3 py-1 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
                        >
                          <GitMerge className="h-3 w-3" />
                          Merge Histories (Keep Remote ID)
                        </button>
                      </div>

                      {rDraft && (
                        <div className="flex flex-wrap items-center gap-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2">
                          <select
                            value={rDraft.targetWorkUid}
                            onChange={(e) =>
                              setRenameDrafts((prev) => ({
                                ...prev,
                                [c.id]: { ...rDraft, targetWorkUid: e.target.value },
                              }))
                            }
                            className="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-1 text-[11px] text-[var(--text-primary)]"
                          >
                            <option value={dup.localWorkUid}>Rename Local Copy</option>
                            <option value={dup.remoteWorkUid}>Rename Remote Copy</option>
                          </select>
                          <input
                            type="text"
                            value={rDraft.newVariant}
                            onChange={(e) =>
                              setRenameDrafts((prev) => ({
                                ...prev,
                                [c.id]: { ...rDraft, newVariant: e.target.value },
                              }))
                            }
                            placeholder="New variant label..."
                            className="min-w-[140px] flex-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2.5 py-1 text-[11px] text-[var(--text-primary)]"
                          />
                          <button
                            type="button"
                            disabled={busy || !rDraft.newVariant.trim()}
                            onClick={() =>
                              void handleResolveConflict(c.id, {
                                action: "rename_variant",
                                targetWorkUid: rDraft.targetWorkUid,
                                newVariant: rDraft.newVariant.trim(),
                              })
                            }
                            className="rounded-full bg-[var(--surface-2)] px-3 py-1 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
                          >
                            Rename &amp; Keep Both
                          </button>
                        </div>
                      )}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}

      {/* Transport Settings Form */}
      <div className="space-y-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="font-semibold text-[var(--text-primary)]">Sync Transport</span>
          <label className="flex cursor-pointer items-center gap-2 text-[var(--text-primary)]">
            <input
              type="checkbox"
              checked={draft.enabled}
              onChange={(e) => setDraft({ ...draft, enabled: e.target.checked })}
              className="accent-[var(--accent)]"
            />
            Enable multi-device sync
          </label>
        </div>

        <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
          {(
            [
              { id: "disabled", label: "Disabled" },
              { id: "local_folder", label: "Syncthing / Folder" },
              { id: "webdav", label: "WebDAV" },
              { id: "s3", label: "S3-Compatible" },
            ] as Array<{ id: SyncTransportKind; label: string }>
          ).map((opt) => {
            const active = draft.transportKind === opt.id;
            return (
              <button
                key={opt.id}
                type="button"
                onClick={() =>
                  setDraft({
                    ...draft,
                    transportKind: opt.id,
                    enabled: opt.id === "disabled" ? false : true,
                  })
                }
                className={`rounded-xl border px-3 py-2 text-center text-xs font-medium transition-colors cursor-pointer ${
                  active
                    ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                    : "border-[var(--border-subtle)] bg-[var(--surface-2)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                {opt.label}
              </button>
            );
          })}
        </div>

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <label className="block">
            <span className="mb-1 block font-medium text-[var(--text-secondary)]">
              Sync Profile ID
            </span>
            <input
              type="text"
              value={draft.profileId}
              onChange={(e) => setDraft({ ...draft, profileId: e.target.value })}
              placeholder="default"
              className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 text-xs text-[var(--text-primary)]"
            />
          </label>

          <label className="block">
            <span className="mb-1 block font-medium text-[var(--text-secondary)]">
              Auto-Sync Interval (minutes, 0 = manual)
            </span>
            <input
              type="number"
              min={0}
              max={1440}
              value={draft.autoSyncIntervalMinutes}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  autoSyncIntervalMinutes: Math.max(0, Number.parseInt(e.target.value, 10) || 0),
                })
              }
              className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 text-xs text-[var(--text-primary)]"
            />
          </label>
        </div>

        {draft.transportKind === "local_folder" && (
          <div className="space-y-1.5">
            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Sync Folder Path (Syncthing, NAS mount, or rclone)
              </span>
              <input
                type="text"
                value={draft.localFolderPath}
                onChange={(e) => setDraft({ ...draft, localFolderPath: e.target.value })}
                placeholder="/home/user/Sync/kyaru"
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
              />
            </label>
            <p className="flex items-center gap-1.5 text-[11px] text-[var(--text-secondary)]">
              <FolderSync className="h-3.5 w-3.5 shrink-0" />
              Uses atomic temp-file writes with fsync + rename for Syncthing &amp; Nextcloud folder
              safety.
            </p>
          </div>
        )}

        {(draft.transportKind === "webdav" || draft.transportKind === "s3") && (
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <label className="block sm:col-span-2">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                {draft.transportKind === "s3" ? "S3 Endpoint URL" : "WebDAV URL"}
              </span>
              <input
                type="url"
                value={draft.endpointUrl}
                onChange={(e) => setDraft({ ...draft, endpointUrl: e.target.value })}
                placeholder={
                  draft.transportKind === "s3"
                    ? "https://s3.us-east-1.amazonaws.com or https://<account>.r2.cloudflarestorage.com"
                    : "https://cloud.example.com/remote.php/dav/files/alice/Kyaru"
                }
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
              />
            </label>

            {draft.transportKind === "s3" && (
              <>
                <label className="block">
                  <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                    Bucket Name
                  </span>
                  <input
                    type="text"
                    value={draft.bucket}
                    onChange={(e) => setDraft({ ...draft, bucket: e.target.value })}
                    placeholder="kyaru-sync"
                    className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
                  />
                </label>

                <label className="block">
                  <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                    Region
                  </span>
                  <input
                    type="text"
                    value={draft.region}
                    onChange={(e) => setDraft({ ...draft, region: e.target.value })}
                    placeholder="auto"
                    className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
                  />
                </label>
              </>
            )}

            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Object / Subfolder Prefix (Optional)
              </span>
              <input
                type="text"
                value={draft.prefix}
                onChange={(e) => setDraft({ ...draft, prefix: e.target.value })}
                placeholder="kyaru-v1"
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
              />
            </label>

            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                {draft.transportKind === "s3" ? "Access Key ID" : "Username"}
              </span>
              <input
                type="text"
                value={draft.username}
                onChange={(e) => setDraft({ ...draft, username: e.target.value })}
                placeholder={draft.transportKind === "s3" ? "AKIA..." : "alice"}
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
              />
            </label>

            <div className="sm:col-span-2">
              <div className="mb-1 flex items-center justify-between">
                <span className="font-medium text-[var(--text-secondary)]">
                  {draft.transportKind === "s3"
                    ? "Secret Access Key"
                    : "Password / App Password"}
                </span>
                {status.config.hasSecret && !clearSavedSecret && (
                  <button
                    type="button"
                    onClick={() => {
                      setClearSavedSecret(true);
                      setSecretInput("");
                    }}
                    className="text-[11px] text-[var(--danger)] hover:underline cursor-pointer"
                  >
                    Clear saved secret
                  </button>
                )}
              </div>
              <input
                type="password"
                value={secretInput}
                onChange={(e) => {
                  setClearSavedSecret(false);
                  setSecretInput(e.target.value);
                }}
                placeholder={
                  clearSavedSecret
                    ? "Secret will be cleared on save"
                    : status.config.hasSecret
                      ? "Saved — leave blank to keep current secret"
                      : "Enter credential secret"
                }
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
              />
            </div>

            {draft.transportKind === "s3" && (
              <label className="flex cursor-pointer items-center gap-2 sm:col-span-2 text-[var(--text-primary)]">
                <input
                  type="checkbox"
                  checked={draft.forcePathStyle}
                  onChange={(e) =>
                    setDraft({ ...draft, forcePathStyle: e.target.checked })
                  }
                  className="accent-[var(--accent)]"
                />
                Force Path-Style Addressing (MinIO, Garage, Self-hosted S3)
              </label>
            )}
          </div>
        )}

        <div className="flex justify-end pt-1">
          <button
            type="button"
            disabled={saving}
            onClick={() => void handleSaveConfig()}
            className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
          >
            {saving && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
            Save Sync Settings
          </button>
        </div>
      </div>

      {/* Advanced Recovery Controls */}
      <details className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
        <summary className="flex cursor-pointer items-center gap-2 font-semibold text-[var(--text-primary)]">
          <ShieldAlert className="h-4 w-4 text-amber-400" />
          Advanced Recovery &amp; Overwrite Controls
        </summary>
        <div className="mt-3 space-y-3 text-[11px] text-[var(--text-secondary)]">
          <p>
            Use only if you want to discard one side&apos;s divergence completely. Kyaru{" "}
            <strong className="text-[var(--text-primary)]">
              always creates an emergency .zip backup
            </strong>{" "}
            in <code className="font-mono">backups/</code> before running either operation.
          </p>

          {confirmRecovery ? (
            <div className="space-y-2 rounded-xl border border-amber-500/40 bg-amber-500/10 p-3">
              <div className="font-semibold text-amber-300">
                {confirmRecovery === "replace_local"
                  ? "Confirm Replace Local Library from Remote?"
                  : "Confirm Force-Publish Local Library to Remote?"}
              </div>
              <p>
                {confirmRecovery === "replace_local"
                  ? "This overwrites local SQLite library, sessions, and conflicts with the remote snapshot after creating a local emergency ZIP backup."
                  : "This overwrites the remote sync manifest and snapshot with your current local database after creating a local emergency ZIP backup."}
              </p>
              <div className="flex gap-2">
                <button
                  type="button"
                  disabled={recovering}
                  onClick={() => void handleRecoveryAction(confirmRecovery)}
                  className="inline-flex items-center gap-1 rounded-full bg-amber-500 px-3 py-1 font-semibold text-black disabled:opacity-50 cursor-pointer"
                >
                  {recovering && <Loader2 className="h-3 w-3 animate-spin" />}
                  Confirm
                </button>
                <button
                  type="button"
                  disabled={recovering}
                  onClick={() => setConfirmRecovery(null)}
                  className="rounded-full bg-[var(--surface-2)] px-3 py-1 text-[var(--text-primary)] cursor-pointer"
                >
                  Cancel
                </button>
              </div>
            </div>
          ) : (
            <div className="flex flex-wrap gap-2">
              <button
                type="button"
                disabled={draft.transportKind === "disabled"}
                onClick={() => setConfirmRecovery("replace_local")}
                className="rounded-full border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3.5 py-1.5 font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
              >
                Replace Local from Remote
              </button>
              <button
                type="button"
                disabled={draft.transportKind === "disabled"}
                onClick={() => setConfirmRecovery("force_publish")}
                className="rounded-full border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3.5 py-1.5 font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
              >
                Force Publish Local
              </button>
            </div>
          )}
        </div>
      </details>
    </div>
  );
}
