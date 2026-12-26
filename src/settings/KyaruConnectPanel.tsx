import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import {
  AlertTriangle,
  Camera,
  Check,
  ChevronRight,
  Copy,
  KeyRound,
  Link2,
  Loader2,
  Plus,
  QrCode,
  RefreshCw,
  ShieldAlert,
  Trash2,
  Wifi,
} from "lucide-react";
import { QrCodeSvg } from "../components/QrCodeSvg";
import { QrScannerModal } from "../components/QrScannerModal";
import type {
  AppServices,
  ConnectConfig,
  ConnectConfigUpdate,
  ConnectDictionaryMode,
  ConnectPairRequestResult,
  ConnectRole,
  ConnectRouteTier,
  ConnectStatus,
  ConnectVideoQuality,
  DiscoveredLanHost,
  PairingTicketInfo,
  PendingPairingRequest,
  SyncMediaPolicy,
  SyncRunResult,
} from "../services/types";

export interface KyaruConnectPanelProps {
  services: AppServices;
  onStatusChange?: (status: ConnectStatus) => void;
  onDataChanged?: () => void;
  /** Optional pairing URI passed in from an OS deep-link to pair immediately. */
  initialPairingUri?: string | null;
  onInitialPairingUriHandled?: () => void;
}

const ROLE_OPTIONS: Array<{ id: ConnectRole; label: string }> = [
  { id: "off", label: "Off" },
  { id: "host", label: "Host This Device" },
  { id: "client", label: "Connect to Host" },
];

const MEDIA_POLICY_OPTIONS: Array<{
  id: SyncMediaPolicy;
  label: string;
  description: string;
}> = [
  {
    id: "auto_novels_ondemand_manga",
    label: "Auto-Download Novels · On-Demand Manga",
    description:
      "Sync EPUB novels automatically and download manga volumes from your Host when tapped.",
  },
  {
    id: "auto_all",
    label: "Auto-Download All Books & Manga",
    description:
      "Download both EPUB novels and manga archives from your Host automatically on sync.",
  },
  {
    id: "progress_only",
    label: "Progress, Covers & Stats Only",
    description:
      "Keep reading files local to each device and sync bookmarks and statistics only.",
  },
];

const DICTIONARY_MODE_OPTIONS: Array<{
  id: ConnectDictionaryMode;
  label: string;
  hint: string;
}> = [
  {
    id: "auto_fallback",
    label: "Auto Fallback",
    hint: "Use local Hachidori first; query your Host when local returns no entries.",
  },
  {
    id: "prefer_host",
    label: "Prefer Host",
    hint: "Query your Host's Hachidori dictionaries first, falling back to local offline.",
  },
  {
    id: "off",
    label: "Off",
    hint: "Never send dictionary lookups to your Host.",
  },
];

const VIDEO_QUALITY_OPTIONS: Array<{
  id: ConnectVideoQuality;
  label: string;
}> = [
  { id: "original", label: "Original / Auto Remux" },
  { id: "720p", label: "720p" },
  { id: "480p", label: "480p" },
];

function formatTimestamp(ms: number | null): string {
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

function formatFingerprint(fp: string): string {
  const clean = fp.trim();
  if (clean.length <= 16) return clean || "—";
  return `${clean.slice(0, 8)}:${clean.slice(8, 16)}…${clean.slice(-8)}`;
}

function formatCountdown(remainingMs: number): string {
  const secs = Math.max(0, Math.ceil(remainingMs / 1000));
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

function routeTierLabel(tier: ConnectRouteTier | null): string {
  switch (tier) {
    case "lan":
      return "LAN";
    case "overlay":
      return "Tailscale";
    case "public":
      return "Public";
    default:
      return "Route";
  }
}

function stripProtocol(url: string | null): string {
  if (!url) return "";
  return url.replace(/^https?:\/\//i, "");
}

function formatSyncSummary(res: SyncRunResult): string {
  const parts: string[] = [];
  if ((res.pulledWorks ?? 0) > 0) {
    parts.push(
      `pulled ${res.pulledWorks} work${res.pulledWorks === 1 ? "" : "s"}`,
    );
  }
  if ((res.pulledSessions ?? 0) > 0) {
    parts.push(
      `pulled ${res.pulledSessions} session${res.pulledSessions === 1 ? "" : "s"}`,
    );
  }
  if (res.pulledChunks > 0) {
    parts.push(
      `${res.pulledChunks} chunk${res.pulledChunks === 1 ? "" : "s"} pulled`,
    );
  }
  if ((res.downloadedMediaBlobs ?? 0) > 0) {
    parts.push(
      `downloaded ${res.downloadedMediaBlobs} file${res.downloadedMediaBlobs === 1 ? "" : "s"}`,
    );
  }
  if ((res.uploadedMediaBlobs ?? 0) > 0) {
    parts.push(
      `uploaded ${res.uploadedMediaBlobs} file${res.uploadedMediaBlobs === 1 ? "" : "s"}`,
    );
  }
  if (res.pushedGeneration !== null) {
    parts.push(`pushed #${res.pushedGeneration}`);
  }
  return parts.length > 0
    ? `Synced with Host: ${parts.join(", ")}.`
    : "Synced with Host: up to date.";
}

export function KyaruConnectPanel({
  services,
  onStatusChange,
  onDataChanged,
  initialPairingUri = null,
  onInitialPairingUriHandled,
}: KyaruConnectPanelProps) {
  const [status, setStatus] = useState<ConnectStatus | null>(null);
  const [config, setConfig] = useState<ConnectConfig | null>(null);
  const configRef = useRef<ConnectConfig | null>(null);
  configRef.current = config;

  // Editable draft fields
  const [deviceNameDraft, setDeviceNameDraft] = useState("");
  const [hostPortDraft, setHostPortDraft] = useState("19640");
  const [newPublicUrlDraft, setNewPublicUrlDraft] = useState("");
  const [heartbeatDraft, setHeartbeatDraft] = useState("120");

  // Host pairing QR ticket state
  const [ticket, setTicket] = useState<PairingTicketInfo | null>(null);
  const [creatingTicket, setCreatingTicket] = useState(false);
  const [nowTickMs, setNowTickMs] = useState(() => Date.now());
  const [copiedUri, setCopiedUri] = useState(false);
  const [respondingReqId, setRespondingReqId] = useState<string | null>(null);
  const [revokingDeviceId, setRevokingDeviceId] = useState<string | null>(null);
  const [confirmRegenCert, setConfirmRegenCert] = useState(false);
  const [regeneratingCert, setRegeneratingCert] = useState(false);

  // Client pairing & discovery state
  const [showScanner, setShowScanner] = useState(false);
  const [pasteUriDraft, setPasteUriDraft] = useState("");
  const [pairingUriBusy, setPairingUriBusy] = useState(false);
  const [lanHosts, setLanHosts] = useState<DiscoveredLanHost[]>([]);
  const [discoveringLan, setDiscoveringLan] = useState(false);
  const [manualHostUrl, setManualHostUrl] = useState("");
  const [requestingPair, setRequestingPair] = useState(false);
  const [pendingClientPair, setPendingClientPair] = useState<{
    hostUrl: string;
    result: ConnectPairRequestResult;
  } | null>(null);
  const [pinDraft, setPinDraft] = useState("");
  const [submittingPin, setSubmittingPin] = useState(false);

  // Client active host actions
  const [syncingNow, setSyncingNow] = useState(false);
  const [switchingHostId, setSwitchingHostId] = useState<string | null>(null);
  const [removingHostId, setRemovingHostId] = useState<string | null>(null);

  // General state
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const saveSeqRef = useRef(0);

  const applyStatus = useCallback(
    (next: ConnectStatus, syncDrafts: boolean) => {
      setStatus(next);
      setConfig(next.config);
      configRef.current = next.config;
      onStatusChange?.(next);
      if (syncDrafts) {
        setDeviceNameDraft(next.config.deviceName);
        setHostPortDraft(String(next.config.hostPort || 19640));
        setHeartbeatDraft(String(next.config.heartbeatSeconds ?? 120));
      }
    },
    [onStatusChange],
  );

  useEffect(() => {
    let active = true;
    setLoading(true);
    void services
      .getConnectStatus()
      .then((st) => {
        if (active) applyStatus(st, true);
      })
      .catch((err) => {
        if (active) {
          setError(err instanceof Error ? err.message : String(err));
        }
      })
      .finally(() => {
        if (active) setLoading(false);
      });

    const unsubStatus = services.subscribeConnectStatus?.((st) => {
      if (active) applyStatus(st, false);
    });
    const unsubPair = services.subscribeConnectPairingRequests?.(
      (req: PendingPairingRequest) => {
        if (!active) return;
        setStatus((prev) => {
          if (!prev) return prev;
          const exists = prev.pendingPairingRequests.some(
            (r) => r.requestId === req.requestId,
          );
          const nextReqs = exists
            ? prev.pendingPairingRequests.map((r) =>
                r.requestId === req.requestId ? req : r,
              )
            : [req, ...prev.pendingPairingRequests];
          return { ...prev, pendingPairingRequests: nextReqs };
        });
      },
    );

    return () => {
      active = false;
      unsubStatus?.();
      unsubPair?.();
    };
  }, [services, applyStatus]);

  // 1-second live countdown ticker while QR ticket is visible
  useEffect(() => {
    if (!ticket) return;
    setNowTickMs(Date.now());
    const timer = window.setInterval(() => {
      setNowTickMs(Date.now());
    }, 1000);
    return () => window.clearInterval(timer);
  }, [ticket]);

  const persistConfig = useCallback(
    async (patch: ConnectConfigUpdate, silent = false) => {
      const seq = ++saveSeqRef.current;
      setSaving(true);
      setError(null);
      if (!silent) setNotice(null);
      try {
        const next = await services.updateConnectConfig(patch);
        if (seq === saveSeqRef.current) {
          applyStatus(next, false);
        }
        return next;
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
    [services, applyStatus],
  );

  const handlePairWithUri = useCallback(
    async (uri: string) => {
      const trimmed = uri.trim();
      if (!trimmed) return;
      setPairingUriBusy(true);
      setError(null);
      setNotice(null);
      try {
        const host = await services.pairConnectWithUri({ pairingUri: trimmed });
        const next = await services.getConnectStatus();
        applyStatus(next, true);
        setPasteUriDraft("");
        setPendingClientPair(null);
        setNotice(`Paired with ${host.deviceName}.`);
        onDataChanged?.();
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setPairingUriBusy(false);
      }
    },
    [services, applyStatus, onDataChanged],
  );

  // Auto-handle deep-link pairing URI passed into Settings
  useEffect(() => {
    if (!initialPairingUri || loading) return;
    const uri = initialPairingUri;
    onInitialPairingUriHandled?.();
    void handlePairWithUri(uri);
  }, [initialPairingUri, loading, handlePairWithUri, onInitialPairingUriHandled]);

  const handleDiscoverLan = useCallback(async () => {
    setDiscoveringLan(true);
    setError(null);
    try {
      const hosts = await services.discoverConnectLanHosts();
      setLanHosts(hosts);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setDiscoveringLan(false);
    }
  }, [services]);

  // Discover LAN hosts automatically when entering Client mode with no active host
  useEffect(() => {
    if (config?.role === "client" && !status?.activeHost && lanHosts.length === 0) {
      void handleDiscoverLan();
    }
  }, [config?.role, status?.activeHost, lanHosts.length, handleDiscoverLan]);

  // Poll pending client pairing request until approved / pin_required / denied / expired
  useEffect(() => {
    if (
      !pendingClientPair ||
      pendingClientPair.result.status !== "pending"
    ) {
      return;
    }
    let active = true;
    const { hostUrl, result } = pendingClientPair;
    const timer = window.setInterval(() => {
      void services
        .pollConnectPairing(hostUrl, result.requestId)
        .then(async (polled) => {
          if (!active) return;
          if (polled.status === "completed") {
            setPendingClientPair(null);
            const next = await services.getConnectStatus();
            if (active) {
              applyStatus(next, true);
              setNotice(`Paired with ${polled.hostName}.`);
              onDataChanged?.();
            }
          } else if (
            polled.status === "denied" ||
            polled.status === "expired"
          ) {
            setPendingClientPair(null);
            setError(
              polled.status === "denied"
                ? `Pairing request was denied by ${polled.hostName}.`
                : `Pairing request to ${polled.hostName} expired.`,
            );
          } else {
            setPendingClientPair({ hostUrl, result: polled });
          }
        })
        .catch(() => {
          // Transient polling error; keep retrying until cancelled or expired
        });
    }, 1500);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [pendingClientPair, services, applyStatus, onDataChanged]);

  const handleSelectRole = (role: ConnectRole) => {
    if (configRef.current?.role === role) return;
    setTicket(null);
    setConfirmRegenCert(false);
    setPendingClientPair(null);
    void persistConfig({ role });
  };

  const commitDeviceName = () => {
    const trimmed = deviceNameDraft.trim();
    if (!trimmed) {
      setDeviceNameDraft(configRef.current?.deviceName ?? "Kyaru");
      return;
    }
    if (configRef.current && configRef.current.deviceName !== trimmed) {
      void persistConfig({ deviceName: trimmed });
    }
  };

  const commitHostPort = () => {
    const parsed = Number.parseInt(hostPortDraft, 10);
    const clamped = Number.isFinite(parsed)
      ? Math.max(1024, Math.min(65535, parsed))
      : 19640;
    setHostPortDraft(String(clamped));
    if (configRef.current && configRef.current.hostPort !== clamped) {
      void persistConfig({ hostPort: clamped });
    }
  };

  const handleAddPublicUrl = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = newPublicUrlDraft.trim();
    if (!trimmed || !configRef.current) return;
    if (!/^https:\/\//i.test(trimmed)) {
      setError("Public / Reverse-Proxy URLs must start with https://");
      return;
    }
    const existing = configRef.current.publicUrls;
    if (existing.includes(trimmed)) {
      setNewPublicUrlDraft("");
      return;
    }
    setNewPublicUrlDraft("");
    void persistConfig({ publicUrls: [...existing, trimmed] });
  };

  const handleRemovePublicUrl = (url: string) => {
    if (!configRef.current) return;
    const next = configRef.current.publicUrls.filter((u) => u !== url);
    void persistConfig({ publicUrls: next });
  };

  const handleCreateTicket = async () => {
    setCreatingTicket(true);
    setError(null);
    setNotice(null);
    setCopiedUri(false);
    try {
      const created = await services.createConnectPairingTicket();
      setTicket(created);
      setNowTickMs(Date.now());
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setCreatingTicket(false);
    }
  };

  const handleCopyPairingLink = () => {
    if (!ticket) return;
    if (navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(ticket.pairingUri).then(() => {
        setCopiedUri(true);
        window.setTimeout(() => setCopiedUri(false), 1800);
      });
    }
  };

  const handleRespondPairing = async (requestId: string, approve: boolean) => {
    setRespondingReqId(requestId);
    setError(null);
    setNotice(null);
    try {
      const updated = await services.respondConnectPairingRequest({
        requestId,
        approve,
      });
      const next = await services.getConnectStatus();
      applyStatus(next, false);
      if (approve && updated.pinCode) {
        setNotice(
          `Approved ${updated.clientDeviceName} — share PIN ${updated.pinCode} to finish pairing.`,
        );
      } else if (approve) {
        setNotice(`Paired ${updated.clientDeviceName}.`);
      } else {
        setNotice(`Denied pairing request from ${updated.clientDeviceName}.`);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRespondingReqId(null);
    }
  };

  const handleRevokeClient = async (deviceId: string, deviceName: string) => {
    setRevokingDeviceId(deviceId);
    setError(null);
    setNotice(null);
    try {
      const next = await services.revokeConnectClient(deviceId);
      applyStatus(next, false);
      setNotice(`Revoked access for ${deviceName}.`);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRevokingDeviceId(null);
    }
  };

  const handleRegenerateCert = async () => {
    setRegeneratingCert(true);
    setError(null);
    setNotice(null);
    try {
      const next = await services.regenerateConnectHostCert();
      applyStatus(next, false);
      setTicket(null);
      setConfirmRegenCert(false);
      setNotice(
        "TLS certificate regenerated. Existing clients must re-pair with the new fingerprint.",
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRegeneratingCert(false);
    }
  };

  const handleRequestPairing = async (hostUrl: string) => {
    const trimmed = hostUrl.trim();
    if (!trimmed) return;
    setRequestingPair(true);
    setError(null);
    setNotice(null);
    setPinDraft("");
    try {
      const result = await services.requestConnectPairing({ hostUrl: trimmed });
      if (result.status === "completed") {
        const next = await services.getConnectStatus();
        applyStatus(next, true);
        setPendingClientPair(null);
        setManualHostUrl("");
        setNotice(`Paired with ${result.hostName}.`);
        onDataChanged?.();
      } else {
        setPendingClientPair({ hostUrl: trimmed, result });
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRequestingPair(false);
    }
  };

  const handleSubmitPin = async (e: FormEvent) => {
    e.preventDefault();
    if (!pendingClientPair) return;
    const pin = pinDraft.trim();
    if (!/^\d{6}$/.test(pin)) {
      setError("Enter the 6-digit PIN displayed on the Host.");
      return;
    }
    setSubmittingPin(true);
    setError(null);
    setNotice(null);
    try {
      const host = await services.completeConnectPinPairing({
        hostUrl: pendingClientPair.hostUrl,
        requestId: pendingClientPair.result.requestId,
        pin,
      });
      const next = await services.getConnectStatus();
      applyStatus(next, true);
      setPendingClientPair(null);
      setPinDraft("");
      setManualHostUrl("");
      setNotice(`Paired with ${host.deviceName}.`);
      onDataChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmittingPin(false);
    }
  };

  const handleSyncNow = async () => {
    setSyncingNow(true);
    setError(null);
    setNotice(null);
    try {
      const res = await services.runConnectSyncNow("manual");
      const next = await services.getConnectStatus();
      applyStatus(next, false);
      setNotice(formatSyncSummary(res));
      onDataChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSyncingNow(false);
    }
  };

  const handleSwitchHost = async (hostId: string | null) => {
    setSwitchingHostId(hostId ?? "__none__");
    setError(null);
    setNotice(null);
    try {
      const next = await services.switchConnectHost(hostId);
      applyStatus(next, false);
      setNotice(
        next.activeHost
          ? `Switched active Host to ${next.activeHost.deviceName}.`
          : "Disconnected from active Host.",
      );
      onDataChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSwitchingHostId(null);
    }
  };

  const handleRemoveHost = async (hostId: string, deviceName: string) => {
    setRemovingHostId(hostId);
    setError(null);
    setNotice(null);
    try {
      const next = await services.removeConnectHost(hostId);
      applyStatus(next, false);
      setNotice(`Removed Host ${deviceName}.`);
      onDataChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRemovingHostId(null);
    }
  };

  const commitHeartbeat = () => {
    const parsed = Number.parseInt(heartbeatDraft, 10);
    const clamped = Number.isFinite(parsed)
      ? Math.max(0, Math.min(3600, parsed))
      : 120;
    setHeartbeatDraft(String(clamped));
    if (configRef.current && configRef.current.heartbeatSeconds !== clamped) {
      void persistConfig({ heartbeatSeconds: clamped });
    }
  };

  if (loading || !status || !config) {
    return (
      <div className="flex items-center gap-2 py-8 text-xs text-[var(--m3-on-surface-variant)]">
        <Loader2 className="h-4 w-4 animate-spin" />
        <span>Loading Kyaru Connect settings…</span>
      </div>
    );
  }

  const ticketRemainingMs = ticket ? ticket.expiresAtMs - nowTickMs : 0;
  const ticketExpired = Boolean(ticket && ticketRemainingMs <= 0);

  const headerStatus = (() => {
    if (config.role === "off") {
      return { label: "Off", tone: "text-[var(--m3-on-surface-variant)]" };
    }
    if (config.role === "host") {
      return status.hostRunning
        ? {
            label: `Listening · :${config.hostPort}`,
            tone: "text-[var(--success)]",
          }
        : { label: "Host stopped", tone: "text-[var(--danger)]" };
    }
    if (!status.activeHost) {
      return {
        label: "Not paired",
        tone: "text-[var(--m3-on-surface-variant)]",
      };
    }
    if (status.syncInProgress) {
      return { label: "Syncing…", tone: "text-[var(--m3-primary)]" };
    }
    return status.hostReachable
      ? {
          label: `${routeTierLabel(status.activeRouteTier)} · ${status.activeHost.deviceName}`,
          tone: "text-[var(--success)]",
        }
      : {
          label: `Offline · ${status.activeHost.deviceName}`,
          tone: "text-[var(--m3-on-surface-variant)]",
        };
  })();

  return (
    <div className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] divide-y divide-[var(--border-subtle)] text-xs text-[var(--m3-on-surface)]">
      {/* Section 1: Role & Status */}
      <section className="space-y-4 p-5">
        <div className="flex flex-wrap items-baseline justify-between gap-2">
          <div>
            <h3 className="text-sm font-semibold text-[var(--m3-on-surface)]">
              Kyaru Connect
            </h3>
            <p className="mt-0.5 text-xs text-[var(--m3-on-surface-variant)]">
              Direct TLS-pinned sync, video &amp; book streaming, and shared
              Hachidori dictionary lookups between your devices.
            </p>
          </div>
          <div className="flex items-center gap-2 text-xs tabular-nums">
            {saving && (
              <span className="text-[var(--m3-on-surface-variant)]">
                Saving…
              </span>
            )}
            <span className={`font-medium ${headerStatus.tone}`}>
              {headerStatus.label}
            </span>
          </div>
        </div>

        {/* Segmented Role Selector */}
        <div
          role="group"
          aria-label="Kyaru Connect mode"
          className="inline-grid w-full max-w-lg grid-cols-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] p-0.5"
        >
          {ROLE_OPTIONS.map((opt) => {
            const active = config.role === opt.id;
            return (
              <button
                key={opt.id}
                type="button"
                aria-pressed={active}
                onClick={() => handleSelectRole(opt.id)}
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

        {config.role === "off" && (
          <p className="text-xs text-[var(--m3-on-surface-variant)]">
            Choose <strong className="text-[var(--m3-on-surface)]">Host This Device</strong> on
            your main PC to serve your library, Watch videos, and Hachidori
            dictionaries, or{" "}
            <strong className="text-[var(--m3-on-surface)]">Connect to Host</strong> on a phone
            or laptop. Works alongside Cloud Sync.
          </p>
        )}

        {(error || status.lastError) && (
          <div
            role="alert"
            className="flex items-start gap-2 text-xs text-[var(--danger)]"
          >
            <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>{error || status.lastError}</span>
          </div>
        )}

        {notice && (
          <div
            role="status"
            className="flex items-center justify-between gap-2 text-xs text-[var(--success)]"
          >
            <span>{notice}</span>
            <button
              type="button"
              onClick={() => setNotice(null)}
              className="text-[11px] underline opacity-80 hover:opacity-100 cursor-pointer"
            >
              Dismiss
            </button>
          </div>
        )}
      </section>

      {/* =========================== HOST MODE =========================== */}
      {config.role === "host" && (
        <>
          {/* Host Identity & Network */}
          <section className="space-y-4 p-5">
            <div>
              <h4 className="text-xs font-semibold text-[var(--m3-on-surface)]">
                Host Identity &amp; Network
              </h4>
              <p className="mt-0.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                Runs on its own isolated HTTPS port without touching the local
                GameSentenceMiner API.
              </p>
            </div>

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <label className="space-y-1">
                <span className="block text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                  Device Name
                </span>
                <input
                  type="text"
                  value={deviceNameDraft}
                  onChange={(e) => setDeviceNameDraft(e.target.value)}
                  onBlur={commitDeviceName}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      commitDeviceName();
                    }
                  }}
                  className="h-9 w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
                />
              </label>

              <label className="space-y-1">
                <span className="block text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                  Listening Port
                </span>
                <input
                  type="number"
                  min={1024}
                  max={65535}
                  value={hostPortDraft}
                  onChange={(e) => setHostPortDraft(e.target.value)}
                  onBlur={commitHostPort}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      commitHostPort();
                    }
                  }}
                  className="h-9 w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 font-mono text-xs tabular-nums text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
                />
              </label>
            </div>

            {/* TLS Fingerprint + ffmpeg status */}
            <div className="grid grid-cols-1 gap-2 border-t border-[var(--border-subtle)] pt-3 text-[11px] sm:grid-cols-2">
              <div className="space-y-0.5">
                <span className="text-[var(--m3-on-surface-variant)]">
                  TLS SHA-256 Fingerprint
                </span>
                <div
                  className="font-mono text-xs tabular-nums text-[var(--m3-on-surface)]"
                  title={status.hostCertFingerprint}
                >
                  {formatFingerprint(status.hostCertFingerprint)}
                </div>
              </div>
              <div className="space-y-0.5">
                <span className="text-[var(--m3-on-surface-variant)]">
                  Video Transcoding
                </span>
                <div className="text-xs text-[var(--m3-on-surface)]">
                  {status.ffmpegAvailable
                    ? "ffmpeg ready · Live MKV remux & 720p/480p transcode"
                    : "ffmpeg unavailable · Direct streaming only"}
                </div>
              </div>
            </div>

            {/* Detected LAN / Overlay Addresses */}
            <div className="space-y-1.5 border-t border-[var(--border-subtle)] pt-3">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <div className="text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                  Detected Addresses
                </div>
                <span className="font-mono text-[10px] tabular-nums text-[var(--m3-on-surface-variant)]">
                  Allow TCP {config.hostPort} in firewall (e.g. ufw allow {config.hostPort}/tcp)
                </span>
              </div>
              {status.hostAddresses.length === 0 ? (
                <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
                  No active network interfaces detected.
                </p>
              ) : (
                <ul className="divide-y divide-[var(--border-subtle)]">
                  {status.hostAddresses.map((addr) => (
                    <li
                      key={`${addr.tier}-${addr.url}`}
                      className="flex items-center justify-between gap-2 py-1.5 text-xs"
                    >
                      <span className="text-[var(--m3-on-surface-variant)]">
                        {addr.label || routeTierLabel(addr.tier)}
                      </span>
                      <span className="font-mono text-[11px] tabular-nums text-[var(--m3-on-surface)]">
                        {addr.url}
                      </span>
                    </li>
                  ))}
                </ul>
              )}
            </div>

            {/* Optional Public / Reverse-Proxy URLs */}
            <div className="space-y-2 border-t border-[var(--border-subtle)] pt-3">
              <div className="text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                Public / Reverse-Proxy URLs (Optional)
              </div>
              {config.publicUrls.length > 0 && (
                <ul className="divide-y divide-[var(--border-subtle)]">
                  {config.publicUrls.map((url) => (
                    <li
                      key={url}
                      className="flex items-center justify-between gap-2 py-1.5"
                    >
                      <span className="truncate font-mono text-[11px] tabular-nums text-[var(--m3-on-surface)]">
                        {url}
                      </span>
                      <button
                        type="button"
                        onClick={() => handleRemovePublicUrl(url)}
                        aria-label={`Remove ${url}`}
                        className="text-[11px] text-[var(--m3-on-surface-variant)] hover:text-[var(--danger)] cursor-pointer"
                      >
                        Remove
                      </button>
                    </li>
                  ))}
                </ul>
              )}
              <form
                onSubmit={handleAddPublicUrl}
                className="flex items-center gap-2"
              >
                <input
                  type="url"
                  value={newPublicUrlDraft}
                  onChange={(e) => setNewPublicUrlDraft(e.target.value)}
                  placeholder="https://kyaru.example.com"
                  className="h-8 min-w-0 flex-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 font-mono text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
                />
                <button
                  type="submit"
                  disabled={!newPublicUrlDraft.trim()}
                  className="inline-flex h-8 shrink-0 items-center gap-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                >
                  <Plus className="h-3.5 w-3.5" />
                  Add URL
                </button>
              </form>
            </div>
          </section>

          {/* Pair New Device (QR Ticket + Copy Link) */}
          <section className="space-y-4 p-5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <h4 className="text-xs font-semibold text-[var(--m3-on-surface)]">
                  Pair New Device
                </h4>
                <p className="mt-0.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                  Generate a single-use 5-minute QR code or pairing link that
                  pins your TLS fingerprint automatically.
                </p>
              </div>
              <button
                type="button"
                disabled={creatingTicket}
                onClick={() => void handleCreateTicket()}
                className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-xl bg-[var(--m3-primary)] px-3.5 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
              >
                {creatingTicket ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <QrCode className="h-3.5 w-3.5" />
                )}
                <span>{ticket ? "Refresh QR Code" : "Show Pairing QR Code"}</span>
              </button>
            </div>

            {ticket && (
              <div className="flex flex-col items-start gap-4 pt-1 sm:flex-row sm:items-center">
                <QrCodeSvg
                  value={ticket.pairingUri}
                  size={188}
                  label={`Pairing QR code for ${ticket.deviceName}`}
                />
                <div className="min-w-0 flex-1 space-y-2.5">
                  <div className="text-xs font-medium tabular-nums">
                    {ticketExpired ? (
                      <span className="text-[var(--danger)]">
                        Ticket expired — generate a new QR code
                      </span>
                    ) : (
                      <span className="text-[var(--m3-on-surface)]">
                        Expires in {formatCountdown(ticketRemainingMs)}
                      </span>
                    )}
                  </div>
                  <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
                    On your phone or laptop, open{" "}
                    <strong className="text-[var(--m3-on-surface)]">
                      Settings → Kyaru Connect → Connect to Host
                    </strong>{" "}
                    and tap <strong className="text-[var(--m3-on-surface)]">Scan QR Code</strong>.
                  </p>
                  <div className="flex flex-wrap items-center gap-2">
                    <button
                      type="button"
                      onClick={handleCopyPairingLink}
                      className="inline-flex h-8 items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                    >
                      {copiedUri ? (
                        <Check className="h-3.5 w-3.5 text-[var(--success)]" />
                      ) : (
                        <Copy className="h-3.5 w-3.5" />
                      )}
                      <span>{copiedUri ? "Copied Link" : "Copy Pairing Link"}</span>
                    </button>
                  </div>
                </div>
              </div>
            )}
          </section>

          {/* Incoming Pairing Requests */}
          {status.pendingPairingRequests.length > 0 && (
            <section className="space-y-3 p-5">
              <h4 className="text-xs font-semibold text-[var(--m3-on-surface)]">
                Incoming Pairing Requests
              </h4>
              <ul className="divide-y divide-[var(--border-subtle)]">
                {status.pendingPairingRequests.map((req) => {
                  const busy = respondingReqId === req.requestId;
                  return (
                    <li
                      key={req.requestId}
                      className="flex flex-wrap items-center justify-between gap-3 py-2.5 first:pt-0 last:pb-0"
                    >
                      <div className="min-w-0 space-y-0.5">
                        <div className="font-medium text-[var(--m3-on-surface)]">
                          {req.clientDeviceName}{" "}
                          <span className="font-normal text-[var(--m3-on-surface-variant)]">
                            · {req.clientPlatform}
                          </span>
                        </div>
                        <div className="text-[11px] tabular-nums text-[var(--m3-on-surface-variant)]">
                          {req.isLan ? "LAN" : "Remote"} · {req.remoteIp}
                        </div>
                        {req.status === "pin_required" && req.pinCode && (
                          <div className="pt-1 text-xs text-[var(--m3-on-surface)]">
                            Enter PIN on client:{" "}
                            <span className="font-mono text-sm font-bold tracking-[0.2em] tabular-nums text-[var(--m3-primary)]">
                              {req.pinCode}
                            </span>
                          </div>
                        )}
                      </div>

                      {req.status === "pending" && (
                        <div className="flex items-center gap-2">
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() =>
                              void handleRespondPairing(req.requestId, false)
                            }
                            className="h-8 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                          >
                            Deny
                          </button>
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() =>
                              void handleRespondPairing(req.requestId, true)
                            }
                            className="h-8 rounded-xl bg-[var(--m3-primary)] px-3.5 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
                          >
                            {busy ? "Working…" : "Allow"}
                          </button>
                        </div>
                      )}
                    </li>
                  );
                })}
              </ul>
            </section>
          )}

          {/* Paired Devices */}
          <section className="space-y-3 p-5">
            <div className="flex items-center justify-between gap-2">
              <h4 className="text-xs font-semibold text-[var(--m3-on-surface)]">
                Paired Devices
              </h4>
              <span className="text-[11px] tabular-nums text-[var(--m3-on-surface-variant)]">
                {status.pairedClients.length} device
                {status.pairedClients.length === 1 ? "" : "s"}
              </span>
            </div>

            {status.pairedClients.length === 0 ? (
              <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
                No paired client devices yet.
              </p>
            ) : (
              <ul className="divide-y divide-[var(--border-subtle)]">
                {status.pairedClients.map((client) => {
                  const busy = revokingDeviceId === client.deviceId;
                  return (
                    <li
                      key={client.deviceId}
                      className="flex flex-wrap items-center justify-between gap-3 py-2.5 first:pt-0 last:pb-0"
                    >
                      <div className="min-w-0 space-y-0.5">
                        <div className="font-medium text-[var(--m3-on-surface)]">
                          {client.deviceName}{" "}
                          <span className="font-normal text-[var(--m3-on-surface-variant)]">
                            · {client.platform}
                          </span>
                        </div>
                        <div className="text-[11px] tabular-nums text-[var(--m3-on-surface-variant)]">
                          Last seen {formatTimestamp(client.lastSeenAtMs)}
                          {client.lastIp ? ` · ${client.lastIp}` : ""}
                        </div>
                      </div>
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() =>
                          void handleRevokeClient(
                            client.deviceId,
                            client.deviceName,
                          )
                        }
                        className="inline-flex h-8 items-center gap-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs font-medium text-[var(--danger)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                      >
                        {busy ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <Trash2 className="h-3.5 w-3.5" />
                        )}
                        <span>Revoke</span>
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}
          </section>

          {/* Advanced (collapsed by default) */}
          <details className="group p-5">
            <summary className="flex cursor-pointer list-none items-center gap-1.5 text-xs font-semibold text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]">
              <ChevronRight className="h-3.5 w-3.5 transition-transform group-open:rotate-90" />
              <span>Advanced</span>
            </summary>
            <div className="mt-3 space-y-2.5 pt-1">
              <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
                Regenerating this Host&apos;s self-signed TLS certificate
                changes its SHA-256 fingerprint. All paired clients will reject
                connections until re-paired.
              </p>
              {!confirmRegenCert ? (
                <button
                  type="button"
                  onClick={() => setConfirmRegenCert(true)}
                  className="inline-flex h-8 items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs font-medium text-[var(--danger)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  <ShieldAlert className="h-3.5 w-3.5" />
                  <span>Regenerate TLS Certificate</span>
                </button>
              ) : (
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-[11px] font-medium text-[var(--danger)]">
                    Confirm certificate regeneration?
                  </span>
                  <button
                    type="button"
                    disabled={regeneratingCert}
                    onClick={() => void handleRegenerateCert()}
                    className="h-8 rounded-xl bg-[var(--danger)] px-3 text-xs font-semibold text-white hover:opacity-90 disabled:opacity-50 cursor-pointer"
                  >
                    {regeneratingCert ? "Regenerating…" : "Yes, Regenerate"}
                  </button>
                  <button
                    type="button"
                    disabled={regeneratingCert}
                    onClick={() => setConfirmRegenCert(false)}
                    className="h-8 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs font-medium text-[var(--m3-on-surface)] cursor-pointer"
                  >
                    Cancel
                  </button>
                </div>
              )}
            </div>
          </details>
        </>
      )}

      {/* ========================== CLIENT MODE ========================== */}
      {config.role === "client" && (
        <>
          {/* Active Host & Saved Hosts */}
          {status.activeHost && (
            <section className="space-y-3 p-5">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="min-w-0 space-y-1">
                  <h4 className="text-xs font-semibold text-[var(--m3-on-surface)]">
                    Active Host · {status.activeHost.deviceName}
                  </h4>
                  <div className="text-[11px] tabular-nums text-[var(--m3-on-surface-variant)]">
                    {status.activeRouteUrl
                      ? `${routeTierLabel(status.activeRouteTier)} · ${stripProtocol(status.activeRouteUrl)}`
                      : "Resolving route…"}
                    {" · "}Last synced{" "}
                    {formatTimestamp(
                      status.lastSyncAtMs ?? status.activeHost.lastSyncedAtMs,
                    )}
                  </div>
                  <div className="text-[11px] tabular-nums text-[var(--m3-on-surface-variant)]">
                    Fingerprint:{" "}
                    <span
                      className="font-mono"
                      title={status.activeHost.certFingerprint}
                    >
                      {formatFingerprint(status.activeHost.certFingerprint)}
                    </span>
                    {status.activeHost.ffmpegAvailable
                      ? " · Transcoding available"
                      : " · Direct stream only"}
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    disabled={syncingNow}
                    onClick={() => void handleSyncNow()}
                    className="inline-flex h-8 items-center gap-1.5 rounded-xl bg-[var(--m3-primary)] px-3.5 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
                  >
                    {syncingNow ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <RefreshCw className="h-3.5 w-3.5" />
                    )}
                    <span>Sync Now</span>
                  </button>
                  <button
                    type="button"
                    disabled={removingHostId === status.activeHost.hostId}
                    onClick={() =>
                      void handleRemoveHost(
                        status.activeHost!.hostId,
                        status.activeHost!.deviceName,
                      )
                    }
                    className="inline-flex h-8 items-center gap-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs font-medium text-[var(--danger)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                    <span>Remove</span>
                  </button>
                </div>
              </div>

              {status.savedHosts.length > 1 && (
                <div className="space-y-1.5 border-t border-[var(--border-subtle)] pt-3">
                  <div className="text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                    Saved Hosts
                  </div>
                  <ul className="divide-y divide-[var(--border-subtle)]">
                    {status.savedHosts.map((host) => {
                      const isActive = host.hostId === status.activeHost?.hostId;
                      return (
                        <li
                          key={host.hostId}
                          className="flex flex-wrap items-center justify-between gap-2 py-1.5"
                        >
                          <div className="min-w-0">
                            <span className="font-medium text-[var(--m3-on-surface)]">
                              {host.deviceName}
                            </span>
                            <span className="ml-2 font-mono text-[11px] tabular-nums text-[var(--m3-on-surface-variant)]">
                              {stripProtocol(
                                host.activeRouteUrl ??
                                  host.addresses[0]?.url ??
                                  "",
                              )}
                            </span>
                          </div>
                          <div className="flex items-center gap-2">
                            {isActive ? (
                              <span className="text-[11px] font-medium text-[var(--success)]">
                                Active
                              </span>
                            ) : (
                              <button
                                type="button"
                                disabled={switchingHostId === host.hostId}
                                onClick={() => void handleSwitchHost(host.hostId)}
                                className="h-7 rounded-lg border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 text-[11px] font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                              >
                                Switch Host
                              </button>
                            )}
                            <button
                              type="button"
                              disabled={removingHostId === host.hostId}
                              onClick={() =>
                                void handleRemoveHost(host.hostId, host.deviceName)
                              }
                              className="text-[11px] text-[var(--m3-on-surface-variant)] hover:text-[var(--danger)] cursor-pointer"
                            >
                              Remove
                            </button>
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                </div>
              )}
            </section>
          )}

          {/* Pair a Host */}
          <section className="space-y-4 p-5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <h4 className="text-xs font-semibold text-[var(--m3-on-surface)]">
                  {status.activeHost ? "Pair Another Host" : "Pair a Host"}
                </h4>
                <p className="mt-0.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                  Scan a QR code, paste a pairing link, pick a discovered LAN
                  Host, or enter a Tailscale / Public URL.
                </p>
              </div>
              <button
                type="button"
                onClick={() => setShowScanner(true)}
                className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-xl bg-[var(--m3-primary)] px-3.5 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 cursor-pointer"
              >
                <Camera className="h-3.5 w-3.5" />
                <span>Scan QR Code</span>
              </button>
            </div>

            {/* Paste Pairing Link */}
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void handlePairWithUri(pasteUriDraft);
              }}
              className="space-y-1.5"
            >
              <label
                htmlFor="connect-paste-uri"
                className="block text-[11px] font-medium text-[var(--m3-on-surface-variant)]"
              >
                Paste Pairing Link
              </label>
              <div className="flex items-center gap-2">
                <input
                  id="connect-paste-uri"
                  type="text"
                  value={pasteUriDraft}
                  onChange={(e) => setPasteUriDraft(e.target.value)}
                  placeholder="kyaru://pair?v=1&..."
                  className="h-8 min-w-0 flex-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 font-mono text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
                />
                <button
                  type="submit"
                  disabled={pairingUriBusy || !pasteUriDraft.trim()}
                  className="inline-flex h-8 shrink-0 items-center gap-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                >
                  {pairingUriBusy ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Link2 className="h-3.5 w-3.5" />
                  )}
                  <span>Pair Link</span>
                </button>
              </div>
            </form>

            {/* Discovered on LAN (mDNS) */}
            <div className="space-y-2 border-t border-[var(--border-subtle)] pt-3">
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                  <Wifi className="h-3.5 w-3.5" />
                  <span>Discovered on LAN</span>
                </span>
                <button
                  type="button"
                  disabled={discoveringLan}
                  onClick={() => void handleDiscoverLan()}
                  className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--m3-primary)] hover:underline disabled:opacity-50 cursor-pointer"
                >
                  <RefreshCw
                    className={`h-3 w-3 ${discoveringLan ? "animate-spin" : ""}`}
                  />
                  <span>{discoveringLan ? "Scanning…" : "Refresh"}</span>
                </button>
              </div>

              {lanHosts.length === 0 ? (
                <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
                  {discoveringLan
                    ? "Scanning local network for Kyaru Hosts…"
                    : "No Kyaru Hosts found on this LAN."}
                </p>
              ) : (
                <ul className="divide-y divide-[var(--border-subtle)]">
                  {lanHosts.map((host) => (
                    <li
                      key={`${host.hostId}-${host.url}`}
                      className="flex flex-wrap items-center justify-between gap-2 py-2 first:pt-0 last:pb-0"
                    >
                      <div className="min-w-0">
                        <div className="font-medium text-[var(--m3-on-surface)]">
                          {host.deviceName}
                        </div>
                        <div className="font-mono text-[11px] tabular-nums text-[var(--m3-on-surface-variant)]">
                          {stripProtocol(host.url)} · {host.shortFingerprint}
                        </div>
                      </div>
                      <button
                        type="button"
                        disabled={requestingPair}
                        onClick={() => void handleRequestPairing(host.url)}
                        className="h-8 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                      >
                        Pair
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </div>

            {/* Manual Host URL */}
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void handleRequestPairing(manualHostUrl);
              }}
              className="space-y-1.5 border-t border-[var(--border-subtle)] pt-3"
            >
              <label
                htmlFor="connect-manual-url"
                className="block text-[11px] font-medium text-[var(--m3-on-surface-variant)]"
              >
                Manual Host URL (LAN, Tailscale, or Reverse Proxy)
              </label>
              <div className="flex items-center gap-2">
                <input
                  id="connect-manual-url"
                  type="url"
                  value={manualHostUrl}
                  onChange={(e) => setManualHostUrl(e.target.value)}
                  placeholder="https://100.64.0.10:19640"
                  className="h-8 min-w-0 flex-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 font-mono text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
                />
                <button
                  type="submit"
                  disabled={requestingPair || !manualHostUrl.trim()}
                  className="h-8 shrink-0 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                >
                  {requestingPair ? "Connecting…" : "Connect"}
                </button>
              </div>
            </form>

            {/* Active Client Pairing State (Cert Changed Warning + Pending Approval / 6-digit PIN) */}
            {pendingClientPair && (
              <div className="space-y-3 border-t border-[var(--border-subtle)] pt-3">
                {pendingClientPair.result.certChanged && (
                  <div
                    role="alert"
                    className="flex items-start gap-2 text-xs text-[var(--danger)]"
                  >
                    <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0" />
                    <div>
                      <div className="font-semibold">
                        Certificate Changed — Verify Host Fingerprint
                      </div>
                      <p className="mt-0.5 text-[11px] tabular-nums">
                        {pendingClientPair.result.hostName} presented a new TLS
                        certificate (
                        <span className="font-mono">
                          {formatFingerprint(
                            pendingClientPair.result.certFingerprint,
                          )}
                        </span>
                        ). Only continue if you regenerated the certificate on
                        the Host.
                      </p>
                    </div>
                  </div>
                )}

                {pendingClientPair.result.status === "pending" &&
                  !pendingClientPair.result.requiresPin && (
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex items-center gap-2 text-xs text-[var(--m3-on-surface)]">
                        <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--m3-primary)]" />
                        <span>
                          Waiting for approval on{" "}
                          <strong>{pendingClientPair.result.hostName}</strong>…
                        </span>
                      </div>
                      <button
                        type="button"
                        onClick={() => setPendingClientPair(null)}
                        className="text-[11px] text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)] cursor-pointer"
                      >
                        Cancel
                      </button>
                    </div>
                  )}

                {(pendingClientPair.result.status === "pin_required" ||
                  pendingClientPair.result.requiresPin) && (
                  <form onSubmit={handleSubmitPin} className="space-y-2">
                    <label
                      htmlFor="connect-pin-input"
                      className="flex items-center gap-1.5 text-xs font-medium text-[var(--m3-on-surface)]"
                    >
                      <KeyRound className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                      <span>
                        Enter the 6-digit PIN shown on{" "}
                        {pendingClientPair.result.hostName}
                      </span>
                    </label>
                    <div className="flex items-center gap-2">
                      <input
                        id="connect-pin-input"
                        type="text"
                        inputMode="numeric"
                        maxLength={6}
                        value={pinDraft}
                        onChange={(e) =>
                          setPinDraft(e.target.value.replace(/\D/g, "").slice(0, 6))
                        }
                        placeholder="000000"
                        className="h-9 w-36 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-center font-mono text-sm tracking-[0.25em] tabular-nums text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
                      />
                      <button
                        type="submit"
                        disabled={submittingPin || pinDraft.length !== 6}
                        className="h-9 rounded-xl bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
                      >
                        {submittingPin ? "Verifying…" : "Verify PIN"}
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          setPendingClientPair(null);
                          setPinDraft("");
                        }}
                        className="h-9 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs font-medium text-[var(--m3-on-surface)] cursor-pointer"
                      >
                        Cancel
                      </button>
                    </div>
                  </form>
                )}
              </div>
            )}
          </section>

          {/* Media, Dictionary & Sync Settings */}
          <section className="space-y-4 p-5">
            <h4 className="text-xs font-semibold text-[var(--m3-on-surface)]">
              Media, Dictionary &amp; Sync Settings
            </h4>

            {/* Books & Manga Policy */}
            <fieldset className="space-y-2">
              <legend className="text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                Books &amp; Manga Files
              </legend>
              <div className="space-y-2">
                {MEDIA_POLICY_OPTIONS.map((opt) => (
                  <label
                    key={opt.id}
                    className="flex cursor-pointer items-start gap-2.5"
                  >
                    <input
                      type="radio"
                      name="connect-media-policy"
                      checked={config.mediaPolicy === opt.id}
                      onChange={() => void persistConfig({ mediaPolicy: opt.id })}
                      className="mt-0.5 accent-[var(--m3-primary)]"
                    />
                    <span>
                      <span className="block font-medium text-[var(--m3-on-surface)]">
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

            {/* Host Hachidori Dictionary Mode */}
            <div className="space-y-2 border-t border-[var(--border-subtle)] pt-3">
              <div className="text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                Host Hachidori Dictionary
              </div>
              <div
                role="group"
                aria-label="Host Hachidori dictionary mode"
                className="inline-grid w-full max-w-md grid-cols-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] p-0.5"
              >
                {DICTIONARY_MODE_OPTIONS.map((opt) => {
                  const active = config.dictionaryMode === opt.id;
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      aria-pressed={active}
                      onClick={() =>
                        void persistConfig({ dictionaryMode: opt.id })
                      }
                      className={`rounded-[10px] px-2.5 py-1.5 text-xs font-medium transition cursor-pointer ${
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
              <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
                {
                  DICTIONARY_MODE_OPTIONS.find(
                    (o) => o.id === config.dictionaryMode,
                  )?.hint
                }
              </p>
            </div>

            {/* Default Remote Video Quality */}
            <div className="space-y-2 border-t border-[var(--border-subtle)] pt-3">
              <div className="text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                Default Remote Video Quality
              </div>
              <div
                role="group"
                aria-label="Default remote video quality"
                className="inline-grid w-full max-w-md grid-cols-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] p-0.5"
              >
                {VIDEO_QUALITY_OPTIONS.map((opt) => {
                  const active = config.videoQuality === opt.id;
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      aria-pressed={active}
                      onClick={() =>
                        void persistConfig({ videoQuality: opt.id })
                      }
                      className={`rounded-[10px] px-2.5 py-1.5 text-xs font-medium transition cursor-pointer ${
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
            </div>

            {/* Sync Cadence & Portable Preferences */}
            <div className="space-y-3 border-t border-[var(--border-subtle)] pt-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <label
                  htmlFor="connect-heartbeat-secs"
                  className="text-xs text-[var(--m3-on-surface)]"
                >
                  Background sync heartbeat (seconds, 0 = resume &amp; reader
                  close only)
                </label>
                <input
                  id="connect-heartbeat-secs"
                  type="number"
                  min={0}
                  max={3600}
                  value={heartbeatDraft}
                  onChange={(e) => setHeartbeatDraft(e.target.value)}
                  onBlur={commitHeartbeat}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      commitHeartbeat();
                    }
                  }}
                  className="h-8 w-24 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 text-right font-mono text-xs tabular-nums text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
                />
              </div>

              <div className="space-y-2">
                <label className="flex cursor-pointer items-center gap-2.5">
                  <input
                    type="checkbox"
                    checked={config.syncPreferences}
                    onChange={(e) =>
                      void persistConfig({ syncPreferences: e.target.checked })
                    }
                    className="accent-[var(--m3-primary)]"
                  />
                  <span>Sync appearance, bookshelf &amp; reader preferences</span>
                </label>
                <label className="flex cursor-pointer items-center gap-2.5">
                  <input
                    type="checkbox"
                    checked={config.syncMediaServers}
                    onChange={(e) =>
                      void persistConfig({ syncMediaServers: e.target.checked })
                    }
                    className="accent-[var(--m3-primary)]"
                  />
                  <span>
                    Sync Media Server configurations (Jellyfin / Plex)
                  </span>
                </label>
                <label className="flex cursor-pointer items-center gap-2.5">
                  <input
                    type="checkbox"
                    checked={config.syncJimaku}
                    onChange={(e) =>
                      void persistConfig({ syncJimaku: e.target.checked })
                    }
                    className="accent-[var(--m3-primary)]"
                  />
                  <span>Sync Jimaku subtitle API key</span>
                </label>
              </div>
            </div>
          </section>
        </>
      )}

      {showScanner && (
        <QrScannerModal
          onDetected={(uri) => {
            setShowScanner(false);
            void handlePairWithUri(uri);
          }}
          onClose={() => setShowScanner(false)}
        />
      )}
    </div>
  );
}
