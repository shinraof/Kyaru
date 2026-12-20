import { Fragment, useEffect, useState, type FormEvent } from "react";
import { ArrowUpRight, Loader2, RefreshCw } from "lucide-react";
import {
  groupByTagNamespace,
  stripTagNamespacePrefix,
} from "../library/tagGroups";
import type {
  AnkiRelookupLeech,
  AnkiSyncConfig,
  AnkiTagRetention,
  AnkiTotalRetention,
  AnkiWorkRetention,
  AppServices,
} from "../services/types";

interface AnkiAnalyticsPanelProps {
  services: AppServices;
  totalRetention?: AnkiTotalRetention;
  relookupLeeches: AnkiRelookupLeech[];
  retentionByWork: AnkiWorkRetention[];
  retentionByTag: AnkiTagRetention[];
  onSynced: () => void;
  onInspectWord?: (headword: string, reading?: string) => void;
}

export function AnkiAnalyticsPanel({
  services,
  totalRetention,
  relookupLeeches,
  retentionByWork,
  retentionByTag,
  onSynced,
  onInspectWord,
}: AnkiAnalyticsPanelProps) {
  const [cfg, setCfg] = useState<AnkiSyncConfig | null>(null);
  const [retentionTab, setRetentionTab] = useState<"work" | "tag">("work");
  const [wordFieldsDraft, setWordFieldsDraft] = useState("");
  const [sentenceFieldsDraft, setSentenceFieldsDraft] = useState("");
  const [saving, setSaving] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void services.getAnkiConfig().then((res) => {
      if (!cancelled) {
        setCfg(res);
        setWordFieldsDraft(res.wordFields.join(", "));
        setSentenceFieldsDraft(res.sentenceFields.join(", "));
      }
    });
    return () => {
      cancelled = true;
    };
  }, [services]);

  const handleSave = async (e: FormEvent) => {
    e.preventDefault();
    if (!cfg) return;
    setSaving(true);
    setError(null);
    setStatusMsg(null);
    try {
      const next: AnkiSyncConfig = {
        ...cfg,
        wordFields: wordFieldsDraft
          .split(",")
          .map((s) => s.trim())
          .filter(Boolean),
        sentenceFields: sentenceFieldsDraft
          .split(",")
          .map((s) => s.trim())
          .filter(Boolean),
      };
      const saved = await services.updateAnkiConfig(next);
      setCfg(saved);
      setStatusMsg("Anki mirror settings saved.");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleSync = async () => {
    setSyncing(true);
    setError(null);
    setStatusMsg(null);
    try {
      const res = await services.syncAnkiMirror();
      setCfg((prev) => (prev ? { ...prev, lastSyncedAtMs: res.syncedAtMs } : prev));
      setStatusMsg(
        `Synced ${res.notesSynced} notes, ${res.cardsSynced} cards, ${res.reviewsSynced} reviews (${res.wordsLinked} word links).`,
      );
      onSynced();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSyncing(false);
    }
  };

  const derivedSummary: AnkiTotalRetention =
    totalRetention ??
    (() => {
      const cardsCount = retentionByWork.reduce((acc, w) => acc + w.cardsCount, 0);
      const matureCardsCount = retentionByWork.reduce(
        (acc, w) => acc + w.matureCardsCount,
        0,
      );
      const reviewsCount = retentionByWork.reduce((acc, w) => acc + w.reviewsCount, 0);
      const passedReviewsCount = retentionByWork.reduce(
        (acc, w) => acc + w.passedReviewsCount,
        0,
      );
      const weightedInterval =
        cardsCount > 0
          ? retentionByWork.reduce(
              (acc, w) => acc + w.avgIntervalDays * w.cardsCount,
              0,
            ) / cardsCount
          : 0;
      return {
        cardsCount,
        matureCardsCount,
        youngCardsCount: Math.max(0, cardsCount - matureCardsCount),
        reviewsCount,
        passedReviewsCount,
        retentionPct:
          reviewsCount > 0 ? (passedReviewsCount / reviewsCount) * 100 : 0,
        matureReviewsCount: 0,
        maturePassedReviewsCount: 0,
        matureRetentionPct: 0,
        youngReviewsCount: 0,
        youngPassedReviewsCount: 0,
        youngRetentionPct: 0,
        avgIntervalDays: weightedInterval,
      };
    })();

  const retentionBarWidth = Math.min(
    100,
    Math.max(derivedSummary.reviewsCount > 0 ? 4 : 0, derivedSummary.retentionPct),
  );

  return (
    <div className="space-y-6">
      <section className="m3-card-28 space-y-4 p-5">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h2 className="text-sm font-semibold text-[var(--m3-on-surface)]">
              Total Anki Retention
            </h2>
            <p className="text-xs text-[var(--m3-on-surface-variant)]">
              Overall pass rate across synced Anki cards and reviews
            </p>
          </div>
          <div className="text-right">
            <div className="m3-display-num text-2xl font-bold text-[var(--m3-primary)]">
              {derivedSummary.reviewsCount > 0
                ? `${derivedSummary.retentionPct.toFixed(1)}%`
                : "—"}
            </div>
            <div className="m3-display-num text-[11px] text-[var(--m3-on-surface-variant)]">
              {derivedSummary.reviewsCount > 0
                ? `${derivedSummary.passedReviewsCount.toLocaleString()} / ${derivedSummary.reviewsCount.toLocaleString()} reviews passed`
                : "No synced reviews yet"}
            </div>
          </div>
        </div>

        <div className="flex h-3 w-full items-center gap-1">
          {retentionBarWidth > 0 && (
            <div
              style={{ width: `${retentionBarWidth}%` }}
              className="h-full rounded-full bg-[var(--m3-primary)] transition-all"
            />
          )}
          {retentionBarWidth < 98 && (
            <div className="h-2 flex-1 rounded-full bg-[var(--m3-surface-highest)]" />
          )}
        </div>

        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
          <div className="m3-card-20 p-3.5">
            <div className="text-[11px] text-[var(--m3-on-surface-variant)]">
              Mature (≥ 21d)
            </div>
            <div className="m3-display-num mt-1 text-lg font-bold text-[var(--m3-success)]">
              {derivedSummary.matureReviewsCount > 0
                ? `${derivedSummary.matureRetentionPct.toFixed(1)}%`
                : "—"}
            </div>
            <div className="m3-display-num text-[11px] text-[var(--m3-on-surface-variant)]">
              {derivedSummary.matureReviewsCount > 0
                ? `${derivedSummary.maturePassedReviewsCount.toLocaleString()} / ${derivedSummary.matureReviewsCount.toLocaleString()} passed`
                : `${derivedSummary.matureCardsCount.toLocaleString()} cards`}
            </div>
          </div>

          <div className="m3-card-20 p-3.5">
            <div className="text-[11px] text-[var(--m3-on-surface-variant)]">
              Young (&lt; 21d)
            </div>
            <div className="m3-display-num mt-1 text-lg font-bold text-[var(--m3-on-surface)]">
              {derivedSummary.youngReviewsCount > 0
                ? `${derivedSummary.youngRetentionPct.toFixed(1)}%`
                : "—"}
            </div>
            <div className="m3-display-num text-[11px] text-[var(--m3-on-surface-variant)]">
              {derivedSummary.youngReviewsCount > 0
                ? `${derivedSummary.youngPassedReviewsCount.toLocaleString()} / ${derivedSummary.youngReviewsCount.toLocaleString()} passed`
                : `${derivedSummary.youngCardsCount.toLocaleString()} cards`}
            </div>
          </div>

          <div className="m3-card-20 p-3.5">
            <div className="text-[11px] text-[var(--m3-on-surface-variant)]">
              Synced Cards
            </div>
            <div className="m3-display-num mt-1 text-lg font-bold text-[var(--m3-on-surface)]">
              {derivedSummary.cardsCount.toLocaleString()}
            </div>
            <div className="m3-display-num text-[11px] text-[var(--m3-on-surface-variant)]">
              {derivedSummary.matureCardsCount.toLocaleString()} mature
            </div>
          </div>

          <div className="m3-card-20 p-3.5">
            <div className="text-[11px] text-[var(--m3-on-surface-variant)]">
              Avg Interval
            </div>
            <div className="m3-display-num mt-1 text-lg font-bold text-[var(--m3-on-surface)]">
              {derivedSummary.cardsCount > 0
                ? `${derivedSummary.avgIntervalDays.toFixed(1)}d`
                : "—"}
            </div>
            <div className="text-[11px] text-[var(--m3-on-surface-variant)]">
              Across mirrored cards
            </div>
          </div>
        </div>
      </section>

      <div className="grid grid-cols-1 gap-6 lg:grid-cols-3">
        <section className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5 lg:col-span-2">
          <h2 className="text-sm font-semibold text-[var(--text-primary)]">
            Post-Mining Lookup Leeches &amp; Work Retention
          </h2>
          <p className="mb-4 text-xs text-[var(--text-muted)]">
            Words already in Anki that keep triggering dictionary lookups, plus per-work retention
          </p>

          {relookupLeeches.length === 0 &&
          retentionByWork.length === 0 &&
          retentionByTag.length === 0 ? (
            <div className="rounded-xl border border-dashed border-[var(--border-subtle)] py-10 text-center text-xs text-[var(--text-muted)]">
              No post-mining lookups or synced Anki work stats yet.
            </div>
          ) : (
            <div className="space-y-4">
              {relookupLeeches.length > 0 && (
                <div className="max-h-48 overflow-y-auto">
                  <table className="w-full border-collapse text-left text-xs">
                    <thead className="text-[var(--text-muted)]">
                      <tr className="border-b border-[var(--border-subtle)]">
                        <th className="py-1.5 pr-3 font-medium">Mined Word</th>
                        <th className="py-1.5 pr-3 text-right font-medium">Lookups</th>
                        <th className="py-1.5 pr-3 text-right font-medium">Max Ivl</th>
                        <th className="py-1.5 pr-3 text-right font-medium">Lapses</th>
                        <th className="py-1.5 font-medium">Context</th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-[var(--border-subtle)]">
                      {relookupLeeches.map((r) => (
                        <tr
                          key={`${r.headword}:${r.reading}`}
                          onClick={() => onInspectWord?.(r.headword, r.reading)}
                          className={
                            onInspectWord
                              ? "group cursor-pointer hover:bg-[var(--surface-hover)]"
                              : undefined
                          }
                        >
                          <td className="py-2 pr-3 font-medium text-[var(--text-primary)]">
                            <span className="inline-flex items-center gap-1 group-hover:text-[var(--accent)]">
                              <span>{r.headword}</span>
                              {onInspectWord && (
                                <ArrowUpRight className="h-3 w-3 opacity-0 transition-opacity group-hover:opacity-100" />
                              )}
                            </span>
                          </td>
                          <td className="py-2 pr-3 text-right tabular-nums text-rose-400">
                            {r.relookupCount}
                          </td>
                          <td className="py-2 pr-3 text-right tabular-nums text-[var(--text-secondary)]">
                            {r.maxIntervalDays}d
                          </td>
                          <td className="py-2 pr-3 text-right tabular-nums text-[var(--text-secondary)]">
                            {r.totalLapses}
                          </td>
                          <td className="max-w-[240px] truncate py-2 text-[var(--text-muted)]">
                            {r.contextSentence || "—"}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}

              {(retentionByWork.length > 0 || retentionByTag.length > 0) && (
                <div>
                  <div className="mb-2 flex items-center gap-1 text-[11px]">
                    <button
                      type="button"
                      onClick={() => setRetentionTab("work")}
                      className={`rounded-md px-2 py-0.5 ${
                        retentionTab === "work"
                          ? "bg-[var(--accent-soft)] font-medium text-[var(--accent)]"
                          : "text-[var(--text-secondary)]"
                      }`}
                    >
                      By Work
                    </button>
                    <button
                      type="button"
                      onClick={() => setRetentionTab("tag")}
                      className={`rounded-md px-2 py-0.5 ${
                        retentionTab === "tag"
                          ? "bg-[var(--accent-soft)] font-medium text-[var(--accent)]"
                          : "text-[var(--text-secondary)]"
                      }`}
                    >
                      By Tag
                    </button>
                  </div>
                  <div className="max-h-48 overflow-y-auto">
                    <table className="w-full border-collapse text-left text-xs">
                      <thead className="text-[var(--text-muted)]">
                        <tr className="border-b border-[var(--border-subtle)]">
                          <th className="py-1.5 pr-3 font-medium">
                            {retentionTab === "work" ? "Work" : "Tag"}
                          </th>
                          <th className="py-1.5 pr-3 text-right font-medium">Cards</th>
                          <th className="py-1.5 pr-3 text-right font-medium">Mature</th>
                          <th className="py-1.5 pr-3 text-right font-medium">Retention</th>
                          <th className="py-1.5 text-right font-medium">Lookups</th>
                        </tr>
                      </thead>
                    <tbody className="divide-y divide-[var(--border-subtle)]">
                      {retentionTab === "work"
                        ? retentionByWork.map((w) => (
                            <tr key={w.workUid}>
                              <td className="py-2 pr-3 font-medium text-[var(--text-primary)]">
                                {w.workTitle}
                              </td>
                              <td className="py-2 pr-3 text-right tabular-nums text-[var(--text-secondary)]">
                                {w.cardsCount}
                              </td>
                              <td className="py-2 pr-3 text-right tabular-nums text-emerald-400">
                                {w.matureCardsCount}
                              </td>
                              <td className="py-2 pr-3 text-right tabular-nums text-[var(--text-primary)]">
                                {w.reviewsCount > 0 ? `${w.retentionPct.toFixed(1)}%` : "—"}
                              </td>
                              <td className="py-2 text-right tabular-nums text-[var(--text-secondary)]">
                                {w.postMiningRelookups}
                              </td>
                            </tr>
                          ))
                        : groupByTagNamespace(
                            retentionByTag.map((t) => ({
                              row: t,
                              parsed: stripTagNamespacePrefix(t.tagLabel),
                            })),
                            (item) => item.parsed.namespace,
                          ).map((group) => (
                            <Fragment key={group.namespace}>
                              <tr>
                                <td
                                  colSpan={5}
                                  className="pb-1 pt-2.5 text-[10px] font-semibold uppercase tracking-wider text-[var(--text-muted)]"
                                >
                                  {group.label}
                                </td>
                              </tr>
                              {group.items.map(({ row: t, parsed }) => (
                                <tr key={t.tagUid}>
                                  <td className="py-2 pr-3 font-medium text-[var(--text-primary)]">
                                    {parsed.name}
                                  </td>
                                  <td className="py-2 pr-3 text-right tabular-nums text-[var(--text-secondary)]">
                                    {t.cardsCount}
                                  </td>
                                  <td className="py-2 pr-3 text-right tabular-nums text-emerald-400">
                                    {t.matureCardsCount}
                                  </td>
                                  <td className="py-2 pr-3 text-right tabular-nums text-[var(--text-primary)]">
                                    {t.reviewsCount > 0 ? `${t.retentionPct.toFixed(1)}%` : "—"}
                                  </td>
                                  <td className="py-2 text-right tabular-nums text-[var(--text-secondary)]">
                                    {t.postMiningRelookups}
                                  </td>
                                </tr>
                              ))}
                            </Fragment>
                          ))}
                    </tbody>
                  </table>
                </div>
              </div>
            )}
          </div>
        )}
      </section>

      <section className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
        <div className="mb-3 flex items-center justify-between">
          <h2 className="text-sm font-semibold text-[var(--text-primary)]">
            AnkiConnect Mirror
          </h2>
          <button
            type="button"
            disabled={syncing}
            onClick={() => void handleSync()}
            className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--accent)] px-3 py-1.5 text-xs font-semibold text-white hover:bg-[var(--accent-hover)] disabled:opacity-50"
          >
            {syncing ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <RefreshCw className="h-3.5 w-3.5" />
            )}
            Sync Now
          </button>
        </div>

        {cfg && (
          <form onSubmit={(e) => void handleSave(e)} className="space-y-3 text-xs">
            <label className="flex cursor-pointer items-center gap-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-2">
              <input
                type="checkbox"
                checked={cfg.enabled}
                onChange={(e) => setCfg({ ...cfg, enabled: e.target.checked })}
              />
              <span className="text-[var(--text-primary)]">
                Auto-sync daily (when Anki is running)
              </span>
            </label>
            <label className="block">
              <span className="mb-1 block text-[var(--text-secondary)]">Endpoint</span>
              <input
                type="text"
                value={cfg.endpoint}
                onChange={(e) => setCfg({ ...cfg, endpoint: e.target.value })}
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
              />
            </label>
            <label className="block">
              <span className="mb-1 block text-[var(--text-secondary)]">
                Deck Filter (optional)
              </span>
              <input
                type="text"
                value={cfg.deckFilter}
                onChange={(e) => setCfg({ ...cfg, deckFilter: e.target.value })}
                placeholder="e.g. Japanese::Mining"
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
              />
            </label>
            <label className="block">
              <span className="mb-1 block text-[var(--text-secondary)]">
                Word Fields (comma-separated)
              </span>
              <input
                type="text"
                value={wordFieldsDraft}
                onChange={(e) => setWordFieldsDraft(e.target.value)}
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
              />
            </label>
            <label className="block">
              <span className="mb-1 block text-[var(--text-secondary)]">
                Sentence Fields (comma-separated)
              </span>
              <input
                type="text"
                value={sentenceFieldsDraft}
                onChange={(e) => setSentenceFieldsDraft(e.target.value)}
                className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
              />
            </label>
            <button
              type="submit"
              disabled={saving}
              className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-2)] py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
            >
              {saving ? "Saving..." : "Save Mirror Config"}
            </button>
          </form>
        )}

        {statusMsg && (
          <p className="mt-3 text-xs text-emerald-400">{statusMsg}</p>
        )}
        {error && <p className="mt-3 text-xs text-rose-400">{error}</p>}
      </section>
      </div>
    </div>
  );
}
