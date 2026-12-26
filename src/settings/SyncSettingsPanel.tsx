import { useCallback, useEffect, useRef, useState } from "react";
import {
  ChevronRight,
  ExternalLink,
  FolderOpen,
  Loader2,
  LogOut,
  RefreshCw,
} from "lucide-react";
import type {
  AppServices,
  GoogleDriveAuthStartResult,
  SyncConfig,
  SyncConfigUpdate,
  SyncConnectionTestResult,
  SyncMediaPolicy,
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
    syncMediaPolicy: cfg.syncMediaPolicy ?? "auto_novels_ondemand_manga",
    syncPreferences: cfg.syncPreferences ?? true,
    syncMediaServers: cfg.syncMediaServers ?? false,
    syncJimaku: cfg.syncJimaku ?? false,
    autoSyncIntervalMinutes: cfg.autoSyncIntervalMinutes ?? 0,
  };
}

function formatSyncTimestamp(ms: number | null): string {
  if (!ms) return "Never";
  try {
    return new Date(ms).toLocaleString(undefined, {
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return new Date(ms).toISOString();
  }
}

function stateStatusText(status: SyncStatus): { label: string; toneClass: string } {
  if (!status.config.enabled || status.config.transportKind === "disabled") {
    return { label: "Off", toneClass: "text-[var(--m3-on-surface-variant)]" };
  }
  switch (status.state) {
    case "clean":
      return { label: "Up to date", toneClass: "text-[var(--success)]" };
    case "dirty":
      return { label: "Unsynced changes", toneClass: "text-[var(--m3-primary)]" };
    case "syncing":
      return { label: "Syncing…", toneClass: "text-[var(--m3-primary)]" };
    case "incompatible_remote":
      return { label: "Incompatible remote", toneClass: "text-[var(--danger)]" };
    case "error":
      return { label: "Sync error", toneClass: "text-[var(--danger)]" };
    default:
      return {
        label:
          status.config.transportKind === "google_drive" && !status.googleDrive.connected
            ? "Not connected"
            : "Setup required",
        toneClass: "text-[var(--m3-on-surface-variant)]",
      };
  }
}

function credentialSourceLabel(
  src: SyncStatus["googleDrive"]["credentialSource"],
): string {
  switch (src) {
    case "custom":
      return "Custom OAuth override";
    case "env":
      return "Environment credentials";
    case "bundled":
      return "Built-in OAuth client";
    default:
      return "Not configured";
  }
}

function formatSyncSummary(res: SyncRunResult, verb: string): string {
  const parts: string[] = [];
  const pulledWorks = res.pulledWorks ?? 0;
  const pulledSessions = res.pulledSessions ?? 0;
  const autoMerged = res.autoMergedDuplicates ?? 0;
  const uploadedBlobs = res.uploadedMediaBlobs ?? 0;
  const downloadedBlobs = res.downloadedMediaBlobs ?? 0;

  if (pulledWorks > 0) {
    parts.push(`pulled ${pulledWorks} work${pulledWorks === 1 ? "" : "s"}`);
  }
  if (pulledSessions > 0) {
    parts.push(`pulled ${pulledSessions} session${pulledSessions === 1 ? "" : "s"}`);
  }
  if (res.pulledChunks > 0) {
    parts.push(`${res.pulledChunks} chunk${res.pulledChunks === 1 ? "" : "s"} pulled`);
  }
  if (downloadedBlobs > 0) {
    parts.push(
      `downloaded ${downloadedBlobs} file${downloadedBlobs === 1 ? "" : "s"}`,
    );
  }
  if (uploadedBlobs > 0) {
    parts.push(`uploaded ${uploadedBlobs} file${uploadedBlobs === 1 ? "" : "s"}`);
  }
  if (autoMerged > 0) {
    parts.push(
      `auto-merged ${autoMerged} duplicate${autoMerged === 1 ? "" : "s"}`,
    );
  }
  if (res.pushedGeneration !== null) {
    parts.push(`pushed #${res.pushedGeneration}`);
  }
  if (res.pushedChunks > 0) {
    parts.push(`${res.pushedChunks} chunk${res.pushedChunks === 1 ? "" : "s"} uploaded`);
  }
  if (parts.length === 0 && res.localChanged) {
    parts.push("updated local library from cloud");
  }
  return parts.length > 0 ? `${verb}: ${parts.join(", ")}.` : `${verb}: up to date.`;
}

const PROVIDER_OPTIONS: Array<{ id: SyncTransportKind; label: string }> = [
  { id: "disabled", label: "Off" },
  { id: "google_drive", label: "Google Drive" },
  { id: "local_folder", label: "Shared Folder" },
];

const MEDIA_POLICY_OPTIONS: Array<{
  id: SyncMediaPolicy;
  label: string;
  description: string;
}> = [
  {
    id: "auto_novels_ondemand_manga",
    label: "Auto-Download Novels · On-Demand Manga",
    description: "Sync EPUB novels automatically and download manga volumes when tapped.",
  },
  {
    id: "auto_all",
    label: "Auto-Download All Books & Manga",
    description: "Download both EPUB novels and manga archives automatically on sync.",
  },
  {
    id: "progress_only",
    label: "Progress, Covers & Stats Only",
    description: "Keep reading files local to each device and sync bookmarks and statistics only.",
  },
];

export function SyncSettingsPanel({
  services,
  onStatusChange,
  onDataChanged,
}: SyncSettingsPanelProps) {
  const [status, setStatus] = useState<SyncStatus | null>(null);
  const [config, setConfig] = useState<SyncConfigUpdate | null>(null);
  const configRef = useRef<SyncConfigUpdate | null>(null);
  configRef.current = config;

  const [folderPathDraft, setFolderPathDraft] = useState("");
  const [profileDraft, setProfileDraft] = useState("default");
  const [intervalDraft, setIntervalDraft] = useState("0");

  const [oauthClientIdDraft, setOauthClientIdDraft] = useState("");
  const [oauthClientSecretDraft, setOauthClientSecretDraft] = useState("");
  const [clearOauthSecret, setClearOauthSecret] = useState(false);

  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [testing, setTesting] = useState(false);
  const [recovering, setRecovering] = useState(false);
  const [confirmRecovery, setConfirmRecovery] = useState<
    "replace_local" | "force_publish" | null
  >(null);

  const [gdriveStarting, setGdriveStarting] = useState(false);
  const [gdriveDisconnecting, setGdriveDisconnecting] = useState(false);
  const [gdriveAuthStart, setGdriveAuthStart] =
    useState<GoogleDriveAuthStartResult | null>(null);
  const [savingOauth, setSavingOauth] = useState(false);

  const [testResult, setTestResult] = useState<SyncConnectionTestResult | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const saveSeqRef = useRef(0);
  const awaitGdriveInitialSyncRef = useRef(false);

  const applyStatus = useCallback(
    (nextStatus: SyncStatus, syncInputs: boolean) => {
      setStatus(nextStatus);
      onStatusChange?.(nextStatus);
      if (syncInputs) {
        const nextCfg = configToUpdate(nextStatus.config);
        configRef.current = nextCfg;
        setConfig(nextCfg);
        setFolderPathDraft(nextCfg.localFolderPath);
        setProfileDraft(nextCfg.profileId);
        setIntervalDraft(String(nextCfg.autoSyncIntervalMinutes));
        setOauthClientIdDraft(nextStatus.googleDrive.customClientId);
        setOauthClientSecretDraft("");
        setClearOauthSecret(false);
      }
    },
    [onStatusChange],
  );

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    services
      .getSyncStatus()
      .then((s) => {
        if (!cancelled) {
          applyStatus(s, true);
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
  }, [services, applyStatus]);

  const persistConfig = useCallback(
    async (
      patch: Partial<SyncConfigUpdate>,
      options?: { silentNotice?: boolean },
    ): Promise<SyncStatus | null> => {
      const base = configRef.current;
      if (!base) return null;
      const next: SyncConfigUpdate = {
        ...base,
        ...patch,
      };
      configRef.current = next;
      setConfig(next);
      setError(null);
      if (!options?.silentNotice) {
        setTestResult(null);
      }

      const seq = ++saveSeqRef.current;
      setSaving(true);
      try {
        const saved = await services.updateSyncConfig(next);
        if (seq === saveSeqRef.current) {
          setStatus(saved);
          onStatusChange?.(saved);
        }
        return saved;
      } catch (err) {
        if (seq === saveSeqRef.current) {
          setError(err instanceof Error ? err.message : String(err));
        }
        return null;
      } finally {
        if (seq === saveSeqRef.current) {
          setSaving(false);
        }
      }
    },
    [services, onStatusChange],
  );

  const executeSync = useCallback(
    async (verb: string) => {
      setSyncing(true);
      setError(null);
      try {
        const res = await services.runSync();
        applyStatus(res.status, false);
        setNotice(formatSyncSummary(res, verb));
        onDataChanged?.();
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
        void services
          .getSyncStatus()
          .then((s) => applyStatus(s, false))
          .catch(() => {});
      } finally {
        setSyncing(false);
      }
    },
    [services, applyStatus, onDataChanged],
  );

  const completeGoogleDriveConnection = useCallback(async () => {
    const base = configRef.current;
    if (base && (!base.enabled || base.transportKind !== "google_drive")) {
      const saved = await persistConfig(
        {
          transportKind: "google_drive",
          enabled: true,
        },
        { silentNotice: true },
      );
      if (!saved) return;
    }
    await executeSync("Connected & synced");
  }, [persistConfig, executeSync]);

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
            if (nextStatus.googleDrive.connected && awaitGdriveInitialSyncRef.current) {
              awaitGdriveInitialSyncRef.current = false;
              await completeGoogleDriveConnection();
            } else {
              awaitGdriveInitialSyncRef.current = false;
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
  }, [gdriveFlowState, services, onStatusChange, completeGoogleDriveConnection]);

  const handleSelectProvider = (provider: SyncTransportKind) => {
    setNotice(null);
    setTestResult(null);
    if (provider === "disabled") {
      void persistConfig({ transportKind: "disabled", enabled: false });
      return;
    }
    if (provider === "google_drive") {
      void persistConfig({ transportKind: "google_drive", enabled: true });
      return;
    }
    const trimmedFolder = folderPathDraft.trim();
    void persistConfig({
      transportKind: "local_folder",
      localFolderPath: trimmedFolder,
      enabled: trimmedFolder.length > 0,
    });
  };

  const commitFolderPath = async (rawPath: string) => {
    const trimmed = rawPath.trim();
    setFolderPathDraft(trimmed);
    const current = configRef.current;
    if (!current) return;
    if (
      current.transportKind === "local_folder" &&
      current.localFolderPath === trimmed &&
      current.enabled === (trimmed.length > 0)
    ) {
      return;
    }
    await persistConfig({
      transportKind: "local_folder",
      localFolderPath: trimmed,
      enabled: trimmed.length > 0,
    });
  };

  const handleBrowseFolder = async () => {
    setError(null);
    try {
      const picked = await services.pickLocalFolder("Select Sync Folder");
      if (picked && picked.trim().length > 0) {
        await commitFolderPath(picked);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleConnectGoogleDrive = async () => {
    setGdriveStarting(true);
    setError(null);
    setNotice(null);
    awaitGdriveInitialSyncRef.current = true;
    try {
      const started = await services.startGoogleDriveAuth();
      const nextStatus = await services.getSyncStatus();
      setStatus(nextStatus);
      onStatusChange?.(nextStatus);
      if (nextStatus.googleDrive.connected) {
        setGdriveAuthStart(null);
        awaitGdriveInitialSyncRef.current = false;
        await completeGoogleDriveConnection();
      } else {
        setGdriveAuthStart(started);
        if (!started.openedBrowser) {
          void services.openExternalUrl(started.authUrl).catch(() => {});
        }
      }
    } catch (err) {
      awaitGdriveInitialSyncRef.current = false;
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setGdriveStarting(false);
    }
  };

  const handleCancelGoogleDriveAuth = async () => {
    awaitGdriveInitialSyncRef.current = false;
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
      setNotice("Disconnected from Google Drive.");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setGdriveDisconnecting(false);
    }
  };

  const handleTestConnection = async () => {
    const current = configRef.current;
    if (!current) return;
    if (current.transportKind === "local_folder") {
      await commitFolderPath(folderPathDraft);
    }
    const latest = configRef.current;
    if (!latest) return;
    setTesting(true);
    setError(null);
    setTestResult(null);
    try {
      const res = await services.testSyncConnection(latest);
      setTestResult(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setTesting(false);
    }
  };

  const handleSyncNow = async () => {
    const current = configRef.current;
    if (current?.transportKind === "local_folder") {
      await commitFolderPath(folderPathDraft);
    }
    await executeSync("Sync finished");
  };

  const commitInterval = () => {
    const parsed = Number.parseInt(intervalDraft, 10);
    const clamped = Number.isFinite(parsed)
      ? Math.max(0, Math.min(1440, parsed))
      : 0;
    setIntervalDraft(String(clamped));
    if (configRef.current && configRef.current.autoSyncIntervalMinutes !== clamped) {
      void persistConfig({ autoSyncIntervalMinutes: clamped });
    }
  };

  const commitProfile = () => {
    const trimmed = profileDraft.trim() || "default";
    setProfileDraft(trimmed);
    if (configRef.current && configRef.current.profileId !== trimmed) {
      void persistConfig({ profileId: trimmed });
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
      setNotice("Google OAuth override saved.");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingOauth(false);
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
      applyStatus(res.status, false);
      setNotice(
        formatSyncSummary(
          res,
          mode === "replace_local"
            ? "Replaced device from cloud"
            : "Overwrote cloud with device",
        ),
      );
      onDataChanged?.();
      setConfirmRecovery(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRecovering(false);
    }
  };

  if (loading || !status || !config) {
    return (
      <div className="flex items-center gap-2 py-8 text-xs text-[var(--m3-on-surface-variant)]">
        <Loader2 className="h-4 w-4 animate-spin" />
        <span>Loading sync settings…</span>
      </div>
    );
  }

  const statusInfo = stateStatusText(status);
  const isGoogleDrive = config.transportKind === "google_drive";
  const isSharedFolder = config.transportKind === "local_folder";
  const canSyncGoogleDrive =
    isGoogleDrive && status.googleDrive.connected && !syncing && !recovering;
  const canSyncSharedFolder =
    isSharedFolder &&
    folderPathDraft.trim().length > 0 &&
    !syncing &&
    !recovering;

  return (
    <div className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] divide-y divide-[var(--border-subtle)] text-xs text-[var(--m3-on-surface)]">
      {/* Section 1: Provider & Connection */}
      <section className="space-y-4 p-5">
        <div className="flex flex-wrap items-baseline justify-between gap-2">
          <div>
            <h3 className="text-sm font-semibold text-[var(--m3-on-surface)]">
              Provider &amp; Connection
            </h3>
            <p className="mt-0.5 text-xs text-[var(--m3-on-surface-variant)]">
              Changes save automatically and keep your devices in sync.
            </p>
          </div>
          <div className="flex items-center gap-2 text-xs">
            {saving && (
              <span className="text-[var(--m3-on-surface-variant)]">Saving…</span>
            )}
            <span className={`font-medium ${statusInfo.toneClass}`}>
              {statusInfo.label}
            </span>
            {status.lastSyncAtMs !== null && (
              <span className="tabular-nums text-[var(--m3-on-surface-variant)]">
                · Last synced {formatSyncTimestamp(status.lastSyncAtMs)}
              </span>
            )}
            {status.remoteGeneration !== null && (
              <span className="tabular-nums text-[var(--m3-on-surface-variant)]">
                · Gen #{status.remoteGeneration}
              </span>
            )}
          </div>
        </div>

        {/* Segmented Provider Selector */}
        <div
          role="group"
          aria-label="Sync provider"
          className="inline-grid w-full max-w-md grid-cols-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] p-0.5"
        >
          {PROVIDER_OPTIONS.map((opt) => {
            const active = config.transportKind === opt.id;
            return (
              <button
                key={opt.id}
                type="button"
                aria-pressed={active}
                onClick={() => handleSelectProvider(opt.id)}
                className={`rounded-[10px] px-3 py-1.5 text-xs font-medium transition cursor-pointer ${
                  active
                    ? "bg-[var(--m3-primary)] text-[var(--m3-on-primary)]"
                    : "text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                }`}
              >
                {opt.label}
              </button>
            );
          })}
        </div>

        {/* Provider-Specific Connection Controls */}
        {config.transportKind === "disabled" && (
          <p className="text-xs text-[var(--m3-on-surface-variant)]">
            Sync is off. Choose Google Drive or a Shared Folder (such as Syncthing) to keep your
            library, reading progress, and preferences synchronized across devices.
          </p>
        )}

        {isGoogleDrive && (
          <div className="space-y-3 pt-1">
            {status.googleDrive.connected ? (
              <div className="flex flex-wrap items-center justify-between gap-3">
                <p className="text-xs text-[var(--m3-on-surface)] tabular-nums">
                  Connected as{" "}
                  <span className="font-semibold">
                    {status.googleDrive.accountEmail ??
                      status.googleDrive.accountName ??
                      "Google Account"}
                  </span>
                  {status.lastSyncAtMs !== null
                    ? ` · Last synced ${formatSyncTimestamp(status.lastSyncAtMs)}`
                    : " · Ready to sync"}
                </p>
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    disabled={!canSyncGoogleDrive}
                    onClick={() => void handleSyncNow()}
                    className="inline-flex h-8 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
                  >
                    {syncing ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <RefreshCw className="h-3.5 w-3.5" />
                    )}
                    <span>{syncing ? "Syncing…" : "Sync Now"}</span>
                  </button>
                  <button
                    type="button"
                    disabled={gdriveDisconnecting || syncing}
                    onClick={() => void handleDisconnectGoogleDrive()}
                    className="inline-flex h-8 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] px-3.5 text-xs font-medium text-[var(--m3-on-surface-variant)] transition hover:text-[var(--m3-on-surface)] disabled:opacity-50 cursor-pointer"
                  >
                    <LogOut className="h-3.5 w-3.5" />
                    <span>{gdriveDisconnecting ? "Disconnecting…" : "Disconnect"}</span>
                  </button>
                </div>
              </div>
            ) : status.googleDrive.authFlowState === "pending" ? (
              <div className="flex flex-wrap items-center justify-between gap-3">
                <span className="inline-flex items-center gap-2 text-xs text-[var(--m3-on-surface)]">
                  <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--m3-primary)]" />
                  Waiting for Google sign-in in your browser…
                </span>
                <div className="flex items-center gap-2">
                  {gdriveAuthStart?.authUrl && (
                    <button
                      type="button"
                      onClick={() =>
                        void services.openExternalUrl(gdriveAuthStart.authUrl).catch(() => {})
                      }
                      className="inline-flex h-8 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                    >
                      <ExternalLink className="h-3.5 w-3.5" />
                      <span>Open Sign-In Page</span>
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => void handleCancelGoogleDriveAuth()}
                    className="inline-flex h-8 items-center rounded-full border border-[var(--border-subtle)] px-3.5 text-xs font-medium text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)] cursor-pointer"
                  >
                    Cancel
                  </button>
                </div>
              </div>
            ) : (
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="space-y-0.5">
                  <p className="text-xs text-[var(--m3-on-surface)]">
                    Connect your Google account to sync via a dedicated{" "}
                    <code className="font-mono text-[11px]">Kyaru Sync</code> folder in Google
                    Drive.
                  </p>
                  {!status.googleDrive.oauthConfigured && (
                    <p className="text-xs text-[var(--danger)]">
                      No OAuth client is configured. Add a custom OAuth client under Advanced &amp;
                      Recovery below.
                    </p>
                  )}
                </div>
                <button
                  type="button"
                  disabled={!status.googleDrive.oauthConfigured || gdriveStarting || syncing}
                  onClick={() => void handleConnectGoogleDrive()}
                  className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
                >
                  {gdriveStarting && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                  <span>
                    {gdriveStarting ? "Connecting…" : "Connect Google Drive"}
                  </span>
                </button>
              </div>
            )}

            {status.googleDrive.authFlowError && (
              <p className="text-xs text-[var(--danger)]">
                {status.googleDrive.authFlowError}
              </p>
            )}
          </div>
        )}

        {isSharedFolder && (
          <div className="space-y-3 pt-1">
            {services.kind === "web" ? (
              <div className="flex flex-wrap items-center gap-2">
                <input
                  type="text"
                  aria-label="Sync folder path"
                  value={folderPathDraft}
                  onChange={(e) => setFolderPathDraft(e.target.value)}
                  onBlur={() => void commitFolderPath(folderPathDraft)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      void commitFolderPath(folderPathDraft);
                    }
                  }}
                  placeholder="/path/to/syncthing/kyaru-sync"
                  className="h-9 min-w-[220px] flex-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 font-mono text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
                />
              </div>
            ) : (
              <div className="flex flex-wrap items-center gap-2">
                <div
                  aria-label="Sync folder path"
                  title={folderPathDraft || "No sync folder selected"}
                  className={`flex h-9 min-w-[220px] flex-1 items-center rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 font-mono text-xs ${
                    folderPathDraft
                      ? "text-[var(--m3-on-surface)]"
                      : "text-[var(--m3-on-surface-variant)]"
                  }`}
                >
                  <span className="truncate">
                    {folderPathDraft || "No sync folder selected"}
                  </span>
                </div>
                <button
                  type="button"
                  onClick={() => void handleBrowseFolder()}
                  className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  <FolderOpen className="h-3.5 w-3.5" />
                  <span>Choose Folder…</span>
                </button>
              </div>
            )}

            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                disabled={!canSyncSharedFolder}
                onClick={() => void handleSyncNow()}
                className="inline-flex h-8 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
              >
                {syncing ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <RefreshCw className="h-3.5 w-3.5" />
                )}
                <span>{syncing ? "Syncing…" : "Sync Now"}</span>
              </button>
              <button
                type="button"
                disabled={folderPathDraft.trim().length === 0 || testing}
                onClick={() => void handleTestConnection()}
                className="inline-flex h-8 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
              >
                {testing && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                <span>{testing ? "Testing…" : "Test Connection"}</span>
              </button>
              {testResult && (
                <span
                  className={`tabular-nums text-xs ${
                    testResult.ok ? "text-[var(--success)]" : "text-[var(--danger)]"
                  }`}
                >
                  {testResult.message}
                  {testResult.remoteManifestFound && testResult.remoteGeneration !== null
                    ? ` (Gen #${testResult.remoteGeneration}, ${testResult.remoteFilesCount} files)`
                    : ""}
                </span>
              )}
            </div>
          </div>
        )}

        {/* Inline Status / Feedback Lines */}
        {notice && (
          <p className="tabular-nums text-xs font-medium text-[var(--success)]">
            {notice}
          </p>
        )}
        {(error || status.lastError) && (
          <p className="text-xs text-[var(--danger)]">{error ?? status.lastError}</p>
        )}
      </section>

      {/* Section 2: What to Sync */}
      <section className="space-y-4 p-5">
        <h3 className="text-sm font-semibold text-[var(--m3-on-surface)]">
          What to Sync
        </h3>

        {/* Books & Manga Files Policy */}
        <fieldset className="space-y-2">
          <legend className="text-xs font-medium text-[var(--m3-on-surface)]">
            Books &amp; Manga Files
          </legend>
          <div className="space-y-2 pt-1">
            {MEDIA_POLICY_OPTIONS.map((opt) => (
              <label
                key={opt.id}
                className="flex cursor-pointer items-start gap-2.5 text-xs"
              >
                <input
                  type="radio"
                  name="sync-media-policy"
                  value={opt.id}
                  checked={config.syncMediaPolicy === opt.id}
                  onChange={() => void persistConfig({ syncMediaPolicy: opt.id })}
                  className="mt-0.5 accent-[var(--m3-primary)]"
                />
                <span>
                  <span className="font-medium text-[var(--m3-on-surface)]">
                    {opt.label}
                  </span>
                  <span className="block text-[11px] text-[var(--m3-on-surface-variant)]">
                    {opt.description}
                  </span>
                </span>
              </label>
            ))}
          </div>
        </fieldset>

        {/* Core Sync Toggles */}
        <div className="space-y-2.5 border-t border-[var(--border-subtle)] pt-3">
          <label className="flex cursor-pointer items-start gap-2.5">
            <input
              type="checkbox"
              checked={config.syncPreferences}
              onChange={(e) =>
                void persistConfig({ syncPreferences: e.target.checked })
              }
              className="mt-0.5 accent-[var(--m3-primary)]"
            />
            <span>
              <span className="font-medium text-[var(--m3-on-surface)]">
                Preferences &amp; Settings
              </span>
              <span className="block text-[11px] text-[var(--m3-on-surface-variant)]">
                Syncs portable reader, theme, Library view/sort, goal, EPUB title, and Watch
                mining preferences.
              </span>
            </span>
          </label>

          <label className="flex cursor-pointer items-start gap-2.5">
            <input
              type="checkbox"
              checked={config.syncCovers}
              onChange={(e) => void persistConfig({ syncCovers: e.target.checked })}
              className="mt-0.5 accent-[var(--m3-primary)]"
            />
            <span>
              <span className="font-medium text-[var(--m3-on-surface)]">
                Cover Images
              </span>
              <span className="block text-[11px] text-[var(--m3-on-surface-variant)]">
                Syncs work and volume cover artwork alongside your library.
              </span>
            </span>
          </label>
        </div>

        {/* Opt-In Sensitive Items */}
        <div className="space-y-2.5 border-t border-[var(--border-subtle)] pt-3">
          <label className="flex cursor-pointer items-start gap-2.5">
            <input
              type="checkbox"
              checked={Boolean(config.syncMediaServers)}
              onChange={(e) =>
                void persistConfig({ syncMediaServers: e.target.checked })
              }
              className="mt-0.5 accent-[var(--m3-primary)]"
            />
            <span>
              <span className="font-medium text-[var(--m3-on-surface)]">
                Media Servers (Jellyfin / Plex)
              </span>
              <span className="block text-[11px] text-[var(--m3-on-surface-variant)]">
                Opt-in: includes server URLs and access tokens in your sync target.
              </span>
            </span>
          </label>

          <label className="flex cursor-pointer items-start gap-2.5">
            <input
              type="checkbox"
              checked={Boolean(config.syncJimaku)}
              onChange={(e) => void persistConfig({ syncJimaku: e.target.checked })}
              className="mt-0.5 accent-[var(--m3-primary)]"
            />
            <span>
              <span className="font-medium text-[var(--m3-on-surface)]">
                Jimaku API Key
              </span>
              <span className="block text-[11px] text-[var(--m3-on-surface-variant)]">
                Opt-in: includes your personal Jimaku API key in your sync target.
              </span>
            </span>
          </label>
        </div>

        <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
          Device-local file paths, MPV plugins, HTTP server bind settings, and torrent jobs are
          always excluded.
        </p>
      </section>

      {/* Section 3: Advanced & Recovery */}
      <details data-testid="sync-advanced-details" className="group">
        <summary className="flex cursor-pointer list-none items-center justify-between p-5 text-sm font-semibold text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface)]/50">
          <span>Advanced &amp; Recovery</span>
          <ChevronRight className="h-4 w-4 text-[var(--m3-on-surface-variant)] transition-transform group-open:rotate-90" />
        </summary>

        <div className="space-y-5 border-t border-[var(--border-subtle)] px-5 py-4">
          {/* Background Interval & Profile Name */}
          <div className="grid gap-4 sm:grid-cols-2">
            <label className="block space-y-1">
              <span className="font-medium text-[var(--m3-on-surface)]">
                Background Sync Interval (minutes)
              </span>
              <input
                type="number"
                min={0}
                max={1440}
                value={intervalDraft}
                onChange={(e) => setIntervalDraft(e.target.value)}
                onBlur={commitInterval}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    commitInterval();
                  }
                }}
                className="h-9 w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 tabular-nums text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
              />
              <span className="block text-[11px] text-[var(--m3-on-surface-variant)]">
                Set to <span className="tabular-nums">0</span> for manual sync only.
              </span>
            </label>

            <label className="block space-y-1">
              <span className="font-medium text-[var(--m3-on-surface)]">
                Profile Name
              </span>
              <input
                type="text"
                value={profileDraft}
                onChange={(e) => setProfileDraft(e.target.value)}
                onBlur={commitProfile}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    commitProfile();
                  }
                }}
                placeholder="default"
                className="h-9 w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 font-mono text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
              />
              <span className="block text-[11px] text-[var(--m3-on-surface-variant)]">
                Isolates separate sync namespaces within the same provider.
              </span>
            </label>
          </div>

          {/* Custom Google OAuth Override */}
          <div className="space-y-3 border-t border-[var(--border-subtle)] pt-4">
            <div className="flex flex-wrap items-baseline justify-between gap-2">
              <h4 className="font-semibold text-[var(--m3-on-surface)]">
                Custom Google OAuth Override
              </h4>
              <span className="tabular-nums text-[11px] text-[var(--m3-on-surface-variant)]">
                {credentialSourceLabel(status.googleDrive.credentialSource)} · OAuth Project:{" "}
                {status.googleDrive.oauthProjectId ?? "—"}
              </span>
            </div>
            <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
              Optional: leave blank to use Kyaru&apos;s bundled Google OAuth credentials.
            </p>
            <div className="grid gap-3 sm:grid-cols-2">
              <label className="block space-y-1">
                <span className="text-[11px] text-[var(--m3-on-surface-variant)]">
                  OAuth Client ID
                </span>
                <input
                  type="text"
                  value={oauthClientIdDraft}
                  onChange={(e) => setOauthClientIdDraft(e.target.value)}
                  placeholder="123456789012-xxxx.apps.googleusercontent.com"
                  className="h-9 w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 font-mono text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
                />
              </label>
              <label className="block space-y-1">
                <span className="text-[11px] text-[var(--m3-on-surface-variant)]">
                  OAuth Client Secret (optional)
                </span>
                <input
                  type="password"
                  value={oauthClientSecretDraft}
                  onChange={(e) => {
                    setOauthClientSecretDraft(e.target.value);
                    if (e.target.value.length > 0) setClearOauthSecret(false);
                  }}
                  placeholder={
                    status.googleDrive.hasCustomClientSecret
                      ? "•••••••• (saved)"
                      : "Optional desktop secret"
                  }
                  className="h-9 w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 font-mono text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
                />
              </label>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-2">
              {status.googleDrive.hasCustomClientSecret ? (
                <label className="inline-flex cursor-pointer items-center gap-2 text-[11px] text-[var(--m3-on-surface-variant)]">
                  <input
                    type="checkbox"
                    checked={clearOauthSecret}
                    onChange={(e) => {
                      setClearOauthSecret(e.target.checked);
                      if (e.target.checked) setOauthClientSecretDraft("");
                    }}
                    className="accent-[var(--m3-primary)]"
                  />
                  <span>Clear saved secret</span>
                </label>
              ) : (
                <span />
              )}
              <button
                type="button"
                disabled={savingOauth}
                onClick={() => void handleSaveOAuthConfig()}
                className="inline-flex h-8 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
              >
                {savingOauth && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                <span>Save OAuth Override</span>
              </button>
            </div>
          </div>

          {/* Hoshi-Reader-Android Compatibility */}
          <div className="space-y-2 border-t border-[var(--border-subtle)] pt-4">
            <h4 className="font-semibold text-[var(--m3-on-surface)]">
              Hoshi-Reader-Android Compatibility
            </h4>
            <HoshiAndroidSyncPanel
              services={services}
              googleDriveStatus={status.googleDrive}
              onDataChanged={onDataChanged}
            />
          </div>

          {/* Recovery Actions */}
          <div className="space-y-3 border-t border-[var(--border-subtle)] pt-4">
            <div className="space-y-0.5">
              <h4 className="font-semibold text-[var(--m3-on-surface)]">Recovery</h4>
              <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
                An automatic emergency ZIP backup of your local database is created before either
                recovery action runs.
              </p>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                disabled={recovering || syncing}
                onClick={() => setConfirmRecovery("replace_local")}
                className="inline-flex h-8 items-center rounded-full border border-[var(--border-subtle)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
              >
                Replace Device from Cloud
              </button>
              <button
                type="button"
                disabled={recovering || syncing}
                onClick={() => setConfirmRecovery("force_publish")}
                className="inline-flex h-8 items-center rounded-full border border-[var(--border-subtle)] px-3.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
              >
                Overwrite Cloud with Device
              </button>
            </div>

            {confirmRecovery !== null && (
              <div className="space-y-2.5 border-t border-[var(--border-subtle)] pt-3">
                <p className="text-xs text-[var(--danger)]">
                  {confirmRecovery === "replace_local"
                    ? "Replace this device's library and history with the latest cloud snapshot? An automatic emergency ZIP backup will be created first."
                    : "Overwrite the cloud sync target with this device's current data? An automatic emergency ZIP backup will be created first."}
                </p>
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    disabled={recovering}
                    onClick={() => void handleRecoveryAction(confirmRecovery)}
                    className="inline-flex h-8 items-center gap-1.5 rounded-full bg-[var(--danger)] px-4 text-xs font-semibold text-white transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
                  >
                    {recovering && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                    <span>
                      {confirmRecovery === "replace_local"
                        ? "Confirm Replace Device"
                        : "Confirm Overwrite Cloud"}
                    </span>
                  </button>
                  <button
                    type="button"
                    disabled={recovering}
                    onClick={() => setConfirmRecovery(null)}
                    className="inline-flex h-8 items-center rounded-full border border-[var(--border-subtle)] px-3.5 text-xs font-medium text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)] cursor-pointer"
                  >
                    Cancel
                  </button>
                </div>
              </div>
            )}
          </div>
        </div>
      </details>
    </div>
  );
}
