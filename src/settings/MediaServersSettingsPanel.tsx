import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import {
  Check,
  CheckCircle2,
  Copy,
  ExternalLink,
  KeyRound,
  Loader2,
  Pencil,
  Plus,
  RefreshCw,
  Server,
  Trash2,
  Tv,
  UserCheck,
  XCircle,
} from "lucide-react";
import type {
  AppServices,
  JellyfinUserOption,
  MediaServerKind,
  MediaServerSummary,
  MediaServerTestResult,
  PlexDiscoveredServer,
  PlexPinStartResult,
} from "../services/types";

export interface MediaServersSettingsPanelProps {
  services: AppServices;
  onChanged?: () => void;
}

type AuthMode = "guided" | "manual";

function kindLabel(kind: MediaServerKind): string {
  return kind === "jellyfin" ? "Jellyfin" : "Plex";
}

export function MediaServersSettingsPanel({
  services,
  onChanged,
}: MediaServersSettingsPanelProps) {
  const [servers, setServers] = useState<MediaServerSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  // Per-server test & delete states
  const [testingUid, setTestingUid] = useState<string | null>(null);
  const [testResults, setTestResults] = useState<
    Record<string, MediaServerTestResult>
  >({});
  const [togglingSyncUid, setTogglingSyncUid] = useState<string | null>(null);
  const [confirmDeleteUid, setConfirmDeleteUid] = useState<string | null>(null);
  const [deletingUid, setDeletingUid] = useState<string | null>(null);

  // Form visibility & shared fields
  const [formOpen, setFormOpen] = useState(false);
  const [editingUid, setEditingUid] = useState<string | null>(null);
  const [kind, setKind] = useState<MediaServerKind>("jellyfin");
  const [authMode, setAuthMode] = useState<AuthMode>("guided");
  const [name, setName] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [syncTwoWay, setSyncTwoWay] = useState(true);
  const [submitting, setSubmitting] = useState(false);

  // Jellyfin fields
  const [jfUsername, setJfUsername] = useState("");
  const [jfPassword, setJfPassword] = useState("");
  const [jfApiKey, setJfApiKey] = useState("");
  const [jfUsers, setJfUsers] = useState<JellyfinUserOption[]>([]);
  const [jfSelectedUserId, setJfSelectedUserId] = useState("");
  const [loadingJfUsers, setLoadingJfUsers] = useState(false);

  // Plex fields
  const [plexToken, setPlexToken] = useState("");
  const [plexPin, setPlexPin] = useState<PlexPinStartResult | null>(null);
  const [plexPolling, setPlexPolling] = useState(false);
  const [plexAuthorizedUser, setPlexAuthorizedUser] = useState<string | null>(
    null,
  );
  const [plexServers, setPlexServers] = useState<PlexDiscoveredServer[]>([]);
  const [selectedPlexMachineId, setSelectedPlexMachineId] = useState<
    string | null
  >(null);
  const [copiedAuthUrl, setCopiedAuthUrl] = useState(false);
  const plexPollTimerRef = useRef<number | null>(null);

  const stopPlexPolling = useCallback(() => {
    if (plexPollTimerRef.current !== null) {
      window.clearInterval(plexPollTimerRef.current);
      plexPollTimerRef.current = null;
    }
    setPlexPolling(false);
  }, []);

  useEffect(() => {
    return () => {
      stopPlexPolling();
    };
  }, [stopPlexPolling]);

  const loadServers = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const list = await services.listMediaServers();
      setServers(list);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [services]);

  useEffect(() => {
    void loadServers();
  }, [loadServers]);

  const resetForm = useCallback(() => {
    stopPlexPolling();
    setEditingUid(null);
    setKind("jellyfin");
    setAuthMode("guided");
    setName("");
    setBaseUrl("");
    setSyncTwoWay(true);
    setJfUsername("");
    setJfPassword("");
    setJfApiKey("");
    setJfUsers([]);
    setJfSelectedUserId("");
    setPlexToken("");
    setPlexPin(null);
    setPlexAuthorizedUser(null);
    setPlexServers([]);
    setSelectedPlexMachineId(null);
    setError(null);
  }, [stopPlexPolling]);

  const openAddForm = (initialKind: MediaServerKind = "jellyfin") => {
    resetForm();
    setKind(initialKind);
    setFormOpen(true);
  };

  const openEditForm = (server: MediaServerSummary) => {
    resetForm();
    setEditingUid(server.uid);
    setKind(server.kind);
    setAuthMode("manual");
    setName(server.name);
    setBaseUrl(server.baseUrl);
    setSyncTwoWay(server.syncProgressTwoWay);
    setJfSelectedUserId(server.userId ?? "");
    setJfUsername(server.username ?? "");
    setSelectedPlexMachineId(server.machineIdentifier ?? null);
    setFormOpen(true);
  };

  const handleToggleSync = async (server: MediaServerSummary) => {
    setTogglingSyncUid(server.uid);
    setError(null);
    try {
      const updated = await services.saveMediaServer({
        uid: server.uid,
        kind: server.kind,
        name: server.name,
        baseUrl: server.baseUrl,
        userId: server.userId,
        username: server.username,
        machineIdentifier: server.machineIdentifier,
        syncProgressTwoWay: !server.syncProgressTwoWay,
      });
      setServers((prev) =>
        prev.map((item) => (item.uid === updated.uid ? updated : item)),
      );
      onChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setTogglingSyncUid(null);
    }
  };

  const handleTestServer = async (serverUid: string) => {
    setTestingUid(serverUid);
    setError(null);
    try {
      const result = await services.testMediaServer(serverUid);
      setTestResults((prev) => ({ ...prev, [serverUid]: result }));
    } catch (err) {
      setTestResults((prev) => ({
        ...prev,
        [serverUid]: {
          connected: false,
          serverName: null,
          serverVersion: null,
          userName: null,
          error: err instanceof Error ? err.message : String(err),
        },
      }));
    } finally {
      setTestingUid(null);
    }
  };

  const handleDeleteServer = async (serverUid: string) => {
    setDeletingUid(serverUid);
    setError(null);
    try {
      await services.deleteMediaServer(serverUid);
      setServers((prev) => prev.filter((item) => item.uid !== serverUid));
      setConfirmDeleteUid(null);
      setNotice("Media server removed.");
      onChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setDeletingUid(null);
    }
  };

  const handleLoadJellyfinUsers = async () => {
    if (!baseUrl.trim()) {
      setError("Enter the Jellyfin server URL first.");
      return;
    }
    if (!jfApiKey.trim() && !editingUid) {
      setError("Enter a Jellyfin API key to load users.");
      return;
    }
    setLoadingJfUsers(true);
    setError(null);
    try {
      const users = await services.listJellyfinUsers({
        baseUrl: baseUrl.trim(),
        apiKey: jfApiKey.trim() || null,
        serverUid: editingUid,
      });
      setJfUsers(users);
      if (users.length > 0 && !jfSelectedUserId) {
        setJfSelectedUserId(users[0].id);
        setJfUsername(users[0].name);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoadingJfUsers(false);
    }
  };

  const handleStartPlexPin = async () => {
    stopPlexPolling();
    setError(null);
    setNotice(null);
    setPlexAuthorizedUser(null);
    setPlexServers([]);
    try {
      const pin = await services.startPlexPinAuth();
      setPlexPin(pin);
      setPlexPolling(true);
      plexPollTimerRef.current = window.setInterval(() => {
        void services
          .pollPlexPinAuth(pin.pinId)
          .then((res) => {
            if (res.expired) {
              stopPlexPolling();
              setError("Plex sign-in code expired. Generate a new code.");
              return;
            }
            if (res.completed) {
              stopPlexPolling();
              setPlexAuthorizedUser(res.username ?? "Plex account");
              setPlexServers(res.discoveredServers);
              const firstServer = res.discoveredServers[0];
              if (firstServer) {
                setSelectedPlexMachineId(firstServer.machineIdentifier);
                if (!name.trim()) setName(firstServer.name);
                const preferredConn =
                  firstServer.connections.find((c) => c.local && !c.relay) ??
                  firstServer.connections.find((c) => !c.relay) ??
                  firstServer.connections[0];
                if (preferredConn) {
                  setBaseUrl(preferredConn.uri);
                }
              }
            }
          })
          .catch((err: unknown) => {
            stopPlexPolling();
            setError(err instanceof Error ? err.message : String(err));
          });
      }, 3000);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleCopyAuthUrl = async () => {
    if (!plexPin?.authUrl) return;
    try {
      await navigator.clipboard.writeText(plexPin.authUrl);
      setCopiedAuthUrl(true);
      window.setTimeout(() => setCopiedAuthUrl(false), 1800);
    } catch {
      // Ignore clipboard failures in restricted environments
    }
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    setNotice(null);
    setSubmitting(true);
    try {
      let saved: MediaServerSummary;
      if (kind === "jellyfin" && authMode === "guided") {
        if (!baseUrl.trim() || !jfUsername.trim()) {
          throw new Error("Server URL and username are required.");
        }
        saved = await services.signInJellyfinServer({
          existingUid: editingUid,
          name: name.trim() || "Jellyfin",
          baseUrl: baseUrl.trim(),
          username: jfUsername.trim(),
          password: jfPassword,
          syncProgressTwoWay: syncTwoWay,
        });
      } else if (kind === "plex" && authMode === "guided") {
        if (!plexPin || !plexAuthorizedUser) {
          throw new Error("Complete Plex PIN authorization before saving.");
        }
        if (!baseUrl.trim()) {
          throw new Error("Select a discovered Plex server or enter a URL.");
        }
        saved = await services.completePlexPinServer({
          pinId: plexPin.pinId,
          existingUid: editingUid,
          name: name.trim() || "Plex",
          baseUrl: baseUrl.trim(),
          machineIdentifier: selectedPlexMachineId,
          syncProgressTwoWay: syncTwoWay,
        });
      } else {
        if (!baseUrl.trim()) {
          throw new Error("Server URL is required.");
        }
        const manualToken = kind === "jellyfin" ? jfApiKey.trim() : plexToken.trim();
        if (!editingUid && !manualToken) {
          throw new Error(
            kind === "jellyfin"
              ? "Jellyfin API key is required."
              : "Plex token is required.",
          );
        }
        if (kind === "jellyfin" && !jfSelectedUserId.trim()) {
          throw new Error(
            "Select a Jellyfin user (click Load Users) or enter a user ID.",
          );
        }
        const pickedUser = jfUsers.find((u) => u.id === jfSelectedUserId);
        saved = await services.saveMediaServer({
          uid: editingUid,
          kind,
          name: name.trim() || kindLabel(kind),
          baseUrl: baseUrl.trim(),
          token: manualToken || null,
          userId: kind === "jellyfin" ? jfSelectedUserId.trim() : null,
          username:
            kind === "jellyfin"
              ? (pickedUser?.name ?? (jfUsername.trim() || null))
              : null,
          machineIdentifier:
            kind === "plex" ? selectedPlexMachineId : null,
          syncProgressTwoWay: syncTwoWay,
        });
      }

      setServers((prev) => {
        const idx = prev.findIndex((item) => item.uid === saved.uid);
        if (idx >= 0) {
          const next = [...prev];
          next[idx] = saved;
          return next;
        }
        return [...prev, saved];
      });
      setFormOpen(false);
      resetForm();
      setNotice(
        `${kindLabel(saved.kind)} server "${saved.name}" saved.`,
      );
      onChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  const inputCls =
    "w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)]/60 focus:border-[var(--m3-primary)] focus:outline-none";

  return (
    <div className="space-y-5 text-xs">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1">
          <h3 className="text-sm font-semibold text-[var(--m3-on-surface)]">
            Media Servers
          </h3>
          <p className="text-xs text-[var(--m3-on-surface-variant)]">
            Connect self-hosted Jellyfin or Plex servers to browse anime, stream directly, auto-fetch Japanese subtitles, and optionally sync watched progress.
          </p>
        </div>
        {servers.length > 0 && !formOpen && (
          <div className="flex flex-wrap items-center gap-2 shrink-0">
            <button
              type="button"
              onClick={() => openAddForm("jellyfin")}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-3 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 cursor-pointer"
            >
              <Plus className="h-3.5 w-3.5" />
              Connect Jellyfin
            </button>
            <button
              type="button"
              onClick={() => openAddForm("plex")}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5 text-xs font-semibold text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <Plus className="h-3.5 w-3.5" />
              Connect Plex
            </button>
          </div>
        )}
      </div>

      {notice && (
        <div className="flex items-center gap-2 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-3.5 py-2.5 text-xs text-emerald-300">
          <CheckCircle2 className="h-4 w-4 shrink-0" />
          <span>{notice}</span>
        </div>
      )}

      {error && (
        <div className="flex items-center gap-2 rounded-xl border border-rose-500/30 bg-rose-500/10 px-3.5 py-2.5 text-xs text-rose-300">
          <XCircle className="h-4 w-4 shrink-0" />
          <span>{error}</span>
        </div>
      )}

      {/* Configured servers list */}
      {loading ? (
        <div className="flex items-center gap-2 py-6 text-xs text-[var(--m3-on-surface-variant)]">
          <Loader2 className="h-4 w-4 animate-spin" />
          Loading configured servers…
        </div>
      ) : servers.length === 0 && !formOpen ? (
        <div className="rounded-2xl border border-dashed border-[var(--border-subtle)] bg-[var(--m3-surface-low)]/60 p-6 text-center">
          <Tv className="mx-auto mb-2.5 h-6 w-6 text-[var(--m3-on-surface-variant)]" />
          <p className="text-sm font-medium text-[var(--m3-on-surface)]">
            No media servers connected yet
          </p>
          <p className="mx-auto mt-1 max-w-md text-xs text-[var(--m3-on-surface-variant)]">
            Add your Jellyfin or Plex server to import anime into the Watch library while keeping Kyaru immersion statistics completely local.
          </p>
          <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
            <button
              type="button"
              onClick={() => openAddForm("jellyfin")}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-primary)] cursor-pointer"
            >
              <Plus className="h-3.5 w-3.5" />
              Connect Jellyfin
            </button>
            <button
              type="button"
              onClick={() => openAddForm("plex")}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <Plus className="h-3.5 w-3.5" />
              Connect Plex
            </button>
          </div>
        </div>
      ) : (
        <div className="space-y-2.5">
          {servers.map((server) => {
            const testRes = testResults[server.uid];
            const isTesting = testingUid === server.uid;
            const isDeleting = deletingUid === server.uid;
            return (
              <div
                key={server.uid}
                className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-4 transition"
              >
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="min-w-0 space-y-1">
                    <div className="flex items-center gap-2">
                      <Server className="h-3.5 w-3.5 shrink-0 text-[var(--m3-primary)]" />
                      <span className="truncate text-sm font-semibold text-[var(--m3-on-surface)]">
                        {server.name}
                      </span>
                    </div>
                    <p className="truncate text-[11px] text-[var(--m3-on-surface-variant)]">
                      {kindLabel(server.kind)}
                      {" · "}
                      <span className="font-mono">{server.baseUrl}</span>
                      {server.username ? ` · ${server.username}` : ""}
                      {server.hasToken ? " · Signed in" : " · Missing token"}
                    </p>
                  </div>

                  <div className="flex items-center gap-1.5">
                    <button
                      type="button"
                      disabled={isTesting}
                      onClick={() => void handleTestServer(server.uid)}
                      className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5 text-[11px] font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                    >
                      {isTesting ? (
                        <Loader2 className="h-3 w-3 animate-spin" />
                      ) : (
                        <RefreshCw className="h-3 w-3" />
                      )}
                      Test
                    </button>
                    <button
                      type="button"
                      onClick={() => openEditForm(server)}
                      className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5 text-[11px] font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                    >
                      <Pencil className="h-3 w-3" />
                      Edit
                    </button>
                    {confirmDeleteUid === server.uid ? (
                      <div className="flex items-center gap-1">
                        <button
                          type="button"
                          disabled={isDeleting}
                          onClick={() => void handleDeleteServer(server.uid)}
                          className="inline-flex items-center gap-1 rounded-full bg-rose-600 px-3 py-1.5 text-[11px] font-semibold text-white hover:bg-rose-500 disabled:opacity-50 cursor-pointer"
                        >
                          {isDeleting && (
                            <Loader2 className="h-3 w-3 animate-spin" />
                          )}
                          Confirm
                        </button>
                        <button
                          type="button"
                          onClick={() => setConfirmDeleteUid(null)}
                          className="rounded-full px-2.5 py-1.5 text-[11px] text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                        >
                          Cancel
                        </button>
                      </div>
                    ) : (
                      <button
                        type="button"
                        onClick={() => setConfirmDeleteUid(server.uid)}
                        aria-label={`Remove ${server.name}`}
                        className="rounded-full p-1.5 text-[var(--m3-on-surface-variant)] hover:bg-rose-500/15 hover:text-rose-300 cursor-pointer"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    )}
                  </div>
                </div>

                {/* Per-server two-way progress sync toggle */}
                <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-[var(--border-subtle)]/70 pt-3">
                  <label className="flex cursor-pointer items-center gap-2 text-xs text-[var(--m3-on-surface)]">
                    <input
                      type="checkbox"
                      checked={server.syncProgressTwoWay}
                      disabled={togglingSyncUid === server.uid}
                      onChange={() => void handleToggleSync(server)}
                      className="accent-[var(--m3-primary)]"
                    />
                    <span>Two-way playback &amp; watched status sync</span>
                  </label>
                  <span className="text-[11px] text-[var(--m3-on-surface-variant)]">
                    {server.syncProgressTwoWay
                      ? "Pulls resume position & reports progress"
                      : "Local playback position only"}
                  </span>
                </div>

                {testRes && (
                  <div
                    className={`mt-2.5 flex items-center gap-2 rounded-xl px-3 py-2 text-[11px] ${
                      testRes.connected
                        ? "bg-emerald-500/10 text-emerald-300"
                        : "bg-rose-500/10 text-rose-300"
                    }`}
                  >
                    {testRes.connected ? (
                      <>
                        <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
                        <span>
                          Connected to {testRes.serverName ?? server.name}
                          {testRes.serverVersion
                            ? ` v${testRes.serverVersion}`
                            : ""}
                          {testRes.userName ? ` as ${testRes.userName}` : ""}
                        </span>
                      </>
                    ) : (
                      <>
                        <XCircle className="h-3.5 w-3.5 shrink-0" />
                        <span>
                          {testRes.error ?? "Could not reach media server"}
                        </span>
                      </>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}

      {/* Add / Edit Server Form */}
      {formOpen && (
        <form
          onSubmit={(e) => void handleSubmit(e)}
          className="space-y-4 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] p-5"
        >
          <div className="flex items-center justify-between gap-2">
            <h4 className="text-sm font-semibold text-[var(--m3-on-surface)]">
              {editingUid ? "Edit Media Server" : "Add Media Server"}
            </h4>
            <button
              type="button"
              onClick={() => {
                setFormOpen(false);
                resetForm();
              }}
              className="rounded-full px-3 py-1 text-[11px] text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              Cancel
            </button>
          </div>

          {/* Provider selector (Jellyfin | Plex only) */}
          <div className="grid grid-cols-2 gap-2 rounded-xl bg-[var(--m3-surface-low)] p-1">
            {(["jellyfin", "plex"] as const).map((option) => {
              const active = kind === option;
              return (
                <button
                  key={option}
                  type="button"
                  disabled={Boolean(editingUid)}
                  onClick={() => {
                    stopPlexPolling();
                    setKind(option);
                    setAuthMode("guided");
                    setError(null);
                  }}
                  className={`rounded-lg py-2 text-xs font-semibold transition cursor-pointer disabled:cursor-default ${
                    active
                      ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                      : "text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                  }`}
                >
                  {kindLabel(option)}
                </button>
              );
            })}
          </div>

          {/* Auth mode switcher */}
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={() => {
                stopPlexPolling();
                setAuthMode("guided");
                setError(null);
              }}
              className={`inline-flex items-center gap-1.5 rounded-full px-3 py-1.5 text-[11px] font-medium transition cursor-pointer ${
                authMode === "guided"
                  ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                  : "border border-[var(--border-subtle)] text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
              }`}
            >
              <UserCheck className="h-3.5 w-3.5" />
              {kind === "jellyfin"
                ? "Sign In (Username & Password)"
                : "Sign in with Plex (PIN)"}
            </button>
            <button
              type="button"
              onClick={() => {
                stopPlexPolling();
                setAuthMode("manual");
                setError(null);
              }}
              className={`inline-flex items-center gap-1.5 rounded-full px-3 py-1.5 text-[11px] font-medium transition cursor-pointer ${
                authMode === "manual"
                  ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                  : "border border-[var(--border-subtle)] text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
              }`}
            >
              <KeyRound className="h-3.5 w-3.5" />
              {kind === "jellyfin" ? "Manual API Key" : "Manual Token"}
            </button>
          </div>

          {/* Jellyfin Guided OR Manual */}
          {kind === "jellyfin" && (
            <div className="space-y-3">
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <label className="block space-y-1">
                  <span className="font-medium text-[var(--m3-on-surface-variant)]">
                    Display name
                  </span>
                  <input
                    type="text"
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                    placeholder="Home Jellyfin"
                    className={inputCls}
                  />
                </label>
                <label className="block space-y-1">
                  <span className="font-medium text-[var(--m3-on-surface-variant)]">
                    Server URL
                  </span>
                  <input
                    type="url"
                    required
                    value={baseUrl}
                    onChange={(e) => setBaseUrl(e.target.value)}
                    placeholder="http://192.168.1.10:8096"
                    className={`${inputCls} font-mono`}
                  />
                </label>
              </div>

              {authMode === "guided" ? (
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <label className="block space-y-1">
                    <span className="font-medium text-[var(--m3-on-surface-variant)]">
                      Username
                    </span>
                    <input
                      type="text"
                      required
                      value={jfUsername}
                      onChange={(e) => setJfUsername(e.target.value)}
                      placeholder="Your Jellyfin username"
                      autoComplete="username"
                      className={inputCls}
                    />
                  </label>
                  <label className="block space-y-1">
                    <span className="font-medium text-[var(--m3-on-surface-variant)]">
                      Password
                    </span>
                    <input
                      type="password"
                      value={jfPassword}
                      onChange={(e) => setJfPassword(e.target.value)}
                      placeholder="Leave blank if account has no password"
                      autoComplete="current-password"
                      className={inputCls}
                    />
                  </label>
                </div>
              ) : (
                <div className="space-y-3">
                  <label className="block space-y-1">
                    <span className="font-medium text-[var(--m3-on-surface-variant)]">
                      Jellyfin API Key
                    </span>
                    <div className="flex gap-2">
                      <input
                        type="password"
                        value={jfApiKey}
                        onChange={(e) => setJfApiKey(e.target.value)}
                        placeholder={
                          editingUid
                            ? "Leave blank to keep saved token"
                            : "Dashboard → API Keys"
                        }
                        className={`${inputCls} font-mono`}
                      />
                      <button
                        type="button"
                        disabled={loadingJfUsers}
                        onClick={() => void handleLoadJellyfinUsers()}
                        className="shrink-0 inline-flex items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                      >
                        {loadingJfUsers && (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        )}
                        Load Users
                      </button>
                    </div>
                  </label>

                  {jfUsers.length > 0 ? (
                    <label className="block space-y-1">
                      <span className="font-medium text-[var(--m3-on-surface-variant)]">
                        Jellyfin User
                      </span>
                      <select
                        value={jfSelectedUserId}
                        onChange={(e) => {
                          setJfSelectedUserId(e.target.value);
                          const matched = jfUsers.find(
                            (u) => u.id === e.target.value,
                          );
                          if (matched) setJfUsername(matched.name);
                        }}
                        className={inputCls}
                      >
                        {jfUsers.map((u) => (
                          <option key={u.id} value={u.id}>
                            {u.name}
                          </option>
                        ))}
                      </select>
                    </label>
                  ) : (
                    <label className="block space-y-1">
                      <span className="font-medium text-[var(--m3-on-surface-variant)]">
                        Jellyfin User ID
                      </span>
                      <input
                        type="text"
                        value={jfSelectedUserId}
                        onChange={(e) => setJfSelectedUserId(e.target.value)}
                        placeholder="Click Load Users above or paste user ID"
                        className={`${inputCls} font-mono`}
                      />
                    </label>
                  )}
                </div>
              )}
            </div>
          )}

          {/* Plex Guided (PIN) OR Manual Token */}
          {kind === "plex" && (
            <div className="space-y-3">
              {authMode === "guided" ? (
                <div className="space-y-3">
                  {!plexPin && !plexAuthorizedUser && (
                    <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-4">
                      <p className="text-xs text-[var(--m3-on-surface-variant)]">
                        Sign in securely with your Plex account using a one-time device PIN. Kyaru will automatically discover your Plex servers.
                      </p>
                      <button
                        type="button"
                        onClick={() => void handleStartPlexPin()}
                        className="mt-3 inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-primary)] cursor-pointer"
                      >
                        Start Plex Sign-In
                      </button>
                    </div>
                  )}

                  {plexPin && !plexAuthorizedUser && (
                    <div className="space-y-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-4">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div>
                          <div className="text-[11px] uppercase tracking-wider text-[var(--m3-on-surface-variant)]">
                            Plex Link Code
                          </div>
                          <div className="mt-0.5 font-mono text-2xl font-bold tracking-[0.25em] text-[var(--m3-on-surface)] tabular-nums">
                            {plexPin.code}
                          </div>
                        </div>
                        <div className="flex flex-wrap items-center gap-2">
                          <a
                            href={plexPin.authUrl}
                            target="_blank"
                            rel="noopener noreferrer"
                            onClick={(e) => {
                              e.preventDefault();
                              void services.openExternalUrl(plexPin.authUrl).catch((err) => {
                                setError(err instanceof Error ? err.message : String(err));
                              });
                            }}
                            className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-primary)] cursor-pointer"
                          >
                            <ExternalLink className="h-3.5 w-3.5" />
                            Open plex.tv
                          </a>
                          <button
                            type="button"
                            onClick={() => void handleCopyAuthUrl()}
                            className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-2 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                          >
                            {copiedAuthUrl ? (
                              <Check className="h-3.5 w-3.5 text-emerald-400" />
                            ) : (
                              <Copy className="h-3.5 w-3.5" />
                            )}
                            {copiedAuthUrl ? "Copied" : "Copy link"}
                          </button>
                        </div>
                      </div>
                      <div className="flex items-center justify-between text-[11px] text-[var(--m3-on-surface-variant)]">
                        <span className="inline-flex items-center gap-1.5">
                          {plexPolling && (
                            <Loader2 className="h-3 w-3 animate-spin" />
                          )}
                          Waiting for approval on plex.tv…
                        </span>
                        <button
                          type="button"
                          onClick={() => {
                            stopPlexPolling();
                            setPlexPin(null);
                          }}
                          className="text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)] cursor-pointer"
                        >
                          Cancel
                        </button>
                      </div>
                    </div>
                  )}

                  {plexAuthorizedUser && (
                    <div className="space-y-3">
                      <div className="flex items-center gap-2 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-3 py-2 text-xs text-emerald-300">
                        <CheckCircle2 className="h-4 w-4 shrink-0" />
                        <span>Signed in as {plexAuthorizedUser}</span>
                      </div>

                      {plexServers.length > 0 && (
                        <div className="space-y-2">
                          <div className="text-[11px] font-medium text-[var(--m3-on-surface-variant)]">
                            Discovered Plex servers
                          </div>
                          <div className="space-y-2">
                            {plexServers.map((srv) => (
                              <div
                                key={srv.machineIdentifier}
                                className="rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-3"
                              >
                                <div className="text-xs font-semibold text-[var(--m3-on-surface)]">
                                  {srv.name}
                                  {srv.owned ? "" : " · Shared"}
                                </div>
                                <div className="mt-2 flex flex-wrap gap-1.5">
                                  {srv.connections.map((conn) => {
                                    const selected =
                                      baseUrl === conn.uri &&
                                      selectedPlexMachineId ===
                                        srv.machineIdentifier;
                                    return (
                                      <button
                                        key={conn.uri}
                                        type="button"
                                        onClick={() => {
                                          setName(srv.name);
                                          setBaseUrl(conn.uri);
                                          setSelectedPlexMachineId(
                                            srv.machineIdentifier,
                                          );
                                        }}
                                        className={`rounded-lg border px-2.5 py-1.5 text-left text-[11px] font-mono transition cursor-pointer ${
                                          selected
                                            ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                                            : "border-[var(--border-subtle)] bg-[var(--m3-surface)] text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                                        }`}
                                      >
                                        {conn.uri}
                                        {" · "}
                                        {conn.relay
                                          ? "Relay"
                                          : conn.local
                                            ? "Local"
                                            : "Remote"}
                                      </button>
                                    );
                                  })}
                                </div>
                              </div>
                            ))}
                          </div>
                        </div>
                      )}

                      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                        <label className="block space-y-1">
                          <span className="font-medium text-[var(--m3-on-surface-variant)]">
                            Display name
                          </span>
                          <input
                            type="text"
                            value={name}
                            onChange={(e) => setName(e.target.value)}
                            placeholder="Home Plex"
                            className={inputCls}
                          />
                        </label>
                        <label className="block space-y-1">
                          <span className="font-medium text-[var(--m3-on-surface-variant)]">
                            Server URL
                          </span>
                          <input
                            type="url"
                            required
                            value={baseUrl}
                            onChange={(e) => setBaseUrl(e.target.value)}
                            placeholder="http://192.168.1.10:32400"
                            className={`${inputCls} font-mono`}
                          />
                        </label>
                      </div>
                    </div>
                  )}
                </div>
              ) : (
                <div className="space-y-3">
                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                    <label className="block space-y-1">
                      <span className="font-medium text-[var(--m3-on-surface-variant)]">
                        Display name
                      </span>
                      <input
                        type="text"
                        value={name}
                        onChange={(e) => setName(e.target.value)}
                        placeholder="Home Plex"
                        className={inputCls}
                      />
                    </label>
                    <label className="block space-y-1">
                      <span className="font-medium text-[var(--m3-on-surface-variant)]">
                        Server URL
                      </span>
                      <input
                        type="url"
                        required
                        value={baseUrl}
                        onChange={(e) => setBaseUrl(e.target.value)}
                        placeholder="http://192.168.1.10:32400"
                        className={`${inputCls} font-mono`}
                      />
                    </label>
                  </div>
                  <label className="block space-y-1">
                    <span className="font-medium text-[var(--m3-on-surface-variant)]">
                      X-Plex-Token
                    </span>
                    <input
                      type="password"
                      value={plexToken}
                      onChange={(e) => setPlexToken(e.target.value)}
                      placeholder={
                        editingUid
                          ? "Leave blank to keep saved token"
                          : "Paste your Plex authentication token"
                      }
                      className={`${inputCls} font-mono`}
                    />
                  </label>
                </div>
              )}
            </div>
          )}

          <label className="flex cursor-pointer items-center gap-2 pt-1">
            <input
              type="checkbox"
              checked={syncTwoWay}
              onChange={(e) => setSyncTwoWay(e.target.checked)}
              className="accent-[var(--m3-primary)]"
            />
            <span className="text-[var(--m3-on-surface)]">
              Enable two-way playback &amp; watched status sync
            </span>
          </label>

          <div className="flex items-center justify-end gap-2 pt-2">
            <button
              type="button"
              onClick={() => {
                setFormOpen(false);
                resetForm();
              }}
              className="rounded-full px-4 py-2 text-xs font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={
                submitting ||
                (kind === "plex" &&
                  authMode === "guided" &&
                  !plexAuthorizedUser)
              }
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-5 py-2 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
            >
              {submitting && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
              {kind === "jellyfin" && authMode === "guided"
                ? "Sign In & Save"
                : editingUid
                  ? "Save Changes"
                  : "Save Server"}
            </button>
          </div>
        </form>
      )}

      <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
        Server credentials are stored locally on this device only and are excluded from cloud sync snapshots.
      </p>
    </div>
  );
}
