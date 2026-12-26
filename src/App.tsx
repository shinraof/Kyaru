import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  BarChart3,
  BookOpen,
  Link2,
  Moon,
  Play,
  Radio,
  Settings,
  Sun,
  X,
} from "lucide-react";
import { BookshelfView } from "./bookshelf/BookshelfView";
import { KyaruLogo } from "./components/KyaruLogo";
import { LogoStudioModal } from "./components/LogoStudioModal";
import { HachidoriRuntimeProvider } from "./dictionary/embeddedRuntime";
import { formatDuration } from "./dashboard/formatters";
import { StatsView, type StatsTabId } from "./dashboard/StatsView";
import { initServices } from "./services";
import type {
  AppServices,
  LiveStatsSnapshot,
  PendingPairingRequest,
} from "./services/types";
import { ReaderShell } from "./reader/ReaderShell";
import {
  TelemetrySettingsModal,
  type SettingsTab,
} from "./settings/TelemetrySettingsModal";
import {
  ThemeProvider,
  parseKyaruThemeId,
  useTheme,
} from "./theme/ThemeContext";
import { WatchView } from "./watch/WatchView";

type AppTab = "collection" | "watch" | "dashboard";

const CONNECT_RESUME_DEBOUNCE_MS = 15_000;

function extractPairingUriFromLocation(): string | null {
  if (typeof window === "undefined") return null;
  const href = window.location.href ?? "";
  if (href.startsWith("kyaru://pair?")) {
    return href;
  }
  const hash = (window.location.hash ?? "").replace(/^#/, "");
  if (hash.startsWith("kyaru://pair?")) {
    return hash;
  }
  if (hash.startsWith("pair?")) {
    return `kyaru://${hash}`;
  }
  try {
    const params = new URLSearchParams(window.location.search ?? "");
    const candidate =
      params.get("pairingUri") ?? params.get("pair") ?? params.get("url");
    if (candidate && candidate.trim().startsWith("kyaru://pair?")) {
      return candidate.trim();
    }
  } catch {
    // Ignore malformed query string
  }
  return null;
}

const TABS: Array<{
  id: AppTab;
  label: string;
  shortLabel: string;
  windowLabel: string;
  icon: typeof BookOpen;
}> = [
  { id: "collection", label: "Bookshelf", shortLabel: "Library", windowLabel: "Bookshelf", icon: BookOpen },
  { id: "watch", label: "Watch", shortLabel: "Watch", windowLabel: "Watch", icon: Play },
  { id: "dashboard", label: "Stats", shortLabel: "Stats", windowLabel: "Stats", icon: BarChart3 },
];

export default function App() {
  const services = useMemo(() => initServices(), []);
  return (
    <ThemeProvider services={services}>
      <HachidoriRuntimeProvider services={services}>
        <AppShell services={services} />
      </HachidoriRuntimeProvider>
    </ThemeProvider>
  );
}

function AppShell({ services }: { services: AppServices }) {
  const { mode, setTheme, toggleMode } = useTheme();
  const [activeTab, setActiveTab] = useState<AppTab>("collection");
  const [statsSubTab, setStatsSubTab] = useState<StatsTabId>("overview");
  const [showSettings, setShowSettings] = useState(false);
  const [settingsInitialTab, setSettingsInitialTab] =
    useState<SettingsTab>("appearance");
  const [pendingDeepLinkPairUri, setPendingDeepLinkPairUri] = useState<
    string | null
  >(null);
  const [incomingPairReq, setIncomingPairReq] =
    useState<PendingPairingRequest | null>(null);
  const [pairReqBusy, setPairReqBusy] = useState(false);
  const [showLogoStudio, setShowLogoStudio] = useState(false);
  const [refreshNonce, setRefreshNonce] = useState(0);
  const [externalOpenWorkUid, setExternalOpenWorkUid] = useState<string | null>(null);
  const [liveStats, setLiveStats] = useState<LiveStatsSnapshot | null>(null);
  const [activeReaderTarget, setActiveReaderTarget] = useState<{
    workUid: string;
    unitUid: string;
    returnTab: "collection" | "watch";
  } | null>(null);
  const lastConnectResumeSyncRef = useRef<number>(0);

  const handleWindowTitle = useCallback(
    (label: string) => {
      void services.setWindowTitle(label);
    },
    [services],
  );

  useEffect(() => {
    const tab = TABS.find((t) => t.id === activeTab);
    if (tab) {
      handleWindowTitle(tab.windowLabel);
    }
  }, [activeTab, handleWindowTitle]);

  useEffect(() => {
    let active = true;
    let unsub: (() => void) | null = null;
    services
      .getLiveStats()
      .then((snap) => {
        if (active) setLiveStats(snap);
      })
      .catch(() => {});

    void services
      .subscribeLiveStats((snap) => {
        if (active) setLiveStats(snap);
      })
      .then((fn) => {
        if (active) {
          unsub = fn;
        } else {
          fn();
        }
      })
      .catch(() => {});

    const interval = window.setInterval(() => {
      services
        .getLiveStats()
        .then((snap) => {
          if (active) setLiveStats(snap);
        })
        .catch(() => {});
    }, 10000);

    return () => {
      active = false;
      unsub?.();
      window.clearInterval(interval);
    };
  }, [services]);

  useEffect(() => {
    if (typeof services.subscribeDataChanged !== "function") return;
    let active = true;
    let unsub: (() => void) | null = null;
    void services
      .subscribeDataChanged(() => {
        if (active) {
          setRefreshNonce((n) => n + 1);
        }
      })
      .then((fn) => {
        if (active) {
          unsub = fn;
        } else {
          fn();
        }
      })
      .catch(() => {});

    return () => {
      active = false;
      unsub?.();
    };
  }, [services]);

  useEffect(() => {
    if (typeof services.getPortableUiPrefs !== "function") return;
    let active = true;
    void services
      .getPortableUiPrefs()
      .then((prefs) => {
        if (!active || !prefs || typeof prefs !== "object") return;
        const nextTheme = parseKyaruThemeId(prefs.themeMode);
        if (nextTheme) {
          setTheme(nextTheme, { persistPortable: false });
        }
        if (typeof localStorage === "undefined") return;
        try {
          if (prefs.bookshelfPrefs && typeof prefs.bookshelfPrefs === "object") {
            localStorage.setItem(
              "kyaru:bookshelf:prefs:v1",
              JSON.stringify(prefs.bookshelfPrefs),
            );
          }
          if (prefs.epubChromePrefs && typeof prefs.epubChromePrefs === "object") {
            localStorage.setItem(
              "kyaru-epub-ui-prefs-v1",
              JSON.stringify(prefs.epubChromePrefs),
            );
          }
          if (prefs.mangaChromePrefs && typeof prefs.mangaChromePrefs === "object") {
            localStorage.setItem(
              "kyaru-manga-ui-prefs-v1",
              JSON.stringify(prefs.mangaChromePrefs),
            );
          }
          if (
            typeof prefs.mokuroCatalogUrl === "string" &&
            prefs.mokuroCatalogUrl.trim()
          ) {
            localStorage.setItem(
              "kyaru:mokuro:catalogBaseUrl:v1",
              prefs.mokuroCatalogUrl.trim(),
            );
          }
        } catch {
          // Non-fatal localStorage write failure
        }
      })
      .catch(() => {});

    return () => {
      active = false;
    };
  }, [services, refreshNonce, setTheme]);

  useEffect(() => {
    const handleDocumentClick = (e: MouseEvent) => {
      if (
        e.defaultPrevented ||
        e.button !== 0 ||
        e.metaKey ||
        e.ctrlKey ||
        e.shiftKey ||
        e.altKey
      ) {
        return;
      }
      const target = e.target as Element | null;
      const anchor = target?.closest?.("a[href]") as HTMLAnchorElement | null;
      if (!anchor) return;
      const rawHref = anchor.getAttribute("href")?.trim() ?? "";
      if (!/^https?:\/\//i.test(rawHref)) return;
      if (anchor.target !== "_blank") return;
      e.preventDefault();
      void services.openExternalUrl(anchor.href).catch(() => {});
    };
    document.addEventListener("click", handleDocumentClick);
    return () => document.removeEventListener("click", handleDocumentClick);
  }, [services]);

  const triggerConnectSync = useCallback(
    async (reason: "resume" | "reader_close") => {
      if (
        typeof services.getConnectStatus !== "function" ||
        typeof services.runConnectSyncNow !== "function"
      ) {
        return;
      }
      if (reason === "resume") {
        const now = Date.now();
        if (now - lastConnectResumeSyncRef.current < CONNECT_RESUME_DEBOUNCE_MS) {
          return;
        }
        lastConnectResumeSyncRef.current = now;
      }
      try {
        const st = await services.getConnectStatus();
        if (st.config.role !== "client" || !st.activeHost) return;
        const res = await services.runConnectSyncNow(reason);
        if (res.localChanged) {
          setRefreshNonce((n) => n + 1);
        }
      } catch {
        // Non-fatal background Connect sync failure (e.g. Host offline)
      }
    },
    [services],
  );

  // Trigger lightweight Connect sync on app launch & focus / visibility resume
  useEffect(() => {
    void triggerConnectSync("resume");
    const onFocus = () => {
      void triggerConnectSync("resume");
    };
    const onVisibilityChange = () => {
      if (document.visibilityState === "visible") {
        void triggerConnectSync("resume");
      }
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [triggerConnectSync]);

  // Surface incoming Kyaru Connect pairing approval requests on the Host
  useEffect(() => {
    if (typeof services.subscribeConnectPairingRequests !== "function") return;
    let active = true;
    const unsub = services.subscribeConnectPairingRequests((req) => {
      if (!active) return;
      if (req.status === "pending" || req.status === "pin_required") {
        setIncomingPairReq(req);
      } else {
        setIncomingPairReq((prev) =>
          prev?.requestId === req.requestId ? null : prev,
        );
      }
    });
    return () => {
      active = false;
      unsub();
    };
  }, [services]);

  // Detect kyaru://pair?... deep-link URI on launch or hash navigation
  useEffect(() => {
    const checkDeepLink = () => {
      const uri = extractPairingUriFromLocation();
      if (!uri) return;
      setPendingDeepLinkPairUri(uri);
      setSettingsInitialTab("connect");
      setShowSettings(true);
    };
    checkDeepLink();
    window.addEventListener("hashchange", checkDeepLink);
    return () => window.removeEventListener("hashchange", checkDeepLink);
  }, []);

  const handleRespondIncomingPair = useCallback(
    async (approve: boolean) => {
      if (!incomingPairReq) return;
      setPairReqBusy(true);
      try {
        const updated = await services.respondConnectPairingRequest({
          requestId: incomingPairReq.requestId,
          approve,
        });
        if (approve && updated.status === "pin_required" && updated.pinCode) {
          setIncomingPairReq(updated);
        } else {
          setIncomingPairReq(null);
        }
      } catch {
        setIncomingPairReq(null);
      } finally {
        setPairReqBusy(false);
      }
    },
    [incomingPairReq, services],
  );

  const hasActiveSession = Boolean(liveStats?.activeSessionUid && liveStats?.activeWorkUid);

  const handleJumpToActiveWork = () => {
    if (!liveStats?.activeWorkUid) return;
    setExternalOpenWorkUid(liveStats.activeWorkUid);
    setStatsSubTab("media");
    setActiveTab("dashboard");
  };

  const handleExternalWorkHandled = useCallback(() => {
    setExternalOpenWorkUid(null);
  }, []);

  if (activeReaderTarget) {
    return (
      <div
        data-native-video-cutout="true"
        className="safe-area-top-pad h-full w-full overflow-hidden bg-[var(--m3-surface)] text-[var(--m3-on-surface)]"
      >
        <ReaderShell
          services={services}
          workUid={activeReaderTarget.workUid}
          unitUid={activeReaderTarget.unitUid}
          onSelectUnit={(nextUnitUid) =>
            setActiveReaderTarget({
              workUid: activeReaderTarget.workUid,
              unitUid: nextUnitUid,
              returnTab: activeReaderTarget.returnTab,
            })
          }
          onClose={() => {
            const backTab = activeReaderTarget.returnTab;
            setActiveReaderTarget(null);
            setActiveTab(backTab);
            setRefreshNonce((n) => n + 1);
            handleWindowTitle(backTab === "watch" ? "Watch" : "Bookshelf");
            void triggerConnectSync("reader_close");
          }}
        />
      </div>
    );
  }

  return (
    <div className="safe-area-top-pad flex h-full flex-col overflow-hidden bg-[var(--m3-surface-dim)] text-[var(--m3-on-surface)] md:flex-row">
      {/* Desktop Left M3 Navigation Rail (zero global + Log FAB) */}
      <aside className="hidden w-[90px] shrink-0 flex-col items-center justify-between bg-[var(--m3-surface-lowest)] py-5 md:flex">
        <div className="flex flex-col items-center gap-6">
          {/* Brand Crest */}
          <button
            type="button"
            onClick={() => setShowLogoStudio(true)}
            title="Kyaru Vector Logo — Click to inspect & export SVG"
            className="group flex flex-col items-center gap-1 cursor-pointer"
          >
            <div className="flex h-12 w-12 items-center justify-center rounded-2xl transition-transform duration-200 group-hover:scale-105 group-active:scale-95">
              <KyaruLogo badge className="h-12 w-12 drop-shadow-sm" />
            </div>
            <span className="text-[11px] font-semibold tracking-tight text-[var(--m3-on-surface-variant)] group-hover:text-[var(--m3-on-surface)]">
              Kyaru
            </span>
          </button>

          {/* Navigation Items */}
          <nav className="flex flex-col items-center gap-3.5" aria-label="Primary navigation">
            {TABS.map((tab) => {
              const Icon = tab.icon;
              const isActive = activeTab === tab.id;
              return (
                <button
                  key={tab.id}
                  type="button"
                  data-active={isActive}
                  onClick={() => {
                    if (tab.id !== "dashboard") {
                      setExternalOpenWorkUid(null);
                    }
                    setActiveTab(tab.id);
                  }}
                  className="m3-nav-item group flex w-[76px] flex-col items-center gap-1 cursor-pointer"
                >
                  <div
                    className={`m3-nav-pill flex h-8 w-14 items-center justify-center ${
                      isActive
                        ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                        : "text-[var(--m3-on-surface-variant)] group-hover:bg-[var(--m3-surface-high)]"
                    }`}
                  >
                    <Icon className="h-[18px] w-[18px]" />
                  </div>
                  <span
                    className={`text-[11px] leading-tight ${
                      isActive
                        ? "font-semibold text-[var(--m3-on-surface)]"
                        : "font-medium text-[var(--m3-on-surface-variant)]"
                    }`}
                  >
                    {tab.shortLabel}
                  </span>
                </button>
              );
            })}
          </nav>
        </div>

        {/* Bottom Rail Controls (live session pulse shown ONLY on Stats) */}
        <div className="flex flex-col items-center gap-2.5">
          {hasActiveSession && liveStats && activeTab === "dashboard" && (
            <button
              type="button"
              onClick={handleJumpToActiveWork}
              title={`Active: ${liveStats.activeWorkTitle ?? "Session"} (${formatDuration(liveStats.activeReadingSeconds)})`}
              className="flex h-10 w-10 items-center justify-center rounded-full bg-[var(--m3-tertiary-container)] text-[var(--m3-tertiary)] transition hover:scale-105 cursor-pointer"
            >
              <Radio className="h-4 w-4 animate-pulse" />
            </button>
          )}
          <button
            type="button"
            onClick={toggleMode}
            title={
              mode === "dark"
                ? "Switch to kyaru-light"
                : "Switch to kyaru-dark"
            }
            className="flex h-10 w-10 items-center justify-center rounded-full bg-[var(--m3-surface-low)] text-[var(--m3-on-surface-variant)] transition hover:bg-[var(--m3-surface-high)] hover:text-[var(--m3-on-surface)] cursor-pointer"
          >
            {mode === "dark" ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
          </button>
          <button
            type="button"
            onClick={() => {
              setSettingsInitialTab("appearance");
              setShowSettings(true);
            }}
            title="Telemetry & Theme Settings"
            className="flex h-10 w-10 items-center justify-center rounded-full bg-[var(--m3-surface-low)] text-[var(--m3-on-surface-variant)] transition hover:bg-[var(--m3-surface-high)] hover:text-[var(--m3-on-surface)] cursor-pointer"
          >
            <Settings className="h-4 w-4" />
          </button>
        </div>
      </aside>

      {/* Main Content Stage */}
      <div className="relative flex min-w-0 flex-1 flex-col overflow-hidden">
        {incomingPairReq && (
          <div
            role="status"
            aria-label="Incoming Kyaru Connect pairing request"
            className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-4 py-2.5 text-xs text-[var(--m3-on-surface)]"
          >
            <div className="flex min-w-0 items-center gap-2">
              <Link2 className="h-4 w-4 shrink-0 text-[var(--m3-primary)]" />
              <div className="min-w-0">
                <span className="font-semibold">
                  {incomingPairReq.clientDeviceName}
                </span>{" "}
                <span className="text-[var(--m3-on-surface-variant)]">
                  ({incomingPairReq.clientPlatform} ·{" "}
                  <span className="tabular-nums">{incomingPairReq.remoteIp}</span>)
                  wants to pair with this Kyaru Host.
                </span>
                {incomingPairReq.status === "pin_required" &&
                  incomingPairReq.pinCode && (
                    <span className="ml-2 font-medium">
                      PIN:{" "}
                      <span className="font-mono text-sm font-bold tracking-[0.2em] tabular-nums text-[var(--m3-primary)]">
                        {incomingPairReq.pinCode}
                      </span>
                    </span>
                  )}
              </div>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              {incomingPairReq.status === "pending" ? (
                <>
                  <button
                    type="button"
                    disabled={pairReqBusy}
                    onClick={() => void handleRespondIncomingPair(false)}
                    className="h-7 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                  >
                    Deny
                  </button>
                  <button
                    type="button"
                    disabled={pairReqBusy}
                    onClick={() => void handleRespondIncomingPair(true)}
                    className="h-7 rounded-xl bg-[var(--m3-primary)] px-3 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
                  >
                    Allow
                  </button>
                </>
              ) : (
                <button
                  type="button"
                  onClick={() => setIncomingPairReq(null)}
                  aria-label="Dismiss pairing PIN banner"
                  className="rounded-full p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              )}
            </div>
          </div>
        )}
        <main className="mobile-main-safe-bottom min-h-0 flex-1 overflow-y-auto">
          {activeTab === "collection" && (
            <BookshelfView
              services={services}
              refreshNonce={refreshNonce}
              onTitleChange={handleWindowTitle}
              onOpenReader={(workUid, unitUid) =>
                setActiveReaderTarget({ workUid, unitUid, returnTab: "collection" })
              }
              onShelfMutated={() => setRefreshNonce((n) => n + 1)}
            />
          )}
          {activeTab === "watch" && (
            <WatchView
              services={services}
              refreshNonce={refreshNonce}
              onTitleChange={handleWindowTitle}
              onOpenPlayer={(workUid, unitUid) =>
                setActiveReaderTarget({ workUid, unitUid, returnTab: "watch" })
              }
              onShelfMutated={() => setRefreshNonce((n) => n + 1)}
              onOpenMediaServerSettings={() => {
                setSettingsInitialTab("mediaServers");
                setShowSettings(true);
              }}
            />
          )}
          {activeTab === "dashboard" && (
            <StatsView
              services={services}
              refreshNonce={refreshNonce}
              activeSubTab={statsSubTab}
              onSubTabChange={setStatsSubTab}
              liveStats={liveStats}
              onJumpToActiveWork={handleJumpToActiveWork}
              onTitleChange={handleWindowTitle}
              externalOpenWorkUid={externalOpenWorkUid}
              onExternalWorkHandled={handleExternalWorkHandled}
            />
          )}
        </main>

        {/* Mobile / Narrow Floating Bottom Capsule Navigation (zero global + Log FAB) */}
        <div className="mobile-bottom-nav-safe pointer-events-none fixed inset-x-0 z-30 flex items-center justify-center md:hidden">
          <div className="pointer-events-auto flex items-center gap-1.5 rounded-full bg-[var(--m3-surface-high)]/95 px-2.5 py-1.5 shadow-xl backdrop-blur-md">
            <button
              type="button"
              onClick={() => setShowLogoStudio(true)}
              title="Kyaru Vector Logo"
              className="flex h-9 w-9 items-center justify-center rounded-full transition hover:scale-105 cursor-pointer"
            >
              <KyaruLogo badge className="h-8 w-8" />
            </button>
            {TABS.map((tab) => {
              const Icon = tab.icon;
              const isActive = activeTab === tab.id;
              return (
                <button
                  key={tab.id}
                  type="button"
                  onClick={() => setActiveTab(tab.id)}
                  className={`flex items-center gap-1.5 rounded-full px-3 py-2 text-xs font-medium transition cursor-pointer ${
                    isActive
                      ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)] font-semibold"
                      : "text-[var(--m3-on-surface-variant)]"
                  }`}
                >
                  <Icon className="h-4 w-4" />
                  <span className="hidden sm:inline">{tab.shortLabel}</span>
                </button>
              );
            })}
            <button
              type="button"
              onClick={toggleMode}
              title={
                mode === "dark"
                  ? "Switch to kyaru-light"
                  : "Switch to kyaru-dark"
              }
              className="flex h-9 w-9 items-center justify-center rounded-full text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-highest)] cursor-pointer"
            >
              {mode === "dark" ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
            </button>
            <button
              type="button"
              onClick={() => {
                setSettingsInitialTab("appearance");
                setShowSettings(true);
              }}
              title="Settings"
              className="flex h-9 w-9 items-center justify-center rounded-full text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-highest)] cursor-pointer"
            >
              <Settings className="h-4 w-4" />
            </button>
          </div>
        </div>
      </div>

      {showSettings && (
        <TelemetrySettingsModal
          services={services}
          initialTab={settingsInitialTab}
          initialPairingUri={pendingDeepLinkPairUri}
          onInitialPairingUriHandled={() => setPendingDeepLinkPairUri(null)}
          onClose={() => setShowSettings(false)}
          onSaved={() => setRefreshNonce((n) => n + 1)}
        />
      )}

      {showLogoStudio && (
        <LogoStudioModal onClose={() => setShowLogoStudio(false)} />
      )}
    </div>
  );
}
