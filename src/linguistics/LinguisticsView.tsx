import { useCallback, useEffect, useState } from "react";
import { Cpu, Loader2, RefreshCw } from "lucide-react";
import type {
  AppServices,
  KanjiSortPreset,
  LinguisticsSnapshot,
  WorkSummary,
} from "../services/types";
import { AnkiAnalyticsPanel } from "./AnkiAnalyticsPanel";
import { KanjiGridPanel } from "./KanjiGridPanel";
import { MiningCandidatesPanel } from "./MiningCandidatesPanel";
import { NoveltyDensityPanel } from "./NoveltyDensityPanel";

interface LinguisticsViewProps {
  services: AppServices;
  refreshNonce?: number;
}

type LinguisticsTab = "all" | "leeches" | "kanji" | "novelty" | "anki";

export function LinguisticsView({ services, refreshNonce = 0 }: LinguisticsViewProps) {
  const [snapshot, setSnapshot] = useState<LinguisticsSnapshot | null>(null);
  const [works, setWorks] = useState<WorkSummary[]>([]);
  const [subTab, setSubTab] = useState<LinguisticsTab>("all");
  const [workUid, setWorkUid] = useState<string>("");
  const [minLookups, setMinLookups] = useState<number>(1);
  const [kanjiSort, setKanjiSort] = useState<KanjiSortPreset>("frequency");
  const [bucketChars, setBucketChars] = useState<10000 | 25000 | 50000 | 100000>(10000);
  const [loading, setLoading] = useState(true);
  const [backfilling, setBackfilling] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadAll = useCallback(async () => {
    setError(null);
    try {
      const [snap, lib] = await Promise.all([
        services.getLinguisticsSnapshot({
          workUid: workUid || null,
          minLookups,
          kanjiSort,
          noveltyBucketChars: bucketChars,
        }),
        services.getLibrarySnapshot({ includeArchived: true }),
      ]);
      setSnapshot(snap);
      setWorks(lib.works);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [services, workUid, minLookups, kanjiSort, bucketChars]);

  useEffect(() => {
    void loadAll();
  }, [loadAll, refreshNonce]);

  const handleBackfill = async () => {
    setBackfilling(true);
    setNotice(null);
    setError(null);
    try {
      const res = await services.runNlpBackfill();
      setNotice(
        `Tokenized ${res.processedEvents} reading events (${res.remainingUntokenized} remaining).`,
      );
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBackfilling(false);
    }
  };

  const selectedWorkCategory =
    works.find((w) => w.uid === workUid)?.category ?? null;

  if (loading && !snapshot) {
    return (
      <div className="flex h-full items-center justify-center">
        <Loader2 className="h-6 w-6 animate-spin text-[var(--accent)]" />
      </div>
    );
  }

  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mx-auto max-w-7xl space-y-6">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold tracking-tight text-[var(--m3-on-surface)]">
              Vocabulary, Kanji &amp; Anki Intelligence
            </h1>
            <p className="text-xs text-[var(--m3-on-surface-variant)]">
              Lindera morphological corpus, lookup leeches, kanji Zipf grid &amp; AnkiConnect mirror
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <div className="m3-connected-group text-xs">
              {(
                [
                  ["all", "Overview"],
                  ["leeches", "Leeches"],
                  ["kanji", "Kanji Grid"],
                  ["novelty", "Novelty"],
                  ["anki", "Anki"],
                ] as Array<[LinguisticsTab, string]>
              ).map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  data-active={subTab === id}
                  onClick={() => setSubTab(id)}
                  className="m3-connected-btn px-3 py-1.5 font-medium cursor-pointer"
                >
                  {label}
                </button>
              ))}
            </div>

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
              onClick={() => void loadAll()}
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
                label="Post-Mine Relookup"
                value={`${snapshot.postMiningRelookupRatePct.toFixed(1)}%`}
              />
            </div>

            {(subTab === "all" || subTab === "leeches") && (
              <MiningCandidatesPanel
                candidates={snapshot.miningCandidates}
                minLookups={minLookups}
                onMinLookupsChange={setMinLookups}
              />
            )}

            {(subTab === "all" || subTab === "kanji") && (
              <KanjiGridPanel
                services={services}
                workUid={workUid || null}
                cells={snapshot.kanjiGrid}
                sortPreset={kanjiSort}
                onSortChange={setKanjiSort}
              />
            )}

            {(subTab === "all" || subTab === "novelty") && (
              <NoveltyDensityPanel
                noveltyCurve={snapshot.noveltyCurve}
                lookupDensity={snapshot.lookupDensity}
                selectedWorkCategory={selectedWorkCategory}
                bucketChars={bucketChars}
                onBucketCharsChange={setBucketChars}
              />
            )}

            {(subTab === "all" || subTab === "anki") && (
              <AnkiAnalyticsPanel
                services={services}
                relookupLeeches={snapshot.relookupLeeches}
                retentionByWork={snapshot.ankiRetentionByWork}
                retentionByTag={snapshot.ankiRetentionByTag}
                onSynced={() => void loadAll()}
              />
            )}
          </>
        )}
      </div>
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
