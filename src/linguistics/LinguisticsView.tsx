import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Cpu, Loader2, RefreshCw } from "lucide-react";
import type {
  AppServices,
  ComprehensionSummary,
  KanjiSortPreset,
  LinguisticsSnapshot,
  SentenceReadabilityBucket,
  WorkSummary,
} from "../services/types";
import { AnkiAnalyticsPanel } from "./AnkiAnalyticsPanel";
import { ComprehensionPanel } from "./ComprehensionPanel";
import { GsmImportModal } from "./GsmImportModal";
import { KanjiGridPanel } from "./KanjiGridPanel";
import { MiningCandidatesPanel } from "./MiningCandidatesPanel";
import { NoveltyDensityPanel } from "./NoveltyDensityPanel";
import { SentenceCleanupModal } from "./SentenceCleanupModal";
import {
  SentenceContextDrawer,
  type SentenceDrawerFilter,
} from "./SentenceContextDrawer";
import {
  SentenceCorpusBrowser,
  type SentenceExplorerDeepLink,
} from "./SentenceCorpusBrowser";

interface LinguisticsViewProps {
  services: AppServices;
  refreshNonce?: number;
  activeSubTab?: LinguisticsTab;
  onSubTabChange?: (tab: LinguisticsTab) => void;
  embeddedInStats?: boolean;
}

export type LinguisticsTab =
  | "all"
  | "vocab"
  | "sentences"
  | "leeches"
  | "kanji"
  | "novelty"
  | "anki";

interface LinguisticsSectionScope {
  needsSnapshot: boolean;
  needsComprehension: boolean;
  includeKanji: boolean;
  includeNovelty: boolean;
  includeMining: boolean;
  includeAnki: boolean;
  includeLookupDensity: boolean;
}

interface LinguisticsServiceCache {
  works: WorkSummary[] | null;
  worksInFlight: Promise<WorkSummary[]> | null;
  snapshots: Map<string, LinguisticsSnapshot>;
  comprehension: Map<string, ComprehensionSummary>;
  untokenizedCount: number | null;
  generation: number;
  lastRefreshNonce: number;
}

const linguisticsCacheByServices = new WeakMap<
  AppServices,
  LinguisticsServiceCache
>();

function getLinguisticsCache(
  services: AppServices,
  refreshNonce: number,
): LinguisticsServiceCache {
  let cache = linguisticsCacheByServices.get(services);
  if (!cache) {
    cache = {
      works: null,
      worksInFlight: null,
      snapshots: new Map(),
      comprehension: new Map(),
      untokenizedCount: null,
      generation: 0,
      lastRefreshNonce: refreshNonce,
    };
    linguisticsCacheByServices.set(services, cache);
  } else if (cache.lastRefreshNonce !== refreshNonce) {
    cache.works = null;
    cache.worksInFlight = null;
    cache.snapshots.clear();
    cache.comprehension.clear();
    cache.generation += 1;
    cache.lastRefreshNonce = refreshNonce;
  }
  return cache;
}

function getSectionScope(tab: LinguisticsTab): LinguisticsSectionScope {
  switch (tab) {
    case "sentences":
      return {
        needsSnapshot: false,
        needsComprehension: false,
        includeKanji: false,
        includeNovelty: false,
        includeMining: false,
        includeAnki: false,
        includeLookupDensity: false,
      };
    case "vocab":
      return {
        needsSnapshot: true,
        needsComprehension: true,
        includeKanji: true,
        includeNovelty: true,
        includeMining: true,
        includeAnki: false,
        includeLookupDensity: true,
      };
    case "anki":
      return {
        needsSnapshot: true,
        needsComprehension: false,
        includeKanji: false,
        includeNovelty: false,
        includeMining: false,
        includeAnki: true,
        includeLookupDensity: false,
      };
    case "leeches":
      return {
        needsSnapshot: true,
        needsComprehension: false,
        includeKanji: false,
        includeNovelty: false,
        includeMining: true,
        includeAnki: false,
        includeLookupDensity: false,
      };
    case "kanji":
      return {
        needsSnapshot: true,
        needsComprehension: false,
        includeKanji: true,
        includeNovelty: false,
        includeMining: false,
        includeAnki: false,
        includeLookupDensity: false,
      };
    case "novelty":
      return {
        needsSnapshot: true,
        needsComprehension: false,
        includeKanji: false,
        includeNovelty: true,
        includeMining: false,
        includeAnki: false,
        includeLookupDensity: true,
      };
    default:
      return {
        needsSnapshot: true,
        needsComprehension: true,
        includeKanji: true,
        includeNovelty: true,
        includeMining: true,
        includeAnki: true,
        includeLookupDensity: true,
      };
  }
}

function buildSnapshotCacheKey(
  tab: LinguisticsTab,
  workUid: string,
  minLookups: number,
  bucketChars: number,
): string {
  switch (tab) {
    case "anki":
    case "kanji":
      return `${tab}|${workUid}`;
    case "leeches":
      return `${tab}|${workUid}|${minLookups}`;
    case "novelty":
      return `${tab}|${workUid}|${bucketChars}`;
    default:
      return `${tab}|${workUid}|${minLookups}|${bucketChars}`;
  }
}

function buildComprehensionCacheKey(
  workUid: string,
  familiarityMinOccurrences: number | null,
): string {
  return `${workUid}|${familiarityMinOccurrences ?? "anki"}`;
}

export function LinguisticsView({
  services,
  refreshNonce = 0,
  activeSubTab,
  onSubTabChange,
  embeddedInStats = false,
}: LinguisticsViewProps) {
  const cache = getLinguisticsCache(services, refreshNonce);

  const [subTab, setSubTab] = useState<LinguisticsTab>("all");
  const effectiveSubTab = activeSubTab ?? subTab;
  const setEffectiveSubTab = useCallback(
    (nextTab: LinguisticsTab) => {
      setSubTab(nextTab);
      onSubTabChange?.(nextTab);
    },
    [onSubTabChange],
  );
  const [workUid, setWorkUid] = useState<string>("");
  const [minLookups, setMinLookups] = useState<number>(1);
  const [kanjiSort, setKanjiSort] = useState<KanjiSortPreset>("global_frequency");
  const [bucketChars, setBucketChars] = useState<10000 | 25000 | 50000 | 100000>(10000);
  const [familiarityMinOccurrences, setFamiliarityMinOccurrences] = useState<number | null>(null);

  const scope = useMemo(() => getSectionScope(effectiveSubTab), [effectiveSubTab]);
  const snapshotKey = buildSnapshotCacheKey(
    effectiveSubTab,
    workUid,
    minLookups,
    bucketChars,
  );
  const compKey = buildComprehensionCacheKey(workUid, familiarityMinOccurrences);

  const [loadedSnapshot, setLoadedSnapshot] = useState<{
    key: string;
    section: LinguisticsTab;
    data: LinguisticsSnapshot;
  } | null>(() => {
    if (!scope.needsSnapshot) return null;
    const hit = cache.snapshots.get(snapshotKey);
    return hit ? { key: snapshotKey, section: effectiveSubTab, data: hit } : null;
  });
  const [loadedComprehension, setLoadedComprehension] = useState<{
    key: string;
    data: ComprehensionSummary;
  } | null>(() => {
    if (!scope.needsComprehension) return null;
    const hit = cache.comprehension.get(compKey);
    return hit ? { key: compKey, data: hit } : null;
  });
  const [works, setWorks] = useState<WorkSummary[]>(() => cache.works ?? []);
  const [untokenizedCount, setUntokenizedCount] = useState<number | null>(
    () => cache.untokenizedCount,
  );
  const [comprehensionLoading, setComprehensionLoading] = useState(
    () => scope.needsComprehension && !cache.comprehension.has(compKey),
  );
  const [backfilling, setBackfilling] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const [reloadVersion, setReloadVersion] = useState(0);
  const [corpusRefreshTick, setCorpusRefreshTick] = useState(0);
  const [deepLink, setDeepLink] = useState<SentenceExplorerDeepLink | null>(null);
  const [drawerFilter, setDrawerFilter] = useState<SentenceDrawerFilter | null>(null);
  const [showGsmImport, setShowGsmImport] = useState(false);
  const [showCleanup, setShowCleanup] = useState(false);

  const snapshotSeqRef = useRef(0);
  const compSeqRef = useRef(0);

  const invalidateCache = useCallback(
    (clearWorks = false) => {
      const currentCache = getLinguisticsCache(services, refreshNonce);
      currentCache.snapshots.clear();
      currentCache.comprehension.clear();
      if (clearWorks) {
        currentCache.works = null;
        currentCache.worksInFlight = null;
      }
      currentCache.generation += 1;
      setReloadVersion((v) => v + 1);
    },
    [services, refreshNonce],
  );

  // Effect 1: Lightweight cached works list (never blocks Sentences mounting)
  useEffect(() => {
    const currentCache = getLinguisticsCache(services, refreshNonce);
    if (currentCache.works !== null) {
      setWorks(currentCache.works);
      return;
    }

    let cancelled = false;
    const gen = currentCache.generation;
    const promise =
      currentCache.worksInFlight ??
      services
        .getLibrarySnapshot({ includeArchived: true })
        .then((lib) => {
          if (currentCache.generation === gen) {
            currentCache.works = lib.works;
          }
          return lib.works;
        })
        .finally(() => {
          if (currentCache.worksInFlight === promise) {
            currentCache.worksInFlight = null;
          }
        });
    currentCache.worksInFlight = promise;

    void promise
      .then((nextWorks) => {
        if (!cancelled && currentCache.generation === gen) {
          setWorks(nextWorks);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
        }
      });

    return () => {
      cancelled = true;
    };
  }, [services, refreshNonce, reloadVersion]);

  // Effect 2: Section-scoped getLinguisticsSnapshot (skipped on Sentences, independent of kanjiSort & familiarityMinOccurrences)
  useEffect(() => {
    if (!scope.needsSnapshot) {
      return;
    }

    const currentCache = getLinguisticsCache(services, refreshNonce);
    const cached = currentCache.snapshots.get(snapshotKey);
    if (cached) {
      setLoadedSnapshot({
        key: snapshotKey,
        section: effectiveSubTab,
        data: cached,
      });
      setUntokenizedCount(cached.untokenizedEventsCount);
      return;
    }

    const seq = ++snapshotSeqRef.current;
    const gen = currentCache.generation;
    setError(null);

    void services
      .getLinguisticsSnapshot({
        workUid: workUid || null,
        minLookups,
        noveltyBucketChars: bucketChars,
        includeKanji: scope.includeKanji,
        includeNovelty: scope.includeNovelty,
        includeMining: scope.includeMining,
        includeAnki: scope.includeAnki,
        includeLookupDensity: scope.includeLookupDensity,
      })
      .then((snap) => {
        if (currentCache.generation === gen) {
          currentCache.snapshots.set(snapshotKey, snap);
          currentCache.untokenizedCount = snap.untokenizedEventsCount;
        }
        if (snapshotSeqRef.current !== seq) return;
        setLoadedSnapshot({
          key: snapshotKey,
          section: effectiveSubTab,
          data: snap,
        });
        setUntokenizedCount(snap.untokenizedEventsCount);
      })
      .catch((err) => {
        if (snapshotSeqRef.current !== seq) return;
        setError(err instanceof Error ? err.message : String(err));
      });
  }, [
    services,
    refreshNonce,
    reloadVersion,
    effectiveSubTab,
    scope,
    snapshotKey,
    workUid,
    minLookups,
    bucketChars,
  ]);

  // Effect 3: Decoupled getComprehensionSummary (only Vocab / All, refetches independently on familiarityMinOccurrences)
  useEffect(() => {
    if (!scope.needsComprehension) {
      setComprehensionLoading(false);
      return;
    }

    const currentCache = getLinguisticsCache(services, refreshNonce);
    const cached = currentCache.comprehension.get(compKey);
    if (cached) {
      setLoadedComprehension({ key: compKey, data: cached });
      setComprehensionLoading(false);
      return;
    }

    const seq = ++compSeqRef.current;
    const gen = currentCache.generation;
    setComprehensionLoading(true);

    void services
      .getComprehensionSummary({
        workUid: workUid || null,
        familiarityMinOccurrences,
      })
      .then((comp) => {
        if (currentCache.generation === gen) {
          currentCache.comprehension.set(compKey, comp);
        }
        if (compSeqRef.current !== seq) return;
        setLoadedComprehension({ key: compKey, data: comp });
      })
      .catch((err) => {
        if (compSeqRef.current !== seq) return;
        setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (compSeqRef.current === seq) {
          setComprehensionLoading(false);
        }
      });
  }, [
    services,
    refreshNonce,
    reloadVersion,
    scope.needsComprehension,
    compKey,
    workUid,
    familiarityMinOccurrences,
  ]);

  const handleCorpusChanged = useCallback(
    (clearWorks = false) => {
      invalidateCache(clearWorks);
      setCorpusRefreshTick((t) => t + 1);
    },
    [invalidateCache],
  );

  const handleBackfill = async () => {
    setBackfilling(true);
    setNotice(null);
    setError(null);
    try {
      const res = await services.runNlpBackfill();
      setNotice(
        `Tokenized ${res.processedEvents} reading events (${res.remainingUntokenized} remaining).`,
      );
      const currentCache = getLinguisticsCache(services, refreshNonce);
      currentCache.untokenizedCount = res.remainingUntokenized;
      setUntokenizedCount(res.remainingUntokenized);
      handleCorpusChanged(false);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBackfilling(false);
    }
  };

  const handleDrilldownBucket = useCallback(
    (bucket: SentenceReadabilityBucket, targetWorkUid?: string | null) => {
      if (targetWorkUid !== undefined) {
        setWorkUid(targetWorkUid ?? "");
      }
      setDeepLink({
        readabilityBucket: bucket,
        nonce: Date.now(),
      });
      setEffectiveSubTab("sentences");
    },
    [setEffectiveSubTab],
  );

  const handleInspectKanji = useCallback(
    (character: string) => {
      setDrawerFilter({
        title: `Kanji 「${character}」`,
        subtitle: "Stored immersion sentences containing this kanji",
        kanjiChar: character,
        workUid: workUid || null,
      });
    },
    [workUid],
  );

  const handleInspectWord = useCallback(
    (headword: string, reading?: string) => {
      setDrawerFilter({
        title: reading && reading !== headword ? `${headword} (${reading})` : headword,
        subtitle: "Stored immersion sentences containing this word",
        wordHeadword: headword,
        wordReading: reading,
        workUid: workUid || null,
      });
    },
    [workUid],
  );

  const selectedWorkCategory =
    works.find((w) => w.uid === workUid)?.category ?? null;

  // Resolve active snapshot/comprehension synchronously from cache so tab switches render with 0 spinner flash
  const cachedSnapshot = scope.needsSnapshot
    ? cache.snapshots.get(snapshotKey) ?? null
    : null;
  const activeSnapshot =
    cachedSnapshot ??
    (scope.needsSnapshot &&
    loadedSnapshot &&
    loadedSnapshot.section === effectiveSubTab
      ? loadedSnapshot.data
      : null);

  const cachedComprehension = scope.needsComprehension
    ? cache.comprehension.get(compKey) ?? null
    : null;
  const activeComprehension =
    cachedComprehension ??
    (scope.needsComprehension && loadedComprehension
      ? loadedComprehension.data
      : null);

  const displayUntokenized =
    activeSnapshot?.untokenizedEventsCount ??
    untokenizedCount ??
    cache.untokenizedCount;

  if (scope.needsSnapshot && !activeSnapshot && !error) {
    return (
      <div className="flex h-full items-center justify-center py-16">
        <Loader2 className="h-6 w-6 animate-spin text-[var(--accent)]" />
      </div>
    );
  }

  return (
    <div className={embeddedInStats ? "" : "h-full overflow-y-auto p-6"}>
      <div className={embeddedInStats ? "space-y-6" : "mx-auto max-w-7xl space-y-6"}>
        <div className="flex flex-wrap items-center justify-between gap-3">
          {embeddedInStats ? (
            <p className="text-xs text-[var(--m3-on-surface-variant)]">
              Full-sentence corpus, i+1 comprehension, lookup leeches, kanji Zipf grid &amp; AnkiConnect mirror
            </p>
          ) : (
            <div>
              <h1 className="text-2xl font-bold tracking-tight text-[var(--m3-on-surface)]">
                Vocabulary, Kanji &amp; Anki Intelligence
              </h1>
              <p className="text-xs text-[var(--m3-on-surface-variant)]">
                Full-sentence corpus, i+1 comprehension, lookup leeches, kanji Zipf grid &amp; AnkiConnect mirror
              </p>
            </div>
          )}

          <div className="flex flex-wrap items-center gap-2">
            {!embeddedInStats && (
              <div className="m3-connected-group text-xs">
              {(
                [
                  ["all", "Overview"],
                  ["sentences", "Sentences"],
                  ["leeches", "Leeches"],
                  ["kanji", "Kanji Grid"],
                  ["novelty", "Novelty"],
                  ["anki", "Anki"],
                ] as Array<[LinguisticsTab, string]>
              ).map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  data-active={effectiveSubTab === id}
                  onClick={() => setEffectiveSubTab(id)}
                  className="m3-connected-btn px-3 py-1.5 font-medium cursor-pointer"
                >
                  {label}
                </button>
              ))}
              </div>
            )}

            <select
              value={workUid}
              onChange={(e) => setWorkUid(e.target.value)}
              className="rounded-full bg-[var(--m3-surface-high)] px-3.5 py-1.5 text-xs text-[var(--m3-on-surface)] outline-none"
            >
              <option value="">All Works</option>
              {works.map((w) => (
                <option key={w.uid} value={w.uid}>
                  {w.title}
                </option>
              ))}
            </select>

            <button
              type="button"
              disabled={backfilling}
              onClick={() => void handleBackfill()}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary-container)] px-3.5 py-1.5 text-xs font-medium text-[var(--m3-on-primary-container)] disabled:opacity-50 cursor-pointer"
            >
              {backfilling ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Cpu className="h-3.5 w-3.5" />
              )}
              {displayUntokenized !== null
                ? `Tokenize Pending (${displayUntokenized})`
                : "Tokenize Pending"}
            </button>

            <button
              type="button"
              onClick={() => handleCorpusChanged(true)}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-surface-high)] px-3.5 py-1.5 text-xs text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-highest)] cursor-pointer"
            >
              <RefreshCw className="h-3.5 w-3.5" />
              Refresh
            </button>
          </div>
        </div>

        {notice && (
          <div className="rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-4 py-2 text-xs text-emerald-300">
            {notice}
          </div>
        )}
        {error && (
          <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-2 text-xs text-rose-300">
            {error}
          </div>
        )}

        {/* Sentences mounts immediately without waiting on getLinguisticsSnapshot or getComprehensionSummary */}
        {effectiveSubTab === "sentences" && (
          <SentenceCorpusBrowser
            services={services}
            works={works}
            selectedWorkUid={workUid}
            onSelectWorkUid={setWorkUid}
            familiarityMinOccurrences={familiarityMinOccurrences}
            onFamiliarityChange={setFamiliarityMinOccurrences}
            deepLink={deepLink}
            refreshTick={corpusRefreshTick}
            onOpenSentenceContext={(sentence) =>
              setDrawerFilter({
                title: sentence.workTitle,
                subtitle: `${sentence.logicalDate}${sentence.unitLabel ? ` · ${sentence.unitLabel}` : ""}`,
                sentenceUid: sentence.uid,
                workUid: sentence.workUid,
              })
            }
            onOpenGsmImport={() => setShowGsmImport(true)}
            onOpenCleanup={() => setShowCleanup(true)}
            onCorpusChanged={() => handleCorpusChanged(false)}
          />
        )}

        {activeSnapshot && effectiveSubTab !== "sentences" && (
          <>
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-6">
              <KpiCard label="Unique Words" value={activeSnapshot.totalUniqueWords.toLocaleString()} />
              <KpiCard label="Unique Kanji" value={activeSnapshot.totalUniqueKanji.toLocaleString()} />
              <KpiCard label="Words in Anki" value={activeSnapshot.wordsInAnki.toLocaleString()} />
              <KpiCard label="Total Lookups" value={activeSnapshot.totalLookups.toLocaleString()} />
              <KpiCard
                label="Lookup → Mined"
                value={`${activeSnapshot.lookupToMinedConversionPct.toFixed(1)}%`}
              />
              <KpiCard
                label="Post-Mining Lookup"
                value={`${activeSnapshot.postMiningRelookupRatePct.toFixed(1)}%`}
              />
            </div>

            {(effectiveSubTab === "all" || effectiveSubTab === "vocab") && (
              <ComprehensionPanel
                summary={activeComprehension}
                loading={comprehensionLoading && !activeComprehension}
                familiarityMinOccurrences={familiarityMinOccurrences}
                onFamiliarityChange={setFamiliarityMinOccurrences}
                onDrilldownBucket={handleDrilldownBucket}
              />
            )}

            {(effectiveSubTab === "all" ||
              effectiveSubTab === "vocab" ||
              effectiveSubTab === "leeches") && (
              <MiningCandidatesPanel
                services={services}
                candidates={activeSnapshot.miningCandidates}
                minLookups={minLookups}
                onMinLookupsChange={setMinLookups}
                onInspectWord={handleInspectWord}
              />
            )}

            {(effectiveSubTab === "all" ||
              effectiveSubTab === "vocab" ||
              effectiveSubTab === "kanji") && (
              <KanjiGridPanel
                services={services}
                workUid={workUid || null}
                cells={activeSnapshot.kanjiGrid}
                sortPreset={kanjiSort}
                onSortChange={setKanjiSort}
                onInspectKanjiSentences={handleInspectKanji}
                onInspectWordSentences={handleInspectWord}
              />
            )}

            {(effectiveSubTab === "all" ||
              effectiveSubTab === "vocab" ||
              effectiveSubTab === "novelty") && (
              <NoveltyDensityPanel
                noveltyCurve={activeSnapshot.noveltyCurve}
                lookupDensity={activeSnapshot.lookupDensity}
                selectedWorkCategory={selectedWorkCategory}
                bucketChars={bucketChars}
                onBucketCharsChange={setBucketChars}
              />
            )}

            {(effectiveSubTab === "all" || effectiveSubTab === "anki") && (
              <AnkiAnalyticsPanel
                services={services}
                totalRetention={activeSnapshot.ankiTotalRetention}
                relookupLeeches={activeSnapshot.relookupLeeches}
                retentionByWork={activeSnapshot.ankiRetentionByWork}
                retentionByTag={activeSnapshot.ankiRetentionByTag}
                onSynced={() => handleCorpusChanged(false)}
                onInspectWord={handleInspectWord}
              />
            )}
          </>
        )}
      </div>

      <SentenceContextDrawer
        services={services}
        filter={drawerFilter}
        familiarityMinOccurrences={familiarityMinOccurrences}
        onClose={() => setDrawerFilter(null)}
        onOpenInExplorer={(opts) => {
          setDrawerFilter(null);
          setDeepLink({
            ...opts,
            nonce: Date.now(),
          });
          setEffectiveSubTab("sentences");
        }}
      />

      {showGsmImport && (
        <GsmImportModal
          services={services}
          works={works}
          onClose={() => setShowGsmImport(false)}
          onImported={() => {
            setNotice("Imported GameSentenceMiner history into Kyaru's sentence corpus.");
            handleCorpusChanged(true);
          }}
        />
      )}

      {showCleanup && (
        <SentenceCleanupModal
          services={services}
          workUid={workUid || null}
          onClose={() => setShowCleanup(false)}
          onCleaned={() => {
            setNotice("Sentence cleanup completed and statistics were recalculated.");
            handleCorpusChanged(false);
          }}
        />
      )}
    </div>
  );
}

function KpiCard({ label, value }: { label: string; value: string }) {
  return (
    <div className="m3-card-20 px-4 py-3.5">
      <div className="text-[11px] text-[var(--m3-on-surface-variant)]">{label}</div>
      <div className="m3-display-num mt-1 text-xl font-bold text-[var(--m3-on-surface)]">
        {value}
      </div>
    </div>
  );
}
