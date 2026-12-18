import { useCallback, useEffect, useMemo, useState } from "react";
import {
  BarChart3,
  BookOpen,
  Languages,
  Moon,
  Plus,
  Radio,
  Settings,
  Sun,
  Target,
} from "lucide-react";
import { KyaruLogo } from "./components/KyaruLogo";
import { LogoStudioModal } from "./components/LogoStudioModal";
import { DashboardView } from "./dashboard/DashboardView";
import { formatDuration } from "./dashboard/formatters";
import { QuickLogModal } from "./dashboard/QuickLogModal";
import { GoalsView } from "./goals/GoalsView";
import { LibraryView } from "./library/LibraryView";
import { LinguisticsView } from "./linguistics/LinguisticsView";
import { initServices } from "./services";
import type { AppServices, LiveStatsSnapshot, WorkSummary } from "./services/types";
import { ReaderShell } from "./reader/ReaderShell";
import { TelemetrySettingsModal } from "./settings/TelemetrySettingsModal";
import { ThemeProvider, useTheme } from "./theme/ThemeContext";

type AppTab = "collection" | "dashboard" | "linguistics" | "goals";

const TABS: Array<{
  id: AppTab;
  label: string;
  shortLabel: string;
  windowLabel: string;
  icon: typeof BookOpen;
}> = [
  { id: "collection", label: "Collection", shortLabel: "Library", windowLabel: "Collection", icon: BookOpen },
  { id: "dashboard", label: "Dashboard", shortLabel: "Stats", windowLabel: "Dashboard", icon: BarChart3 },
  { id: "linguistics", label: "Vocab & Kanji", shortLabel: "Vocab", windowLabel: "Vocab & Kanji", icon: Languages },
  { id: "goals", label: "Goals", shortLabel: "Goals", windowLabel: "Goals", icon: Target },
];

export default function App() {
  const services = useMemo(() => initServices(), []);
  return (
    <ThemeProvider services={services}>
      <AppShell services={services} />
    </ThemeProvider>
  );
}

function AppShell({ services }: { services: AppServices }) {
  const { mode, toggleMode } = useTheme();
  const [activeTab, setActiveTab] = useState<AppTab>("collection");
  const [showSettings, setShowSettings] = useState(false);
  const [showQuickLog, setShowQuickLog] = useState(false);
  const [showLogoStudio, setShowLogoStudio] = useState(false);
  const [quickLogWorks, setQuickLogWorks] = useState<WorkSummary[]>([]);
  const [refreshNonce, setRefreshNonce] = useState(0);
  const [externalOpenWorkUid, setExternalOpenWorkUid] = useState<string | null>(null);
  const [liveStats, setLiveStats] = useState<LiveStatsSnapshot | null>(null);
  const [activeReaderTarget, setActiveReaderTarget] = useState<{
    workUid: string;
    unitUid: string;
  } | null>(null);

  const handleWindowTitle = useCallback(
    (label: string) => {
      void services.setWindowTitle(label);
    },
    [services],
  );

  useEffect(() => {
    const tab = TABS.find((t) => t.id === activeTab);
    if (tab && activeTab !== "collection") {
      handleWindowTitle(tab.windowLabel);
    } else if (activeTab === "collection") {
      handleWindowTitle("Collection");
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

  const openGlobalQuickLog = async () => {
    try {
      const snap = await services.getLibrarySnapshot({ includeArchived: false });
      setQuickLogWorks(snap.works);
    } catch {
      setQuickLogWorks([]);
    }
    setShowQuickLog(true);
  };

  const hasActiveSession = Boolean(liveStats?.activeSessionUid && liveStats?.activeWorkUid);

  const handleJumpToActiveWork = () => {
    if (!liveStats?.activeWorkUid) return;
    setExternalOpenWorkUid(liveStats.activeWorkUid);
    setActiveTab("collection");
  };

  if (activeReaderTarget) {
    return (
      <div className="h-screen w-screen overflow-hidden bg-[var(--m3-surface)] text-[var(--m3-on-surface)]">
        <ReaderShell
          services={services}
          workUid={activeReaderTarget.workUid}
          unitUid={activeReaderTarget.unitUid}
          onSelectUnit={(nextUnitUid) =>
            setActiveReaderTarget({
              workUid: activeReaderTarget.workUid,
              unitUid: nextUnitUid,
            })
          }
          onClose={() => {
            setActiveReaderTarget(null);
            setRefreshNonce((n) => n + 1);
            const tab = TABS.find((t) => t.id === activeTab);
            handleWindowTitle(tab ? tab.windowLabel : "Collection");
          }}
        />
      </div>
    );
  }

  return (
    <div className="flex h-screen flex-col overflow-hidden bg-[var(--m3-surface-dim)] text-[var(--m3-on-surface)] md:flex-row">
      {/* Desktop Left M3 Navigation Rail */}
      <aside className="hidden w-[92px] shrink-0 flex-col items-center justify-between bg-[var(--m3-surface-lowest)] py-5 md:flex">
        <div className="flex flex-col items-center gap-5">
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

          {/* Primary FAB */}
          <button
            type="button"
            onClick={() => void openGlobalQuickLog()}
            title="Log Immersion Session"
            className="m3-fab flex h-14 w-14 flex-col items-center justify-center gap-0.5 cursor-pointer"
          >
            <Plus className="h-5 w-5" />
            <span className="text-[10px] font-semibold">Log</span>
          </button>

          {/* Navigation Items */}
          <nav className="mt-1 flex flex-col items-center gap-3" aria-label="Primary navigation">
            {TABS.map((tab) => {
              const Icon = tab.icon;
              const isActive = activeTab === tab.id;
              return (
                <button
                  key={tab.id}
                  type="button"
                  data-active={isActive}
                  onClick={() => {
                    if (tab.id !== "collection") {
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

        {/* Bottom Rail Controls */}
        <div className="flex flex-col items-center gap-2.5">
          {hasActiveSession && liveStats && (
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
            onClick={() => setShowSettings(true)}
            title="Telemetry & Theme Settings"
            className="flex h-10 w-10 items-center justify-center rounded-full bg-[var(--m3-surface-low)] text-[var(--m3-on-surface-variant)] transition hover:bg-[var(--m3-surface-high)] hover:text-[var(--m3-on-surface)] cursor-pointer"
          >
            <Settings className="h-4 w-4" />
          </button>
        </div>
      </aside>

      {/* Main Content Stage */}
      <div className="relative flex min-w-0 flex-1 flex-col overflow-hidden">
        {/* Live Active Session Pulse Capsule (Desktop Top-Right) */}
        {hasActiveSession && liveStats && (
          <div className="pointer-events-none fixed right-6 top-4 z-30 hidden md:flex">
            <button
              type="button"
              onClick={handleJumpToActiveWork}
              className="pointer-events-auto flex items-center gap-2.5 rounded-full bg-[var(--m3-surface-high)] px-4 py-2 text-xs shadow-lg transition hover:bg-[var(--m3-surface-highest)] cursor-pointer"
            >
              <span className="h-2 w-2 rounded-full bg-[var(--m3-tertiary)] animate-pulse" />
              <span className="max-w-[180px] truncate font-semibold text-[var(--m3-on-surface)]">
                {liveStats.activeWorkTitle ?? "Active Session"}
              </span>
              <span className="m3-display-num text-[var(--m3-tertiary)]">
                {formatDuration(liveStats.activeReadingSeconds)}
              </span>
            </button>
          </div>
        )}

        <main className="min-h-0 flex-1 overflow-y-auto pb-24 md:pb-0">
          {activeTab === "collection" && (
            <LibraryView
              services={services}
              onTitleChange={handleWindowTitle}
              externalOpenWorkUid={externalOpenWorkUid}
              onExternalWorkHandled={() => setExternalOpenWorkUid(null)}
              refreshNonce={refreshNonce}
              onOpenReader={(workUid, unitUid) =>
                setActiveReaderTarget({ workUid, unitUid })
              }
            />
          )}
          {activeTab === "dashboard" && (
            <DashboardView
              services={services}
              refreshNonce={refreshNonce}
              onOpenReader={(workUid, unitUid) =>
                setActiveReaderTarget({ workUid, unitUid })
              }
            />
          )}
          {activeTab === "linguistics" && (
            <LinguisticsView services={services} refreshNonce={refreshNonce} />
          )}
          {activeTab === "goals" && (
            <GoalsView services={services} refreshNonce={refreshNonce} />
          )}
        </main>

        {/* Mobile / Narrow Split Floating Bottom Capsule Navigation */}
        <div className="pointer-events-none fixed inset-x-0 bottom-3 z-30 flex items-center justify-center px-3 md:hidden">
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
              onClick={() => void openGlobalQuickLog()}
              title="Log Session"
              className="m3-fab flex h-9 w-9 items-center justify-center cursor-pointer"
            >
              <Plus className="h-4 w-4" />
            </button>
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
              onClick={() => setShowSettings(true)}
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
          onClose={() => setShowSettings(false)}
          onSaved={() => setRefreshNonce((n) => n + 1)}
        />
      )}

      {showQuickLog && (
        <QuickLogModal
          services={services}
          works={quickLogWorks}
          onLogged={() => {
            setShowQuickLog(false);
            setRefreshNonce((n) => n + 1);
          }}
          onClose={() => setShowQuickLog(false)}
        />
      )}
      {showLogoStudio && (
        <LogoStudioModal onClose={() => setShowLogoStudio(false)} />
      )}
    </div>
  );
}
