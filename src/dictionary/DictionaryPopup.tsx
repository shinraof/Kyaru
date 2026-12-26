import { useEffect, useRef, useState } from "react";
import {
  AlertCircle,
  BookOpen,
  Check,
  Copy,
  Loader2,
  Plus,
  X,
} from "lucide-react";
import type {
  AppServices,
  DictionaryEntry,
  DictionaryLookupResponse,
  DictionaryMineResult,
} from "../services/types";
import { useHachidoriRuntime } from "./embeddedRuntime";

export interface DictionaryPopupAnchor {
  x: number;
  y: number;
}

export interface DictionaryPopupContext {
  query: string;
  sentence?: string;
  workUid?: string;
  unitUid?: string;
  sourceTitle?: string;
  screenshotDataUrl?: string;
  screenshotFilename?: string;
  audioDataUrl?: string;
  audioFilename?: string;
  pictureField?: string;
  sentenceAudioField?: string;
  sentenceField?: string;
  anchor?: DictionaryPopupAnchor;
}

export interface DictionaryPopupProps {
  services: AppServices;
  context: DictionaryPopupContext;
  onClose: () => void;
  /** When true, records BreakEvent(lookup_open/close) and LookupEvent(dwellMs). Default true. */
  recordTelemetry?: boolean;
  /** When true, renders embedded inside a parent lookup card instead of a fixed floating dialog. */
  inline?: boolean;
}

function formatPitchBadge(positions: number[]): string {
  return positions.map((p) => `[${p}]`).join(" ");
}

function entryGlossaryPlainText(entry: DictionaryEntry): string {
  return entry.definitions
    .map((d) => {
      const lines = d.glosses.map((g, i) => `${i + 1}. ${g}`).join("\n");
      return `[${d.dictionary}]\n${lines}`;
    })
    .join("\n\n");
}

export function DictionaryPopup({
  services,
  context,
  onClose,
  recordTelemetry = true,
  inline = false,
}: DictionaryPopupProps) {
  const embedded = useHachidoriRuntime();
  const useEmbedded = Boolean(embedded?.isEmbeddedMode);
  const embeddedInstalled = Boolean(embedded?.hostStatus?.installed);
  const embeddedScanLength = embedded?.config?.scanLength;
  const embeddedLookupTerms = embedded?.lookupTerms;

  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<DictionaryLookupResponse | null>(null);
  const [miningIdx, setMiningIdx] = useState<number | null>(null);
  const [minedMap, setMinedMap] = useState<Record<number, DictionaryMineResult>>({});
  const [mineError, setMineError] = useState<string | null>(null);
  const [copiedIdx, setCopiedIdx] = useState<number | null>(null);

  const openedAtRef = useRef<number>(Date.now());
  const topEntryRef = useRef<DictionaryEntry | null>(null);
  const popupRef = useRef<HTMLDivElement | null>(null);

  // Fetch lookup from Embedded Hachidori (hoshidicts Wasm) or Hachidori Relay / Yomitan API
  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setError(null);
    setResult(null);
    setMinedMap({});
    setMineError(null);
    openedAtRef.current = Date.now();
    topEntryRef.current = null;

    if (recordTelemetry) {
      void services
        .ingestBreakEvent({
          kind: "lookup_open",
          workUid: context.workUid,
        })
        .catch(() => {});
    }

    const cleanupTelemetry = () => {
      cancelled = true;
      if (recordTelemetry) {
        const dwellMs = Math.max(0, Date.now() - openedAtRef.current);
        const top = topEntryRef.current;
        const headword = top?.headword || context.query.trim().slice(0, 16);
        if (headword) {
          void services
            .ingestLookupEvent({
              workUid: context.workUid,
              unitUid: context.unitUid,
              headword,
              reading: top?.reading || undefined,
              contextSentence: context.sentence || undefined,
              dwellMs,
            })
            .catch(() => {});
        }
        void services
          .ingestBreakEvent({
            kind: "lookup_close",
            workUid: context.workUid,
          })
          .catch(() => {});
      }
    };

    const runLookup = async (): Promise<DictionaryLookupResponse> => {
      const connectStatus =
        typeof services.getConnectStatus === "function"
          ? await services.getConnectStatus().catch(() => null)
          : null;
      const connectClientActive = Boolean(
        connectStatus &&
          connectStatus.config.role === "client" &&
          connectStatus.activeHost &&
          connectStatus.config.dictionaryMode !== "off",
      );
      const dictMode = connectClientActive
        ? connectStatus!.config.dictionaryMode
        : "off";

      const tryHost = async (): Promise<DictionaryLookupResponse | null> => {
        if (
          !connectClientActive ||
          typeof services.lookupConnectHostDictionary !== "function"
        ) {
          return null;
        }
        try {
          return await services.lookupConnectHostDictionary(
            context.query,
            embeddedScanLength,
          );
        } catch {
          return null;
        }
      };

      const tryLocal = async (): Promise<{
        res: DictionaryLookupResponse | null;
        err: Error | null;
      }> => {
        if (useEmbedded) {
          if (!embeddedInstalled || !embeddedLookupTerms) {
            return {
              res: null,
              err: new Error(
                "Embedded Hachidori is not installed yet. Open Settings → Hachidori to install it (or switch to External Relay).",
              ),
            };
          }
          try {
            const res = await embeddedLookupTerms(
              context.query,
              embeddedScanLength,
            );
            return { res, err: null };
          } catch (err) {
            return {
              res: null,
              err: err instanceof Error ? err : new Error(String(err)),
            };
          }
        }
        try {
          const res = await services.lookupDictionaryTerms({
            text: context.query,
          });
          return { res, err: null };
        } catch (err) {
          return {
            res: null,
            err: err instanceof Error ? err : new Error(String(err)),
          };
        }
      };

      if (dictMode === "prefer_host") {
        const hostRes = await tryHost();
        if (hostRes && hostRes.entries.length > 0) {
          return hostRes;
        }
        const local = await tryLocal();
        if (local.res && local.res.entries.length > 0) {
          return local.res;
        }
        if (hostRes) return hostRes;
        if (local.res) return local.res;
        if (local.err) throw local.err;
        return { query: context.query, matchedLength: 0, entries: [] };
      }

      const local = await tryLocal();
      if (local.res && local.res.entries.length > 0) {
        return local.res;
      }
      if (dictMode === "auto_fallback") {
        const hostRes = await tryHost();
        if (hostRes && hostRes.entries.length > 0) {
          return hostRes;
        }
      }
      if (local.res) return local.res;
      if (local.err) throw local.err;
      return { query: context.query, matchedLength: 0, entries: [] };
    };

    void runLookup()
      .then((res) => {
        if (!cancelled) {
          setResult(res);
          topEntryRef.current = res.entries[0] ?? null;
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });

    return cleanupTelemetry;
  }, [
    services,
    context.query,
    context.sentence,
    context.workUid,
    context.unitUid,
    recordTelemetry,
    useEmbedded,
    embeddedInstalled,
    embeddedScanLength,
    embeddedLookupTerms,
  ]);

  // Dismiss on Escape or click outside (floating mode only)
  useEffect(() => {
    if (inline) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    const onMouseDown = (e: MouseEvent) => {
      if (popupRef.current && !popupRef.current.contains(e.target as Node)) {
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("mousedown", onMouseDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("mousedown", onMouseDown);
    };
  }, [inline, onClose]);

  const handleMine = async (entry: DictionaryEntry, idx: number) => {
    setMiningIdx(idx);
    setMineError(null);
    try {
      const pitchStr = entry.pitchAccents
        .map((p) => `${p.dictionary}: ${formatPitchBadge(p.positions)}`)
        .join(" / ");
      const mined = await services.mineDictionaryEntry({
        headword: entry.headword,
        reading: entry.reading || null,
        glossary: entryGlossaryPlainText(entry),
        sentence: context.sentence || null,
        pitchAccent: pitchStr || null,
        workUid: context.workUid || null,
        unitUid: context.unitUid || null,
        sourceTitle: context.sourceTitle || null,
        screenshotDataUrl: context.screenshotDataUrl || null,
        screenshotFilename: context.screenshotFilename || null,
        audioDataUrl: context.audioDataUrl || null,
        audioFilename: context.audioFilename || null,
        pictureField: context.pictureField || null,
        sentenceAudioField: context.sentenceAudioField || null,
        sentenceField: context.sentenceField || null,
      });
      setMinedMap((prev) => ({ ...prev, [idx]: mined }));
    } catch (err) {
      setMineError(err instanceof Error ? err.message : String(err));
    } finally {
      setMiningIdx(null);
    }
  };

  const handleCopy = (entry: DictionaryEntry, idx: number) => {
    const text = entry.reading && entry.reading !== entry.headword
      ? `${entry.headword} (${entry.reading})`
      : entry.headword;
    if (navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(text).then(() => {
        setCopiedIdx(idx);
        window.setTimeout(() => setCopiedIdx(null), 1400);
      });
    }
  };

  // Clamp popup inside viewport (floating mode)
  const vw = typeof window !== "undefined" ? window.innerWidth : 1280;
  const vh = typeof window !== "undefined" ? window.innerHeight : 800;
  const popupW = 400;
  const popupMaxH = 420;
  const rawX = context.anchor?.x ?? vw / 2 - popupW / 2;
  const rawY = context.anchor?.y ?? vh / 2 - 160;
  const left = Math.max(12, Math.min(rawX, vw - popupW - 12));
  const top =
    rawY + popupMaxH + 16 > vh
      ? Math.max(12, rawY - Math.min(popupMaxH, 320) - 12)
      : Math.max(12, rawY + 14);

  return (
    <div
      ref={popupRef}
      role={inline ? "region" : "dialog"}
      aria-label="Hachidori Dictionary Popup"
      style={inline ? undefined : { top, left, width: Math.min(popupW, vw - 24) }}
      className={
        inline
          ? "flex max-h-60 flex-col overflow-hidden rounded-xl border border-[var(--m3-outline-variant)]/70 bg-[var(--m3-surface)]"
          : "fixed z-[80] flex max-h-[420px] flex-col overflow-hidden rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] shadow-2xl"
      }
    >
      {/* Header */}
      {!inline && (
        <div className="flex items-center justify-between gap-2 border-b border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] px-3.5 py-2">
          <div className="flex min-w-0 items-center gap-1.5 text-xs font-semibold text-[var(--m3-on-surface)]">
            <BookOpen className="h-3.5 w-3.5 shrink-0 text-[var(--m3-primary)]" />
            <span className="truncate">Hachidori Dictionary</span>
            <span className="truncate font-normal text-[var(--m3-on-surface-variant)]">
              · {context.query.slice(0, 18)}
            </span>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close dictionary popup"
            className="rounded-full p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {/* Body */}
      <div className="flex-1 space-y-3 overflow-y-auto p-3.5 text-xs">
        {mineError && (
          <div className="flex items-start gap-1.5 rounded-xl border border-rose-500/30 bg-rose-500/10 px-2.5 py-2 text-[11px] text-rose-300">
            <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>{mineError}</span>
          </div>
        )}

        {loading ? (
          <div className="flex items-center justify-center gap-2 py-8 text-[var(--m3-on-surface-variant)]">
            <Loader2 className="h-4 w-4 animate-spin text-[var(--m3-primary)]" />
            {useEmbedded
              ? "Looking up via Embedded Hachidori (hoshidicts Wasm)..."
              : "Looking up via Hachidori Relay..."}
          </div>
        ) : error ? (
          <div className="space-y-1.5 rounded-xl border border-amber-500/30 bg-amber-500/10 p-3 text-[11px] text-amber-200">
            <div className="flex items-center gap-1.5 font-semibold">
              <AlertCircle className="h-3.5 w-3.5 shrink-0" />
              {useEmbedded
                ? "Embedded Hachidori (hoshidicts Wasm) unavailable"
                : "Hachidori Relay / Yomitan API unreachable"}
            </div>
            <p className="text-[var(--m3-on-surface-variant)]">{error}</p>
            <p className="text-[10px] text-[var(--m3-on-surface-variant)]">
              {useEmbedded
                ? "Open Settings → Hachidori to install the embedded runtime, import a Yomitan dictionary (.zip), or switch to External Relay."
                : "Make sure Anki is open with the Hachidori Relay add-on (or Yomitan API) running, or configure the endpoint in Settings → Hachidori."}
            </p>
          </div>
        ) : !result || result.entries.length === 0 ? (
          <div className="py-6 text-center text-[var(--m3-on-surface-variant)]">
            No dictionary entries found for &ldquo;{context.query}&rdquo;.
          </div>
        ) : (
          result.entries.map((entry, idx) => {
            const mined = minedMap[idx];
            const isMining = miningIdx === idx;
            return (
              <article
                key={`${entry.headword}-${entry.reading}-${idx}`}
                className="space-y-2 rounded-xl border border-[var(--m3-outline-variant)]/60 bg-[var(--m3-surface-low)] p-3"
              >
                <div className="flex items-start justify-between gap-2">
                  <div>
                    <div className="flex flex-wrap items-baseline gap-2">
                      <span className="text-base font-bold text-[var(--m3-on-surface)]">
                        {entry.headword}
                      </span>
                      {entry.reading && entry.reading !== entry.headword && (
                        <span className="text-xs text-[var(--m3-on-surface-variant)]">
                          {entry.reading}
                        </span>
                      )}
                    </div>
                    <div className="mt-1 flex flex-wrap items-center gap-1">
                      {entry.deinflectionTrace.length > 0 && (
                        <span className="rounded-full bg-[var(--m3-secondary-container)] px-2 py-0.5 text-[10px] font-medium text-[var(--m3-on-secondary-container)]">
                          {entry.deinflectionTrace.join(" ← ")}
                        </span>
                      )}
                      {entry.pitchAccents.map((pa, pIdx) => (
                        <span
                          key={`${pa.dictionary}-${pIdx}`}
                          className="rounded-full bg-indigo-500/15 px-2 py-0.5 font-mono text-[10px] font-semibold text-indigo-300"
                          title={pa.dictionary}
                        >
                          {formatPitchBadge(pa.positions)}
                        </span>
                      ))}
                      {entry.frequencies.slice(0, 3).map((fr, fIdx) => (
                        <span
                          key={`${fr.dictionary}-${fIdx}`}
                          className="rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-medium text-emerald-300"
                        >
                          {fr.dictionary}: {fr.displayValue}
                        </span>
                      ))}
                    </div>
                  </div>

                  <div className="flex shrink-0 items-center gap-1">
                    <button
                      type="button"
                      onClick={() => handleCopy(entry, idx)}
                      title="Copy word"
                      className="rounded-full border border-[var(--m3-outline-variant)] p-1.5 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                    >
                      {copiedIdx === idx ? (
                        <Check className="h-3 w-3 text-emerald-400" />
                      ) : (
                        <Copy className="h-3 w-3" />
                      )}
                    </button>
                    {mined ? (
                      <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/20 px-2.5 py-1 text-[10px] font-semibold text-emerald-300">
                        <Check className="h-3 w-3" />
                        Mined
                      </span>
                    ) : (
                      <button
                        type="button"
                        disabled={isMining}
                        onClick={() => void handleMine(entry, idx)}
                        className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-primary)] px-2.5 py-1 text-[10px] font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
                      >
                        {isMining ? (
                          <Loader2 className="h-3 w-3 animate-spin" />
                        ) : (
                          <Plus className="h-3 w-3" />
                        )}
                        Mine to Anki
                      </button>
                    )}
                  </div>
                </div>

                <div className="space-y-2">
                  {entry.definitions.map((def, dIdx) => (
                    <div key={`${def.dictionary}-${dIdx}`} className="space-y-1">
                      <div className="flex flex-wrap items-center gap-1">
                        <span className="rounded bg-[var(--m3-primary-container)] px-1.5 py-0.5 text-[10px] font-semibold text-[var(--m3-on-primary-container)]">
                          {def.dictionary}
                        </span>
                        {def.tags.map((t, tIdx) => (
                          <span
                            key={`${t}-${tIdx}`}
                            className="rounded bg-[var(--m3-surface-high)] px-1.5 py-0.5 text-[10px] text-[var(--m3-on-surface-variant)]"
                          >
                            {t}
                          </span>
                        ))}
                      </div>
                      <ol className="list-decimal space-y-0.5 pl-4 text-[11px] leading-relaxed text-[var(--m3-on-surface)]">
                        {def.glosses.slice(0, 6).map((g, gIdx) => (
                          <li key={gIdx}>{g}</li>
                        ))}
                      </ol>
                    </div>
                  ))}
                </div>
              </article>
            );
          })
        )}
      </div>
    </div>
  );
}
