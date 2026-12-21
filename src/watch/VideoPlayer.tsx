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
  Music,
  PanelRight,
  Pause,
  Play,
  Repeat,
  RotateCcw,
  Search,
  SlidersHorizontal,
  Subtitles,
  Upload,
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
  DictionaryConfig,
  LiveStatsSnapshot,
  MediaCategory,
  MediaPlaybackProgress,
  SubtitleCue,
  Unit,
  VideoSubtitleTrack,
} from "../services/types";
import { useVideoEngine } from "./useVideoEngine";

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
  const pausedByLookupRef = useRef(false);
  const autoExtractedUnitRef = useRef<string | null>(null);
  const userChoseSubRef = useRef(false);

  const [subTrack, setSubTrack] = useState<VideoSubtitleTrack | null>(null);
  const [subsHydrated, setSubsHydrated] = useState(false);
  const [subError, setSubError] = useState<string | null>(null);
  const [uploadingSub, setUploadingSub] = useState(false);
  const [extractingTrackId, setExtractingTrackId] = useState<number | null>(null);
  const [dictConfig, setDictConfig] = useState<DictionaryConfig | null>(null);

  // Subtitle & UI preferences
  const [subOffsetMs, setSubOffsetMs] = useState(
    Math.round((initialPlayback?.subtitleOffsetSeconds ?? 0) * 1000),
  );
  const [subFontSize, setSubFontSize] = useState(22);
  const [autoPauseOnLookup, setAutoPauseOnLookup] = useState(true);
  const [showSubSettings, setShowSubSettings] = useState(false);
  const [showSidebar, setShowSidebar] = useState(true);
  const [transcriptQuery, setTranscriptQuery] = useState("");

  // A-B Loop & Multi-cue selection
  const [abLoop, setAbLoop] = useState<{ start: number; end: number } | null>(
    null,
  );
  const [selectedCueIndices, setSelectedCueIndices] = useState<number[]>([]);
  const lastClickedCueRef = useRef<number | null>(null);

  // Lookup card state
  const [lookupContext, setLookupContext] = useState<{
    query: string;
    sentence: string;
    screenshotDataUrl: string | null;
  } | null>(null);

  const persistProgress = useCallback(
    (
      pos: number,
      dur: number,
      rate: number,
      offsetMs: number,
      audioTrack?: string | null,
    ) => {
      const pct = dur > 0 ? Math.min(100, (pos / dur) * 100) : 0;
      onSavePlayback(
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
      onSavePlayback,
      subTrack?.fileName,
      subTrack?.subtitleAssetUri,
    ],
  );

  const engine = useVideoEngine({
    services,
    unitUid: unit.uid,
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
    isPlaying,
    currentTime,
    duration,
    playbackRate,
    bufferingPercent,
    pausedForCache,
    audioTracks,
    embeddedSubtitleTracks,
    selectedAudioTrackId,
    selectedSubtitleTrackId,
    liveSubText,
    togglePlayPause: engineTogglePlayPause,
    play: enginePlay,
    pause: enginePause,
    seekTo,
    setSpeed,
    setAudioTrack,
    setNativeSubtitleTrack,
    captureFrame,
    html5Handlers,
  } = engine;

  // Load external subtitles + DictionaryConfig per unit
  useEffect(() => {
    let active = true;
    setLookupContext(null);
    setAbLoop(null);
    setSubError(null);
    setSubTrack(null);
    setSubsHydrated(false);
    setSelectedCueIndices([]);
    seenCuesRef.current = new Set();
    userChoseSubRef.current = false;
    autoExtractedUnitRef.current = null;

    void Promise.all([
      services.getUnitSubtitles(unit.uid).catch(() => null),
      services.getDictionaryConfig().catch(() => null),
    ]).then(([subs, dCfg]) => {
      if (!active) return;
      setSubTrack(subs);
      setSubsHydrated(true);
      if (dCfg) setDictConfig(dCfg);
    });

    return () => {
      active = false;
    };
  }, [services, unit.uid]);

  const cues: SubtitleCue[] = useMemo(() => subTrack?.cues ?? [], [subTrack]);

  // Auto-extract the preferred Japanese (or first non-bitmap) embedded MKV
  // subtitle track once per local unit when no external subtitles are paired.
  useEffect(() => {
    if (backend !== "libmpv" || !subsHydrated || isTorrentStream) return;
    if (userChoseSubRef.current || autoExtractedUnitRef.current === unit.uid) return;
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

    autoExtractedUnitRef.current = unit.uid;
    let active = true;
    setNativeSubtitleTrack(preferred.id);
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
    isTorrentStream,
    services,
    setNativeSubtitleTrack,
    subsHydrated,
    unit.uid,
  ]);

  const activeCue = useMemo(() => {
    if (cues.length === 0) return null;
    const t = currentTime + subOffsetMs / 1000;
    return cues.find((c) => t >= c.startSeconds && t < c.endSeconds) ?? null;
  }, [cues, currentTime, subOffsetMs]);

  // Prefer structured external/extracted cue text; fall back to live mpv
  // `sub-text` while streaming an incomplete MKV torrent.
  const displayedSubText = activeCue?.text ?? liveSubText ?? null;
  const displayedSubKey = activeCue
    ? `${unit.uid}:cue:${activeCue.index}`
    : liveSubText
      ? `${unit.uid}:live:${liveSubText}`
      : null;

  // Emit unique subtitle cue reading events (deduplicated against replays / A-B loops)
  useEffect(() => {
    if (!displayedSubText || !displayedSubKey || !isPlaying) return;
    if (seenCuesRef.current.has(displayedSubKey)) return;
    seenCuesRef.current.add(displayedSubKey);
    void services
      .ingestReadingEvents([
        {
          workUid,
          unitUid: unit.uid,
          category: workCategory,
          subcategory: workSubcategory,
          rawText: displayedSubText,
          source: "kyaru:video",
          externalLineId: displayedSubKey,
        },
      ])
      .then((snap) => onLiveStats?.(snap))
      .catch(() => {});
  }, [
    displayedSubKey,
    displayedSubText,
    isPlaying,
    onLiveStats,
    services,
    unit.uid,
    workCategory,
    workSubcategory,
    workUid,
  ]);

  // Clock-paced Watching heartbeat every 15s while playing
  useEffect(() => {
    if (!isPlaying) return;
    const interval = window.setInterval(() => {
      if (document.hidden) return;
      void services
        .ingestHeartbeat({
          workUid,
          unitUid: unit.uid,
          category: workCategory,
          wallDeltaMs: 15_000,
          mediaDurationDeltaMs: Math.round(15_000 * playbackRate),
          playbackSpeed: playbackRate,
          paused: false,
          focused: true,
        })
        .then((snap) => onLiveStats?.(snap))
        .catch(() => {});
    }, 15_000);
    return () => window.clearInterval(interval);
  }, [
    isPlaying,
    onLiveStats,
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

  const openLookup = useCallback(
    (query: string, sentence: string) => {
      const trimmed = query.trim();
      if (!trimmed) return;
      if (autoPauseOnLookup && isPlaying) {
        enginePause();
        pausedByLookupRef.current = true;
      }
      setLookupContext({
        query: trimmed,
        sentence,
        screenshotDataUrl: null,
      });
      void captureFrame().then((screenshot) => {
        if (!screenshot) return;
        setLookupContext((prev) =>
          prev && prev.query === trimmed && prev.sentence === sentence
            ? { ...prev, screenshotDataUrl: screenshot }
            : prev,
        );
      });
    },
    [autoPauseOnLookup, captureFrame, enginePause, isPlaying],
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

  // Keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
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
      } else if (e.key.toLowerCase() === "r") {
        e.preventDefault();
        handleReplayCue();
      } else if (e.key.toLowerCase() === "l") {
        e.preventDefault();
        handleToggleAbLoop();
      } else if (e.key === "Escape" && lookupContext) {
        e.preventDefault();
        closeLookup();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    closeLookup,
    handleJumpNextCue,
    handleJumpPrevCue,
    handleReplayCue,
    handleToggleAbLoop,
    lookupContext,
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

  const handleSelectSubtitleOption = async (value: string) => {
    userChoseSubRef.current = true;
    setSubError(null);
    if (value === "none") {
      setNativeSubtitleTrack(null);
      setSubTrack(null);
      return;
    }
    if (value === "external") {
      setNativeSubtitleTrack(null);
      const ext = await services.getUnitSubtitles(unit.uid).catch(() => null);
      if (ext) setSubTrack(ext);
      return;
    }
    if (value.startsWith("embedded:")) {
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
      if (isTorrentStream) {
        // Streaming torrent: defer full MKV demux, use live mpv `sub-text`.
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

  const filteredCues = useMemo(() => {
    const q = transcriptQuery.trim().toLowerCase();
    if (!q) return cues;
    return cues.filter((c) => c.text.toLowerCase().includes(q));
  }, [cues, transcriptQuery]);

  const handleCueRowClick = (cue: SubtitleCue, shiftKey: boolean) => {
    if (shiftKey && lastClickedCueRef.current !== null) {
      const a = Math.min(lastClickedCueRef.current, cue.index);
      const b = Math.max(lastClickedCueRef.current, cue.index);
      const range: number[] = [];
      for (let i = a; i <= b; i += 1) range.push(i);
      setSelectedCueIndices(range);
      return;
    }
    lastClickedCueRef.current = cue.index;
    setSelectedCueIndices([]);
    seekTo(Math.max(0, cue.startSeconds - subOffsetMs / 1000 + 0.02));
  };

  const handleLoopSelectedCues = () => {
    if (selectedCueIndices.length < 2) return;
    const first = cues.find((c) => c.index === selectedCueIndices[0]);
    const last = cues.find(
      (c) => c.index === selectedCueIndices[selectedCueIndices.length - 1],
    );
    if (first && last) {
      setAbLoop({ start: first.startSeconds, end: last.endSeconds });
      seekTo(Math.max(0, first.startSeconds - subOffsetMs / 1000 + 0.02));
    }
  };

  const handleMineSelectedCues = () => {
    if (selectedCueIndices.length === 0) return;
    const combined = selectedCueIndices
      .map((idx) => cues.find((c) => c.index === idx)?.text ?? "")
      .filter(Boolean)
      .join(" ");
    if (!combined) return;
    const scanLen = dictConfig?.scanLength ?? 16;
    openLookup(combined.slice(0, scanLen), combined);
  };

  const subSelectValue =
    selectedSubtitleTrackId != null
      ? `embedded:${selectedSubtitleTrackId}`
      : subTrack?.fileName
        ? "external"
        : "none";

  return (
    <div
      data-native-video-cutout="true"
      className="flex h-full w-full flex-col overflow-hidden bg-[var(--m3-surface)] text-[var(--m3-on-surface)]"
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

      {/* Top Player Bar (opaque theme chrome) */}
      <header className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-4 py-2.5 text-xs">
        <div className="flex min-w-0 items-center gap-2.5">
          <button
            type="button"
            onClick={() => {
              persistProgress(currentTime, duration, playbackRate, subOffsetMs);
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
          {(subTrack?.fileName || embeddedSubtitleTracks.length > 0) && (
            <label
              title="Subtitle track"
              className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1"
            >
              {extractingTrackId != null ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--m3-primary)]" />
              ) : (
                <Subtitles className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
              )}
              <select
                aria-label="Subtitle track"
                value={subSelectValue}
                onChange={(e) => void handleSelectSubtitleOption(e.target.value)}
                className="max-w-[140px] bg-transparent text-xs text-[var(--m3-on-surface)] outline-none"
              >
                <option value="none" className="bg-[var(--m3-surface)]">
                  CC: Off
                </option>
                {subTrack?.fileName && subTrack.source !== "embedded" && (
                  <option value="external" className="bg-[var(--m3-surface)]">
                    {subTrack.fileName}
                  </option>
                )}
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

      {/* Collapsible Subtitle Settings Strip */}
      {showSubSettings && (
        <div className="flex flex-wrap items-center gap-4 border-b border-[var(--border-subtle)] bg-[var(--m3-surface-lowest)] px-4 py-2.5 text-xs">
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

      {/* Main Split: Video Stage + Transcript Sidebar */}
      <div
        data-native-video-cutout="true"
        className="flex min-h-0 flex-1 flex-col lg:flex-row"
      >
        {/* Video Column */}
        <div
          data-native-video-cutout="true"
          className={
            backend === "libmpv"
              ? "flex min-h-0 min-w-0 flex-1 flex-col justify-between gap-0 p-0"
              : "flex min-h-0 min-w-0 flex-1 flex-col justify-between gap-3 p-4"
          }
        >
          <div
            ref={stageRef}
            data-native-video-cutout="true"
            onClick={backend === "libmpv" ? togglePlayPause : undefined}
            className={`relative flex min-h-0 flex-1 items-center justify-center overflow-hidden ${
              backend === "libmpv"
                ? "rounded-none border-0 bg-transparent cursor-pointer"
                : "rounded-2xl border border-[var(--border-subtle)] bg-black"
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
              <div className="pointer-events-none absolute inset-x-4 bottom-4 flex justify-center">
                <div
                  ref={subOverlayRef}
                  onMouseMove={handleSubtitleMouseMove}
                  onMouseUp={handleSubtitleMouseUp}
                  onClick={(e) => {
                    e.stopPropagation();
                    handleSubtitleClick();
                  }}
                  style={{ fontSize: `${subFontSize}px` }}
                  className="pointer-events-auto max-w-4xl cursor-text select-text rounded-xl bg-black/78 px-4 py-2 text-center font-semibold leading-relaxed text-white shadow-xl backdrop-blur-sm"
                >
                  {displayedSubText}
                </div>
              </div>
            )}
          </div>

          {/* Opaque Bottom Dock: Lookup Card + Scrubber Controls */}
          <div
            className={
              backend === "libmpv"
                ? "flex flex-col gap-3 border-t border-[var(--border-subtle)] bg-[var(--m3-surface)] p-3"
                : "flex flex-col gap-3"
            }
          >
            {/* Inline Hachidori Lookup Card (opaque surface) */}
            {lookupContext && dictConfig?.enabled !== false && (
              <div className="space-y-2 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-3 shadow-lg">
                <div className="flex items-center justify-between gap-2 text-xs">
                  <div className="truncate font-semibold text-[var(--m3-on-surface)]">
                    Lookup: {lookupContext.query}
                    {lookupContext.screenshotDataUrl && (
                      <span className="ml-2 rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-medium text-emerald-300">
                        Frame captured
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
                <input
                  type="range"
                  min={0}
                  max={Math.max(1, duration)}
                  step={0.1}
                  value={Math.min(currentTime, Math.max(1, duration))}
                  onChange={(e) => seekTo(Number(e.target.value))}
                  className="flex-1 cursor-pointer accent-[var(--m3-primary)]"
                />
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
                </div>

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
              </div>
            </div>
          </div>
        </div>

        {/* Interactive Transcript Sidebar (opaque surface) */}
        {showSidebar && (
          <aside className="flex max-h-[45vh] w-full shrink-0 flex-col border-t border-[var(--border-subtle)] bg-[var(--m3-surface-low)] lg:max-h-none lg:w-[340px] lg:border-t-0 lg:border-l">
            <div className="space-y-2 border-b border-[var(--border-subtle)] p-3">
              <div className="flex items-center justify-between text-xs">
                <span className="inline-flex items-center gap-1.5 font-semibold text-[var(--m3-on-surface)]">
                  <Subtitles className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                  Transcript
                </span>
                <span className="text-[11px] text-[var(--m3-on-surface-variant)]">
                  Shift+Click for multi-cue
                </span>
              </div>

              <div className="relative">
                <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--m3-on-surface-variant)]" />
                <input
                  type="text"
                  value={transcriptQuery}
                  onChange={(e) => setTranscriptQuery(e.target.value)}
                  placeholder="Search cues..."
                  className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] py-1.5 pr-3 pl-8 text-xs text-[var(--m3-on-surface)]"
                />
              </div>

              {selectedCueIndices.length >= 2 && (
                <div className="flex items-center justify-between gap-2 rounded-xl border border-[var(--m3-primary)]/40 bg-[var(--m3-primary-container)]/30 px-2.5 py-1.5 text-[11px]">
                  <span className="font-semibold">
                    {selectedCueIndices.length} cues selected
                  </span>
                  <div className="flex gap-1.5">
                    <button
                      type="button"
                      onClick={handleLoopSelectedCues}
                      className="rounded-lg border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2 py-0.5 font-medium cursor-pointer"
                    >
                      Loop Range
                    </button>
                    <button
                      type="button"
                      onClick={handleMineSelectedCues}
                      className="rounded-lg bg-[var(--m3-primary)] px-2.5 py-0.5 font-semibold text-[var(--m3-on-primary)] cursor-pointer"
                    >
                      Mine Range
                    </button>
                  </div>
                </div>
              )}
            </div>

            <div className="flex-1 space-y-1.5 overflow-y-auto p-2.5 text-xs">
              {filteredCues.length === 0 ? (
                <div className="rounded-xl border border-dashed border-[var(--border-subtle)] p-4 text-center text-[var(--m3-on-surface-variant)]">
                  {cues.length === 0
                    ? "Attach an .srt, .vtt, or .ass subtitle file to browse the interactive transcript."
                    : "No matching subtitle cues."}
                </div>
              ) : (
                filteredCues.map((cue) => {
                  const isActive = activeCue?.index === cue.index;
                  const isSelected = selectedCueIndices.includes(cue.index);
                  return (
                    <button
                      key={cue.index}
                      type="button"
                      onClick={(e) => handleCueRowClick(cue, e.shiftKey)}
                      className={`w-full rounded-xl border p-2.5 text-left transition cursor-pointer ${
                        isSelected
                          ? "border-[var(--m3-tertiary)] bg-[var(--m3-tertiary-container)]/35"
                          : isActive
                            ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)]/35"
                            : "border-[var(--border-subtle)] bg-[var(--m3-surface)] hover:bg-[var(--m3-surface-high)]/60"
                      }`}
                    >
                      <div className="mb-0.5 font-mono text-[10px] text-[var(--m3-on-surface-variant)]">
                        {formatTimestampSeconds(cue.startSeconds)}
                      </div>
                      <div className="leading-snug text-[var(--m3-on-surface)]">
                        {cue.text}
                      </div>
                    </button>
                  );
                })
              )}
            </div>
          </aside>
        )}
      </div>
    </div>
  );
}
