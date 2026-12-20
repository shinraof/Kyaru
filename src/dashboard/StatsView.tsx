import {
  BarChart3,
  BookOpen,
  Brain,
  Flame,
  MessageSquareText,
  Target,
  TrendingUp,
} from "lucide-react";
import { GoalsView } from "../goals/GoalsView";
import { LinguisticsView, type LinguisticsTab } from "../linguistics/LinguisticsView";
import type { AppServices } from "../services/types";
import { DashboardView } from "./DashboardView";

export type StatsTabId =
  | "overview"
  | "goals"
  | "vocab"
  | "sentences"
  | "kanji"
  | "novelty"
  | "anki";

interface StatsViewProps {
  services: AppServices;
  refreshNonce?: number;
  activeSubTab: StatsTabId;
  onSubTabChange: (tab: StatsTabId) => void;
}

const STATS_TABS: Array<{
  id: StatsTabId;
  label: string;
  heading: string;
  icon: typeof BarChart3;
}> = [
  { id: "overview", label: "Overview", heading: "Stats — Overview", icon: BarChart3 },
  { id: "goals", label: "Goals", heading: "Stats — Goals", icon: Target },
  {
    id: "vocab",
    label: "Vocab",
    heading: "Stats — Vocab & Comprehension",
    icon: Brain,
  },
  {
    id: "sentences",
    label: "Sentences",
    heading: "Stats — Sentences",
    icon: MessageSquareText,
  },
  { id: "kanji", label: "Kanji", heading: "Stats — Kanji", icon: BookOpen },
  { id: "novelty", label: "Novelty", heading: "Stats — Novelty", icon: TrendingUp },
  { id: "anki", label: "Anki Stats", heading: "Stats — Anki Stats", icon: Flame },
];

export function StatsView({
  services,
  refreshNonce = 0,
  activeSubTab,
  onSubTabChange,
}: StatsViewProps) {
  const currentTab = STATS_TABS.find((t) => t.id === activeSubTab) ?? STATS_TABS[0];

  const handleLinguisticsTabChange = (tab: LinguisticsTab) => {
    if (tab === "all" || tab === "leeches" || tab === "vocab") {
      onSubTabChange("vocab");
      return;
    }
    onSubTabChange(tab);
  };

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto max-w-7xl space-y-5 px-4 pt-6 pb-8 sm:px-6">
        <div className="space-y-4">
          <h1 className="text-center text-2xl font-bold tracking-tight text-[var(--m3-on-surface)]">
            {currentTab.heading}
          </h1>

          <div className="mx-auto max-w-6xl rounded-2xl border border-[var(--m3-outline-variant)]/70 bg-[var(--m3-surface-low)] px-3 py-2.5 shadow-sm">
            <nav
              aria-label="Stats sections"
              className="flex items-center gap-2 overflow-x-auto whitespace-nowrap sm:justify-center"
            >
              {STATS_TABS.map((tab) => {
                const Icon = tab.icon;
                const isActive = activeSubTab === tab.id;
                return (
                  <button
                    key={tab.id}
                    type="button"
                    data-active={isActive}
                    onClick={() => onSubTabChange(tab.id)}
                    className={`inline-flex shrink-0 items-center gap-1.5 rounded-xl px-4 py-2 text-xs font-semibold transition cursor-pointer ${
                      isActive
                        ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)] ring-1 ring-[var(--m3-primary)]/40"
                        : "bg-[var(--m3-surface-high)] text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-highest)] hover:text-[var(--m3-on-surface)]"
                    }`}
                  >
                    <Icon className="h-3.5 w-3.5" />
                    <span>{tab.label}</span>
                  </button>
                );
              })}
            </nav>
          </div>
        </div>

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
  );
}
