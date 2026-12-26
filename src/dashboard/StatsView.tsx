import { useCallback, useState } from "react";
import {
  BarChart3,
  Brain,
  Flame,
  Layers,
  MessageSquareText,
  Radio,
  Target,
} from "lucide-react";
import { GoalsView } from "../goals/GoalsView";
import { LibraryView } from "../library/LibraryView";
import { LinguisticsView, type LinguisticsTab } from "../linguistics/LinguisticsView";
import type { AppServices, LiveStatsSnapshot } from "../services/types";
import { DashboardView } from "./DashboardView";
import { formatDuration } from "./formatters";

export type StatsTabId =
  | "overview"
  | "media"
  | "goals"
  | "vocab"
  | "sentences"
  | "anki";

interface StatsViewProps {
  services: AppServices;
  refreshNonce?: number;
  activeSubTab: StatsTabId;
  onSubTabChange: (tab: StatsTabId) => void;
  liveStats?: LiveStatsSnapshot | null;
  onJumpToActiveWork?: () => void;
  onTitleChange?: (label: string) => void;
  externalOpenWorkUid?: string | null;
  onExternalWorkHandled?: () => void;
}

const STATS_TABS: Array<{
  id: StatsTabId;
  label: string;
  heading: string;
  icon: typeof BarChart3;
}> = [
  { id: "overview", label: "Overview", heading: "Stats — Overview", icon: BarChart3 },
  { id: "media", label: "Media", heading: "Stats — Media", icon: Layers },
  { id: "goals", label: "Goals", heading: "Stats — Goals", icon: Target },
  {
    id: "vocab",
    label: "Vocab",
    heading: "Stats — Vocab, Kanji & Novelty",
    icon: Brain,
  },
  {
    id: "sentences",
    label: "Sentences",
    heading: "Stats — Sentences",
    icon: MessageSquareText,
  },
  { id: "anki", label: "Anki Stats", heading: "Stats — Anki Stats", icon: Flame },
];

export function StatsView({
  services,
  refreshNonce = 0,
  activeSubTab,
  onSubTabChange,
  liveStats = null,
  onJumpToActiveWork,
  onTitleChange,
  externalOpenWorkUid = null,
  onExternalWorkHandled,
}: StatsViewProps) {
  const [mediaResetNonce, setMediaResetNonce] = useState(0);
  const currentTab = STATS_TABS.find((t) => t.id === activeSubTab) ?? STATS_TABS[0];
  const hasActiveSession = Boolean(liveStats?.activeSessionUid && liveStats?.activeWorkUid);

  const handleLinguisticsTabChange = (tab: LinguisticsTab) => {
    if (
      tab === "all" ||
      tab === "leeches" ||
      tab === "vocab" ||
      tab === "kanji" ||
      tab === "novelty"
    ) {
      onSubTabChange("vocab");
      return;
    }
    onSubTabChange(tab);
  };

  const handleSelectSubTab = (tab: StatsTabId) => {
    if (tab === "media" && activeSubTab === "media") {
      setMediaResetNonce((n) => n + 1);
    }
    onSubTabChange(tab);
    if (tab !== "media") {
      onTitleChange?.("Stats");
    }
  };

  const handleLibraryTitleChange = useCallback(
    (label: string) => {
      onTitleChange?.(label);
    },
    [onTitleChange],
  );

  return (
    <div className="flex h-full flex-col overflow-hidden">
      {/* Sticky M3 Header (zero global Log or Reader controls) */}
      <div className="sticky top-0 z-20 shrink-0 border-b border-[var(--m3-outline-variant)]/30 bg-[var(--m3-surface-lowest)]/95 px-4 py-3.5 backdrop-blur-md sm:px-6">
        <div className="mx-auto max-w-7xl space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <h1 className="text-xl font-bold tracking-tight text-[var(--m3-on-surface)] sm:text-2xl">
              {currentTab.heading}
            </h1>

            {hasActiveSession && liveStats && onJumpToActiveWork && (
              <button
                type="button"
                onClick={onJumpToActiveWork}
                className="animate-pop-spring inline-flex h-9 items-center gap-2.5 rounded-full bg-[var(--m3-tertiary-container)] px-4 text-xs font-medium text-[var(--m3-tertiary)] transition hover:brightness-110 cursor-pointer"
              >
                <Radio className="h-3.5 w-3.5 animate-pulse" />
                <span className="max-w-[180px] truncate font-semibold">
                  Live: {liveStats.activeWorkTitle ?? "Active Session"}
                </span>
                <span className="m3-display-num font-bold">
                  {formatDuration(liveStats.activeReadingSeconds)}
                </span>
              </button>
            )}
          </div>

          <div className="overflow-x-auto whitespace-nowrap pb-0.5">
            <nav
              aria-label="Stats sections"
              className="m3-connected-group min-w-max"
            >
              {STATS_TABS.map((tab) => {
                const Icon = tab.icon;
                const isActive = activeSubTab === tab.id;
                return (
                  <button
                    key={tab.id}
                    type="button"
                    data-active={isActive}
                    onClick={() => handleSelectSubTab(tab.id)}
                    className="m3-connected-btn inline-flex shrink-0 items-center gap-1.5 px-3.5 py-2 text-xs font-medium cursor-pointer"
                  >
                    <Icon className="h-3.5 w-3.5" />
                    <span>{tab.label}</span>
                  </button>
                );
              })}
            </nav>
          </div>
        </div>
      </div>

      {activeSubTab === "media" ? (
        <div className="min-h-0 flex-1 overflow-hidden">
          <LibraryView
            services={services}
            onTitleChange={handleLibraryTitleChange}
            externalOpenWorkUid={externalOpenWorkUid}
            onExternalWorkHandled={onExternalWorkHandled}
            refreshNonce={refreshNonce}
            resetSelectionNonce={mediaResetNonce}
            embeddedInStats
          />
        </div>
      ) : (
        <div className="min-h-0 flex-1 overflow-y-auto">
          <div className="mx-auto max-w-7xl px-4 py-5 sm:px-6">
            {activeSubTab === "overview" ? (
              <DashboardView
                services={services}
                refreshNonce={refreshNonce}
                embeddedInStats
              />
            ) : activeSubTab === "goals" ? (
              <GoalsView
                services={services}
                refreshNonce={refreshNonce}
                embeddedInStats
              />
            ) : (
              <LinguisticsView
                services={services}
                refreshNonce={refreshNonce}
                activeSubTab={activeSubTab}
                onSubTabChange={handleLinguisticsTabChange}
                embeddedInStats
              />
            )}
          </div>
        </div>
      )}
    </div>
  );
}
