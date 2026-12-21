import { useCallback, useEffect, useState } from "react";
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

export function LinguisticsView({
  services,
  refreshNonce = 0,
  activeSubTab,
  onSubTabChange,
  embeddedInStats = false,
}: LinguisticsViewProps) {
  const [snapshot, setSnapshot] = useState<LinguisticsSnapshot | null>(null);
  const [comprehension, setComprehension] = useState<ComprehensionSummary | null>(null);
  const [comprehensionLoading, setComprehensionLoading] = useState(true);
  const [works, setWorks] = useState<WorkSummary[]>([]);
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
  const [loading, setLoading] = useState(true);
  const [backfilling, setBackfilling] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const [corpusRefreshTick, setCorpusRefreshTick] = useState(0);
  const [deepLink, setDeepLink] = useState<SentenceExplorerDeepLink | null>(null);
  const [drawerFilter, setDrawerFilter] = useState<SentenceDrawerFilter | null>(null);
  const [showGsmImport, setShowGsmImport] = useState(false);
  const [showCleanup, setShowCleanup] = useState(false);

  const loadAll = useCallback(async () => {
    setError(null);
    setComprehensionLoading(true);
    try {
      const [snap, lib, comp] = await Promise.all([
        services.getLinguisticsSnapshot({
          workUid: workUid || null,
          minLookups,
          kanjiSort,
          noveltyBucketChars: bucketChars,
        }),
        services.getLibrarySnapshot({ includeArchived: true }),
        services.getComprehensionSummary({
          workUid: workUid || null,
          familiarityMinOccurrences,
        }),
      ]);
      setSnapshot(snap);
      setWorks(lib.works);
      setComprehension(comp);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
      setComprehensionLoading(false);
    }
  }, [services, workUid, minLookups, kanjiSort, bucketChars, familiarityMinOccurrences]);

  useEffect(() => {
    void loadAll();
  }, [loadAll, refreshNonce]);

  const handleCorpusChanged = useCallback(() => {
    setCorpusRefreshTick((t) => t + 1);
    void loadAll();
  }, [loadAll]);

  const handleBackfill = async () => {
    setBackfilling(true);
    setNotice(null);
    setError(null);
    try {
      const res = await services.runNlpBackfill();
      setNotice(
        `Tokenized ${res.processedEvents} reading events (${res.remainingUntokenized} remaining).`,
      );
      setCorpusRefreshTick((t) => t + 1);
      await loadAll();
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

  if (loading && !snapshot) {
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
              Tokenize Pending ({snapshot?.untokenizedEventsCount ?? 0})
            </button>

            <button
              type="button"
              onClick={() => {
                setCorpusRefreshTick((t) => t + 1);
                void loadAll();
              }}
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

        {snapshot && (
          <>
            {effectiveSubTab !== "sentences" && (
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-6">
                <KpiCard label="Unique Words" value={snapshot.totalUniqueWords.toLocaleString()} />
                <KpiCard label="Unique Kanji" value={snapshot.totalUniqueKanji.toLocaleString()} />
                <KpiCard label="Words in Anki" value={snapshot.wordsInAnki.toLocaleString()} />
                <KpiCard label="Total Lookups" value={snapshot.totalLookups.toLocaleString()} />
                <KpiCard
                  label="Lookup → Mined"
                  value={`${snapshot.lookupToMinedConversionPct.toFixed(1)}%`}
                />
                <KpiCard
                  label="Post-Mining Lookup"
                  value={`${snapshot.postMiningRelookupRatePct.toFixed(1)}%`}
                />
              </div>
            )}

            {(effectiveSubTab === "all" || effectiveSubTab === "vocab") && (
              <ComprehensionPanel
                summary={comprehension}
                loading={comprehensionLoading}
                familiarityMinOccurrences={familiarityMinOccurrences}
                onFamiliarityChange={setFamiliarityMinOccurrences}
                onDrilldownBucket={handleDrilldownBucket}
              />
            )}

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
                onCorpusChanged={handleCorpusChanged}
              />
            )}

            {(effectiveSubTab === "all" ||
              effectiveSubTab === "vocab" ||
              effectiveSubTab === "leeches") && (
              <MiningCandidatesPanel
                services={services}
                candidates={snapshot.miningCandidates}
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
                cells={snapshot.kanjiGrid}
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
                noveltyCurve={snapshot.noveltyCurve}
                lookupDensity={snapshot.lookupDensity}
                selectedWorkCategory={selectedWorkCategory}
                bucketChars={bucketChars}
                onBucketCharsChange={setBucketChars}
              />
            )}

            {(effectiveSubTab === "all" || effectiveSubTab === "anki") && (
              <AnkiAnalyticsPanel
                services={services}
                totalRetention={snapshot.ankiTotalRetention}
                relookupLeeches={snapshot.relookupLeeches}
                retentionByWork={snapshot.ankiRetentionByWork}
                retentionByTag={snapshot.ankiRetentionByTag}
                onSynced={handleCorpusChanged}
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
            handleCorpusChanged();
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
            handleCorpusChanged();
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
