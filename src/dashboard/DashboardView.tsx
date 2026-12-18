import { useCallback, useEffect, useState } from "react";
import { Activity, BookOpen, Flame, Loader2, Play, Plus, Radio } from "lucide-react";
import { CoverImage } from "../library/CoverImage";
import {
  computePercentComplete,
  formatUnitProgressSummary,
  getMediaBadgeLabel,
} from "../reader/progress";
import type {
  AppServices,
  ContinueImmersionEntry,
  DashboardFilterRequest,
  DashboardRangeResponse,
  DashboardSnapshot,
  GoalWithProgress,
  LiveStatsSnapshot,
  MediaCategory,
  RangeBucket,
  RangeGroupBy,
  WorkSummary,
} from "../services/types";
import { ActivityFlowChart, CATEGORY_THEME_COLORS } from "./ActivityFlowChart";
import {
  CATEGORIES,
  formatDuration,
  formatHours,
  formatWorkSpeed,
  shiftIsoDate,
  todayIsoDate,
} from "./formatters";
import { HeatmapCard } from "./HeatmapCard";
import { QuickLogModal } from "./QuickLogModal";
import { RecentSessionsCard } from "./RecentSessionsCard";
import { RhythmCards } from "./RhythmCards";

interface DashboardViewProps {
  services: AppServices;
  refreshNonce?: number;
  onOpenReader?: (workUid: string, unitUid: string) => void;
}

function defaultStartForBucket(endDate: string, bucket: RangeBucket): string {
  switch (bucket) {
    case "day":
      return shiftIsoDate(endDate, -29);
    case "week":
      return shiftIsoDate(endDate, -83);
    case "month":
      return shiftIsoDate(endDate, -364);
    case "year":
      return "2000-01-01";
  }
}

export function DashboardView({
  services,
  refreshNonce = 0,
  onOpenReader,
}: DashboardViewProps) {
  const [snapshot, setSnapshot] = useState<DashboardSnapshot | null>(null);
  const [live, setLive] = useState<LiveStatsSnapshot | null>(null);
  const [range, setRange] = useState<DashboardRangeResponse | null>(null);
  const [works, setWorks] = useState<WorkSummary[]>([]);
  const [primaryGoal, setPrimaryGoal] = useState<GoalWithProgress | null>(null);
  const [continueEntries, setContinueEntries] = useState<ContinueImmersionEntry[]>([]);

  const [bucket, setBucket] = useState<RangeBucket>("day");
  const [groupBy, setGroupBy] = useState<RangeGroupBy>("category");
  const [categoryFilter, setCategoryFilter] = useState<MediaCategory | "All">("All");
  const [subcategoryFilter, setSubcategoryFilter] = useState<string>("");
  const [showQuickLog, setShowQuickLog] = useState(false);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const loadAll = useCallback(async () => {
    setError(null);
    try {
      const filter: DashboardFilterRequest | undefined =
        categoryFilter !== "All" || subcategoryFilter.trim()
          ? {
              category: categoryFilter === "All" ? null : categoryFilter,
              subcategory: subcategoryFilter.trim() || null,
            }
          : undefined;
      const [snap, liveSnap, libSnap, goalsList, contList] = await Promise.all([
        services.getDashboardSnapshot(filter),
        services.getLiveStats(),
        services.getLibrarySnapshot({ includeArchived: true }),
        services.listGoals().catch(() => [] as GoalWithProgress[]),
        services.listContinueImmersion(6).catch(() => [] as ContinueImmersionEntry[]),
      ]);
      const endDate = snap.today.logicalDate || todayIsoDate();
      const startDate = defaultStartForBucket(endDate, bucket);
      const rangeRes = await services.getDashboardRange({
        startDate,
        endDate,
        bucket,
        groupBy,
        category: filter?.category ?? null,
        subcategory: filter?.subcategory ?? null,
      });
      setSnapshot(snap);
      setLive(liveSnap);
      setRange(rangeRes);
      setWorks(libSnap.works);
      setPrimaryGoal(goalsList.find((g) => g.percentComplete < 100) ?? goalsList[0] ?? null);
      setContinueEntries(contList);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [services, bucket, groupBy, categoryFilter, subcategoryFilter]);

  useEffect(() => {
    void loadAll();
  }, [loadAll, refreshNonce]);

  useEffect(() => {
    let unsub: (() => void) | null = null;
    let active = true;
    let lastRefreshMs = 0;
    void services
      .subscribeLiveStats((nextLive) => {
        if (!active) return;
        setLive(nextLive);
        const now = Date.now();
        if (now - lastRefreshMs >= 3000) {
          lastRefreshMs = now;
          void services
            .getDashboardSnapshot()
            .then((snap) => {
              if (active) setSnapshot(snap);
            })
            .catch(() => {});
        }
      })
      .then((fn) => {
        if (active) {
          unsub = fn;
        } else {
          fn();
        }
      });
    return () => {
      active = false;
      if (unsub) unsub();
    };
  }, [services]);

  const handleDeleteSession = async (uid: string) => {
    setError(null);
    try {
      await services.deleteSession(uid);
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  if (loading && !snapshot) {
    return (
      <div className="flex h-full items-center justify-center gap-2 text-sm text-[var(--text-secondary)]">
        <Loader2 className="h-4 w-4 animate-spin" />
        Loading immersion dashboard...
      </div>
    );
  }

  const today = snapshot?.today;
  const todayImmersion =
    live && today && live.logicalDate === today.logicalDate
      ? Math.max(today.totalImmersionSeconds, live.todayTotalImmersionSeconds)
      : (today?.totalImmersionSeconds ?? 0);
  const todayChars =
    live && today && live.logicalDate === today.logicalDate
      ? Math.max(today.totalCharacters, live.todayTotalCharacters)
      : (today?.totalCharacters ?? 0);
  const todayMined =
    live && today && live.logicalDate === today.logicalDate
      ? Math.max(today.cardsMined, live.todayCardsMined)
      : (today?.cardsMined ?? 0);
  const todayLookups =
    live && today && live.logicalDate === today.logicalDate
      ? Math.max(today.lookupsCount, live.todayLookupsCount)
      : (today?.lookupsCount ?? 0);

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto max-w-6xl space-y-5 p-6">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold tracking-tight text-[var(--m3-on-surface)]">
              Immersion Dashboard
            </h1>
            <p className="text-xs text-[var(--m3-on-surface-variant)]">
              Logical day {today?.logicalDate ?? todayIsoDate()} · Dual-time accounting &amp; category/subcategory speeds
            </p>
          </div>

          <button
            type="button"
            onClick={() => setShowQuickLog(true)}
            className="m3-fab inline-flex items-center gap-1.5 px-4 py-2.5 text-xs font-semibold cursor-pointer"
          >
            <Plus className="h-4 w-4" />
            Log Session
          </button>
        </div>

        {/* Category & Subcategory Filter Bar */}
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-1.5 text-xs">
            {(["All", ...CATEGORIES] as const).map((cat) => (
              <button
                key={cat}
                type="button"
                onClick={() => setCategoryFilter(cat)}
                className={`rounded-full px-3.5 py-1.5 font-medium transition cursor-pointer ${
                  categoryFilter === cat
                    ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                    : "bg-[var(--m3-surface-high)] text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                }`}
              >
                {cat}
              </button>
            ))}
          </div>
          <div className="flex items-center gap-2">
            <select
              value={subcategoryFilter}
              onChange={(e) => setSubcategoryFilter(e.target.value)}
              className="rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] px-3 py-1.5 text-xs text-[var(--m3-on-surface)]"
            >
              <option value="">All Subcategories</option>
              {Array.from(
                new Set(
                  works
                    .filter((w) => categoryFilter === "All" || w.category === categoryFilter)
                    .map((w) => w.subcategory)
                    .filter(Boolean),
                ),
              )
                .sort()
                .map((sub) => (
                  <option key={sub} value={sub}>
                    {sub}
                  </option>
                ))}
            </select>
            {(categoryFilter !== "All" || subcategoryFilter !== "") && (
              <button
                type="button"
                onClick={() => {
                  setCategoryFilter("All");
                  setSubcategoryFilter("");
                }}
                className="rounded-full px-2.5 py-1 text-[11px] font-medium text-[var(--m3-primary)] hover:bg-[var(--m3-primary-container)]/40 cursor-pointer"
              >
                Reset
              </button>
            )}
          </div>
        </div>

        {error && (
          <div className="m3-card-12 bg-[var(--m3-error)]/15 px-4 py-2.5 text-xs text-[var(--m3-error)]">
            {error}
          </div>
        )}

        {/* Active Live Session Banner */}
        {live?.activeSessionUid && (
          <div className="animate-pop-spring m3-card-20 flex flex-wrap items-center justify-between gap-3 bg-[var(--m3-primary-container)] px-5 py-3.5 text-xs text-[var(--m3-on-primary-container)]">
            <div className="flex flex-wrap items-center gap-2">
              <Radio className="h-4 w-4 animate-pulse text-[var(--m3-primary)]" />
              <span className="font-semibold">
                Live: {live.activeWorkTitle}
              </span>
              {live.activeUnitLabel && (
                <span className="rounded-full bg-[var(--m3-surface-lowest)]/40 px-2 py-0.5 text-[11px] font-medium">
                  {live.activeUnitLabel}
                </span>
              )}
              {live.activeCategory && (
                <span className="rounded-full bg-[var(--m3-surface-lowest)]/40 px-2 py-0.5 text-[11px] font-medium">
                  {live.activeCategory}
                  {live.activeSubcategory ? ` · ${live.activeSubcategory}` : ""}
                </span>
              )}
              {live.activeWorkCategory &&
                live.activeCategory &&
                live.activeWorkCategory !== live.activeCategory && (
                  <span className="rounded-full bg-[var(--m3-warning)]/20 px-2 py-0.5 text-[10px] font-semibold text-[var(--m3-warning)]">
                    Override ({live.activeWorkCategory} → {live.activeCategory})
                  </span>
                )}
            </div>
            <div className="m3-display-num flex flex-wrap items-center gap-4">
              <span>Active: {formatDuration(live.activeReadingSeconds)}</span>
              <span>Lookup: {formatDuration(live.lookupSeconds)}</span>
              <span>{live.charactersRead.toLocaleString()} chars</span>
              {live.activeCategory && (
                <span className="font-semibold">
                  {formatWorkSpeed(
                    live.activeCategory,
                    live.activeSubcategory ?? "",
                    live.liveCph,
                    live.livePph,
                    live.mediaDurationSeconds > 1
                      ? (live.activeReadingSeconds + live.lookupSeconds) /
                          live.mediaDurationSeconds
                      : 0,
                  )}
                </span>
              )}
            </div>
          </div>
        )}

        {/* Continue Immersion Strip */}
        {(() => {
          const filteredContinue = continueEntries.filter((entry) => {
            if (categoryFilter !== "All" && entry.category !== categoryFilter) {
              return false;
            }
            if (
              subcategoryFilter.trim() &&
              entry.subcategory.trim().toLowerCase() !==
                subcategoryFilter.trim().toLowerCase()
            ) {
              return false;
            }
            return true;
          });
          if (filteredContinue.length === 0) return null;
          return (
            <section className="space-y-2.5">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-[var(--m3-on-surface-variant)]">
                  <BookOpen className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                  <span>Continue Immersion</span>
                </div>
                <span className="text-[11px] text-[var(--m3-on-surface-variant)]">
                  Click any card to resume in ReaderShell
                </span>
              </div>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
                {filteredContinue.map((entry) => {
                  const pct = computePercentComplete(entry.progress);
                  const summary = formatUnitProgressSummary(
                    entry.progress,
                    entry.category,
                    entry.subcategory,
                  );
                  const badge = getMediaBadgeLabel(entry.unit.mediaAssetUri);
                  return (
                    <button
                      key={entry.unit.uid}
                      type="button"
                      onClick={() =>
                        onOpenReader?.(entry.workUid, entry.unit.uid)
                      }
                      className="m3-card-20 group flex items-center gap-3.5 border border-[var(--m3-outline-variant)]/70 p-3.5 text-left transition hover:border-[var(--m3-primary)]/60 hover:bg-[var(--m3-surface-high)] cursor-pointer"
                    >
                      <CoverImage
                        services={services}
                        sha256={entry.coverBlobSha256}
                        title={entry.workTitle}
                        className="h-16 w-12 shrink-0 rounded-xl shadow"
                      />
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center justify-between gap-2">
                          <span className="truncate text-sm font-bold text-[var(--m3-on-surface)]">
                            {entry.workTitle}
                          </span>
                          {badge && (
                            <span className="shrink-0 rounded-full bg-[var(--m3-primary-container)] px-2 py-0.5 text-[10px] font-bold uppercase text-[var(--m3-on-primary-container)]">
                              {badge}
                            </span>
                          )}
                        </div>
                        <div className="mt-0.5 truncate text-xs text-[var(--m3-on-surface-variant)]">
                          {entry.unit.numberLabel ? `#${entry.unit.numberLabel} · ` : ""}
                          {entry.unit.title || entry.unit.unitKind}
                        </div>
                        <div className="mt-2 flex items-center gap-2">
                          <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--m3-surface-highest)]">
                            <div
                              className="h-full rounded-full bg-[var(--m3-primary)] transition-all"
                              style={{ width: `${Math.max(4, Math.round(pct))}%` }}
                            />
                          </div>
                          <span className="shrink-0 font-mono text-[11px] font-semibold text-[var(--m3-primary)]">
                            {summary ?? `${Math.round(pct)}%`}
                          </span>
                        </div>
                      </div>
                      <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)] transition group-hover:scale-105">
                        <Play className="h-3.5 w-3.5" />
                      </div>
                    </button>
                  );
                })}
              </div>
            </section>
          );
        })()}

        {/* Today & All-Time Hero Bento */}
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
          <div className="m3-card-28 flex items-center justify-between gap-4 p-6 lg:col-span-5">
            <div>
              <div className="flex items-center gap-1.5 text-xs font-medium text-[var(--m3-on-surface-variant)]">
                <Activity className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                <span>Today&apos;s Immersion</span>
              </div>
              <div className="m3-display-num mt-2 text-3xl font-bold text-[var(--m3-on-surface)]">
                {formatDuration(todayImmersion)}
              </div>
              <div className="mt-1.5 text-xs text-[var(--m3-on-surface-variant)]">
                All-time: {formatHours(snapshot?.allTimeImmersionSeconds ?? 0)}
                {today && today.lookupSeconds > 0
                  ? ` · ${formatDuration(today.lookupSeconds)} lookup`
                  : ""}
              </div>
              {primaryGoal && (
                <div className="mt-3 inline-flex items-center gap-2 rounded-full bg-[var(--m3-surface-high)] px-3 py-1 text-[11px] text-[var(--m3-on-surface)]">
                  <span className="h-2 w-2 rounded-full bg-[var(--m3-primary)]" />
                  <span className="max-w-[180px] truncate">{primaryGoal.name}</span>
                  <span className="m3-display-num font-semibold text-[var(--m3-primary)]">
                    {Math.round(primaryGoal.percentComplete)}%
                  </span>
                </div>
              )}
            </div>

            {/* Radial Goal Progress Ring */}
            <div className="relative flex h-24 w-24 shrink-0 items-center justify-center">
              <svg viewBox="0 0 88 88" className="h-24 w-24 -rotate-90">
                <circle
                  cx={44}
                  cy={44}
                  r={36}
                  fill="none"
                  stroke="var(--m3-surface-highest)"
                  strokeWidth={8}
                />
                <circle
                  cx={44}
                  cy={44}
                  r={36}
                  fill="none"
                  stroke="var(--m3-primary)"
                  strokeWidth={8}
                  strokeLinecap="round"
                  strokeDasharray={2 * Math.PI * 36}
                  strokeDashoffset={
                    2 *
                    Math.PI *
                    36 *
                    (1 - Math.min(1, Math.max(0.04, (primaryGoal?.percentComplete ?? 0) / 100)))
                  }
                />
              </svg>
              <div className="m3-display-num absolute text-center text-sm font-bold text-[var(--m3-on-surface)]">
                {primaryGoal ? `${Math.round(primaryGoal.percentComplete)}%` : "0%"}
              </div>
            </div>
          </div>

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-3 lg:col-span-7">
            <div className="m3-card-28 flex flex-col justify-between p-5">
              <div className="text-xs font-medium text-[var(--m3-on-surface-variant)]">
                Today&apos;s Volume
              </div>
              <div className="m3-display-num mt-2 text-2xl font-bold text-[var(--m3-on-surface)]">
                {todayChars.toLocaleString()}
                <span className="ml-1 text-xs font-normal text-[var(--m3-on-surface-variant)]">
                  chars
                </span>
              </div>
              <div className="mt-1 text-xs text-[var(--m3-on-surface-variant)]">
                All-time: {(snapshot?.allTimeCharacters ?? 0).toLocaleString()} chars
              </div>
            </div>

            <div className="m3-card-28 flex flex-col justify-between p-5">
              <div className="text-xs font-medium text-[var(--m3-on-surface-variant)]">
                Mining &amp; Lookups
              </div>
              <div className="m3-display-num mt-2 text-2xl font-bold text-[var(--m3-on-surface)]">
                {todayMined}
                <span className="ml-1 text-xs font-normal text-[var(--m3-on-surface-variant)]">
                  mined
                </span>
              </div>
              <div className="mt-1 text-xs text-[var(--m3-on-surface-variant)]">
                {todayLookups} lookups today · {snapshot?.allTimeCardsMined ?? 0} total mined
              </div>
            </div>

            <div className="m3-card-28 flex flex-col justify-between p-5">
              <div className="flex items-center justify-between text-xs font-medium text-[var(--m3-on-surface-variant)]">
                <span>Daily Streak</span>
                <Flame className="h-3.5 w-3.5 text-[var(--m3-warning)]" />
              </div>
              <div className="m3-display-num mt-2 text-2xl font-bold text-[var(--m3-on-surface)]">
                {snapshot?.streaks.currentStreakDays ?? 0}d
              </div>
              <div className="mt-1 text-xs text-[var(--m3-on-surface-variant)]">
                Longest: {snapshot?.streaks.longestStreakDays ?? 0}d ·{" "}
                {snapshot?.streaks.activeDaysTotal ?? 0} active days
              </div>
            </div>
          </div>
        </div>

        {/* Category-Isolated Today Speeds & Immersion */}
        {today && (
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            <button
              type="button"
              onClick={() =>
                setCategoryFilter((prev) => (prev === "Watching" ? "All" : "Watching"))
              }
              className={`m3-card-20 px-4 py-3.5 text-left text-xs transition cursor-pointer ${
                categoryFilter === "Watching" ? "ring-2 ring-[var(--m3-primary)]" : ""
              }`}
            >
              <div className="flex items-center justify-between text-[var(--m3-on-surface-variant)]">
                <span className="inline-flex items-center gap-1.5">
                  <svg viewBox="0 0 8 8" className="h-2 w-2 shrink-0" aria-hidden="true">
                    <circle cx="4" cy="4" r="4" fill={CATEGORY_THEME_COLORS.Watching} />
                  </svg>
                  Watching
                </span>
                <span className="m3-display-num font-medium">
                  {formatDuration(today.watchingImmersionSeconds)}
                </span>
              </div>
              <div className="m3-display-num mt-1 text-base font-semibold text-[var(--m3-on-surface)]">
                {formatWorkSpeed("Watching", "Anime", 0, 0, today.watchingStudyRatio)}
              </div>
            </button>

            <button
              type="button"
              onClick={() =>
                setCategoryFilter((prev) => (prev === "Listening" ? "All" : "Listening"))
              }
              className={`m3-card-20 px-4 py-3.5 text-left text-xs transition cursor-pointer ${
                categoryFilter === "Listening" ? "ring-2 ring-[var(--m3-primary)]" : ""
              }`}
            >
              <div className="flex items-center justify-between text-[var(--m3-on-surface-variant)]">
                <span className="inline-flex items-center gap-1.5">
                  <svg viewBox="0 0 8 8" className="h-2 w-2 shrink-0" aria-hidden="true">
                    <circle cx="4" cy="4" r="4" fill={CATEGORY_THEME_COLORS.Listening} />
                  </svg>
                  Listening
                </span>
                <span className="m3-display-num font-medium">
                  {formatDuration(today.listeningImmersionSeconds)}
                </span>
              </div>
              <div className="m3-display-num mt-1 text-base font-semibold text-[var(--m3-on-surface)]">
                {formatWorkSpeed("Listening", "Podcast", 0, 0, today.listeningStudyRatio)}
              </div>
            </button>

            <button
              type="button"
              onClick={() =>
                setCategoryFilter((prev) => (prev === "Reading" ? "All" : "Reading"))
              }
              className={`m3-card-20 px-4 py-3.5 text-left text-xs transition cursor-pointer ${
                categoryFilter === "Reading" ? "ring-2 ring-[var(--m3-primary)]" : ""
              }`}
            >
              <div className="flex items-center justify-between text-[var(--m3-on-surface-variant)]">
                <span className="inline-flex items-center gap-1.5">
                  <svg viewBox="0 0 8 8" className="h-2 w-2 shrink-0" aria-hidden="true">
                    <circle cx="4" cy="4" r="4" fill={CATEGORY_THEME_COLORS.Reading} />
                  </svg>
                  Reading
                </span>
                <span className="m3-display-num font-medium">
                  {formatDuration(today.readingImmersionSeconds)}
                </span>
              </div>
              <div className="m3-display-num mt-1 text-sm font-semibold text-[var(--m3-on-surface)]">
                Prose: {formatWorkSpeed("Reading", "Light Novel", today.readingProseCph, 0, 0)}
              </div>
              <div className="m3-display-num mt-0.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                Manga: {formatWorkSpeed("Reading", "Manga", today.readingMangaCph, today.readingMangaPph, 0)}
              </div>
            </button>

            <button
              type="button"
              onClick={() =>
                setCategoryFilter((prev) => (prev === "Playing" ? "All" : "Playing"))
              }
              className={`m3-card-20 px-4 py-3.5 text-left text-xs transition cursor-pointer ${
                categoryFilter === "Playing" ? "ring-2 ring-[var(--m3-primary)]" : ""
              }`}
            >
              <div className="flex items-center justify-between text-[var(--m3-on-surface-variant)]">
                <span className="inline-flex items-center gap-1.5">
                  <svg viewBox="0 0 8 8" className="h-2 w-2 shrink-0" aria-hidden="true">
                    <circle cx="4" cy="4" r="4" fill={CATEGORY_THEME_COLORS.Playing} />
                  </svg>
                  Playing
                </span>
                <span className="m3-display-num font-medium">
                  {formatDuration(today.playingImmersionSeconds)}
                </span>
              </div>
              <div className="m3-display-num mt-1 text-sm font-semibold text-[var(--m3-on-surface)]">
                VN: {formatWorkSpeed("Playing", "Visual Novel", today.playingVnCph, 0, 0)}
              </div>
              <div className="m3-display-num mt-0.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                Games: {formatDuration(today.playingGameImmersionSeconds)}
              </div>
            </button>
          </div>
        )}

        <HeatmapCard cells={snapshot?.heatmap ?? []} />

        <ActivityFlowChart
          range={range}
          bucket={bucket}
          groupBy={groupBy}
          onBucketChange={setBucket}
          onGroupByChange={setGroupBy}
        />

        <RhythmCards
          hourly={snapshot?.hourlyRhythm ?? []}
          weekday={snapshot?.weekdayRhythm ?? []}
        />

        <RecentSessionsCard
          sessions={snapshot?.recentSessions ?? []}
          onDelete={(uid) => void handleDeleteSession(uid)}
        />
      </div>

      {showQuickLog && (
        <QuickLogModal
          services={services}
          works={works}
          defaultDate={snapshot?.today.logicalDate}
          onLogged={() => void loadAll()}
          onClose={() => setShowQuickLog(false)}
        />
      )}
    </div>
  );
}
