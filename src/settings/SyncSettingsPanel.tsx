import { useCallback, useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  BookOpen,
  CheckCircle2,
  Cloud,
  CloudOff,
  ExternalLink,
  GitMerge,
  KeyRound,
  Loader2,
  LogOut,
  RefreshCw,
  ShieldAlert,
  Wifi,
} from "lucide-react";
import type {
  AppServices,
  GoogleDriveAuthStartResult,
  SyncConfig,
  SyncConfigUpdate,
  SyncConflict,
  SyncConnectionTestResult,
  SyncRunResult,
  SyncStatus,
  SyncTransportKind,
} from "../services/types";
import { HoshiAndroidSyncPanel } from "./HoshiAndroidSyncPanel";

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
    syncCovers: cfg.syncCovers ?? true,
    syncMediaServers: cfg.syncMediaServers ?? false,
    syncJimaku: cfg.syncJimaku ?? false,
    autoSyncIntervalMinutes: cfg.autoSyncIntervalMinutes,
  };
}

function formatValue(val: unknown): string {
  if (val === null || val === undefined) return "(empty)";
  if (typeof val === "string") return val.length > 0 ? val : "(empty string)";
  return JSON.stringify(val);
}

function credentialSourceLabel(
  src: SyncStatus["googleDrive"]["credentialSource"],
): string {
  switch (src) {
    case "custom":
      return "Custom OAuth Client";
    case "env":
      return "Environment Variables";
    case "bundled":
      return "Built-in Client";
    default:
      return "Not Configured";
  }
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

  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [resolvingId, setResolvingId] = useState<string | null>(null);
  const [recovering, setRecovering] = useState(false);
  const [confirmRecovery, setConfirmRecovery] = useState<
    "replace_local" | "force_publish" | null
  >(null);

  const [gdriveStarting, setGdriveStarting] = useState(false);
  const [gdriveDisconnecting, setGdriveDisconnecting] = useState(false);
  const [gdriveAuthStart, setGdriveAuthStart] =
    useState<GoogleDriveAuthStartResult | null>(null);
  const [oauthClientIdDraft, setOauthClientIdDraft] = useState("");
  const [oauthClientSecretDraft, setOauthClientSecretDraft] = useState("");
  const [clearOauthSecret, setClearOauthSecret] = useState(false);
  const [savingOauth, setSavingOauth] = useState(false);

  const awaitGdriveAutoSaveRef = useRef(false);
  const draftRef = useRef<SyncConfigUpdate | null>(null);
  draftRef.current = draft;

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
        setOauthClientIdDraft(nextStatus.googleDrive.customClientId);
        setOauthClientSecretDraft("");
        setClearOauthSecret(false);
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

  const gdriveFlowState = status?.googleDrive.authFlowState ?? "idle";
  useEffect(() => {
    if (gdriveFlowState !== "pending") return;
    let active = true;
    const timer = window.setInterval(() => {
      void services
        .getSyncStatus()
        .then(async (nextStatus) => {
          if (!active) return;
          setStatus(nextStatus);
          onStatusChange?.(nextStatus);
          if (nextStatus.googleDrive.authFlowState !== "pending") {
            setGdriveAuthStart(null);
            if (nextStatus.googleDrive.connected) {
              setNotice("Signed in to Google Drive.");
              if (
                awaitGdriveAutoSaveRef.current &&
                draftRef.current &&
                (!nextStatus.config.enabled ||
                  nextStatus.config.transportKind !== "google_drive")
              ) {
                awaitGdriveAutoSaveRef.current = false;
                const autoPayload: SyncConfigUpdate = {
                  ...draftRef.current,
                  transportKind: "google_drive",
                  enabled: true,
                };
                try {
                  const saved = await services.updateSyncConfig(autoPayload);
                  if (active) {
                    const nextConflicts = await services.getSyncConflicts();
                    applyLoadedState(saved, nextConflicts, true);
                  }
                } catch (err) {
                  if (active) {
                    setError(err instanceof Error ? err.message : String(err));
                  }
                }
              } else {
                awaitGdriveAutoSaveRef.current = false;
              }
            }
          }
        })
        .catch(() => {
          // Transient polling errors do not disrupt active OAuth flow.
        });
    }, 1500);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [gdriveFlowState, services, onStatusChange, applyLoadedState]);

  const handleSaveConfig = async () => {
    if (!draft) return;
    setSaving(true);
    setError(null);
    setNotice(null);
    try {
      const nextStatus = await services.updateSyncConfig(draft);
      const nextConflicts = await services.getSyncConflicts();
      applyLoadedState(nextStatus, nextConflicts, true);
      setNotice("Sync settings saved.");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleTestConnection = async () => {
    if (!draft) return;
    setTesting(true);
    setError(null);
    setTestResult(null);
    try {
      const res = await services.testSyncConnection(draft);
      setTestResult(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setTesting(false);
    }
  };

  const handleStartGoogleDriveAuth = async () => {
    setGdriveStarting(true);
    setError(null);
    setNotice(null);
    awaitGdriveAutoSaveRef.current = true;
    try {
      const started = await services.startGoogleDriveAuth();
      const nextStatus = await services.getSyncStatus();
      setStatus(nextStatus);
      onStatusChange?.(nextStatus);
      if (nextStatus.googleDrive.connected) {
        setGdriveAuthStart(null);
        setNotice("Signed in to Google Drive.");
        if (
          draftRef.current &&
          (!nextStatus.config.enabled ||
            nextStatus.config.transportKind !== "google_drive")
        ) {
          awaitGdriveAutoSaveRef.current = false;
          const saved = await services.updateSyncConfig({
            ...draftRef.current,
            transportKind: "google_drive",
            enabled: true,
          });
          const nextConflicts = await services.getSyncConflicts();
          applyLoadedState(saved, nextConflicts, true);
        } else {
          awaitGdriveAutoSaveRef.current = false;
        }
      } else {
        setGdriveAuthStart(started);
        if (!started.openedBrowser) {
          void services.openExternalUrl(started.authUrl).catch(() => {});
        }
      }
    } catch (err) {
      awaitGdriveAutoSaveRef.current = false;
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setGdriveStarting(false);
    }
  };

  const handleCancelGoogleDriveAuth = async () => {
    awaitGdriveAutoSaveRef.current = false;
    setError(null);
    try {
      const nextStatus = await services.cancelGoogleDriveAuth();
      setGdriveAuthStart(null);
      setStatus(nextStatus);
      onStatusChange?.(nextStatus);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleDisconnectGoogleDrive = async () => {
    setGdriveDisconnecting(true);
    setError(null);
    setNotice(null);
    try {
      const nextStatus = await services.disconnectGoogleDrive();
      setGdriveAuthStart(null);
      setStatus(nextStatus);
      onStatusChange?.(nextStatus);
      setNotice("Signed out of Google Drive.");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setGdriveDisconnecting(false);
    }
  };

  const handleSaveOAuthConfig = async () => {
    setSavingOauth(true);
    setError(null);
    setNotice(null);
    try {
      const nextStatus = await services.updateGoogleDriveOAuthConfig({
        clientId: oauthClientIdDraft.trim(),
        clientSecret: clearOauthSecret
          ? ""
          : oauthClientSecretDraft.trim().length > 0
            ? oauthClientSecretDraft.trim()
            : null,
      });
      setStatus(nextStatus);
      onStatusChange?.(nextStatus);
      setOauthClientIdDraft(nextStatus.googleDrive.customClientId);
      setOauthClientSecretDraft("");
      setClearOauthSecret(false);
      setNotice("Google OAuth credentials saved.");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingOauth(false);
    }
  };

  const applySyncRunResult = (res: SyncRunResult, verb: string) => {
    applyLoadedState(res.status, res.conflicts, false);
    if (res.conflicts.length > 0) {
      setNotice(
        `Sync paused: ${res.conflicts.length} conflict${res.conflicts.length === 1 ? "" : "s"} to resolve.`,
      );
    } else {
      const parts: string[] = [];
      const pulledWorks = res.pulledWorks ?? 0;
      const pulledSessions = res.pulledSessions ?? 0;
      if (pulledWorks > 0) {
        parts.push(`pulled ${pulledWorks} work${pulledWorks === 1 ? "" : "s"}`);
      }
      if (pulledSessions > 0) {
        parts.push(
          `pulled ${pulledSessions} session${pulledSessions === 1 ? "" : "s"}`,
        );
      }
      if (res.pulledChunks > 0) {
        parts.push(
          `${res.pulledChunks} chunk${res.pulledChunks === 1 ? "" : "s"} pulled`,
        );
      }
      if (res.pushedGeneration !== null) parts.push(`pushed #${res.pushedGeneration}`);
      if (res.pushedChunks > 0) parts.push(`${res.pushedChunks} uploaded`);
      if (parts.length === 0 && res.localChanged) {
        parts.push("updated local library from remote");
      }
      setNotice(
        parts.length > 0 ? `${verb}: ${parts.join(", ")}.` : `${verb}: up to date.`,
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
    draft.enabled !== savedBaseline.enabled ||
    draft.transportKind !== savedBaseline.transportKind ||
    draft.profileId.trim() !== savedBaseline.profileId.trim() ||
    draft.localFolderPath.trim() !== savedBaseline.localFolderPath.trim() ||
    draft.syncCovers !== savedBaseline.syncCovers ||
    (draft.syncMediaServers ?? false) !== (savedBaseline.syncMediaServers ?? false) ||
    (draft.syncJimaku ?? false) !== (savedBaseline.syncJimaku ?? false) ||
    draft.autoSyncIntervalMinutes !== savedBaseline.autoSyncIntervalMinutes;
  const gdriveDisconnected =
    draft.transportKind === "google_drive" && !status.googleDrive.connected;
  const canRunSync =
    status.config.enabled &&
    status.config.transportKind !== "disabled" &&
    (status.config.transportKind !== "google_drive" ||
      status.googleDrive.connected) &&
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
                Sync
              </span>
              <span
                className={`rounded-full border px-2.5 py-0.5 text-[11px] font-medium ${badge.classes}`}
              >
                {badge.label}
              </span>
            </div>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-[var(--text-secondary)]">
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
                  {status.pendingConflictsCount} conflict(s)
                </span>
              )}
            </div>
          </div>

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => void handleTestConnection()}
              disabled={testing || draft.transportKind === "disabled" || gdriveDisconnected}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3.5 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
            >
              {testing ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Wifi className="h-3.5 w-3.5" />
              )}
              Test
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
            Save changes before syncing.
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
            {conflicts.length} Sync Conflict{conflicts.length === 1 ? "" : "s"}
          </div>
          <p className="text-[11px] text-[var(--text-secondary)]">
            Choose which version to keep.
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
                          Delete
                        </button>
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() =>
                            void handleResolveConflict(c.id, { action: "restore" })
                          }
                          className="rounded-full bg-[var(--m3-primary)] px-3 py-1 text-[11px] font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
                        >
                          Keep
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
                          Merge (local)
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
                          Merge (remote)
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
          <span className="font-semibold text-[var(--text-primary)]">Provider</span>
          <label className="flex cursor-pointer items-center gap-2 text-[var(--text-primary)]">
            <input
              type="checkbox"
              checked={draft.enabled}
              onChange={(e) => setDraft({ ...draft, enabled: e.target.checked })}
              className="accent-[var(--accent)]"
            />
            Enable sync
          </label>
        </div>

        <div className="grid grid-cols-3 gap-2">
          {(
            [
              { id: "disabled", label: "Off" },
              { id: "google_drive", label: "Google Drive" },
              { id: "local_folder", label: "Folder" },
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
                    enabled: opt.id !== "disabled",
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
              Profile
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
              Interval (min)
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

        {draft.transportKind === "google_drive" && (
          <div className="space-y-3">
            {status.googleDrive.connected ? (
              <div className="space-y-3 rounded-2xl border border-[var(--success)]/45 bg-[var(--surface-2)] p-4">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="min-w-0 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-sm font-semibold text-[var(--text-primary)]">
                        {status.googleDrive.accountEmail ||
                          status.googleDrive.accountName ||
                          "Google Account"}
                      </span>
                      <span className="rounded-full bg-[var(--success)]/15 px-2.5 py-0.5 text-[11px] font-semibold text-[var(--success)]">
                        Connected
                      </span>
                      <span className="rounded-full bg-[var(--surface-1)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--text-secondary)]">
                        Private
                      </span>
                    </div>
                  </div>
                  <button
                    type="button"
                    disabled={gdriveDisconnecting}
                    onClick={() => void handleDisconnectGoogleDrive()}
                    className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3.5 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
                  >
                    {gdriveDisconnecting ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <LogOut className="h-3.5 w-3.5" />
                    )}
                    Sign out
                  </button>
                </div>
              </div>
            ) : (
              <div className="space-y-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-2)] p-4">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="inline-flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
                    <Cloud className="h-4 w-4 text-[var(--m3-primary)]" />
                    <span>Google Drive</span>
                  </div>
                  <span className="rounded-full bg-[var(--surface-1)] px-2.5 py-0.5 text-[11px] font-semibold text-[var(--text-secondary)]">
                    {status.googleDrive.authFlowState === "pending"
                      ? "Waiting for browser"
                      : "Not connected"}
                  </span>
                </div>

                <p className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
                  Privately synced in Kyaru&apos;s own Drive folder.
                </p>

                {!status.googleDrive.oauthConfigured && (
                  <p className="rounded-lg border border-amber-500/35 bg-amber-500/10 px-2.5 py-1.5 text-[11px] text-amber-300">
                    Add a Google OAuth Client ID below or set{" "}
                    <code className="font-mono">KYARU_GOOGLE_CLIENT_ID</code>.
                  </p>
                )}

                {status.googleDrive.authFlowState === "error" &&
                  status.googleDrive.authFlowError && (
                    <p className="rounded-lg bg-[var(--danger)]/10 px-2.5 py-1.5 text-[11px] text-[var(--danger)]">
                      {status.googleDrive.authFlowError}
                    </p>
                  )}

                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    disabled={
                      gdriveStarting ||
                      !status.googleDrive.oauthConfigured ||
                      status.googleDrive.authFlowState === "pending"
                    }
                    onClick={() => void handleStartGoogleDriveAuth()}
                    className="inline-flex items-center gap-2 rounded-full bg-[var(--m3-primary)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
                  >
                    {gdriveStarting || status.googleDrive.authFlowState === "pending" ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Cloud className="h-3.5 w-3.5" />
                    )}
                    {status.googleDrive.authFlowState === "pending"
                      ? "Waiting for Google Sign-In..."
                      : "Sign in with Google"}
                  </button>

                  {status.googleDrive.authFlowState === "pending" && (
                    <button
                      type="button"
                      onClick={() => void handleCancelGoogleDriveAuth()}
                      className="rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3.5 py-2 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                    >
                      Cancel
                    </button>
                  )}

                  {status.googleDrive.authFlowState === "pending" &&
                    gdriveAuthStart?.authUrl && (
                      <a
                        href={gdriveAuthStart.authUrl}
                        target="_blank"
                        rel="noopener noreferrer"
                        onClick={(e) => {
                          e.preventDefault();
                          void services.openExternalUrl(gdriveAuthStart.authUrl).catch((err) => {
                            setError(err instanceof Error ? err.message : String(err));
                          });
                        }}
                        className="inline-flex items-center gap-1.5 text-[11px] font-medium text-[var(--m3-primary)] hover:underline cursor-pointer"
                      >
                        <ExternalLink className="h-3.5 w-3.5" />
                        Open Google Sign-In Page
                      </a>
                    )}
                </div>
              </div>
            )}

            {status.googleDrive.oauthProjectId && (
              <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)]/70 px-3 py-2 text-[11px] text-[var(--text-secondary)]">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="font-medium text-[var(--text-primary)]">
                    OAuth Project: {status.googleDrive.oauthProjectId}
                  </span>
                </div>
                <p className="mt-1 text-[10px] leading-relaxed text-[var(--text-secondary)]">
                  Desktop and Android must use the same Google Cloud Project to share
                  Drive <code className="font-mono">appDataFolder</code>.
                </p>
              </div>
            )}

            <details
              open={!status.googleDrive.oauthConfigured}
              className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] p-3"
            >
              <summary className="flex cursor-pointer items-center justify-between gap-2 font-medium text-[var(--text-primary)]">
                <span className="inline-flex items-center gap-1.5">
                  <KeyRound className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                  Custom OAuth Client
                </span>
                <span className="rounded-full bg-[var(--surface-1)] px-2 py-0.5 text-[10px] font-medium text-[var(--text-secondary)]">
                  {credentialSourceLabel(status.googleDrive.credentialSource)}
                </span>
              </summary>
              <div className="mt-3 space-y-2.5 text-[11px]">
                <label className="block">
                  <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                    Client ID
                  </span>
                  <input
                    type="text"
                    value={oauthClientIdDraft}
                    onChange={(e) => setOauthClientIdDraft(e.target.value)}
                    placeholder="123456789-abc.apps.googleusercontent.com"
                    className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
                  />
                </label>

                <div>
                  <div className="mb-1 flex items-center justify-between">
                    <span className="font-medium text-[var(--text-secondary)]">
                      Client Secret (Optional)
                    </span>
                    {status.googleDrive.hasCustomClientSecret && !clearOauthSecret && (
                      <button
                        type="button"
                        onClick={() => {
                          setClearOauthSecret(true);
                          setOauthClientSecretDraft("");
                        }}
                        className="text-[11px] text-[var(--danger)] hover:underline cursor-pointer"
                      >
                        Clear saved secret
                      </button>
                    )}
                  </div>
                  <input
                    type="password"
                    value={oauthClientSecretDraft}
                    onChange={(e) => {
                      setClearOauthSecret(false);
                      setOauthClientSecretDraft(e.target.value);
                    }}
                    placeholder={
                      clearOauthSecret
                        ? "Secret will be cleared on save"
                        : status.googleDrive.hasCustomClientSecret
                          ? "Saved — leave blank to keep current secret"
                          : "Enter OAuth client secret if required"
                    }
                    className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
                  />
                </div>

                <div className="flex justify-end">
                  <button
                    type="button"
                    disabled={savingOauth}
                    onClick={() => void handleSaveOAuthConfig()}
                    className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3.5 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
                  >
                    {savingOauth && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                    Save OAuth Credentials
                  </button>
                </div>
              </div>
            </details>
          </div>
        )}

        {draft.transportKind === "local_folder" && (
          <div className="space-y-1.5">
            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Folder path
              </span>
              <input
                type="text"
                value={draft.localFolderPath}
                onChange={(e) => setDraft({ ...draft, localFolderPath: e.target.value })}
                placeholder="/home/user/Sync/kyaru"
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
              />
            </label>
          </div>
        )}

        {draft.transportKind !== "disabled" && (
          <div className="space-y-2.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-2)]/70 p-3">
            <div className="text-[11px] font-semibold text-[var(--text-primary)]">
              Sync Scope
            </div>
            <label className="flex cursor-pointer items-center gap-2 text-[var(--text-primary)]">
              <input
                type="checkbox"
                checked={draft.syncCovers}
                onChange={(e) =>
                  setDraft({ ...draft, syncCovers: e.target.checked })
                }
                className="accent-[var(--accent)]"
              />
              <span>Sync cover images</span>
            </label>

            <label className="flex cursor-pointer items-start gap-2 text-[var(--text-primary)]">
              <input
                type="checkbox"
                checked={draft.syncMediaServers ?? false}
                onChange={(e) =>
                  setDraft({ ...draft, syncMediaServers: e.target.checked })
                }
                className="mt-0.5 accent-[var(--accent)]"
              />
              <span>
                <span className="block">Sync Jellyfin / Plex media servers</span>
                <span className="block text-[10px] text-[var(--text-secondary)]">
                  Includes server URLs &amp; access tokens; off by default.
                </span>
              </span>
            </label>

            <label className="flex cursor-pointer items-start gap-2 text-[var(--text-primary)]">
              <input
                type="checkbox"
                checked={draft.syncJimaku ?? false}
                onChange={(e) =>
                  setDraft({ ...draft, syncJimaku: e.target.checked })
                }
                className="mt-0.5 accent-[var(--accent)]"
              />
              <span>
                <span className="block">Sync Jimaku API key</span>
                <span className="block text-[10px] text-[var(--text-secondary)]">
                  Includes personal Jimaku API key; off by default.
                </span>
              </span>
            </label>

            <p className="text-[10px] leading-relaxed text-[var(--text-secondary)]">
              All portable preferences (telemetry rules, Library view/sort, custom
              goals, Watch mining fields, EPUB title rules, theme &amp; reader defaults)
              sync automatically across devices. Media Servers and Jimaku are opt-in.
            </p>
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
            Save
          </button>
        </div>
      </div>

      {/* Hoshi-Reader-Android EPUB Progress Adapter (collapsed by default) */}
      <details
        data-testid="hoshi-compatibility-details"
        className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4"
      >
        <summary className="cursor-pointer list-none">
          <div className="flex items-center gap-2 font-semibold text-[var(--text-primary)]">
            <BookOpen className="h-4 w-4 text-[var(--accent)]" />
            <span>Hoshi Reader App Compatibility (External App Progress Only)</span>
          </div>
          <p className="mt-1 text-[11px] text-[var(--text-secondary)]">
            Only for syncing progress with the separate Hoshi Reader app — not for
            Kyaru-to-Kyaru sync (use Kyaru Sync above for Desktop &amp; Android).
          </p>
        </summary>
        <div className="mt-3">
          <HoshiAndroidSyncPanel
            services={services}
            googleDriveStatus={status.googleDrive}
            onDataChanged={onDataChanged}
          />
        </div>
      </details>

      {/* Overwrite Controls */}
      <details className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
        <summary className="flex cursor-pointer items-center gap-2 font-semibold text-[var(--text-primary)]">
          <ShieldAlert className="h-4 w-4 text-amber-400" />
          Overwrite
        </summary>
        <div className="mt-3 space-y-3 text-[11px] text-[var(--text-secondary)]">
          <p>A safety backup is saved first.</p>

          {confirmRecovery ? (
            <div className="space-y-2 rounded-xl border border-amber-500/40 bg-amber-500/10 p-3">
              <div className="font-semibold text-amber-300">
                {confirmRecovery === "replace_local"
                  ? "Replace local data with remote?"
                  : "Overwrite remote with local data?"}
              </div>
              <p>
                {confirmRecovery === "replace_local"
                  ? "Replaces your local library and sessions with the remote copy."
                  : "Replaces the remote copy with your local library and sessions."}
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
                Use remote
              </button>
              <button
                type="button"
                disabled={draft.transportKind === "disabled"}
                onClick={() => setConfirmRecovery("force_publish")}
                className="rounded-full border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3.5 py-1.5 font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
              >
                Use local
              </button>
            </div>
          )}
        </div>
      </details>
    </div>
  );
}
