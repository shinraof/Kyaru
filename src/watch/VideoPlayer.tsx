import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import {
  AlertCircle,
  ArrowLeft,
  ChevronLeft,
  ChevronRight,
  Loader2,
  Maximize,
  Minimize,
  Music,
  PanelRight,
  Pause,
  Play,
  Puzzle,
  Repeat,
  RotateCcw,
  Scissors,
  Search,
  Server,
  SlidersHorizontal,
  Sparkles,
  Subtitles,
  ThumbsDown,
  ThumbsUp,
  Upload,
  Volume2,
  X,
} from "lucide-react";
import { DictionaryPopup } from "../dictionary/DictionaryPopup";
import {
  extractTextAtPoint,
  matchesDictionaryHoverTrigger,
} from "../dictionary/triggerScan";
import { formatTimestampSeconds } from "../reader/progress";
import type {
  AppServices,
  ConnectVideoQuality,
  DictionaryConfig,
  LiveStatsSnapshot,
  MediaCategory,
  MediaPlaybackProgress,
  MediaServerPlaybackContext,
  MpvPluginsOverview,
  ScreenshotMode,
  SubtitleCue,
  SubtitleTokenAnnotation,
  Unit,
  VideoSubtitleTrack,
  WatchMiningSettings,
} from "../services/types";
import { formatCueRangeLabel, resolveCueTiming } from "./cueTiming";
import { JimakuSearchModal } from "./JimakuSearchModal";
import { keyboardEventToMpvKey } from "./mpvKeyMap";
import { useVideoEngine } from "./useVideoEngine";
import { VirtualizedTranscriptSidebar } from "./VirtualizedTranscriptSidebar";

export interface VideoPlayerProps {
  services: AppServices;
  workUid: string;
  workTitle: string;
  workCategory: MediaCategory;
  workSubcategory: string;
  unit: Unit;
  initialPlayback?: MediaPlaybackProgress | null;
  prevUnit?: Unit | null;
  nextUnit?: Unit | null;
  onSelectUnit?: (unitUid: string) => void;
  onSavePlayback: (playback: MediaPlaybackProgress, percentComplete: number) => void;
  onLiveStats?: (snap: LiveStatsSnapshot) => void;
  onClose: () => void;
}

export function VideoPlayer({
  services,
  workUid,
  workTitle,
  workCategory,
  workSubcategory,
  unit,
  initialPlayback = null,
  prevUnit = null,
  nextUnit = null,
  onSelectUnit,
  onSavePlayback,
  onLiveStats,
  onClose,
}: VideoPlayerProps) {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const subFileInputRef = useRef<HTMLInputElement | null>(null);
  const subOverlayRef = useRef<HTMLDivElement | null>(null);
  const lastHoverScanRef = useRef<{ key: string; at: number }>({ key: "", at: 0 });
  const seenCuesRef = useRef<Set<string>>(new Set());
  const inFlightCuesRef = useRef<Set<string>>(new Set());
  const pausedByLookupRef = useRef(false);
  const autoSelectedNativeSubRef = useRef<string | null>(null);
  const autoExtractedUnitRef = useRef<string | null>(null);
  const userChoseSubRef = useRef(false);
  const lastHeartbeatAtRef = useRef<number | null>(null);

  const [subTrack, setSubTrack] = useState<VideoSubtitleTrack | null>(null);
  const [subsHydrated, setSubsHydrated] = useState(false);
  const [subError, setSubError] = useState<string | null>(null);
  const [uploadingSub, setUploadingSub] = useState(false);
  const [showJimakuSearch, setShowJimakuSearch] = useState(false);
  const [showMpvPluginsBar, setShowMpvPluginsBar] = useState(false);
  const [mpvPlugins, setMpvPlugins] = useState<MpvPluginsOverview | null>(null);
  const [extractingTrackId, setExtractingTrackId] = useState<number | null>(null);
  const isMediaServerUnit = Boolean(
    unit.mediaAssetUri?.startsWith("kyaru-mediaserver://"),
  );
  const [mediaServerCtx, setMediaServerCtx] =
    useState<MediaServerPlaybackContext | null>(null);
  const [fetchingServerTrackId, setFetchingServerTrackId] = useState<
    string | null
  >(null);
  const [selectedServerTrackId, setSelectedServerTrackId] = useState<
    string | null
  >(null);
  const pendingRemoteSeekRef = useRef<number | null>(null);
  const remoteSeekAppliedUnitRef = useRef<string | null>(null);
  const msHasPlayedRef = useRef(false);
  const msPrevPlayingRef = useRef(false);
  const msLatestPosRef = useRef({ currentTime: 0, duration: 0 });
  const initialPosForMediaServerRef = useRef(
    initialPlayback?.positionSeconds ?? 0,
  );
  const unitUpdatedAtRef = useRef(unit.updatedAt || 0);
  initialPosForMediaServerRef.current = initialPlayback?.positionSeconds ?? 0;
  unitUpdatedAtRef.current = unit.updatedAt || 0;
  const [dictConfig, setDictConfig] = useState<DictionaryConfig | null>(null);
  const [miningSettings, setMiningSettings] = useState<WatchMiningSettings>({
    audioPadStartMs: 150,
    audioPadEndMs: 250,
    audioFormat: "mp3",
    screenshotMode: "webp",
    animatedAvifFps: 10,
    animatedAvifMaxWidth: 640,
    animatedAvifMaxDurationSec: 6,
    pictureField: null,
    sentenceAudioField: null,
    sentenceField: null,
    updateLastCardOverwrite: false,
  });
  const [savingMiningSettings, setSavingMiningSettings] = useState(false);
  const [annotationsByCue, setAnnotationsByCue] = useState<
    Map<number, SubtitleTokenAnnotation[]>
  >(() => new Map());

  // Subtitle & UI preferences
  const [subOffsetMs, setSubOffsetMs] = useState(
    Math.round((initialPlayback?.subtitleOffsetSeconds ?? 0) * 1000),
  );
  const [subFontSize, setSubFontSize] = useState(22);
  const [autoPauseOnLookup, setAutoPauseOnLookup] = useState(true);
  const [showSubSettings, setShowSubSettings] = useState(false);
  const [showSidebar, setShowSidebar] = useState(true);
  const [transcriptQuery, setTranscriptQuery] = useState("");
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [oscActive, setOscActive] = useState(true);
  const [hoveringOsc, setHoveringOsc] = useState(false);
  const [cursorActive, setCursorActive] = useState(true);
  const isFullscreenRef = useRef(false);
  const oscActiveRef = useRef(true);
  const hoveringOscRef = useRef(false);
  const oscHideTimerRef = useRef<number | null>(null);
  const cursorHideTimerRef = useRef<number | null>(null);
  const lastManualFsToggleAtRef = useRef(0);
  const fullscreenEnteredAtRef = useRef(0);
  const usesViewportFallbackFsRef = useRef(false);
  const sidebarBeforeFullscreenRef = useRef<boolean | null>(null);
  const showSidebarRef = useRef(showSidebar);
  showSidebarRef.current = showSidebar;
  isFullscreenRef.current = isFullscreen;
  oscActiveRef.current = oscActive;
  hoveringOscRef.current = hoveringOsc;

  // A-B Loop & Multi-cue selection
  const [abLoop, setAbLoop] = useState<{ start: number; end: number } | null>(
    null,
  );
  const [selectedRange, setSelectedRange] = useState<{
    startIdx: number;
    endIdx: number;
  } | null>(null);
  const lastClickedCueRef = useRef<number | null>(null);

  // Lookup card state
  const [lookupContext, setLookupContext] = useState<{
    query: string;
    sentence: string;
    cueIndex: number | null;
    startNudgeMs: number;
    endNudgeMs: number;
    screenshotMode: ScreenshotMode;
    screenshotDataUrl: string | null;
    screenshotFilename: string | null;
    audioDataUrl: string | null;
    audioFilename: string | null;
    capturingAudio: boolean;
    capturingAvif: boolean;
    mediaNote: string | null;
  } | null>(null);

  // GSM-style Update Last Card toast
  const [updatingLastCard, setUpdatingLastCard] = useState(false);
  const [lastCardToast, setLastCardToast] = useState<{
    message: string;
    ankiNoteId?: number;
    error?: boolean;
  } | null>(null);

  const onSavePlaybackRef = useRef(onSavePlayback);
  onSavePlaybackRef.current = onSavePlayback;
  const onLiveStatsRef = useRef(onLiveStats);
  onLiveStatsRef.current = onLiveStats;

  const persistProgress = useCallback(
    (
      pos: number,
      dur: number,
      rate: number,
      offsetMs: number,
      audioTrack?: string | null,
    ) => {
      const pct = dur > 0 ? Math.min(100, (pos / dur) * 100) : 0;
      onSavePlaybackRef.current(
        {
          positionSeconds: pos,
          durationSeconds: dur,
          playbackRate: rate,
          subtitleTrack: subTrack?.fileName ?? initialPlayback?.subtitleTrack ?? null,
          audioTrack: audioTrack ?? initialPlayback?.audioTrack ?? null,
          subtitleOffsetSeconds: offsetMs / 1000,
          subtitleAssetUri:
            subTrack?.subtitleAssetUri ?? initialPlayback?.subtitleAssetUri ?? null,
        },
        pct,
      );
    },
    [
      initialPlayback?.audioTrack,
      initialPlayback?.subtitleAssetUri,
      initialPlayback?.subtitleTrack,
      subTrack?.fileName,
      subTrack?.subtitleAssetUri,
    ],
  );

  const isConnectUnit = Boolean(
    unit.mediaAssetUri?.startsWith("kyaru-connect://"),
  );

  const engine = useVideoEngine({
    services,
    unitUid: unit.uid,
    isConnectUnit,
    initialPlayback,
    fallbackDurationSeconds: unit.durationSeconds || 0,
    stageRef,
    videoRef,
    onPersistProgress: (pos, dur, rate, audioTrack) =>
      persistProgress(pos, dur, rate, subOffsetMs, audioTrack),
    onAbLoopTick: (t) => (abLoop && t >= abLoop.end ? abLoop.start : null),
  });

  const {
    backend,
    loading: loadingStream,
    error: streamError,
    streamUrl,
    isTorrentStream,
    isConnectHostStream,
    connectVideoQuality,
    supportsTranscode,
    changingQuality,
    isPlaying,
    currentTime,
    duration,
    playbackRate,
    bufferingPercent,
    pausedForCache,
    audioTracks,
    embeddedSubtitleTracks,
    chapters,
    selectedAudioTrackId,
    selectedSubtitleTrackId,
    liveSubText,
    liveSubStart,
    liveSubEnd,
    togglePlayPause: engineTogglePlayPause,
    play: enginePlay,
    pause: enginePause,
    seekTo,
    setSpeed,
    setConnectQuality,
    setAudioTrack,
    setNativeSubtitleTrack,
    sendKeypress,
    triggerScriptBinding,
    captureFrame,
    html5Handlers,
  } = engine;

  // Load external subtitles + DictionaryConfig + WatchMiningSettings + MPV plugins per unit
  useEffect(() => {
    let active = true;
    setLookupContext(null);
    setAbLoop(null);
    setSubError(null);
    setSubTrack(null);
    setSubsHydrated(false);
    setSelectedRange(null);
    setAnnotationsByCue(new Map());
    seenCuesRef.current = new Set();
    inFlightCuesRef.current = new Set();
    userChoseSubRef.current = false;
    autoSelectedNativeSubRef.current = null;
    autoExtractedUnitRef.current = null;
    setMediaServerCtx(null);
    setSelectedServerTrackId(null);
    setFetchingServerTrackId(null);
    pendingRemoteSeekRef.current = null;
    remoteSeekAppliedUnitRef.current = null;
    msHasPlayedRef.current = false;
    msPrevPlayingRef.current = false;

    const mediaServerPrepPromise = isMediaServerUnit
      ? services.prepareMediaServerPlayback(unit.uid).catch(() => null)
      : Promise.resolve(null);

    void Promise.all([
      services.getUnitSubtitles(unit.uid).catch(() => null),
      services.getDictionaryConfig().catch(() => null),
      services.getWatchMiningSettings().catch(() => null),
      mediaServerPrepPromise,
      services.getMpvPluginsOverview().catch(() => null),
    ]).then(([subs, dCfg, mCfg, msCtx, pluginsOverview]) => {
      if (!active) return;
      if (pluginsOverview) {
        setMpvPlugins(pluginsOverview);
      }
      if (msCtx) {
        setMediaServerCtx(msCtx);
        if (msCtx.autoFetchedSubtitles && msCtx.autoFetchedSubtitles.cues.length > 0) {
          setSubTrack(msCtx.autoFetchedSubtitles);
          const jaTrack = msCtx.subtitleTracks.find(
            (t) => t.isJapanese && t.isText && t.downloadable,
          );
          if (jaTrack) {
            setSelectedServerTrackId(jaTrack.trackId);
          }
        } else {
          setSubTrack(subs);
        }
        const localPos = initialPosForMediaServerRef.current;
        const remotePos = msCtx.remotePositionSeconds;
        const remoteIsNewer =
          msCtx.remoteLastPlayedMs != null &&
          msCtx.remoteLastPlayedMs > unitUpdatedAtRef.current;
        if (
          msCtx.syncProgressTwoWay &&
          remotePos > 2 &&
          (localPos < 2 || (remoteIsNewer && Math.abs(remotePos - localPos) > 5))
        ) {
          pendingRemoteSeekRef.current = remotePos;
        }
      } else {
        setSubTrack(subs);
      }
      setSubsHydrated(true);
      if (dCfg) setDictConfig(dCfg);
      if (mCfg) setMiningSettings(mCfg);
    });

    return () => {
      active = false;
    };
  }, [isMediaServerUnit, services, unit.uid]);

  // Apply remote resume position once the media stream finishes loading
  useEffect(() => {
    if (
      !isMediaServerUnit ||
      loadingStream ||
      pendingRemoteSeekRef.current == null ||
      remoteSeekAppliedUnitRef.current === unit.uid
    ) {
      return;
    }
    const target = pendingRemoteSeekRef.current;
    pendingRemoteSeekRef.current = null;
    remoteSeekAppliedUnitRef.current = unit.uid;
    seekTo(target);
  }, [isMediaServerUnit, loadingStream, seekTo, unit.uid]);

  // Keep latest playback position for two-way media server reporting
  useEffect(() => {
    msLatestPosRef.current = { currentTime, duration };
  }, [currentTime, duration]);

  // Report play / pause / 30s heartbeat / stop progress back to Jellyfin or Plex
  // when per-server two-way sync is enabled.
  const syncProgressTwoWay = Boolean(
    isMediaServerUnit && mediaServerCtx?.syncProgressTwoWay,
  );

  useEffect(() => {
    if (!syncProgressTwoWay) return;
    const prevPlaying = msPrevPlayingRef.current;
    msPrevPlayingRef.current = isPlaying;

    const sendReport = (state: "playing" | "paused" | "stopped") => {
      const { currentTime: pos, duration: dur } = msLatestPosRef.current;
      void services
        .reportMediaServerProgress({
          unitUid: unit.uid,
          state,
          positionSeconds: Math.max(0, pos),
          durationSeconds: Math.max(0, dur),
        })
        .catch(() => {
          // Transient media server errors must never disrupt playback or telemetry
        });
    };

    if (isPlaying) {
      msHasPlayedRef.current = true;
      if (!prevPlaying) {
        sendReport("playing");
      }
      const timer = window.setInterval(() => {
        sendReport("playing");
      }, 30_000);
      return () => {
        window.clearInterval(timer);
      };
    } else if (prevPlaying && msHasPlayedRef.current) {
      sendReport("paused");
    }
    return undefined;
  }, [isPlaying, services, syncProgressTwoWay, unit.uid]);

  // Report "stopped" when unmounting or switching episodes
  useEffect(() => {
    if (!syncProgressTwoWay) return;
    const capturedUnitUid = unit.uid;
    return () => {
      if (!msHasPlayedRef.current) return;
      const { currentTime: pos, duration: dur } = msLatestPosRef.current;
      void services
        .reportMediaServerProgress({
          unitUid: capturedUnitUid,
          state: "stopped",
          positionSeconds: Math.max(0, pos),
          durationSeconds: Math.max(0, dur),
        })
        .catch(() => {});
    };
  }, [services, syncProgressTwoWay, unit.uid]);

  const cues: SubtitleCue[] = useMemo(() => subTrack?.cues ?? [], [subTrack]);

  // Auto-select the preferred Japanese (or first non-bitmap) embedded subtitle
  // track in libmpv so live sub-text and telemetry stay active even while
  // streaming a torrent, and extract full MKV cues once available locally.
  useEffect(() => {
    if (backend !== "libmpv" || !subsHydrated) return;
    if (userChoseSubRef.current) return;
    if (cues.length > 0 || embeddedSubtitleTracks.length === 0) return;

    const textTracks = embeddedSubtitleTracks.filter((t) => !t.isBitmap);
    if (textTracks.length === 0) return;

    const preferred =
      textTracks.find(
        (t) =>
          /^(ja|jpn)$/i.test(t.lang ?? "") ||
          /jp|jap|日本語/i.test(t.title ?? ""),
      ) ?? textTracks[0];
    const embeddedIndex = embeddedSubtitleTracks.findIndex(
      (t) => t.id === preferred.id,
    );
    if (embeddedIndex < 0) return;

    if (autoSelectedNativeSubRef.current !== unit.uid) {
      autoSelectedNativeSubRef.current = unit.uid;
      setNativeSubtitleTrack(preferred.id);
    }

    if (isTorrentStream || isMediaServerUnit || autoExtractedUnitRef.current === unit.uid) return;

    autoExtractedUnitRef.current = unit.uid;
    let active = true;
    setExtractingTrackId(preferred.id);
    void services
      .extractEmbeddedUnitSubtitle(unit.uid, embeddedIndex)
      .then((extracted) => {
        if (!active || userChoseSubRef.current) return;
        setSubTrack(extracted);
      })
      .catch(() => {
        // Non-fatal during automatic discovery; user can still select manually.
      })
      .finally(() => {
        if (active) setExtractingTrackId(null);
      });

    return () => {
      active = false;
    };
  }, [
    backend,
    cues.length,
    embeddedSubtitleTracks,
    isMediaServerUnit,
    isTorrentStream,
    services,
    setNativeSubtitleTrack,
    subsHydrated,
    unit.uid,
  ]);

  // Fetch sparse inline token annotations (lapsed_anki, lookup_leech, i1_target)
  useEffect(() => {
    if (cues.length === 0) {
      setAnnotationsByCue(new Map());
      return;
    }
    let active = true;
    void services
      .annotateSubtitleCues({
        cues: cues.map((c) => ({ index: c.index, text: c.text })),
      })
      .then((res) => {
        if (!active) return;
        const map = new Map<number, SubtitleTokenAnnotation[]>();
        for (const row of res.cues) {
          if (row.tokens.length > 0) {
            map.set(row.index, row.tokens);
          }
        }
        setAnnotationsByCue(map);
      })
      .catch(() => {
        if (active) setAnnotationsByCue(new Map());
      });
    return () => {
      active = false;
    };
  }, [cues, services]);

  const activeCues = useMemo(() => {
    if (cues.length === 0) return [];
    const t = currentTime + subOffsetMs / 1000;
    return cues.filter((c) => t >= c.startSeconds && t < c.endSeconds);
  }, [cues, currentTime, subOffsetMs]);

  const activeCue = useMemo(
    () => (activeCues.length > 0 ? activeCues[activeCues.length - 1] : null),
    [activeCues],
  );

  // Prefer structured external/extracted cue text (joining overlapping lines);
  // fall back to live mpv `sub-text` while streaming an incomplete MKV torrent.
  const displayedSubText = useMemo(() => {
    if (activeCues.length > 0) {
      const uniqueLines: string[] = [];
      for (const c of activeCues) {
        const trimmed = c.text.trim();
        if (trimmed && !uniqueLines.includes(trimmed)) {
          uniqueLines.push(trimmed);
        }
      }
      if (uniqueLines.length > 0) {
        return uniqueLines.join("\n");
      }
    }
    const liveTrimmed = liveSubText?.trim() ?? "";
    return liveTrimmed.length > 0 ? liveTrimmed : null;
  }, [activeCues, liveSubText]);

  // Emit unique subtitle cue reading events (deduplicated against replays / A-B loops),
  // capturing every active cue even when ASS signs/notes overlap dialogue.
  useEffect(() => {
    if (!isPlaying) return;
    const candidates: Array<{
      key: string;
      rawText: string;
      mediaPositionMs: number;
    }> = [];

    if (activeCues.length > 0) {
      for (const cue of activeCues) {
        const trimmed = cue.text.trim();
        if (!trimmed) continue;
        candidates.push({
          key: `${unit.uid}:cue:${cue.index}`,
          rawText: trimmed,
          mediaPositionMs: Math.max(0, Math.round(cue.startSeconds * 1000)),
        });
      }
    } else if (liveSubText && liveSubText.trim().length > 0) {
      const trimmed = liveSubText.trim();
      candidates.push({
        key: `${unit.uid}:live:${trimmed}`,
        rawText: trimmed,
        mediaPositionMs: Math.max(
          0,
          Math.round((liveSubStart ?? currentTime) * 1000),
        ),
      });
    }

    const pending = candidates.filter(
      (c) =>
        !seenCuesRef.current.has(c.key) && !inFlightCuesRef.current.has(c.key),
    );
    if (pending.length === 0) return;

    const unitAtSend = unit.uid;
    for (const item of pending) {
      inFlightCuesRef.current.add(item.key);
    }

    void services
      .ingestReadingEvents(
        pending.map((item) => ({
          workUid,
          unitUid: unitAtSend,
          category: workCategory,
          subcategory: workSubcategory,
          rawText: item.rawText,
          mediaPositionMs: item.mediaPositionMs,
          source: "kyaru:video",
          externalLineId: item.key,
        })),
      )
      .then((snap) => {
        for (const item of pending) {
          seenCuesRef.current.add(item.key);
        }
        onLiveStatsRef.current?.(snap);
      })
      .catch(() => {
        // Leave out of seenCuesRef so transient failures can retry.
      })
      .finally(() => {
        for (const item of pending) {
          inFlightCuesRef.current.delete(item.key);
        }
      });
  }, [
    activeCues,
    currentTime,
    isPlaying,
    liveSubStart,
    liveSubText,
    services,
    unit.uid,
    workCategory,
    workSubcategory,
    workUid,
  ]);

  // Clock-paced Watching heartbeat every 15s while playing, with partial flush on pause/unmount
  useEffect(() => {
    if (!isPlaying) {
      lastHeartbeatAtRef.current = null;
      return;
    }
    lastHeartbeatAtRef.current = Date.now();
    const sendHeartbeat = (elapsedMs: number) => {
      if (document.hidden || elapsedMs < 1_000) return;
      const wallDeltaMs = Math.min(30_000, Math.round(elapsedMs));
      void services
        .ingestHeartbeat({
          workUid,
          unitUid: unit.uid,
          category: workCategory,
          wallDeltaMs,
          mediaDurationDeltaMs: Math.round(wallDeltaMs * playbackRate),
          playbackSpeed: playbackRate,
          paused: false,
          focused: true,
        })
        .then((snap) => onLiveStatsRef.current?.(snap))
        .catch(() => {});
    };

    const interval = window.setInterval(() => {
      const now = Date.now();
      const prev = lastHeartbeatAtRef.current ?? now - 15_000;
      lastHeartbeatAtRef.current = now;
      sendHeartbeat(now - prev);
    }, 15_000);

    return () => {
      window.clearInterval(interval);
      if (lastHeartbeatAtRef.current != null) {
        const elapsed = Date.now() - lastHeartbeatAtRef.current;
        lastHeartbeatAtRef.current = null;
        sendHeartbeat(elapsed);
      }
    };
  }, [
    isPlaying,
    playbackRate,
    services,
    unit.uid,
    workCategory,
    workUid,
  ]);

  const togglePlayPause = useCallback(() => {
    pausedByLookupRef.current = false;
    engineTogglePlayPause();
  }, [engineTogglePlayPause]);

  const activeAudioStreamIndex = useMemo(() => {
    if (selectedAudioTrackId == null) return 0;
    const idx = audioTracks.findIndex((t) => t.id === selectedAudioTrackId);
    return idx >= 0 ? idx : 0;
  }, [audioTracks, selectedAudioTrackId]);

  const openLookup = useCallback(
    (query: string, sentence: string, cueIndex?: number | null) => {
      const trimmed = query.trim();
      if (!trimmed) return;
      if (autoPauseOnLookup && isPlaying) {
        enginePause();
        pausedByLookupRef.current = true;
      }
      const mode = miningSettings.screenshotMode;
      setLookupContext({
        query: trimmed,
        sentence,
        cueIndex: cueIndex ?? activeCue?.index ?? null,
        startNudgeMs: 0,
        endNudgeMs: 0,
        screenshotMode: mode,
        screenshotDataUrl: null,
        screenshotFilename: null,
        audioDataUrl: null,
        audioFilename: null,
        capturingAudio: false,
        capturingAvif: false,
        mediaNote: null,
      });
      void captureFrame().then((screenshot) => {
        if (!screenshot) return;
        setLookupContext((prev) =>
          prev && prev.query === trimmed && prev.sentence === sentence
            ? {
                ...prev,
                screenshotDataUrl: screenshot,
                screenshotFilename: `kyaru_${unit.uid.slice(0, 8)}_${Date.now()}.webp`,
              }
            : prev,
        );
      });
    },
    [
      activeCue?.index,
      autoPauseOnLookup,
      captureFrame,
      enginePause,
      isPlaying,
      miningSettings.screenshotMode,
      unit.uid,
    ],
  );

  const resolvedLookupTiming = useMemo(() => {
    if (!lookupContext) return null;
    return resolveCueTiming({
      cues,
      selectedRange:
        lookupContext.cueIndex != null ? null : selectedRange,
      activeCueIndex: lookupContext.cueIndex ?? activeCue?.index ?? null,
      subOffsetMs,
      audioPadStartMs: miningSettings.audioPadStartMs,
      audioPadEndMs: miningSettings.audioPadEndMs,
      liveSubStartSec: liveSubStart,
      liveSubEndSec: liveSubEnd,
      currentTimeSec: currentTime,
      durationSec: duration,
      startNudgeMs: lookupContext.startNudgeMs,
      endNudgeMs: lookupContext.endNudgeMs,
    });
  }, [
    activeCue?.index,
    cues,
    currentTime,
    duration,
    liveSubEnd,
    liveSubStart,
    lookupContext,
    miningSettings.audioPadEndMs,
    miningSettings.audioPadStartMs,
    selectedRange,
    subOffsetMs,
  ]);

  const handleExtractLookupAudio = useCallback(async () => {
    if (!lookupContext || !resolvedLookupTiming) return;
    const targetQuery = lookupContext.query;
    const targetSentence = lookupContext.sentence;
    setLookupContext((prev) =>
      prev && prev.query === targetQuery && prev.sentence === targetSentence
        ? { ...prev, capturingAudio: true, mediaNote: null }
        : prev,
    );
    try {
      const media = await services.extractCueAudio({
        unitUid: unit.uid,
        startSeconds: resolvedLookupTiming.startSeconds,
        endSeconds: resolvedLookupTiming.endSeconds,
        audioStreamIndex: activeAudioStreamIndex,
        format: miningSettings.audioFormat,
      });
      setLookupContext((prev) =>
        prev && prev.query === targetQuery && prev.sentence === targetSentence
          ? {
              ...prev,
              capturingAudio: false,
              audioDataUrl: media.dataUrl,
              audioFilename: `kyaru_${unit.uid.slice(0, 8)}_${Date.now()}.${media.ext}`,
              mediaNote: `Audio sliced (${media.ext.toUpperCase()})`,
            }
          : prev,
      );
    } catch (err) {
      setLookupContext((prev) =>
        prev && prev.query === targetQuery && prev.sentence === targetSentence
          ? {
              ...prev,
              capturingAudio: false,
              mediaNote: err instanceof Error ? err.message : String(err),
            }
          : prev,
      );
    }
  }, [
    activeAudioStreamIndex,
    lookupContext,
    miningSettings.audioFormat,
    resolvedLookupTiming,
    services,
    unit.uid,
  ]);

  const handleSetLookupScreenshotMode = useCallback(
    async (mode: ScreenshotMode) => {
      if (!lookupContext) return;
      const targetQuery = lookupContext.query;
      const targetSentence = lookupContext.sentence;
      setLookupContext((prev) =>
        prev && prev.query === targetQuery && prev.sentence === targetSentence
          ? {
              ...prev,
              screenshotMode: mode,
              capturingAvif: mode === "animated_avif",
              mediaNote: null,
            }
          : prev,
      );
      if (mode === "webp") {
        const frame = await captureFrame();
        setLookupContext((prev) =>
          prev && prev.query === targetQuery && prev.sentence === targetSentence
            ? {
                ...prev,
                screenshotDataUrl: frame ?? prev.screenshotDataUrl,
                screenshotFilename: frame
                  ? `kyaru_${unit.uid.slice(0, 8)}_${Date.now()}.webp`
                  : prev.screenshotFilename,
              }
            : prev,
        );
        return;
      }
      if (!resolvedLookupTiming) return;
      try {
        const avif = await services.captureCueAvif({
          unitUid: unit.uid,
          startSeconds: resolvedLookupTiming.startSeconds,
          endSeconds: resolvedLookupTiming.endSeconds,
        });
        setLookupContext((prev) =>
          prev && prev.query === targetQuery && prev.sentence === targetSentence
            ? {
                ...prev,
                capturingAvif: false,
                screenshotDataUrl: avif.dataUrl,
                screenshotFilename: `kyaru_${unit.uid.slice(0, 8)}_${Date.now()}.${avif.ext}`,
                mediaNote:
                  avif.ext === "avif"
                    ? "Animated AVIF ready"
                    : "Fell back to static WebP",
              }
            : prev,
        );
      } catch {
        const fallback = await captureFrame();
        setLookupContext((prev) =>
          prev && prev.query === targetQuery && prev.sentence === targetSentence
            ? {
                ...prev,
                screenshotMode: "webp",
                capturingAvif: false,
                screenshotDataUrl: fallback ?? prev.screenshotDataUrl,
                screenshotFilename: fallback
                  ? `kyaru_${unit.uid.slice(0, 8)}_${Date.now()}.webp`
                  : prev.screenshotFilename,
                mediaNote: "AVIF unavailable — fell back to WebP",
              }
            : prev,
        );
      }
    },
    [captureFrame, lookupContext, resolvedLookupTiming, services, unit.uid],
  );

  const closeLookup = useCallback(() => {
    setLookupContext(null);
    if (pausedByLookupRef.current) {
      pausedByLookupRef.current = false;
      enginePlay();
    }
  }, [enginePlay]);

  const handleSubtitleMouseMove = useCallback(
    (e: ReactMouseEvent<HTMLDivElement>) => {
      if (!displayedSubText) return;
      const enabled = dictConfig ? dictConfig.enabled : true;
      if (!enabled) return;
      const triggerMode = dictConfig?.triggerMode ?? "shift_hover";
      if (!matchesDictionaryHoverTrigger(triggerMode, e)) return;
      const now = Date.now();
      if (now - lastHoverScanRef.current.at < 140) return;

      const scanLength = dictConfig?.scanLength ?? 16;
      const scanned = extractTextAtPoint(
        e.clientX,
        e.clientY,
        scanLength,
        subOverlayRef.current,
      );
      const query = scanned?.text || displayedSubText.slice(0, scanLength);
      if (!query || lastHoverScanRef.current.key === query) return;
      lastHoverScanRef.current = { key: query, at: now };
      openLookup(query, displayedSubText);
    },
    [dictConfig, displayedSubText, openLookup],
  );

  const handleSubtitleMouseUp = useCallback(() => {
    if (!displayedSubText) return;
    const sel = window.getSelection()?.toString().trim();
    if (sel) {
      openLookup(sel, displayedSubText);
    }
  }, [displayedSubText, openLookup]);

  const handleSubtitleClick = useCallback(() => {
    if (!displayedSubText) return;
    const sel = window.getSelection()?.toString().trim();
    if (sel) return;
    const enabled = dictConfig ? dictConfig.enabled : true;
    if (!enabled) return;
    const scanLength = dictConfig?.scanLength ?? 16;
    openLookup(displayedSubText.slice(0, scanLength), displayedSubText);
  }, [dictConfig, displayedSubText, openLookup]);

  const handleJumpPrevCue = useCallback(() => {
    if (cues.length === 0) {
      seekTo(Math.max(0, currentTime - 5));
      return;
    }
    const t = currentTime + subOffsetMs / 1000;
    const prev = [...cues].reverse().find((c) => c.startSeconds < t - 0.6);
    seekTo(prev ? prev.startSeconds : 0);
  }, [cues, currentTime, seekTo, subOffsetMs]);

  const handleJumpNextCue = useCallback(() => {
    if (cues.length === 0) {
      seekTo(currentTime + 5);
      return;
    }
    const t = currentTime + subOffsetMs / 1000;
    const next = cues.find((c) => c.startSeconds > t + 0.15);
    if (next) seekTo(next.startSeconds + 0.02);
  }, [cues, currentTime, seekTo, subOffsetMs]);

  const handleReplayCue = useCallback(() => {
    if (activeCue) {
      seekTo(Math.max(0, activeCue.startSeconds - subOffsetMs / 1000 + 0.02));
    } else {
      seekTo(Math.max(0, currentTime - 3));
    }
  }, [activeCue, currentTime, seekTo, subOffsetMs]);

  const handleToggleAbLoop = useCallback(() => {
    if (abLoop) {
      setAbLoop(null);
      return;
    }
    if (activeCue) {
      setAbLoop({ start: activeCue.startSeconds, end: activeCue.endSeconds });
    } else if (cues.length > 0) {
      setAbLoop({ start: cues[0].startSeconds, end: cues[0].endSeconds });
    }
  }, [abLoop, activeCue, cues]);

  const handleUpdateLastCard = useCallback(
    async (explicitSentence?: string) => {
      if (updatingLastCard) return;
      setUpdatingLastCard(true);
      setLastCardToast(null);
      try {
        const timing = resolveCueTiming({
          cues,
          selectedRange,
          activeCueIndex: activeCue?.index ?? null,
          subOffsetMs,
          audioPadStartMs: miningSettings.audioPadStartMs,
          audioPadEndMs: miningSettings.audioPadEndMs,
          liveSubStartSec: liveSubStart,
          liveSubEndSec: liveSubEnd,
          currentTimeSec: currentTime,
          durationSec: duration,
        });

        let sentence = explicitSentence?.trim() || "";
        if (!sentence && selectedRange) {
          const lo = Math.min(selectedRange.startIdx, selectedRange.endIdx);
          const hi = Math.max(selectedRange.startIdx, selectedRange.endIdx);
          sentence = cues
            .filter((c) => c.index >= lo && c.index <= hi)
            .map((c) => c.text)
            .join(" ");
        }
        if (!sentence) {
          sentence = displayedSubText ?? "";
        }

        let screenshotDataUrl: string | null = null;
        let screenshotFilename: string | null = null;
        if (miningSettings.screenshotMode === "animated_avif") {
          try {
            const avif = await services.captureCueAvif({
              unitUid: unit.uid,
              startSeconds: timing.startSeconds,
              endSeconds: timing.endSeconds,
            });
            screenshotDataUrl = avif.dataUrl;
            screenshotFilename = `kyaru_${unit.uid.slice(0, 8)}_${Date.now()}.${avif.ext}`;
          } catch {
            screenshotDataUrl = await captureFrame();
            if (screenshotDataUrl) {
              screenshotFilename = `kyaru_${unit.uid.slice(0, 8)}_${Date.now()}.webp`;
            }
          }
        } else {
          screenshotDataUrl = await captureFrame();
          if (screenshotDataUrl) {
            screenshotFilename = `kyaru_${unit.uid.slice(0, 8)}_${Date.now()}.webp`;
          }
        }

        let audioDataUrl: string | null = null;
        let audioFilename: string | null = null;
        try {
          const audio = await services.extractCueAudio({
            unitUid: unit.uid,
            startSeconds: timing.startSeconds,
            endSeconds: timing.endSeconds,
            audioStreamIndex: activeAudioStreamIndex,
            format: miningSettings.audioFormat,
          });
          audioDataUrl = audio.dataUrl;
          audioFilename = `kyaru_${unit.uid.slice(0, 8)}_${Date.now()}.${audio.ext}`;
        } catch {
          // Audio slicing is best-effort (e.g., if ffmpeg is unavailable or streaming torrent).
        }

        const res = await services.updateLastAnkiCard({
          sentence: sentence || null,
          screenshotDataUrl,
          screenshotFilename,
          audioDataUrl,
          audioFilename,
          overwrite: miningSettings.updateLastCardOverwrite,
          workUid,
          unitUid: unit.uid,
          sourceTitle: `${workTitle} ${unit.numberLabel}`.trim(),
          pictureField: miningSettings.pictureField,
          sentenceAudioField: miningSettings.sentenceAudioField,
          sentenceField: miningSettings.sentenceField,
        });

        const parts: string[] = [`Updated card "${res.headword}"`];
        if (res.hasScreenshot) parts.push("media");
        if (res.hasAudio) parts.push("audio");
        setLastCardToast({
          message: parts.join(" + "),
          ankiNoteId: res.ankiNoteId,
        });
      } catch (err) {
        setLastCardToast({
          message: err instanceof Error ? err.message : String(err),
          error: true,
        });
      } finally {
        setUpdatingLastCard(false);
      }
    },
    [
      activeAudioStreamIndex,
      activeCue?.index,
      captureFrame,
      cues,
      currentTime,
      displayedSubText,
      duration,
      liveSubEnd,
      liveSubStart,
      miningSettings,
      selectedRange,
      services,
      subOffsetMs,
      unit.numberLabel,
      unit.uid,
      updatingLastCard,
      workTitle,
      workUid,
    ],
  );

  const handleSaveMiningSettings = useCallback(async () => {
    setSavingMiningSettings(true);
    try {
      const saved = await services.updateWatchMiningSettings(miningSettings);
      setMiningSettings(saved);
      setLastCardToast({ message: "Mining settings saved" });
    } catch (err) {
      setLastCardToast({
        message: err instanceof Error ? err.message : String(err),
        error: true,
      });
    } finally {
      setSavingMiningSettings(false);
    }
  }, [miningSettings, services]);

  const handleBrowseLastCardInAnki = useCallback(
    async (noteId: number) => {
      try {
        await services.browseAnkiNote(noteId);
      } catch {
        // Best-effort browser open
      }
    },
    [services],
  );

  const activeMpvPlugins = useMemo(
    () =>
      mpvPlugins?.config.enabled
        ? mpvPlugins.plugins.filter((p) => p.installed && p.enabled)
        : [],
    [mpvPlugins],
  );
  const videoclipActive = useMemo(
    () => activeMpvPlugins.some((p) => p.id === "videoclip"),
    [activeMpvPlugins],
  );
  const sponsorblockActive = useMemo(
    () => activeMpvPlugins.some((p) => p.id === "sponsorblock"),
    [activeMpvPlugins],
  );

  const TOP_OSC_ZONE_PX = 72;
  const BOTTOM_OSC_ZONE_PX = 136;

  const scheduleOscHide = useCallback(() => {
    setOscActive(true);
    if (oscHideTimerRef.current !== null) {
      window.clearTimeout(oscHideTimerRef.current);
      oscHideTimerRef.current = null;
    }
    oscHideTimerRef.current = window.setTimeout(() => {
      setOscActive(false);
      oscHideTimerRef.current = null;
    }, 1500);
  }, []);

  const scheduleCursorHide = useCallback(() => {
    setCursorActive(true);
    if (cursorHideTimerRef.current !== null) {
      window.clearTimeout(cursorHideTimerRef.current);
      cursorHideTimerRef.current = null;
    }
    cursorHideTimerRef.current = window.setTimeout(() => {
      setCursorActive(false);
      cursorHideTimerRef.current = null;
    }, 1500);
  }, []);

  const handlePlayerActivity = useCallback(
    (e: ReactMouseEvent<HTMLDivElement>) => {
      if (!isFullscreenRef.current) return;
      if (Date.now() - fullscreenEnteredAtRef.current < 300) return;
      scheduleCursorHide();
      const rect = e.currentTarget.getBoundingClientRect();
      if (rect.height <= 0) return;
      const y = e.clientY - rect.top;
      const inEdgeZone =
        y <= TOP_OSC_ZONE_PX || y >= rect.height - BOTTOM_OSC_ZONE_PX;
      if (inEdgeZone) {
        scheduleOscHide();
      } else if (oscActiveRef.current && !hoveringOscRef.current) {
        if (oscHideTimerRef.current !== null) {
          window.clearTimeout(oscHideTimerRef.current);
          oscHideTimerRef.current = null;
        }
        setOscActive(false);
      }
    },
    [scheduleCursorHide, scheduleOscHide],
  );

  const applyFullscreenUiState = useCallback((next: boolean) => {
    isFullscreenRef.current = next;
    setIsFullscreen(next);
    if (oscHideTimerRef.current !== null) {
      window.clearTimeout(oscHideTimerRef.current);
      oscHideTimerRef.current = null;
    }
    if (cursorHideTimerRef.current !== null) {
      window.clearTimeout(cursorHideTimerRef.current);
      cursorHideTimerRef.current = null;
    }
    if (next) {
      fullscreenEnteredAtRef.current = Date.now();
      if (sidebarBeforeFullscreenRef.current === null) {
        sidebarBeforeFullscreenRef.current = showSidebarRef.current;
      }
      setShowSidebar(false);
      setHoveringOsc(false);
      setOscActive(false);
      setCursorActive(false);
    } else {
      usesViewportFallbackFsRef.current = false;
      setOscActive(true);
      setHoveringOsc(false);
      setCursorActive(true);
      if (sidebarBeforeFullscreenRef.current !== null) {
        setShowSidebar(sidebarBeforeFullscreenRef.current);
        sidebarBeforeFullscreenRef.current = null;
      }
    }
    window.requestAnimationFrame(() => {
      window.dispatchEvent(new Event("resize"));
    });
  }, []);

  const setFullscreen = useCallback(
    async (next: boolean) => {
      lastManualFsToggleAtRef.current = Date.now();
      try {
        const applied = await services.setWindowFullscreen(next);
        if (
          applied &&
          backend !== "libmpv" &&
          typeof document !== "undefined" &&
          !document.fullscreenElement
        ) {
          usesViewportFallbackFsRef.current = true;
        } else {
          usesViewportFallbackFsRef.current = false;
        }
        applyFullscreenUiState(applied);
      } catch {
        usesViewportFallbackFsRef.current = next && backend !== "libmpv";
        applyFullscreenUiState(next);
      }
    },
    [applyFullscreenUiState, backend, services],
  );

  const toggleFullscreen = useCallback(async () => {
    await setFullscreen(!isFullscreenRef.current);
  }, [setFullscreen]);

  // Sync with external OS/compositor (e.g. Hyprland Super+F) and browser fullscreen changes
  useEffect(() => {
    let active = true;
    let resizeTimer: number | null = null;

    const syncWindowFullscreen = async () => {
      if (Date.now() - lastManualFsToggleAtRef.current < 400) return;
      try {
        const osFs = await services.isWindowFullscreen();
        if (!active) return;
        if (osFs && !isFullscreenRef.current) {
          usesViewportFallbackFsRef.current = false;
          applyFullscreenUiState(true);
        } else if (
          !osFs &&
          isFullscreenRef.current &&
          !usesViewportFallbackFsRef.current
        ) {
          applyFullscreenUiState(false);
        }
      } catch {
        // Ignore probe failures
      }
    };

    void syncWindowFullscreen();

    const onResize = () => {
      if (resizeTimer !== null) window.clearTimeout(resizeTimer);
      resizeTimer = window.setTimeout(() => {
        resizeTimer = null;
        void syncWindowFullscreen();
      }, 80);
    };

    const onFullscreenChange = () => {
      if (typeof document === "undefined") return;
      const domFs = Boolean(document.fullscreenElement);
      if (domFs && !isFullscreenRef.current) {
        usesViewportFallbackFsRef.current = false;
        applyFullscreenUiState(true);
      } else if (
        !domFs &&
        isFullscreenRef.current &&
        backend !== "libmpv" &&
        !usesViewportFallbackFsRef.current
      ) {
        applyFullscreenUiState(false);
      }
    };

    window.addEventListener("resize", onResize);
    document.addEventListener("fullscreenchange", onFullscreenChange);
    return () => {
      active = false;
      if (resizeTimer !== null) window.clearTimeout(resizeTimer);
      window.removeEventListener("resize", onResize);
      document.removeEventListener("fullscreenchange", onFullscreenChange);
    };
  }, [applyFullscreenUiState, backend, services]);

  // Exit window fullscreen cleanly if VideoPlayer unmounts while fullscreen
  useEffect(() => {
    return () => {
      if (oscHideTimerRef.current !== null) {
        window.clearTimeout(oscHideTimerRef.current);
        oscHideTimerRef.current = null;
      }
      if (cursorHideTimerRef.current !== null) {
        window.clearTimeout(cursorHideTimerRef.current);
        cursorHideTimerRef.current = null;
      }
      if (isFullscreenRef.current) {
        void services.setWindowFullscreen(false).catch(() => {});
      }
    };
  }, [services]);

  const keepOscVisible =
    !isFullscreen ||
    hoveringOsc ||
    Boolean(lookupContext) ||
    showSubSettings ||
    showMpvPluginsBar ||
    showJimakuSearch ||
    Boolean(subError) ||
    Boolean(lastCardToast);
  const oscVisible = keepOscVisible || oscActive;

  // Keyboard shortcuts (+ unbound key forwarding to libmpv plugins)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (showJimakuSearch) return;
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (e.key === " ") {
        e.preventDefault();
        togglePlayPause();
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        handleJumpPrevCue();
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        handleJumpNextCue();
      } else if (e.key.toLowerCase() === "r" && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        handleReplayCue();
      } else if (e.key.toLowerCase() === "l" && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        handleToggleAbLoop();
      } else if (
        e.key.toLowerCase() === "f" &&
        !e.ctrlKey &&
        !e.altKey &&
        !e.metaKey
      ) {
        e.preventDefault();
        void toggleFullscreen();
      } else if (e.shiftKey && e.key.toLowerCase() === "m") {
        e.preventDefault();
        void handleUpdateLastCard();
      } else if (e.key === "Escape" && lookupContext) {
        e.preventDefault();
        closeLookup();
      } else if (e.key === "Escape" && isFullscreenRef.current) {
        e.preventDefault();
        void setFullscreen(false);
      } else if (
        backend === "libmpv" &&
        mpvPlugins?.config.enabled &&
        mpvPlugins.config.forwardUnboundKeys &&
        activeMpvPlugins.length > 0
      ) {
        const mpvKey = keyboardEventToMpvKey(e);
        if (mpvKey) {
          e.preventDefault();
          sendKeypress(mpvKey);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    activeMpvPlugins.length,
    backend,
    closeLookup,
    handleJumpNextCue,
    handleJumpPrevCue,
    handleReplayCue,
    handleToggleAbLoop,
    handleUpdateLastCard,
    lookupContext,
    mpvPlugins,
    sendKeypress,
    setFullscreen,
    showJimakuSearch,
    toggleFullscreen,
    togglePlayPause,
  ]);

  const handleUploadSubtitleFile = async (file: File | null) => {
    if (!file) return;
    userChoseSubRef.current = true;
    setUploadingSub(true);
    setSubError(null);
    try {
      const bytes = Array.from(new Uint8Array(await file.arrayBuffer()));
      const track = await services.attachUnitSubtitleBytes(
        unit.uid,
        file.name,
        bytes,
      );
      setSubTrack(track);
      setNativeSubtitleTrack(null);
    } catch (err) {
      setSubError(err instanceof Error ? err.message : String(err));
    } finally {
      setUploadingSub(false);
    }
  };

  const handleFetchServerSubtitleTrack = async (trackId: string) => {
    userChoseSubRef.current = true;
    setSubError(null);
    setFetchingServerTrackId(trackId);
    try {
      const fetched = await services.fetchMediaServerSubtitle({
        unitUid: unit.uid,
        trackId,
      });
      setSubTrack(fetched);
      setNativeSubtitleTrack(null);
      setSelectedServerTrackId(trackId);
    } catch (err) {
      setSubError(err instanceof Error ? err.message : String(err));
    } finally {
      setFetchingServerTrackId(null);
    }
  };

  const handleSelectSubtitleOption = async (value: string) => {
    userChoseSubRef.current = true;
    setSubError(null);
    if (value === "none") {
      setNativeSubtitleTrack(null);
      setSubTrack(null);
      setSelectedServerTrackId(null);
      return;
    }
    if (value === "external") {
      setNativeSubtitleTrack(null);
      setSelectedServerTrackId(null);
      const ext = await services.getUnitSubtitles(unit.uid).catch(() => null);
      if (ext) setSubTrack(ext);
      return;
    }
    if (value.startsWith("server:")) {
      const trackId = value.slice("server:".length);
      const trackInfo = mediaServerCtx?.subtitleTracks.find(
        (t) => t.trackId === trackId,
      );
      if (trackInfo && !trackInfo.downloadable) {
        setSubError(
          "This server subtitle track cannot be downloaded as text. Attach an external .srt/.ass file or pick a text track.",
        );
        return;
      }
      await handleFetchServerSubtitleTrack(trackId);
      return;
    }
    if (value.startsWith("embedded:")) {
      setSelectedServerTrackId(null);
      const trackId = Number(value.slice("embedded:".length));
      if (!Number.isFinite(trackId)) return;
      const embeddedIndex = embeddedSubtitleTracks.findIndex(
        (t) => t.id === trackId,
      );
      const trackInfo =
        embeddedIndex >= 0 ? embeddedSubtitleTracks[embeddedIndex] : undefined;
      setNativeSubtitleTrack(trackId);
      if (trackInfo?.isBitmap) {
        setSubError(
          "Selected embedded track is bitmap (PGS/VobSub) — text lookup unavailable.",
        );
        return;
      }
      if (isTorrentStream || isMediaServerUnit) {
        // Streaming torrent/media server: defer full MKV demux, use live mpv `sub-text`.
        return;
      }
      setExtractingTrackId(trackId);
      try {
        const extracted = await services.extractEmbeddedUnitSubtitle(
          unit.uid,
          embeddedIndex >= 0 ? embeddedIndex : Math.max(0, trackId - 1),
        );
        setSubTrack(extracted);
      } catch (err) {
        setSubError(err instanceof Error ? err.message : String(err));
      } finally {
        setExtractingTrackId(null);
      }
    }
  };

  const handleCueRowClick = (
    cue: SubtitleCue,
    event: ReactMouseEvent<HTMLDivElement>,
  ) => {
    if (event.shiftKey && lastClickedCueRef.current !== null) {
      setSelectedRange({
        startIdx: Math.min(lastClickedCueRef.current, cue.index),
        endIdx: Math.max(lastClickedCueRef.current, cue.index),
      });
      return;
    }
    lastClickedCueRef.current = cue.index;
    setSelectedRange(null);
    seekTo(Math.max(0, cue.startSeconds - subOffsetMs / 1000 + 0.02));
  };

  const handleTokenClick = (
    cue: SubtitleCue,
    token: SubtitleTokenAnnotation,
  ) => {
    openLookup(token.headword || token.surface, cue.text, cue.index);
  };

  const handleLoopSelectedCues = () => {
    if (!selectedRange) return;
    const lo = Math.min(selectedRange.startIdx, selectedRange.endIdx);
    const hi = Math.max(selectedRange.startIdx, selectedRange.endIdx);
    const first = cues.find((c) => c.index === lo);
    const last = cues.find((c) => c.index === hi);
    if (first && last) {
      setAbLoop({ start: first.startSeconds, end: last.endSeconds });
      seekTo(Math.max(0, first.startSeconds - subOffsetMs / 1000 + 0.02));
    }
  };

  const handleMineSelectedCues = () => {
    if (!selectedRange) return;
    const lo = Math.min(selectedRange.startIdx, selectedRange.endIdx);
    const hi = Math.max(selectedRange.startIdx, selectedRange.endIdx);
    const combined = cues
      .filter((c) => c.index >= lo && c.index <= hi)
      .map((c) => c.text)
      .filter(Boolean)
      .join(" ");
    if (!combined) return;
    const scanLen = dictConfig?.scanLength ?? 16;
    openLookup(combined.slice(0, scanLen), combined, null);
  };

  const handleUpdateLastCardRange = () => {
    if (!selectedRange) return;
    const lo = Math.min(selectedRange.startIdx, selectedRange.endIdx);
    const hi = Math.max(selectedRange.startIdx, selectedRange.endIdx);
    const combined = cues
      .filter((c) => c.index >= lo && c.index <= hi)
      .map((c) => c.text)
      .filter(Boolean)
      .join(" ");
    void handleUpdateLastCard(combined || undefined);
  };

  const subSelectValue =
    selectedSubtitleTrackId != null
      ? `embedded:${selectedSubtitleTrackId}`
      : selectedServerTrackId != null
        ? `server:${selectedServerTrackId}`
        : subTrack?.fileName
          ? "external"
          : "none";

  return (
    <div
      data-native-video-cutout="true"
      data-fullscreen={isFullscreen ? "true" : "false"}
      onMouseMove={handlePlayerActivity}
      className={`relative flex h-full w-full flex-col overflow-hidden text-[var(--m3-on-surface)] ${
        isFullscreen ? "bg-black" : "bg-[var(--m3-surface)]"
      }`}
    >
      {/* Hidden subtitle picker */}
      <input
        ref={subFileInputRef}
        type="file"
        accept=".srt,.vtt,.ass,.ssa"
        className="hidden"
        onChange={(e) => {
          const f = e.target.files?.[0] ?? null;
          e.target.value = "";
          void handleUploadSubtitleFile(f);
        }}
      />

      {/* Top Chrome Wrapper (floats & auto-hides over video in fullscreen) */}
      <div
        data-testid="video-player-topbar"
        data-osc-visible={oscVisible ? "true" : "false"}
        onMouseEnter={() => {
          if (isFullscreen && oscVisible) setHoveringOsc(true);
        }}
        onMouseLeave={() => {
          if (isFullscreen) {
            setHoveringOsc(false);
            scheduleOscHide();
          }
        }}
        className={
          isFullscreen
            ? `absolute inset-x-0 top-0 z-20 transition-opacity duration-200 ${
                oscVisible
                  ? "visible opacity-100 pointer-events-auto"
                  : "invisible opacity-0 pointer-events-none"
              }`
            : ""
        }
      >
      {/* Top Player Bar (opaque theme chrome) */}
      <header
        className={`flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border-subtle)] px-4 py-2.5 text-xs ${
          isFullscreen
            ? "bg-[var(--m3-surface-low)]/92 backdrop-blur-md"
            : "bg-[var(--m3-surface-low)]"
        }`}
      >
        <div className="flex min-w-0 items-center gap-2.5">
          <button
            type="button"
            onClick={() => {
              persistProgress(currentTime, duration, playbackRate, subOffsetMs);
              if (isFullscreenRef.current) {
                void services.setWindowFullscreen(false).catch(() => {});
              }
              onClose();
            }}
            className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5 font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            <ArrowLeft className="h-3.5 w-3.5" />
            Watch
          </button>

          <div className="min-w-0">
            <div className="truncate font-semibold text-[var(--m3-on-surface)]">
              {workTitle} · {unit.numberLabel ? `${unit.numberLabel} ` : ""}
              {unit.title}
            </div>
            <div className="flex flex-wrap items-center gap-2 text-[11px] text-[var(--m3-on-surface-variant)]">
              <span>
                {subTrack?.fileName
                  ? `${subTrack.source === "embedded" ? "Embedded: " : ""}${subTrack.fileName} (${cues.length} cues)`
                  : liveSubText
                    ? "Live subtitle stream"
                    : "No subtitles paired"}
              </span>
              <span
                data-testid="video-backend-badge"
                className="rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2 py-0.5 font-mono text-[10px]"
              >
                {backend === "libmpv" ? "libmpv" : "HTML5"}
              </span>
              {pausedForCache && (
                <span className="rounded-full bg-amber-500/15 px-2 py-0.5 text-[10px] font-medium text-amber-300">
                  Buffering {Math.round(bufferingPercent)}%
                </span>
              )}
              {abLoop && (
                <span className="rounded-full bg-[var(--m3-primary-container)] px-2 py-0.5 text-[10px] font-semibold text-[var(--m3-on-primary-container)]">
                  A-B Loop {formatTimestampSeconds(abLoop.start)}–
                  {formatTimestampSeconds(abLoop.end)}
                </span>
              )}
            </div>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {prevUnit && onSelectUnit && (
            <button
              type="button"
              onClick={() => onSelectUnit(prevUnit.uid)}
              title={`Previous: ${prevUnit.title}`}
              className="rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] p-1.5 text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <ChevronLeft className="h-4 w-4" />
            </button>
          )}
          {nextUnit && onSelectUnit && (
            <button
              type="button"
              onClick={() => onSelectUnit(nextUnit.uid)}
              title={`Next: ${nextUnit.title}`}
              className="rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] p-1.5 text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <ChevronRight className="h-4 w-4" />
            </button>
          )}

          {/* Compact Audio Track Selector (♪) */}
          {audioTracks.length > 0 && (
            <label
              title="Audio track"
              className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1"
            >
              <Music className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
              <select
                aria-label="Audio track"
                value={selectedAudioTrackId ?? audioTracks[0].id}
                onChange={(e) => setAudioTrack(Number(e.target.value))}
                className="max-w-[120px] bg-transparent text-xs text-[var(--m3-on-surface)] outline-none"
              >
                {audioTracks.map((t) => (
                  <option key={t.id} value={t.id} className="bg-[var(--m3-surface)]">
                    {t.title || t.lang || `Audio ${t.id}`}
                  </option>
                ))}
              </select>
            </label>
          )}

          {/* Compact Subtitle Track Selector (CC) */}
          {(subTrack?.fileName ||
            embeddedSubtitleTracks.length > 0 ||
            (mediaServerCtx?.subtitleTracks.length ?? 0) > 0) && (
            <label
              title="Subtitle track"
              className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1"
            >
              {extractingTrackId != null || fetchingServerTrackId != null ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--m3-primary)]" />
              ) : (
                <Subtitles className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
              )}
              <select
                aria-label="Subtitle track"
                value={subSelectValue}
                onChange={(e) => void handleSelectSubtitleOption(e.target.value)}
                className="max-w-[160px] bg-transparent text-xs text-[var(--m3-on-surface)] outline-none"
              >
                <option value="none" className="bg-[var(--m3-surface)]">
                  CC: Off
                </option>
                {subTrack?.fileName &&
                  subTrack.source !== "embedded" &&
                  selectedServerTrackId == null && (
                    <option value="external" className="bg-[var(--m3-surface)]">
                      {subTrack.fileName}
                    </option>
                  )}
                {(mediaServerCtx?.subtitleTracks ?? []).map((t) => (
                  <option
                    key={t.trackId}
                    value={`server:${t.trackId}`}
                    className="bg-[var(--m3-surface)]"
                  >
                    Server: {t.title || t.language || `Track ${t.streamIndex}`}
                    {t.codec ? ` (${t.codec.toUpperCase()})` : ""}
                    {!t.downloadable ? " [unavailable]" : ""}
                  </option>
                ))}
                {embeddedSubtitleTracks.map((t) => (
                  <option
                    key={t.id}
                    value={`embedded:${t.id}`}
                    className="bg-[var(--m3-surface)]"
                  >
                    {t.title || t.lang || `Track ${t.id}`}
                    {t.isBitmap ? " (bitmap)" : ""}
                  </option>
                ))}
              </select>
            </label>
          )}

          <label className="inline-flex cursor-pointer items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5">
            <input
              type="checkbox"
              checked={autoPauseOnLookup}
              onChange={(e) => setAutoPauseOnLookup(e.target.checked)}
              className="accent-[var(--m3-primary)]"
            />
            <span>Auto-pause on lookup</span>
          </label>

          <button
            type="button"
            onClick={() => setShowSubSettings((v) => !v)}
            className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5 font-medium hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            <SlidersHorizontal className="h-3.5 w-3.5" />
            Subtitles
          </button>

          {backend === "libmpv" && activeMpvPlugins.length > 0 && (
            <button
              type="button"
              onClick={() => setShowMpvPluginsBar((v) => !v)}
              data-testid="video-player-mpv-plugins-btn"
              className={`inline-flex items-center gap-1.5 rounded-full px-3 py-1.5 font-medium cursor-pointer ${
                showMpvPluginsBar
                  ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                  : "border border-[var(--border-subtle)] bg-[var(--m3-surface)] hover:bg-[var(--m3-surface-high)]"
              }`}
            >
              <Puzzle className="h-3.5 w-3.5" />
              Plugins ({activeMpvPlugins.length})
            </button>
          )}

          <button
            type="button"
            onClick={() => setShowSidebar((v) => !v)}
            className={`inline-flex items-center gap-1.5 rounded-full px-3 py-1.5 font-medium cursor-pointer ${
              showSidebar
                ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                : "border border-[var(--border-subtle)] bg-[var(--m3-surface)]"
            }`}
          >
            <PanelRight className="h-3.5 w-3.5" />
            Transcript
          </button>
        </div>
      </header>

      {/* Collapsible MPV Plugins Quick-Action Strip */}
      {backend === "libmpv" && showMpvPluginsBar && activeMpvPlugins.length > 0 && (
        <div
          data-testid="video-player-mpv-plugins-bar"
          className="flex flex-wrap items-center gap-2 border-b border-[var(--border-subtle)] bg-[var(--m3-surface-lowest)] px-4 py-2 text-xs"
        >
          <span className="font-medium text-[var(--m3-on-surface-variant)]">
            MPV Plugins:
          </span>

          {videoclipActive && (
            <button
              type="button"
              onClick={() => sendKeypress("c")}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1 font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <Scissors className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
              Videoclip Menu (c)
            </button>
          )}

          {sponsorblockActive && (
            <>
              <button
                type="button"
                onClick={() =>
                  triggerScriptBinding("sponsorblock/set_segment")
                }
                className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1 font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              >
                Mark Sponsor (g)
              </button>
              <button
                type="button"
                onClick={() =>
                  triggerScriptBinding("sponsorblock/submit_segment")
                }
                className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1 font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              >
                Submit (G)
              </button>
              <button
                type="button"
                onClick={() =>
                  triggerScriptBinding("sponsorblock/upvote_segment")
                }
                title="Upvote last SponsorBlock segment (h)"
                className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1 font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              >
                <ThumbsUp className="h-3 w-3" />
                Upvote (h)
              </button>
              <button
                type="button"
                onClick={() =>
                  triggerScriptBinding("sponsorblock/downvote_segment")
                }
                title="Downvote last SponsorBlock segment (H)"
                className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1 font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              >
                <ThumbsDown className="h-3 w-3" />
                Downvote (H)
              </button>
            </>
          )}

          <span className="ml-auto text-[11px] text-[var(--m3-on-surface-variant)]">
            {mpvPlugins?.config.forwardUnboundKeys
              ? "Script hotkeys active"
              : "Script hotkeys off (Settings → MPV Plugins)"}
          </span>
        </div>
      )}

      {/* Collapsible Subtitle & Mining Settings Strip */}
      {showSubSettings && (
        <div className="space-y-2.5 border-b border-[var(--border-subtle)] bg-[var(--m3-surface-lowest)] px-4 py-2.5 text-xs">
          <div className="flex flex-wrap items-center gap-4">
            <label className="flex items-center gap-2">
              <span className="text-[var(--m3-on-surface-variant)]">Size</span>
              <input
                type="range"
                min={16}
                max={36}
                value={subFontSize}
                onChange={(e) => setSubFontSize(Number(e.target.value))}
                className="w-24 accent-[var(--m3-primary)]"
              />
              <span className="font-mono">{subFontSize}px</span>
            </label>

            <div className="flex items-center gap-1.5">
              <span className="text-[var(--m3-on-surface-variant)]">Timing Offset:</span>
              <button
                type="button"
                onClick={() => setSubOffsetMs((m) => m - 250)}
                className="rounded-lg border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2 py-0.5 cursor-pointer"
              >
                -250ms
              </button>
              <span className="min-w-[54px] text-center font-mono">
                {subOffsetMs > 0 ? `+${subOffsetMs}` : subOffsetMs} ms
              </span>
              <button
                type="button"
                onClick={() => setSubOffsetMs((m) => m + 250)}
                className="rounded-lg border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2 py-0.5 cursor-pointer"
              >
                +250ms
              </button>
            </div>

            <button
              type="button"
              disabled={uploadingSub}
              onClick={() => subFileInputRef.current?.click()}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1 font-medium hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
            >
              {uploadingSub ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Upload className="h-3.5 w-3.5" />
              )}
              Attach .srt / .vtt / .ass
            </button>

            <button
              type="button"
              onClick={() => setShowJimakuSearch(true)}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1 font-medium hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <Search className="h-3.5 w-3.5" />
              Search Jimaku
            </button>
          </div>

          {/* Media Server Subtitle Track Switcher */}
          {isMediaServerUnit && mediaServerCtx && (
            <div className="flex flex-wrap items-center gap-2 border-t border-[var(--border-subtle)]/60 pt-2">
              <span className="inline-flex items-center gap-1 font-medium text-[var(--m3-on-surface-variant)]">
                <Server className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                {mediaServerCtx.serverKind === "plex" ? "Plex" : "Jellyfin"} Subtitles:
              </span>
              {mediaServerCtx.subtitleTracks.length === 0 ? (
                <span className="text-[var(--m3-on-surface-variant)]">
                  No server subtitle tracks reported
                </span>
              ) : (
                mediaServerCtx.subtitleTracks.map((track) => {
                  const isActive = selectedServerTrackId === track.trackId;
                  const isFetching = fetchingServerTrackId === track.trackId;
                  const label = [
                    track.title || track.language || `Track ${track.streamIndex}`,
                    track.codec ? track.codec.toUpperCase() : null,
                  ]
                    .filter(Boolean)
                    .join(" · ");
                  return (
                    <button
                      key={track.trackId}
                      type="button"
                      disabled={!track.downloadable || isFetching}
                      onClick={() =>
                        void handleFetchServerSubtitleTrack(track.trackId)
                      }
                      title={
                        track.downloadable
                          ? `Fetch "${label}" from server`
                          : "Bitmap or embedded-only track cannot be downloaded as text"
                      }
                      className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-[11px] font-medium transition cursor-pointer disabled:cursor-not-allowed disabled:opacity-50 ${
                        isActive
                          ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                          : "border border-[var(--border-subtle)] bg-[var(--m3-surface)] text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)]"
                      }`}
                    >
                      {isFetching && <Loader2 className="h-3 w-3 animate-spin" />}
                      <span>{label}</span>
                      {!track.isText && (
                        <span className="text-[10px] text-[var(--m3-on-surface-variant)]">
                          bitmap
                        </span>
                      )}
                    </button>
                  );
                })
              )}
              {mediaServerCtx.subtitleNotice && (
                <span className="text-[11px] text-amber-300">
                  {mediaServerCtx.subtitleNotice}
                </span>
              )}
            </div>
          )}

          <div className="flex flex-wrap items-center gap-3 border-t border-[var(--border-subtle)]/60 pt-2">
            <label className="flex items-center gap-1.5">
              <span className="text-[var(--m3-on-surface-variant)]">Pad start</span>
              <input
                type="number"
                min={0}
                max={5000}
                step={50}
                value={miningSettings.audioPadStartMs}
                onChange={(e) =>
                  setMiningSettings((s) => ({
                    ...s,
                    audioPadStartMs: Math.max(0, Number(e.target.value) || 0),
                  }))
                }
                className="w-16 rounded-md border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-1.5 py-0.5 font-mono"
              />
              <span className="text-[var(--m3-on-surface-variant)]">ms</span>
            </label>

            <label className="flex items-center gap-1.5">
              <span className="text-[var(--m3-on-surface-variant)]">Pad end</span>
              <input
                type="number"
                min={0}
                max={5000}
                step={50}
                value={miningSettings.audioPadEndMs}
                onChange={(e) =>
                  setMiningSettings((s) => ({
                    ...s,
                    audioPadEndMs: Math.max(0, Number(e.target.value) || 0),
                  }))
                }
                className="w-16 rounded-md border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-1.5 py-0.5 font-mono"
              />
              <span className="text-[var(--m3-on-surface-variant)]">ms</span>
            </label>

            <label className="flex items-center gap-1.5">
              <span className="text-[var(--m3-on-surface-variant)]">Audio</span>
              <select
                aria-label="Cue audio format"
                value={miningSettings.audioFormat}
                onChange={(e) =>
                  setMiningSettings((s) => ({
                    ...s,
                    audioFormat: e.target.value as "mp3" | "opus",
                  }))
                }
                className="rounded-md border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-1.5 py-0.5"
              >
                <option value="mp3">MP3</option>
                <option value="opus">Opus</option>
              </select>
            </label>

            <label className="flex items-center gap-1.5">
              <span className="text-[var(--m3-on-surface-variant)]">Capture</span>
              <select
                aria-label="Default screenshot mode"
                value={miningSettings.screenshotMode}
                onChange={(e) =>
                  setMiningSettings((s) => ({
                    ...s,
                    screenshotMode: e.target.value as ScreenshotMode,
                  }))
                }
                className="rounded-md border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-1.5 py-0.5"
              >
                <option value="webp">Static WebP</option>
                <option value="animated_avif">Animated AVIF</option>
              </select>
            </label>

            {miningSettings.screenshotMode === "animated_avif" && (
              <>
                <label className="flex items-center gap-1">
                  <span className="text-[var(--m3-on-surface-variant)]">FPS</span>
                  <input
                    type="number"
                    min={4}
                    max={24}
                    value={miningSettings.animatedAvifFps}
                    onChange={(e) =>
                      setMiningSettings((s) => ({
                        ...s,
                        animatedAvifFps: Math.max(4, Math.min(24, Number(e.target.value) || 10)),
                      }))
                    }
                    className="w-12 rounded-md border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-1 py-0.5 font-mono"
                  />
                </label>
                <label className="flex items-center gap-1">
                  <span className="text-[var(--m3-on-surface-variant)]">Width</span>
                  <input
                    type="number"
                    min={240}
                    max={1280}
                    step={40}
                    value={miningSettings.animatedAvifMaxWidth}
                    onChange={(e) =>
                      setMiningSettings((s) => ({
                        ...s,
                        animatedAvifMaxWidth: Math.max(
                          240,
                          Math.min(1280, Number(e.target.value) || 640),
                        ),
                      }))
                    }
                    className="w-16 rounded-md border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-1 py-0.5 font-mono"
                  />
                </label>
                <label className="flex items-center gap-1">
                  <span className="text-[var(--m3-on-surface-variant)]">Max s</span>
                  <input
                    type="number"
                    min={1}
                    max={15}
                    value={miningSettings.animatedAvifMaxDurationSec}
                    onChange={(e) =>
                      setMiningSettings((s) => ({
                        ...s,
                        animatedAvifMaxDurationSec: Math.max(
                          1,
                          Math.min(15, Number(e.target.value) || 6),
                        ),
                      }))
                    }
                    className="w-12 rounded-md border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-1 py-0.5 font-mono"
                  />
                </label>
              </>
            )}

            <label className="flex items-center gap-1">
              <span className="text-[var(--m3-on-surface-variant)]">Pic field</span>
              <input
                type="text"
                placeholder="Auto"
                value={miningSettings.pictureField ?? ""}
                onChange={(e) =>
                  setMiningSettings((s) => ({
                    ...s,
                    pictureField: e.target.value.trim() ? e.target.value : null,
                  }))
                }
                className="w-24 rounded-md border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-1.5 py-0.5 text-xs"
              />
            </label>

            <label className="flex items-center gap-1">
              <span className="text-[var(--m3-on-surface-variant)]">Audio field</span>
              <input
                type="text"
                placeholder="Auto"
                value={miningSettings.sentenceAudioField ?? ""}
                onChange={(e) =>
                  setMiningSettings((s) => ({
                    ...s,
                    sentenceAudioField: e.target.value.trim() ? e.target.value : null,
                  }))
                }
                className="w-24 rounded-md border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-1.5 py-0.5 text-xs"
              />
            </label>

            <label className="flex items-center gap-1">
              <span className="text-[var(--m3-on-surface-variant)]">Sentence field</span>
              <input
                type="text"
                placeholder="Auto"
                value={miningSettings.sentenceField ?? ""}
                onChange={(e) =>
                  setMiningSettings((s) => ({
                    ...s,
                    sentenceField: e.target.value.trim() ? e.target.value : null,
                  }))
                }
                className="w-24 rounded-md border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-1.5 py-0.5 text-xs"
              />
            </label>

            <label className="flex items-center gap-1.5 cursor-pointer">
              <input
                type="checkbox"
                checked={miningSettings.updateLastCardOverwrite}
                onChange={(e) =>
                  setMiningSettings((s) => ({
                    ...s,
                    updateLastCardOverwrite: e.target.checked,
                  }))
                }
                className="accent-[var(--m3-primary)]"
              />
              <span>Overwrite fields on Update Last Card</span>
            </label>

            <button
              type="button"
              disabled={savingMiningSettings}
              onClick={() => void handleSaveMiningSettings()}
              className="ml-auto rounded-full bg-[var(--m3-primary)] px-3 py-1 font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
            >
              {savingMiningSettings ? "Saving…" : "Save Mining Settings"}
            </button>
          </div>
        </div>
      )}

      {/* Non-blocking Subtitle Warning Banner (opaque, dismissible) */}
      {subError && (
        <div
          role="alert"
          className="flex items-center justify-between gap-2 border-b border-rose-500/35 bg-[var(--m3-surface-lowest)] px-4 py-2 text-xs text-rose-300"
        >
          <div className="flex min-w-0 items-center gap-2">
            <AlertCircle className="h-3.5 w-3.5 shrink-0 text-rose-400" />
            <span className="truncate">{subError}</span>
          </div>
          <button
            type="button"
            onClick={() => setSubError(null)}
            aria-label="Dismiss subtitle warning"
            className="rounded-full p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      </div>

      {/* Main Split: Video Stage + Transcript Sidebar */}
      <div
        data-native-video-cutout="true"
        className="flex min-h-0 flex-1 flex-col lg:flex-row"
      >
        {/* Video Column */}
        <div
          data-native-video-cutout="true"
          className={
            backend === "libmpv" || isFullscreen
              ? "relative flex min-h-0 min-w-0 flex-1 flex-col justify-between gap-0 p-0"
              : "relative flex min-h-0 min-w-0 flex-1 flex-col justify-between gap-3 p-4"
          }
        >
          <div
            ref={stageRef}
            data-native-video-cutout="true"
            onClick={backend === "libmpv" ? togglePlayPause : undefined}
            onDoubleClick={() => void toggleFullscreen()}
            className={`relative flex min-h-0 flex-1 items-center justify-center overflow-hidden ${
              backend === "libmpv"
                ? "rounded-none border-0 bg-transparent"
                : isFullscreen
                  ? "rounded-none border-0 bg-black"
                  : "rounded-2xl border border-[var(--border-subtle)] bg-black"
            } ${
              isFullscreen && !oscVisible && !cursorActive
                ? "cursor-none"
                : backend === "libmpv"
                  ? "cursor-pointer"
                  : ""
            }`}
          >
            {loadingStream ? (
              <div className="flex items-center gap-2 text-xs text-white/80">
                <Loader2 className="h-4 w-4 animate-spin" />
                Resolving video stream...
              </div>
            ) : streamError ? (
              <div className="flex max-w-md items-start gap-2 rounded-2xl border border-rose-500/40 bg-rose-500/15 p-4 text-xs text-rose-200 backdrop-blur-sm">
                <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" />
                <span>{streamError}</span>
              </div>
            ) : backend === "libmpv" ? null : streamUrl ? (
              <video
                ref={videoRef}
                src={streamUrl}
                crossOrigin="anonymous"
                playsInline
                onLoadedMetadata={(e) => html5Handlers.onLoadedMetadata(e.currentTarget)}
                onPlay={() => html5Handlers.onPlay()}
                onPause={(e) => html5Handlers.onPause(e.currentTarget)}
                onTimeUpdate={(e) => html5Handlers.onTimeUpdate(e.currentTarget)}
                onClick={togglePlayPause}
                className="h-full w-full object-contain"
              />
            ) : (
              <div className="text-xs text-white/60">
                No video stream bound for this episode.
              </div>
            )}

            {/* Interactive Subtitle Overlay (React always owns subtitles) */}
            {displayedSubText && (
              <div
                className={`pointer-events-none absolute inset-x-4 flex justify-center transition-[bottom] duration-200 ${
                  isFullscreen
                    ? oscVisible
                      ? "bottom-28"
                      : "bottom-6"
                    : "bottom-4"
                }`}
              >
                <div
                  ref={subOverlayRef}
                  onMouseMove={handleSubtitleMouseMove}
                  onMouseUp={handleSubtitleMouseUp}
                  onClick={(e) => {
                    e.stopPropagation();
                    handleSubtitleClick();
                  }}
                  onDoubleClick={(e) => {
                    e.stopPropagation();
                  }}
                  style={{ fontSize: `${subFontSize}px` }}
                  className="pointer-events-auto max-w-4xl cursor-text select-text rounded-xl bg-black/78 px-4 py-2 text-center font-semibold leading-relaxed text-white shadow-xl backdrop-blur-sm"
                >
                  {displayedSubText}
                </div>
              </div>
            )}
          </div>

          {/* Opaque Bottom Dock / Floating Fullscreen OSC: Lookup Card + Scrubber Controls */}
          <div
            data-testid="video-player-osc"
            data-osc-visible={oscVisible ? "true" : "false"}
            onMouseEnter={() => {
              if (isFullscreen && oscVisible) setHoveringOsc(true);
            }}
            onMouseLeave={() => {
              if (isFullscreen) {
                setHoveringOsc(false);
                scheduleOscHide();
              }
            }}
            className={
              isFullscreen
                ? `absolute inset-x-0 bottom-0 z-20 flex flex-col gap-3 bg-gradient-to-t from-black/80 via-black/45 to-transparent px-4 pb-4 pt-8 transition-opacity duration-200 ${
                    oscVisible
                      ? "visible opacity-100 pointer-events-auto"
                      : "invisible opacity-0 pointer-events-none"
                  }`
                : backend === "libmpv"
                  ? "flex flex-col gap-3 border-t border-[var(--border-subtle)] bg-[var(--m3-surface)] p-3"
                  : "flex flex-col gap-3"
            }
          >
            {/* Inline Hachidori Lookup Card (opaque surface) */}
          {lookupContext && dictConfig?.enabled !== false && (
            <div className="space-y-2 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-3 shadow-lg">
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <div className="flex flex-wrap items-center gap-2 min-w-0">
                  <span className="truncate font-semibold text-[var(--m3-on-surface)]">
                    Lookup: {lookupContext.query}
                  </span>
                  {resolvedLookupTiming && (
                    <span
                      data-testid="lookup-timing-range"
                      className="rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2 py-0.5 font-mono text-[10px] text-[var(--m3-on-surface-variant)]"
                    >
                      {formatCueRangeLabel(
                        resolvedLookupTiming.startSeconds,
                        resolvedLookupTiming.endSeconds,
                      )}
                    </span>
                  )}
                  {lookupContext.screenshotDataUrl && (
                    <span className="rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-medium text-emerald-300">
                      {lookupContext.screenshotMode === "animated_avif"
                        ? "AVIF ready"
                        : "Frame captured"}
                    </span>
                  )}
                </div>
                <button
                  type="button"
                  onClick={closeLookup}
                  aria-label="Close lookup"
                  className="rounded-full p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>

              {/* Cue Timing Nudge, WebP/AVIF Toggle & Audio Preview Controls */}
              <div className="flex flex-wrap items-center gap-2 text-[11px]">
                <div className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2 py-0.5">
                  <span className="text-[var(--m3-on-surface-variant)]">Start</span>
                  <button
                    type="button"
                    aria-label="Nudge start -250ms"
                    onClick={() =>
                      setLookupContext((prev) =>
                        prev ? { ...prev, startNudgeMs: prev.startNudgeMs - 250 } : prev,
                      )
                    }
                    className="rounded px-1 font-mono hover:bg-[var(--m3-surface-high)] cursor-pointer"
                  >
                    -250ms
                  </button>
                  <span className="min-w-[40px] text-center font-mono text-[10px]">
                    {lookupContext.startNudgeMs > 0
                      ? `+${lookupContext.startNudgeMs}`
                      : lookupContext.startNudgeMs}
                  </span>
                  <button
                    type="button"
                    aria-label="Nudge start +250ms"
                    onClick={() =>
                      setLookupContext((prev) =>
                        prev ? { ...prev, startNudgeMs: prev.startNudgeMs + 250 } : prev,
                      )
                    }
                    className="rounded px-1 font-mono hover:bg-[var(--m3-surface-high)] cursor-pointer"
                  >
                    +250ms
                  </button>
                </div>

                <div className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2 py-0.5">
                  <span className="text-[var(--m3-on-surface-variant)]">End</span>
                  <button
                    type="button"
                    aria-label="Nudge end -250ms"
                    onClick={() =>
                      setLookupContext((prev) =>
                        prev ? { ...prev, endNudgeMs: prev.endNudgeMs - 250 } : prev,
                      )
                    }
                    className="rounded px-1 font-mono hover:bg-[var(--m3-surface-high)] cursor-pointer"
                  >
                    -250ms
                  </button>
                  <span className="min-w-[40px] text-center font-mono text-[10px]">
                    {lookupContext.endNudgeMs > 0
                      ? `+${lookupContext.endNudgeMs}`
                      : lookupContext.endNudgeMs}
                  </span>
                  <button
                    type="button"
                    aria-label="Nudge end +250ms"
                    onClick={() =>
                      setLookupContext((prev) =>
                        prev ? { ...prev, endNudgeMs: prev.endNudgeMs + 250 } : prev,
                      )
                    }
                    className="rounded px-1 font-mono hover:bg-[var(--m3-surface-high)] cursor-pointer"
                  >
                    +250ms
                  </button>
                </div>

                <div
                  role="group"
                  aria-label="Screenshot capture mode"
                  className="inline-flex overflow-hidden rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)]"
                >
                  <button
                    type="button"
                    onClick={() => void handleSetLookupScreenshotMode("webp")}
                    className={`px-2.5 py-0.5 font-medium cursor-pointer ${
                      lookupContext.screenshotMode === "webp"
                        ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                        : "text-[var(--m3-on-surface-variant)]"
                    }`}
                  >
                    WebP
                  </button>
                  <button
                    type="button"
                    disabled={lookupContext.capturingAvif}
                    onClick={() => void handleSetLookupScreenshotMode("animated_avif")}
                    className={`inline-flex items-center gap-1 px-2.5 py-0.5 font-medium cursor-pointer disabled:opacity-50 ${
                      lookupContext.screenshotMode === "animated_avif"
                        ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                        : "text-[var(--m3-on-surface-variant)]"
                    }`}
                  >
                    {lookupContext.capturingAvif && (
                      <Loader2 className="h-3 w-3 animate-spin" />
                    )}
                    AVIF
                  </button>
                </div>

                <button
                  type="button"
                  disabled={lookupContext.capturingAudio}
                  onClick={() => void handleExtractLookupAudio()}
                  className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-0.5 font-medium hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                >
                  {lookupContext.capturingAudio ? (
                    <Loader2 className="h-3 w-3 animate-spin" />
                  ) : (
                    <Volume2 className="h-3 w-3" />
                  )}
                  Slice Audio ({miningSettings.audioFormat.toUpperCase()})
                </button>

                {lookupContext.mediaNote && (
                  <span className="text-[10px] text-[var(--m3-on-surface-variant)]">
                    {lookupContext.mediaNote}
                  </span>
                )}
              </div>

              {lookupContext.audioDataUrl && (
                <audio
                  controls
                  preload="metadata"
                  src={lookupContext.audioDataUrl}
                  aria-label="Cue audio preview"
                  className="h-8 w-full"
                />
              )}

              <DictionaryPopup
                services={services}
                inline
                recordTelemetry
                context={{
                  query: lookupContext.query,
                  sentence: lookupContext.sentence,
                  workUid,
                  unitUid: unit.uid,
                  sourceTitle: `${workTitle} ${unit.numberLabel}`.trim(),
                  screenshotDataUrl: lookupContext.screenshotDataUrl ?? undefined,
                  screenshotFilename: lookupContext.screenshotFilename ?? undefined,
                  audioDataUrl: lookupContext.audioDataUrl ?? undefined,
                  audioFilename: lookupContext.audioFilename ?? undefined,
                  pictureField: miningSettings.pictureField ?? undefined,
                  sentenceAudioField: miningSettings.sentenceAudioField ?? undefined,
                  sentenceField: miningSettings.sentenceField ?? undefined,
                }}
                onClose={closeLookup}
              />
            </div>
          )}

          {/* Scrubber & Playback Controls (opaque surface) */}
          <div className="space-y-2 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-3 text-xs">
            <div className="flex items-center gap-3 font-mono">
              <span className="w-12 text-right tabular-nums">
                {formatTimestampSeconds(currentTime)}
              </span>
              <div className="relative flex flex-1 items-center">
                <input
                  type="range"
                  min={0}
                  max={Math.max(1, duration)}
                  step={0.1}
                  value={Math.min(currentTime, Math.max(1, duration))}
                  onChange={(e) => seekTo(Number(e.target.value))}
                  className="w-full cursor-pointer accent-[var(--m3-primary)]"
                />
                {duration > 0 && chapters.length > 0 && (
                  <div className="pointer-events-none absolute inset-x-0 top-1/2 -translate-y-1/2 h-3">
                    {chapters.map((ch, idx) => {
                      const pct = Math.min(
                        100,
                        Math.max(0, (ch.time / duration) * 100),
                      );
                      const isSponsor = /\[sponsorblock\]/i.test(
                        ch.title ?? "",
                      );
                      return (
                        <button
                          key={`${ch.time}-${idx}`}
                          type="button"
                          onClick={() => seekTo(ch.time)}
                          title={`${ch.title || `Chapter ${idx + 1}`} (${formatTimestampSeconds(ch.time)})`}
                          style={{ left: `${pct}%` }}
                          className={`pointer-events-auto absolute top-0 h-3 w-1 -translate-x-1/2 rounded-full cursor-pointer ${
                            isSponsor
                              ? "bg-amber-400/90 hover:bg-amber-300"
                              : "bg-[var(--m3-on-surface-variant)]/60 hover:bg-[var(--m3-primary)]"
                          }`}
                        />
                      );
                    })}
                  </div>
                )}
              </div>
              <span className="w-12 tabular-nums text-[var(--m3-on-surface-variant)]">
                {formatTimestampSeconds(duration)}
              </span>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  onClick={togglePlayPause}
                  className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 font-semibold text-[var(--m3-on-primary)] cursor-pointer"
                >
                  {isPlaying ? (
                    <Pause className="h-3.5 w-3.5" />
                  ) : (
                    <Play className="h-3.5 w-3.5" />
                  )}
                  {isPlaying ? "Pause" : "Play"}
                </button>

                <button
                  type="button"
                  onClick={handleJumpPrevCue}
                  className="rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1.5 hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  Prev Cue
                </button>

                <button
                  type="button"
                  onClick={handleReplayCue}
                  className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1.5 hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  <RotateCcw className="h-3 w-3" />
                  Replay
                </button>

                <button
                  type="button"
                  onClick={handleJumpNextCue}
                  className="rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1.5 hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  Next Cue
                </button>

                <button
                  type="button"
                  onClick={handleToggleAbLoop}
                  className={`inline-flex items-center gap-1 rounded-full px-3 py-1.5 font-medium cursor-pointer ${
                    abLoop
                      ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                      : "border border-[var(--border-subtle)] bg-[var(--m3-surface)]"
                  }`}
                >
                  <Repeat className="h-3 w-3" />
                  {abLoop ? "A-B Loop: On" : "A-B Loop"}
                </button>

                <button
                  type="button"
                  disabled={updatingLastCard}
                  onClick={() => void handleUpdateLastCard()}
                  title="Update latest Anki card with current cue audio, screenshot & sentence (Shift+M)"
                  className="inline-flex items-center gap-1 rounded-full border border-[var(--m3-primary)]/50 bg-[var(--m3-surface)] px-3 py-1.5 font-medium text-[var(--m3-primary)] hover:bg-[var(--m3-primary)]/10 disabled:opacity-50 cursor-pointer"
                >
                  {updatingLastCard ? (
                    <Loader2 className="h-3 w-3 animate-spin" />
                  ) : (
                    <Sparkles className="h-3 w-3" />
                  )}
                  Update Last Card
                </button>
              </div>

              <div className="flex items-center gap-2">
                {isConnectHostStream && (
                  <label className="flex items-center gap-1.5 text-[var(--m3-on-surface-variant)]">
                    <span>Quality</span>
                    <select
                      aria-label="Stream quality"
                      disabled={changingQuality}
                      value={connectVideoQuality}
                      onChange={(e) => {
                        const q = e.target.value as ConnectVideoQuality;
                        void setConnectQuality(q);
                      }}
                      className="rounded-lg border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2 py-1 text-xs text-[var(--m3-on-surface)] disabled:opacity-50"
                    >
                      <option value="original">Original / Auto Remux</option>
                      <option value="720p" disabled={!supportsTranscode}>
                        720p
                      </option>
                      <option value="480p" disabled={!supportsTranscode}>
                        480p
                      </option>
                    </select>
                  </label>
                )}

                <label className="flex items-center gap-1.5 text-[var(--m3-on-surface-variant)]">
                  <span>Speed</span>
                  <select
                    value={playbackRate}
                    onChange={(e) => {
                      const rate = Number(e.target.value) || 1;
                      setSpeed(rate);
                    }}
                    className="rounded-lg border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2 py-1 text-xs text-[var(--m3-on-surface)]"
                  >
                    <option value={0.75}>0.75×</option>
                    <option value={1}>1.0×</option>
                    <option value={1.25}>1.25×</option>
                    <option value={1.5}>1.5×</option>
                  </select>
                </label>

                <button
                  type="button"
                  data-testid="video-fullscreen-btn"
                  onClick={() => void toggleFullscreen()}
                  aria-label={isFullscreen ? "Exit fullscreen" : "Fullscreen"}
                  title={isFullscreen ? "Exit fullscreen (f)" : "Fullscreen (f)"}
                  className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1.5 font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  {isFullscreen ? (
                    <Minimize className="h-3.5 w-3.5" />
                  ) : (
                    <Maximize className="h-3.5 w-3.5" />
                  )}
                  <span className="hidden sm:inline">
                    {isFullscreen ? "Exit" : "Fullscreen"}
                  </span>
                </button>
              </div>
            </div>
          </div>

            {lastCardToast && (
              <div
                role="status"
                className={`flex items-center justify-between gap-2 rounded-xl border px-3 py-1.5 text-[11px] ${
                  lastCardToast.error
                    ? "border-rose-500/40 bg-rose-500/15 text-rose-200"
                    : "border-emerald-500/40 bg-emerald-500/15 text-emerald-200"
                }`}
              >
                <span>{lastCardToast.message}</span>
                <div className="flex items-center gap-2">
                  {lastCardToast.ankiNoteId != null && (
                    <button
                      type="button"
                      onClick={() =>
                        void handleBrowseLastCardInAnki(lastCardToast.ankiNoteId!)
                      }
                      className="rounded-md border border-current/40 px-2 py-0.5 font-medium hover:bg-white/10 cursor-pointer"
                    >
                      Browse in Anki
                    </button>
                  )}
                  <button
                    type="button"
                    aria-label="Dismiss notification"
                    onClick={() => setLastCardToast(null)}
                    className="rounded p-0.5 hover:bg-white/10 cursor-pointer"
                  >
                    <X className="h-3 w-3" />
                  </button>
                </div>
              </div>
            )}
          </div>
        </div>

        {/* Virtualized Transcript Sidebar with inline semantic token highlights */}
        <VirtualizedTranscriptSidebar
          cues={cues}
          annotationsByCue={annotationsByCue}
          activeCueIndex={activeCue?.index ?? null}
          searchQuery={transcriptQuery}
          onSearchChange={setTranscriptQuery}
          selectedRange={selectedRange}
          onCueClick={handleCueRowClick}
          onTokenClick={handleTokenClick}
          onLoopRange={handleLoopSelectedCues}
          onMineRange={handleMineSelectedCues}
          onUpdateLastCardRange={handleUpdateLastCardRange}
          onClearRange={() => setSelectedRange(null)}
          formatTime={formatTimestampSeconds}
          open={showSidebar}
          onClose={() => setShowSidebar(false)}
        />
      </div>

      {showJimakuSearch && (
        <JimakuSearchModal
          services={services}
          unitUid={unit.uid}
          workTitle={workTitle}
          unitLabel={unit.numberLabel || unit.title}
          onAttached={(track) => {
            userChoseSubRef.current = true;
            setSubTrack(track);
            setNativeSubtitleTrack(null);
            setSelectedServerTrackId(null);
            setSubError(null);
          }}
          onClose={() => setShowJimakuSearch(false)}
        />
      )}
    </div>
  );
}
