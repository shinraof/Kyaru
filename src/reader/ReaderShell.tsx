import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  ArrowLeft,
  BookOpen,
  ChevronLeft,
  ChevronRight,
  FileAudio,
  Film,
  FolderOpen,
  Highlighter,
  Images,
  PanelRight,
  Plus,
  Radio,
  Save,
  Trash2,
} from "lucide-react";
import { formatDuration } from "../dashboard/formatters";
import type {
  AppServices,
  HoshiHighlight,
  HoshiHighlightColor,
  LiveStatsSnapshot,
  MediaAssetInfo,
  Unit,
  UnitReaderProgress,
  WorkDetail,
} from "../services/types";
import { HoshiEpubReader } from "./epub/HoshiEpubReader";
import { MangaReader } from "./manga/MangaReader";
import { VideoPlayer } from "../watch/VideoPlayer";
import { MediaAssetBindModal } from "./MediaAssetBindModal";
import {
  computePercentComplete,
  formatTimestampSeconds,
  getMediaBadgeLabel,
  HOSHI_HIGHLIGHT_SWATCHES,
  inferAssetKindFromName,
  inferSurfaceForWorkAndAsset,
  parseUnitReaderProgress,
  type ReaderSurface,
} from "./progress";

export interface ReaderShellProps {
  services: AppServices;
  workUid: string;
  unitUid: string;
  onClose: () => void;
  onSelectUnit: (unitUid: string) => void;
}

const HIGHLIGHT_COLORS: HoshiHighlightColor[] = [
  "yellow",
  "green",
  "blue",
  "pink",
  "purple",
];

function formatDiagnosticStreamUrl(url: string | null): string {
  if (!url) return "—";
  return url.replace(
    /^(https?:\/\/(?:127\.0\.0\.1|localhost):\d+\/stream\/)[^/]+(\/.*)$/i,
    "$1•••$2",
  );
}

export function ReaderShell({
  services,
  workUid,
  unitUid,
  onClose,
  onSelectUnit,
}: ReaderShellProps) {
  const [detail, setDetail] = useState<WorkDetail | null>(null);
  const [assetInfo, setAssetInfo] = useState<MediaAssetInfo | null>(null);
  const [progress, setProgress] = useState<UnitReaderProgress>(() =>
    parseUnitReaderProgress("{}"),
  );
  const [liveStats, setLiveStats] = useState<LiveStatsSnapshot | null>(null);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [lastSavedAt, setLastSavedAt] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [showBindModal, setShowBindModal] = useState(false);
  const [reloadNonce, setReloadNonce] = useState(0);
  const [sidePanelOverride, setSidePanelOverride] = useState<boolean | null>(
    null,
  );

  // Playback ref & state
  const mediaRef = useRef<HTMLVideoElement & HTMLAudioElement>(null);
  const [isPlaying, setIsPlaying] = useState(false);
  const [mediaLoadError, setMediaLoadError] = useState<string | null>(null);
  const [initialSeekApplied, setInitialSeekApplied] = useState(false);
  const [resolvedMediaStreamUrl, setResolvedMediaStreamUrl] = useState<string | null>(
    null,
  );

  // Hoshi highlight form state
  const [hlText, setHlText] = useState("");
  const [hlFurigana, setHlFurigana] = useState("");
  const [hlColor, setHlColor] = useState<HoshiHighlightColor>("yellow");

  // Quick live reading event logger state (feeds M4 NLP + M3 telemetry)
  const [passageText, setPassageText] = useState("");
  const [passagePages, setPassagePages] = useState(0);
  const [loggingEvent, setLoggingEvent] = useState(false);

  const progressRef = useRef<UnitReaderProgress>(progress);
  progressRef.current = progress;
  const dirtyRef = useRef(false);
  const saveTimerRef = useRef<number | null>(null);
  const loadedUnitUidRef = useRef<string | null>(null);

  const unit: Unit | null = useMemo(
    () => detail?.units.find((u) => u.uid === unitUid) ?? null,
    [detail, unitUid],
  );

  const sortedUnits = useMemo(
    () =>
      detail ? [...detail.units].sort((a, b) => a.sortIndex - b.sortIndex) : [],
    [detail],
  );
  const unitIdx = sortedUnits.findIndex((u) => u.uid === unitUid);
  const prevUnit = unitIdx > 0 ? sortedUnits[unitIdx - 1] : null;
  const nextUnit =
    unitIdx >= 0 && unitIdx + 1 < sortedUnits.length
      ? sortedUnits[unitIdx + 1]
      : null;

  const surface: ReaderSurface = useMemo(() => {
    if (!detail) return "epub";
    const assetKind =
      assetInfo?.assetKind ?? inferAssetKindFromName(unit?.mediaAssetUri);
    return inferSurfaceForWorkAndAsset(
      detail.work.category,
      detail.work.subcategory,
      assetKind,
    );
  }, [detail, assetInfo?.assetKind, unit?.mediaAssetUri]);

  const fallbackStreamUrl = useMemo(() => {
    if (!unit) return null;
    return services.resolveUnitMediaStreamUrl(
      unit.uid,
      assetInfo?.mediaAssetUri ?? unit.mediaAssetUri,
    );
  }, [services, unit, assetInfo?.mediaAssetUri]);

  const activeUnitUid = unit?.uid ?? null;
  const activeMediaAssetUri =
    assetInfo?.mediaAssetUri ?? unit?.mediaAssetUri ?? null;
  const effectiveVideoMediaUri =
    unit?.mediaAssetUri ||
    (assetInfo?.exists && assetInfo.mediaAssetUri ? assetInfo.mediaAssetUri : null);
  const needsShellAvStream = Boolean(
    !loading &&
      activeUnitUid &&
      assetInfo?.exists &&
      (surface === "audio" || (surface === "video" && !effectiveVideoMediaUri)),
  );

  useEffect(() => {
    if (!needsShellAvStream || !activeUnitUid) {
      setResolvedMediaStreamUrl(null);
      return;
    }
    let active = true;
    setResolvedMediaStreamUrl(null);
    setMediaLoadError(null);
    void services
      .resolveUnitVideoStream(activeUnitUid)
      .then((res) => {
        if (!active) return;
        const nextUrl = res.streamUrl.trim();
        if (nextUrl) {
          setResolvedMediaStreamUrl(nextUrl);
        } else {
          setResolvedMediaStreamUrl(
            services.resolveUnitMediaStreamUrl(activeUnitUid, activeMediaAssetUri),
          );
        }
      })
      .catch((err) => {
        if (!active) return;
        setResolvedMediaStreamUrl(null);
        setMediaLoadError(err instanceof Error ? err.message : String(err));
      });
    return () => {
      active = false;
    };
  }, [
    needsShellAvStream,
    services,
    activeUnitUid,
    activeMediaAssetUri,
    reloadNonce,
  ]);

  const streamUrl = needsShellAvStream
    ? resolvedMediaStreamUrl
    : fallbackStreamUrl;

  const hasReadableEpub =
    surface === "epub" &&
    Boolean(
      assetInfo &&
        assetInfo.exists &&
        (assetInfo.sourceKind === "managed" ||
          assetInfo.sourceKind === "local_path"),
    );
  const hasReadableManga =
    surface === "manga" &&
    Boolean(
      assetInfo &&
        assetInfo.exists &&
        (assetInfo.sourceKind === "managed" ||
          assetInfo.sourceKind === "local_path") &&
        /\.(cbz|zip|mokuro)$/i.test(
          assetInfo.mediaAssetUri ??
            unit?.mediaAssetUri ??
            assetInfo.fileName ??
            "",
        ),
    );
  const showSidePanel =
    sidePanelOverride ?? !(hasReadableEpub || hasReadableManga);

  const flushProgress = useCallback(
    async (
      targetUnitUid: string,
      opts?: { markOpened?: boolean; autoSetOngoing?: boolean },
    ) => {
      if (saveTimerRef.current !== null) {
        window.clearTimeout(saveTimerRef.current);
        saveTimerRef.current = null;
      }
      if (!dirtyRef.current && !opts?.markOpened) return;
      dirtyRef.current = false;
      setSaving(true);
      try {
        const updatedUnit = await services.saveUnitReaderProgress({
          unitUid: targetUnitUid,
          progress: progressRef.current,
          markOpened: opts?.markOpened ?? false,
          autoSetOngoing: opts?.autoSetOngoing ?? true,
        });
        setLastSavedAt(Date.now());
        setDetail((prev) =>
          prev
            ? {
                ...prev,
                units: prev.units.map((u) =>
                  u.uid === updatedUnit.uid ? updatedUnit : u,
                ),
              }
            : prev,
        );
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setSaving(false);
      }
    },
    [services],
  );

  const scheduleProgressUpdate = useCallback(
    (
      updater: (prev: UnitReaderProgress) => UnitReaderProgress,
      explicitPercent?: number,
    ) => {
      setProgress((prev) => {
        const next = updater(prev);
        next.activeSurface = surface;
        next.percentComplete =
          typeof explicitPercent === "number" && Number.isFinite(explicitPercent)
            ? Math.max(0, Math.min(100, explicitPercent))
            : computePercentComplete({
                ...next,
                percentComplete: 0,
              });
        progressRef.current = next;
        return next;
      });
      dirtyRef.current = true;
      if (saveTimerRef.current !== null) {
        window.clearTimeout(saveTimerRef.current);
      }
      saveTimerRef.current = window.setTimeout(() => {
        void flushProgress(unitUid, { autoSetOngoing: true });
      }, 600);
    },
    [flushProgress, surface, unitUid],
  );

  useEffect(() => {
    let active = true;
    setLoading(true);
    setError(null);
    setMediaLoadError(null);
    setInitialSeekApplied(false);
    setIsPlaying(false);
    setSidePanelOverride(null);

    Promise.all([
      services.getWorkDetail(workUid),
      services.inspectUnitMediaAsset(unitUid),
      services.getLiveStats(),
    ])
      .then(([workDetail, info, live]) => {
        if (!active) return;
        setDetail(workDetail);
        setAssetInfo(info);
        setLiveStats(live);
        void services.setWindowTitle(workDetail.work.title);

        const targetUnit = workDetail.units.find((u) => u.uid === unitUid);
        const parsed = parseUnitReaderProgress(targetUnit?.readerProgressJson);
        const resolvedKind =
          info.assetKind ?? inferAssetKindFromName(targetUnit?.mediaAssetUri);
        const initialSurface = inferSurfaceForWorkAndAsset(
          workDetail.work.category,
          workDetail.work.subcategory,
          resolvedKind,
        );
        const initialized: UnitReaderProgress = {
          ...parsed,
          activeSurface: initialSurface,
          epub:
            parsed.epub ??
            (initialSurface === "epub"
              ? {
                  bookmark: {
                    chapterIndex: 0,
                    progress: 0,
                    characterCount: 0,
                  },
                  highlights: [],
                }
              : null),
          manga:
            parsed.manga ??
            (initialSurface === "manga"
              ? {
                  currentPage: 1,
                  totalPages: targetUnit?.pageCount || 1,
                  pageMode: "single",
                  readingDirection: "rtl",
                }
              : null),
          playback:
            parsed.playback ??
            (initialSurface === "video" || initialSurface === "audio"
              ? {
                  positionSeconds: 0,
                  durationSeconds: targetUnit?.durationSeconds || 0,
                  playbackRate: 1.0,
                }
              : null),
        };
        setProgress(initialized);
        progressRef.current = initialized;
        loadedUnitUidRef.current = unitUid;

        // Touch lastOpenedAt so Continue Immersion picks up this unit cleanly
        dirtyRef.current = false;
        void services
          .saveUnitReaderProgress({
            unitUid,
            progress: initialized,
            markOpened: true,
            autoSetOngoing: false,
          })
          .catch(() => {});
      })
      .catch((err) => {
        if (active) setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (active) setLoading(false);
      });

    return () => {
      active = false;
      if (loadedUnitUidRef.current && dirtyRef.current) {
        void flushProgress(loadedUnitUidRef.current, { autoSetOngoing: true });
      } else if (saveTimerRef.current !== null) {
        window.clearTimeout(saveTimerRef.current);
      }
    };
  }, [services, workUid, unitUid, flushProgress]);

  useEffect(() => {
    let unsub: (() => void) | null = null;
    services
      .subscribeLiveStats((snap) => {
        setLiveStats(snap);
      })
      .then((fn) => {
        unsub = fn;
      })
      .catch(() => {});
    return () => {
      if (unsub) unsub();
    };
  }, [services]);

  // Emit focus/unfocus telemetry breaks cleanly while reader is active
  useEffect(() => {
    const handleUnfocus = () => {
      if (dirtyRef.current) {
        void flushProgress(unitUid, { autoSetOngoing: true });
      }
      void services
        .ingestBreakEvent({
          kind: "window_unfocus",
          workUid,
        })
        .catch(() => {});
    };
    const handleVisibility = () => {
      if (document.hidden) {
        handleUnfocus();
      }
    };
    window.addEventListener("blur", handleUnfocus);
    document.addEventListener("visibilitychange", handleVisibility);
    return () => {
      window.removeEventListener("blur", handleUnfocus);
      document.removeEventListener("visibilitychange", handleVisibility);
    };
  }, [services, workUid, unitUid, flushProgress]);

  // 5-second playback heartbeat for Video & Audio units while playing + focused
  useEffect(() => {
    if (!isPlaying || !detail || (surface !== "video" && surface !== "audio")) {
      return;
    }
    const timer = window.setInterval(() => {
      if (document.hidden) return;
      const el = mediaRef.current;
      const rate = el?.playbackRate && el.playbackRate > 0 ? el.playbackRate : 1;
      void services
        .ingestHeartbeat({
          workUid,
          unitUid,
          category: detail.work.category,
          wallDeltaMs: 5000,
          mediaDurationDeltaMs: Math.round(5000 * rate),
          playbackSpeed: rate,
          paused: false,
          focused: true,
        })
        .then(setLiveStats)
        .catch(() => {});
    }, 5000);
    return () => window.clearInterval(timer);
  }, [isPlaying, detail, surface, services, workUid, unitUid]);

  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const onSelectUnitRef = useRef(onSelectUnit);
  onSelectUnitRef.current = onSelectUnit;

  const handleCloseShell = useCallback(async () => {
    await flushProgress(unitUid, { autoSetOngoing: true });
    onCloseRef.current();
  }, [flushProgress, unitUid]);

  const handleSwitchUnit = useCallback(
    async (targetUnitUid: string) => {
      if (targetUnitUid === unitUid) return;
      await flushProgress(unitUid, { autoSetOngoing: true });
      onSelectUnitRef.current(targetUnitUid);
    },
    [flushProgress, unitUid],
  );

  const handleFlushCurrentProgress = useCallback(
    () => flushProgress(unitUid, { autoSetOngoing: true }),
    [flushProgress, unitUid],
  );

  const handleOpenBindModal = useCallback(() => {
    setShowBindModal(true);
  }, []);

  const handleBackFromChild = useCallback(() => {
    void handleCloseShell();
  }, [handleCloseShell]);

  const handleSelectUnitFromChild = useCallback(
    (nextUid: string) => {
      void handleSwitchUnit(nextUid);
    },
    [handleSwitchUnit],
  );

  const handleUpdateEpubProgress = useCallback(
    (
      epubUpdater: (
        prev: NonNullable<UnitReaderProgress["epub"]>,
      ) => NonNullable<UnitReaderProgress["epub"]>,
      bookPct?: number,
    ) => {
      scheduleProgressUpdate(
        (prev) => ({
          ...prev,
          epub: epubUpdater(prev.epub ?? { highlights: [] }),
        }),
        bookPct,
      );
    },
    [scheduleProgressUpdate],
  );

  const fallbackUnitPages = unit?.pageCount || 1;
  const handleUpdateMangaProgress = useCallback(
    (
      mangaUpdater: (
        prev: NonNullable<UnitReaderProgress["manga"]>,
      ) => NonNullable<UnitReaderProgress["manga"]>,
      volPct?: number,
    ) => {
      scheduleProgressUpdate(
        (prev) => ({
          ...prev,
          manga: mangaUpdater(
            prev.manga ?? {
              currentPage: 1,
              totalPages: fallbackUnitPages,
              pageMode: "spread",
              readingDirection: "rtl",
            },
          ),
        }),
        volPct,
      );
    },
    [fallbackUnitPages, scheduleProgressUpdate],
  );

  const handleSavePlayback = useCallback(
    (
      playback: NonNullable<UnitReaderProgress["playback"]>,
      pctValue?: number,
    ) => {
      scheduleProgressUpdate(
        (prev) => ({
          ...prev,
          activeSurface: "video",
          playback,
        }),
        pctValue,
      );
    },
    [scheduleProgressUpdate],
  );

  const handleCloseVideoPlayer = useCallback(() => {
    void flushProgress(unitUid, { autoSetOngoing: true }).finally(() =>
      onCloseRef.current(),
    );
  }, [flushProgress, unitUid]);

  const handleSelectVideoUnit = useCallback(
    (nextUid: string) => {
      void flushProgress(unitUid, { autoSetOngoing: true });
      onSelectUnitRef.current(nextUid);
    },
    [flushProgress, unitUid],
  );

  const handleAddHighlight = (e: React.FormEvent) => {
    e.preventDefault();
    const text = hlText.trim();
    if (!text) return;
    const item: HoshiHighlight = {
      id: `hl-${Date.now().toString(36)}`,
      character: progress.epub?.bookmark?.characterCount ?? 0,
      offset: 0,
      text,
      textFurigana: hlFurigana.trim() || null,
      color: hlColor,
      createdAt: Date.now(),
    };
    scheduleProgressUpdate((prev) => ({
      ...prev,
      epub: {
        ...(prev.epub ?? { highlights: [] }),
        bookmark: prev.epub?.bookmark ?? {
          chapterIndex: 0,
          progress: 0,
          characterCount: 0,
        },
        highlights: [item, ...(prev.epub?.highlights ?? [])],
      },
    }));
    setHlText("");
    setHlFurigana("");
  };

  const handleDeleteHighlight = (id: string) => {
    scheduleProgressUpdate((prev) => ({
      ...prev,
      epub: {
        ...(prev.epub ?? { highlights: [] }),
        highlights: (prev.epub?.highlights ?? []).filter((h) => h.id !== id),
      },
    }));
  };

  const handleSubmitReadingEvent = async (e: React.FormEvent) => {
    e.preventDefault();
    const text = passageText.trim();
    if (!text || !detail) return;
    setLoggingEvent(true);
    setError(null);
    try {
      const snap = await services.ingestReadingEvents([
        {
          workUid,
          unitUid,
          category: detail.work.category,
          subcategory: detail.work.subcategory,
          rawText: text,
          pagesDelta: passagePages > 0 ? passagePages : 0,
          mediaPositionMs:
            surface === "video" || surface === "audio"
              ? Math.round((progress.playback?.positionSeconds ?? 0) * 1000)
              : undefined,
          source: "kyaru:reader",
        },
      ]);
      setLiveStats(snap);
      setPassageText("");
      setPassagePages(0);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoggingEvent(false);
    }
  };

  const SurfaceIcon =
    surface === "video"
      ? Film
      : surface === "audio"
        ? FileAudio
        : surface === "manga"
          ? Images
          : BookOpen;

  const badgeExt = getMediaBadgeLabel(assetInfo?.mediaAssetUri ?? unit?.mediaAssetUri);
  const pct = computePercentComplete(progress);

  if (!loading && detail && unit && surface === "epub" && hasReadableEpub) {
    return (
      <div className="relative h-full w-full overflow-hidden">
        <HoshiEpubReader
          services={services}
          workUid={workUid}
          workCategory={detail.work.category}
          workSubcategory={detail.work.subcategory}
          unit={unit}
          epubProgress={progress.epub}
          onUpdateEpubProgress={handleUpdateEpubProgress}
          onFlushProgress={handleFlushCurrentProgress}
          onLiveStats={setLiveStats}
          onBack={handleBackFromChild}
          liveStats={liveStats}
          assetInfo={assetInfo}
          sortedUnits={sortedUnits}
          onSelectUnit={handleSelectUnitFromChild}
          onOpenBindModal={handleOpenBindModal}
        />
        {showBindModal && (
          <MediaAssetBindModal
            services={services}
            work={detail.work}
            unit={unit}
            onClose={() => setShowBindModal(false)}
            onUnitUpdated={(updatedUnit, nextInfo) => {
              if (nextInfo) setAssetInfo(nextInfo);
              setDetail((prev) =>
                prev
                  ? {
                      ...prev,
                      units: prev.units.map((u) =>
                        u.uid === updatedUnit.uid
                          ? {
                              ...u,
                              mediaAssetUri: updatedUnit.mediaAssetUri,
                              mediaAssetSha256: updatedUnit.mediaAssetSha256,
                              updatedAt: Date.now(),
                            }
                          : u,
                      ),
                    }
                  : prev,
              );
              setMediaLoadError(null);
              setInitialSeekApplied(false);
              setReloadNonce((n) => n + 1);
            }}
          />
        )}
      </div>
    );
  }

  if (!loading && detail && unit && surface === "manga" && hasReadableManga) {
    return (
      <div className="relative h-full w-full overflow-hidden">
        <MangaReader
          services={services}
          workUid={workUid}
          workCategory={detail.work.category}
          workSubcategory={detail.work.subcategory}
          unit={unit}
          mangaProgress={progress.manga}
          onUpdateMangaProgress={handleUpdateMangaProgress}
          onFlushProgress={handleFlushCurrentProgress}
          onLiveStats={setLiveStats}
          onBack={handleBackFromChild}
          liveStats={liveStats}
          assetInfo={assetInfo}
          sortedUnits={sortedUnits}
          onSelectUnit={handleSelectUnitFromChild}
          onOpenBindModal={handleOpenBindModal}
          reloadNonce={reloadNonce}
        />
        {showBindModal && (
          <MediaAssetBindModal
            services={services}
            work={detail.work}
            unit={unit}
            onClose={() => setShowBindModal(false)}
            onUnitUpdated={(updatedUnit, nextInfo) => {
              if (nextInfo) setAssetInfo(nextInfo);
              setDetail((prev) =>
                prev
                  ? {
                      ...prev,
                      units: prev.units.map((u) =>
                        u.uid === updatedUnit.uid
                          ? {
                              ...u,
                              mediaAssetUri: updatedUnit.mediaAssetUri,
                              mediaAssetSha256: updatedUnit.mediaAssetSha256,
                              updatedAt: Date.now(),
                            }
                          : u,
                      ),
                    }
                  : prev,
              );
              setMediaLoadError(null);
              setInitialSeekApplied(false);
              setReloadNonce((n) => n + 1);
            }}
          />
        )}
      </div>
    );
  }

  if (!loading && detail && unit && surface === "video" && effectiveVideoMediaUri) {
    const effectiveUnit =
      unit.mediaAssetUri === effectiveVideoMediaUri
        ? unit
        : { ...unit, mediaAssetUri: effectiveVideoMediaUri };
    return (
      <div
        data-native-video-cutout="true"
        className="relative h-full w-full overflow-hidden"
      >
        <VideoPlayer
          services={services}
          workUid={workUid}
          workTitle={detail.work.title}
          workCategory={detail.work.category}
          workSubcategory={detail.work.subcategory}
          unit={effectiveUnit}
          initialPlayback={progress.playback}
          prevUnit={prevUnit}
          nextUnit={nextUnit}
          onSelectUnit={handleSelectVideoUnit}
          onSavePlayback={handleSavePlayback}
          onLiveStats={setLiveStats}
          onClose={handleCloseVideoPlayer}
        />
      </div>
    );
  }

  return (
    <div className="flex h-full w-full flex-col bg-[var(--m3-surface)] text-[var(--m3-on-surface)]">
      {/* Immersive Top App Bar */}
      <header className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] px-5 py-3">
        <div className="flex min-w-0 items-center gap-3">
          <button
            type="button"
            onClick={() => void handleCloseShell()}
            className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-surface-high)] px-3.5 py-1.5 text-xs font-semibold text-[var(--m3-on-surface)] hover:bg-[var(--m3-primary-container)] hover:text-[var(--m3-on-primary-container)] cursor-pointer"
          >
            <ArrowLeft className="h-4 w-4" />
            Back to Dashboard
          </button>

          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <SurfaceIcon className="h-4 w-4 shrink-0 text-[var(--m3-primary)]" />
              <h1 className="truncate text-sm font-bold">
                {detail?.work.title ?? "Loading..."}
              </h1>
              {badgeExt && (
                <span className="rounded-full bg-[var(--m3-primary-container)] px-2 py-0.5 text-[10px] font-bold uppercase text-[var(--m3-on-primary-container)]">
                  {badgeExt}
                </span>
              )}
            </div>
            <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[11px] text-[var(--m3-on-surface-variant)]">
              <span>
                {detail?.work.category} · {detail?.work.subcategory}
              </span>
              <span>· {Math.round(pct)}%</span>
              {saving && <span className="text-[var(--m3-primary)]">Saving progress…</span>}
              {!saving && lastSavedAt && (
                <span>
                  Saved {new Date(lastSavedAt).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
                </span>
              )}
            </div>
          </div>
        </div>

        {/* Unit Selector & Live Session Telemetry Pill */}
        <div className="flex flex-wrap items-center gap-2">
          {liveStats?.activeSessionUid && liveStats.activeWorkUid === workUid && (
            <div className="inline-flex items-center gap-2 rounded-full bg-[var(--m3-primary-container)] px-3 py-1 text-[11px] font-medium text-[var(--m3-on-primary-container)]">
              <Radio className="h-3.5 w-3.5 animate-pulse text-[var(--m3-primary)]" />
              <span>{formatDuration(liveStats.activeReadingSeconds)}</span>
              {liveStats.charactersRead > 0 && (
                <span>· {liveStats.charactersRead.toLocaleString()} ch</span>
              )}
              {liveStats.liveCph > 0 && (
                <span>· {Math.round(liveStats.liveCph).toLocaleString()} cph</span>
              )}
              {liveStats.livePph > 0 && (
                <span>· {Math.round(liveStats.livePph).toLocaleString()} pph</span>
              )}
            </div>
          )}

          {sortedUnits.length > 0 && (
            <div className="flex items-center gap-1 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] px-1.5 py-0.5">
              <button
                type="button"
                disabled={!prevUnit}
                onClick={() => prevUnit && void handleSwitchUnit(prevUnit.uid)}
                title="Previous unit"
                className="rounded-full p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-lowest)] disabled:opacity-35 cursor-pointer"
              >
                <ChevronLeft className="h-4 w-4" />
              </button>
              <select
                value={unitUid}
                onChange={(e) => void handleSwitchUnit(e.target.value)}
                aria-label="Select unit"
                className="max-w-[200px] bg-transparent text-xs font-medium text-[var(--m3-on-surface)] focus:outline-none"
              >
                {sortedUnits.map((u) => (
                  <option key={u.uid} value={u.uid}>
                    {u.numberLabel ? `#${u.numberLabel} ` : ""}
                    {u.title || u.unitKind}
                  </option>
                ))}
              </select>
              <button
                type="button"
                disabled={!nextUnit}
                onClick={() => nextUnit && void handleSwitchUnit(nextUnit.uid)}
                title="Next unit"
                className="rounded-full p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-lowest)] disabled:opacity-35 cursor-pointer"
              >
                <ChevronRight className="h-4 w-4" />
              </button>
            </div>
          )}

          {unit && (
            <button
              type="button"
              onClick={() => setShowBindModal(true)}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] px-3 py-1.5 text-xs font-semibold hover:bg-[var(--m3-primary-container)] cursor-pointer"
            >
              <FolderOpen className="h-3.5 w-3.5" />
              {assetInfo?.sourceKind === "none" ? "Bind Media" : "Manage Asset"}
            </button>
          )}

          {unit && (
            <button
              type="button"
              onClick={() => setSidePanelOverride(!showSidePanel)}
              aria-pressed={showSidePanel}
              className={`inline-flex items-center gap-1.5 rounded-full border px-3 py-1.5 text-xs font-semibold transition cursor-pointer ${
                showSidePanel
                  ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                  : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] hover:bg-[var(--m3-primary-container)]"
              }`}
              title="Toggle Telemetry & Manual Tools Panel"
            >
              <PanelRight className="h-3.5 w-3.5" />
              <span className="hidden sm:inline">Telemetry &amp; Tools</span>
            </button>
          )}
        </div>
      </header>

      {error && (
        <div className="mx-6 mt-4 rounded-2xl bg-[var(--m3-error)]/15 px-4 py-2.5 text-xs text-[var(--m3-error)]">
          {error}
        </div>
      )}

      {/* Reader / Player Workspace */}
      <div className="flex-1 overflow-y-auto p-6">
        {loading || !detail || !unit ? (
          <div className="flex h-64 items-center justify-center text-sm text-[var(--m3-on-surface-variant)]">
            Opening unit workspace…
          </div>
        ) : (
          <div
            className={`mx-auto grid ${
              hasReadableEpub ? "max-w-7xl" : "max-w-6xl"
            } gap-6 ${showSidePanel ? "lg:grid-cols-3" : "grid-cols-1"}`}
          >
            {/* Primary Consumption Surface */}
            <section
              className={`space-y-4 ${showSidePanel ? "lg:col-span-2" : ""}`}
            >
              {(!assetInfo || assetInfo.sourceKind === "none") && (
                <div className="m3-card-20 border border-dashed border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] p-8 text-center">
                  <SurfaceIcon className="mx-auto h-10 w-10 text-[var(--m3-primary)]" />
                  <h2 className="mt-3 text-base font-bold">
                    No media asset bound to this unit yet
                  </h2>
                  <p className="mx-auto mt-1 max-w-md text-xs text-[var(--m3-on-surface-variant)]">
                    Bind a local file in-place, upload into managed storage, or attach a stream URL to enable native playback, range streaming, and cross-device progress sync.
                  </p>
                  <button
                    type="button"
                    onClick={() => setShowBindModal(true)}
                    className="mt-4 inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 cursor-pointer"
                  >
                    <FolderOpen className="h-4 w-4" />
                    Bind or Upload Media
                  </button>
                </div>
              )}

              {assetInfo && assetInfo.sourceKind !== "none" && !assetInfo.exists && (
                <div className="m3-card-16 flex items-center justify-between gap-3 border border-[var(--m3-warning)]/50 bg-[var(--m3-secondary-container)] p-4 text-xs text-[var(--m3-on-secondary-container)]">
                  <div className="flex items-center gap-2.5">
                    <AlertTriangle className="h-5 w-5 shrink-0 text-[var(--m3-warning)]" />
                    <div>
                      <div className="font-semibold">
                        Bound media file is missing at its previous path
                      </div>
                      <div className="font-mono text-xs opacity-85">
                        {assetInfo.mediaAssetUri}
                      </div>
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={() => setShowBindModal(true)}
                    className="shrink-0 rounded-full bg-[var(--m3-primary)] px-3 py-1 font-semibold text-[var(--m3-on-primary)] cursor-pointer"
                  >
                    Relink
                  </button>
                </div>
              )}

              {/* Video / Audio Player Surface */}
              {(surface === "video" || surface === "audio") &&
                (streamUrl || mediaLoadError) &&
                assetInfo?.exists && (
                  <div className="m3-card-20 overflow-hidden border border-[var(--m3-outline-variant)] bg-black/90">
                    {streamUrl &&
                      (surface === "video" ? (
                        <video
                          ref={mediaRef}
                          key={streamUrl}
                          src={streamUrl}
                          controls
                          className="max-h-[540px] w-full bg-black"
                          onLoadedMetadata={(e) => {
                            const el = e.currentTarget;
                            if (!initialSeekApplied && progress.playback) {
                              const savedPos = progress.playback.positionSeconds;
                              if (
                                savedPos > 0 &&
                                Number.isFinite(el.duration) &&
                                savedPos < el.duration - 1
                              ) {
                                el.currentTime = savedPos;
                              }
                              if (progress.playback.playbackRate > 0) {
                                el.playbackRate = progress.playback.playbackRate;
                              }
                              setInitialSeekApplied(true);
                            }
                            if (Number.isFinite(el.duration) && el.duration > 0) {
                              scheduleProgressUpdate((prev) => ({
                                ...prev,
                                playback: {
                                  positionSeconds: el.currentTime,
                                  durationSeconds: el.duration,
                                  playbackRate: el.playbackRate,
                                  subtitleTrack: prev.playback?.subtitleTrack ?? null,
                                  audioTrack: prev.playback?.audioTrack ?? null,
                                  subtitleOffsetSeconds:
                                    prev.playback?.subtitleOffsetSeconds ?? null,
                                },
                              }));
                            }
                          }}
                          onPlay={() => {
                            setIsPlaying(true);
                            setMediaLoadError(null);
                          }}
                          onPause={() => {
                            setIsPlaying(false);
                            void services
                              .ingestBreakEvent({ kind: "pause", workUid })
                              .catch(() => {});
                            void flushProgress(unitUid, { autoSetOngoing: true });
                          }}
                          onTimeUpdate={(e) => {
                            const el = e.currentTarget;
                            scheduleProgressUpdate((prev) => ({
                              ...prev,
                              playback: {
                                positionSeconds: el.currentTime,
                                durationSeconds:
                                  Number.isFinite(el.duration) && el.duration > 0
                                    ? el.duration
                                    : prev.playback?.durationSeconds ??
                                      unit.durationSeconds,
                                playbackRate: el.playbackRate,
                                subtitleTrack: prev.playback?.subtitleTrack ?? null,
                                audioTrack: prev.playback?.audioTrack ?? null,
                                subtitleOffsetSeconds:
                                  prev.playback?.subtitleOffsetSeconds ?? null,
                              },
                            }));
                          }}
                          onRateChange={(e) => {
                            const el = e.currentTarget;
                            scheduleProgressUpdate((prev) => ({
                              ...prev,
                              playback: {
                                positionSeconds: el.currentTime,
                                durationSeconds:
                                  Number.isFinite(el.duration) && el.duration > 0
                                    ? el.duration
                                    : prev.playback?.durationSeconds ?? 0,
                                playbackRate: el.playbackRate,
                              },
                            }));
                          }}
                          onError={() =>
                            setMediaLoadError(
                              "Browser HTML5 video could not decode this container/codec (e.g., MKV/HEVC). Embedded libmpv arrives in Milestone 10; range streaming & playback resume remain ready.",
                            )
                          }
                        />
                      ) : (
                        <div className="bg-[var(--m3-surface-lowest)] p-6 text-[var(--m3-on-surface)]">
                          <div className="mb-3 flex items-center justify-between">
                            <span className="text-sm font-semibold">
                              {assetInfo.fileName ?? unit.title}
                            </span>
                            <span className="text-xs text-[var(--m3-on-surface-variant)]">
                              {formatTimestampSeconds(
                                progress.playback?.positionSeconds ?? 0,
                              )}{" "}
                              /{" "}
                              {formatTimestampSeconds(
                                progress.playback?.durationSeconds ??
                                  unit.durationSeconds,
                              )}
                            </span>
                          </div>
                          <audio
                            ref={mediaRef}
                            key={streamUrl}
                            src={streamUrl}
                            controls
                            className="w-full"
                            onLoadedMetadata={(e) => {
                              const el = e.currentTarget;
                              if (!initialSeekApplied && progress.playback) {
                                if (
                                  progress.playback.positionSeconds > 0 &&
                                  Number.isFinite(el.duration) &&
                                  progress.playback.positionSeconds < el.duration - 1
                                ) {
                                  el.currentTime = progress.playback.positionSeconds;
                                }
                                el.playbackRate = progress.playback.playbackRate || 1;
                                setInitialSeekApplied(true);
                              }
                            }}
                            onPlay={() => {
                              setIsPlaying(true);
                              setMediaLoadError(null);
                            }}
                            onPause={() => {
                              setIsPlaying(false);
                              void services
                                .ingestBreakEvent({ kind: "pause", workUid })
                                .catch(() => {});
                              void flushProgress(unitUid, { autoSetOngoing: true });
                            }}
                            onTimeUpdate={(e) => {
                              const el = e.currentTarget;
                              scheduleProgressUpdate((prev) => ({
                                ...prev,
                                playback: {
                                  positionSeconds: el.currentTime,
                                  durationSeconds:
                                    Number.isFinite(el.duration) && el.duration > 0
                                      ? el.duration
                                      : prev.playback?.durationSeconds ??
                                        unit.durationSeconds,
                                  playbackRate: el.playbackRate,
                                },
                              }));
                            }}
                            onError={() =>
                              setMediaLoadError(
                                "Audio element could not decode this stream in the current runtime.",
                              )
                            }
                          />
                        </div>
                      ))}
                    {mediaLoadError && (
                      <div className="border-t border-[var(--m3-warning)]/40 bg-[var(--m3-secondary-container)] px-4 py-2.5 text-xs text-[var(--m3-on-secondary-container)]">
                        {mediaLoadError}
                      </div>
                    )}
                  </div>
                )}

              {/* Unbound or remote-URL EPUB fallback controls */}
              {surface === "epub" && !hasReadableEpub && (
                <div className="m3-card-20 space-y-5 border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] p-5">
                  {assetInfo?.sourceKind === "remote_stream" && (
                    <div className="rounded-xl border border-[var(--m3-warning)]/40 bg-[var(--m3-secondary-container)] p-3 text-xs text-[var(--m3-on-secondary-container)]">
                      Remote URLs cannot be unpacked into the EPUB reader directly. Use Manage Asset to bind a local or uploaded .epub archive.
                    </div>
                  )}
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div>
                      <span className="text-[11px] font-semibold uppercase tracking-wider text-[var(--m3-primary)]">
                        Hoshi-Reader EPUB Schema (M7 Integration Ready)
                      </span>
                      <h2 className="text-base font-bold">
                        {assetInfo?.fileName ?? unit.title ?? "EPUB Volume"}
                      </h2>
                    </div>
                    <button
                      type="button"
                      onClick={() =>
                        void flushProgress(unitUid, { autoSetOngoing: true })
                      }
                      className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-primary-container)] px-3 py-1 text-xs font-semibold text-[var(--m3-on-primary-container)] cursor-pointer"
                    >
                      <Save className="h-3.5 w-3.5" />
                      Save Now
                    </button>
                  </div>

                  {/* Bookmark Position */}
                  <div className="grid gap-3 sm:grid-cols-3">
                    <label className="rounded-xl bg-[var(--m3-surface-high)] p-3 text-xs">
                      <span className="text-[var(--m3-on-surface-variant)]">
                        Spine Chapter (1-indexed)
                      </span>
                      <input
                        type="number"
                        min={1}
                        value={(progress.epub?.bookmark?.chapterIndex ?? 0) + 1}
                        onChange={(e) => {
                          const idx = Math.max(
                            0,
                            (Number.parseInt(e.target.value, 10) || 1) - 1,
                          );
                          scheduleProgressUpdate((prev) => ({
                            ...prev,
                            epub: {
                              ...(prev.epub ?? { highlights: [] }),
                              bookmark: {
                                chapterIndex: idx,
                                progress: prev.epub?.bookmark?.progress ?? 0,
                                characterCount:
                                  prev.epub?.bookmark?.characterCount ?? 0,
                              },
                            },
                          }));
                        }}
                        className="mt-1 w-full bg-transparent text-base font-bold focus:outline-none"
                      />
                    </label>

                    <label className="rounded-xl bg-[var(--m3-surface-high)] p-3 text-xs">
                      <span className="text-[var(--m3-on-surface-variant)]">
                        Reading Progress (%)
                      </span>
                      <div className="mt-1 flex items-center gap-2">
                        <input
                          type="range"
                          min={0}
                          max={100}
                          value={Math.round(
                            (progress.epub?.bookmark?.progress ?? 0) * 100,
                          )}
                          onChange={(e) => {
                            const frac =
                              Math.max(
                                0,
                                Math.min(100, Number(e.target.value) || 0),
                              ) / 100;
                            scheduleProgressUpdate((prev) => ({
                              ...prev,
                              epub: {
                                ...(prev.epub ?? { highlights: [] }),
                                bookmark: {
                                  chapterIndex:
                                    prev.epub?.bookmark?.chapterIndex ?? 0,
                                  progress: frac,
                                  characterCount: Math.round(
                                    (unit.characterCount || 100_000) * frac,
                                  ),
                                },
                              },
                            }));
                          }}
                          className="w-full accent-[var(--m3-primary)]"
                        />
                        <span className="w-10 text-right font-mono font-bold">
                          {Math.round(
                            (progress.epub?.bookmark?.progress ?? 0) * 100,
                          )}
                          %
                        </span>
                      </div>
                    </label>

                    <label className="rounded-xl bg-[var(--m3-surface-high)] p-3 text-xs">
                      <span className="text-[var(--m3-on-surface-variant)]">
                        Cumulative Characters
                      </span>
                      <input
                        type="number"
                        min={0}
                        value={progress.epub?.bookmark?.characterCount ?? 0}
                        onChange={(e) => {
                          const chars = Math.max(
                            0,
                            Number.parseInt(e.target.value, 10) || 0,
                          );
                          scheduleProgressUpdate((prev) => ({
                            ...prev,
                            epub: {
                              ...(prev.epub ?? { highlights: [] }),
                              bookmark: {
                                chapterIndex:
                                  prev.epub?.bookmark?.chapterIndex ?? 0,
                                progress: prev.epub?.bookmark?.progress ?? 0,
                                characterCount: chars,
                              },
                            },
                          }));
                        }}
                        className="mt-1 w-full bg-transparent text-base font-bold focus:outline-none"
                      />
                    </label>
                  </div>

                  {/* Hoshi 5-Color Highlights */}
                  <div className="space-y-3 border-t border-[var(--m3-outline-variant)] pt-4">
                    <div className="flex items-center justify-between">
                      <span className="inline-flex items-center gap-1.5 text-xs font-semibold">
                        <Highlighter className="h-4 w-4 text-[var(--m3-primary)]" />
                        Hoshi Highlights ({progress.epub?.highlights.length ?? 0})
                      </span>
                      {progress.epub?.sasayaki && (
                        <span className="text-[11px] text-[var(--m3-on-surface-variant)]">
                          Sasayaki Audio: {formatTimestampSeconds(progress.epub.sasayaki.lastPosition)} ({progress.epub.sasayaki.rate}x)
                        </span>
                      )}
                    </div>

                    <form
                      onSubmit={handleAddHighlight}
                      className="flex flex-wrap items-center gap-2"
                    >
                      <input
                        type="text"
                        value={hlText}
                        onChange={(e) => setHlText(e.target.value)}
                        placeholder="Add highlighted passage or phrase..."
                        className="min-w-[180px] flex-1 rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] px-3 py-1.5 text-xs focus:border-[var(--m3-primary)] focus:outline-none"
                      />
                      <input
                        type="text"
                        value={hlFurigana}
                        onChange={(e) => setHlFurigana(e.target.value)}
                        placeholder="Furigana (optional)"
                        className="w-36 rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] px-3 py-1.5 text-xs focus:border-[var(--m3-primary)] focus:outline-none"
                      />
                      <div className="flex items-center gap-1">
                        {HIGHLIGHT_COLORS.map((c) => (
                          <button
                            key={c}
                            type="button"
                            onClick={() => setHlColor(c)}
                            title={HOSHI_HIGHLIGHT_SWATCHES[c].label}
                            className={`h-5 w-5 rounded-full border-2 cursor-pointer ${
                              hlColor === c ? "border-[var(--m3-on-surface)] scale-110" : "border-transparent opacity-70"
                            }`}
                            style={{ backgroundColor: HOSHI_HIGHLIGHT_SWATCHES[c].dotHex }}
                          />
                        ))}
                      </div>
                      <button
                        type="submit"
                        className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-primary)] px-3 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] cursor-pointer"
                      >
                        <Plus className="h-3.5 w-3.5" />
                        Highlight
                      </button>
                    </form>

                    {(progress.epub?.highlights.length ?? 0) > 0 && (
                      <ul className="space-y-2">
                        {progress.epub!.highlights.map((hl) => {
                          const swatch = HOSHI_HIGHLIGHT_SWATCHES[hl.color];
                          return (
                            <li
                              key={hl.id}
                              className={`flex items-center justify-between gap-3 rounded-xl border px-3 py-2 text-xs ${swatch.chipStyle}`}
                            >
                              <div>
                                <span className="font-semibold">{hl.text}</span>
                                {hl.textFurigana && (
                                  <span className="ml-2 opacity-80">
                                    ({hl.textFurigana})
                                  </span>
                                )}
                              </div>
                              <button
                                type="button"
                                onClick={() => handleDeleteHighlight(hl.id)}
                                className="opacity-70 hover:opacity-100 cursor-pointer"
                                title="Remove highlight"
                              >
                                <Trash2 className="h-3.5 w-3.5" />
                              </button>
                            </li>
                          );
                        })}
                      </ul>
                    )}
                  </div>
                </div>
              )}

              {/* Manga Surface (M8 Mokuro/CBZ Canvas Integration Target) */}
              {surface === "manga" && (
                <div className="m3-card-20 space-y-4 border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] p-5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div>
                      <span className="text-[11px] font-semibold uppercase tracking-wider text-[var(--m3-primary)]">
                        Manga / Mokuro Progress (M8 Canvas Ready)
                      </span>
                      <h2 className="text-base font-bold">
                        {assetInfo?.fileName ?? unit.title ?? "Manga Volume"}
                      </h2>
                    </div>
                  </div>
                  <div className="grid gap-3 sm:grid-cols-3">
                    <label className="rounded-xl bg-[var(--m3-surface-high)] p-3 text-xs">
                      <span className="text-[var(--m3-on-surface-variant)]">
                        Current Page
                      </span>
                      <input
                        type="number"
                        min={0}
                        max={Math.max(1, progress.manga?.totalPages ?? unit.pageCount ?? 999)}
                        value={progress.manga?.currentPage ?? 1}
                        onChange={(e) => {
                          const p = Math.max(0, Number.parseInt(e.target.value, 10) || 0);
                          scheduleProgressUpdate((prev) => ({
                            ...prev,
                            manga: {
                              ...(prev.manga ?? { currentPage: 1, totalPages: unit.pageCount || 200 }),
                              currentPage: p,
                              totalPages: prev.manga?.totalPages || unit.pageCount || 200,
                            },
                          }));
                        }}
                        className="mt-1 w-full bg-transparent text-base font-bold focus:outline-none"
                      />
                    </label>
                    <label className="rounded-xl bg-[var(--m3-surface-high)] p-3 text-xs">
                      <span className="text-[var(--m3-on-surface-variant)]">
                        Total Pages
                      </span>
                      <input
                        type="number"
                        min={1}
                        value={progress.manga?.totalPages || unit.pageCount || 200}
                        onChange={(e) => {
                          const tp = Math.max(1, Number.parseInt(e.target.value, 10) || 1);
                          scheduleProgressUpdate((prev) => ({
                            ...prev,
                            manga: {
                              ...(prev.manga ?? { currentPage: 1, totalPages: tp }),
                              totalPages: tp,
                            },
                          }));
                        }}
                        className="mt-1 w-full bg-transparent text-base font-bold focus:outline-none"
                      />
                    </label>
                    <label className="rounded-xl bg-[var(--m3-surface-high)] p-3 text-xs">
                      <span className="text-[var(--m3-on-surface-variant)]">
                        Direction & Layout
                      </span>
                      <select
                        value={progress.manga?.readingDirection ?? "rtl"}
                        onChange={(e) =>
                          scheduleProgressUpdate((prev) => ({
                            ...prev,
                            manga: {
                              ...(prev.manga ?? { currentPage: 1, totalPages: unit.pageCount || 200 }),
                              readingDirection: e.target.value,
                            },
                          }))
                        }
                        className="mt-1.5 w-full bg-transparent text-xs font-semibold focus:outline-none"
                      >
                        <option value="rtl">RTL (Right to Left)</option>
                        <option value="ltr">LTR (Left to Right)</option>
                      </select>
                    </label>
                  </div>
                </div>
              )}
            </section>

            {/* Right Rail: Live Immersion Telemetry & Asset Diagnostics */}
            {showSidePanel && (
              <aside className="space-y-4">
                <div className="m3-card-20 border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] p-4">
                  <h3 className="text-xs font-bold uppercase tracking-wider text-[var(--m3-primary)]">
                    Emit Live Telemetry Event
                  </h3>
                  <p className="mt-1 text-[11px] text-[var(--m3-on-surface-variant)]">
                    Sends a real ReadingEvent into Rust LiveSessionTracker &amp; lindera NLP corpus.
                  </p>
                  <form onSubmit={handleSubmitReadingEvent} className="mt-3 space-y-2.5">
                    <textarea
                      rows={3}
                      value={passageText}
                      onChange={(e) => setPassageText(e.target.value)}
                      placeholder="日本語の文やセリフを入力..."
                      className="w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] px-3 py-2 text-xs focus:border-[var(--m3-primary)] focus:outline-none"
                    />
                    {surface === "manga" && (
                      <label className="flex items-center justify-between text-xs text-[var(--m3-on-surface-variant)]">
                        <span>Pages delta</span>
                        <input
                          type="number"
                          min={0}
                          value={passagePages}
                          onChange={(e) =>
                            setPassagePages(Math.max(0, Number.parseInt(e.target.value, 10) || 0))
                          }
                          className="w-20 rounded-lg border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] px-2 py-1 text-right text-xs text-[var(--m3-on-surface)]"
                        />
                      </label>
                    )}
                    <button
                      type="submit"
                      disabled={loggingEvent || !passageText.trim()}
                      className="w-full rounded-full bg-[var(--m3-primary)] py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 cursor-pointer disabled:opacity-50"
                    >
                      {loggingEvent ? "Recording..." : "Record Passage"}
                    </button>
                  </form>
                </div>

                <div className="m3-card-20 space-y-2 border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] p-4 text-xs">
                  <h3 className="font-bold uppercase tracking-wider text-[var(--m3-on-surface-variant)]">
                    Stream &amp; Integrity Diagnostics
                  </h3>
                  <div className="flex justify-between">
                    <span className="text-[var(--m3-on-surface-variant)]">Source Kind</span>
                    <span className="font-medium">{assetInfo?.sourceKind ?? "none"}</span>
                  </div>
                  <div className="flex justify-between">
                    <span className="text-[var(--m3-on-surface-variant)]">Resolved Stream</span>
                    <span className="max-w-[170px] truncate font-mono text-[11px]">
                      {formatDiagnosticStreamUrl(streamUrl)}
                    </span>
                  </div>
                  <div className="flex justify-between">
                    <span className="text-[var(--m3-on-surface-variant)]">SHA-256</span>
                    <span className="font-mono text-[11px]">
                      {assetInfo?.mediaAssetSha256
                        ? `${assetInfo.mediaAssetSha256.slice(0, 12)}…`
                        : "Pending / Stream"}
                    </span>
                  </div>
                </div>
              </aside>
            )}
          </div>
        )}
      </div>

      {showBindModal && detail && unit && (
        <MediaAssetBindModal
          services={services}
          work={detail.work}
          unit={unit}
          onClose={() => setShowBindModal(false)}
          onUnitUpdated={(updatedUnit, nextInfo) => {
            if (nextInfo) setAssetInfo(nextInfo);
            setDetail((prev) =>
              prev
                ? {
                    ...prev,
                    units: prev.units.map((u) =>
                      u.uid === updatedUnit.uid
                        ? {
                            ...u,
                            mediaAssetUri: updatedUnit.mediaAssetUri,
                            mediaAssetSha256: updatedUnit.mediaAssetSha256,
                            updatedAt: Date.now(),
                          }
                        : u,
                    ),
                  }
                : prev,
            );
            setMediaLoadError(null);
            setInitialSeekApplied(false);
          }}
        />
      )}
    </div>
  );
}
