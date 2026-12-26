import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type RefObject,
} from "react";
import type {
  AppServices,
  ConnectVideoQuality,
  MediaPlaybackProgress,
  NativeChapter,
  NativeMediaTrack,
  NativeSurfaceRect,
  NativeVideoCommand,
  NativeVideoState,
  VideoBackendCapabilities,
} from "../services/types";

export interface UseVideoEngineOptions {
  services: AppServices;
  unitUid: string;
  isConnectUnit?: boolean;
  initialPlayback?: MediaPlaybackProgress | null;
  fallbackDurationSeconds?: number;
  stageRef: RefObject<HTMLDivElement | null>;
  videoRef: RefObject<HTMLVideoElement | null>;
  onPersistProgress: (pos: number, dur: number, rate: number, audioTrack?: string | null) => void;
  onAbLoopTick?: (currentTime: number) => number | null;
}

export interface VideoEngineApi {
  backend: "libmpv" | "html5";
  capabilities: VideoBackendCapabilities | null;
  loading: boolean;
  error: string | null;
  streamUrl: string | null;
  isTorrentStream: boolean;
  isConnectHostStream: boolean;
  connectVideoQuality: ConnectVideoQuality;
  supportsTranscode: boolean;
  changingQuality: boolean;
  isPlaying: boolean;
  currentTime: number;
  duration: number;
  playbackRate: number;
  bufferingPercent: number;
  pausedForCache: boolean;
  audioTracks: NativeMediaTrack[];
  embeddedSubtitleTracks: NativeMediaTrack[];
  chapters: NativeChapter[];
  selectedAudioTrackId: number | null;
  selectedSubtitleTrackId: number | null;
  liveSubText: string | null;
  liveSubStart: number | null;
  liveSubEnd: number | null;
  togglePlayPause: () => void;
  play: () => void;
  pause: () => void;
  seekTo: (seconds: number) => void;
  setSpeed: (speed: number) => void;
  setConnectQuality: (quality: ConnectVideoQuality) => Promise<void>;
  setAudioTrack: (trackId: number) => void;
  setNativeSubtitleTrack: (trackId: number | null) => void;
  sendKeypress: (key: string) => void;
  triggerScriptBinding: (name: string) => void;
  captureFrame: () => Promise<string | null>;
  html5Handlers: {
    onLoadedMetadata: (v: HTMLVideoElement) => void;
    onPlay: () => void;
    onPause: (v: HTMLVideoElement) => void;
    onTimeUpdate: (v: HTMLVideoElement) => void;
  };
}

function readStageRect(el: HTMLElement | null): NativeSurfaceRect | null {
  if (!el) return null;
  const r = el.getBoundingClientRect();
  return {
    x: r.left,
    y: r.top,
    width: r.width,
    height: r.height,
    dpr: typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1,
  };
}

function captureHtml5Frame(video: HTMLVideoElement | null): string | null {
  if (!video || video.videoWidth <= 0 || video.videoHeight <= 0) return null;
  try {
    const maxW = 1280;
    const scale = Math.min(1, maxW / video.videoWidth);
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(video.videoWidth * scale));
    canvas.height = Math.max(1, Math.round(video.videoHeight * scale));
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;
    ctx.drawImage(video, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL("image/webp", 0.85);
  } catch {
    return null;
  }
}

export function useVideoEngine({
  services,
  unitUid,
  isConnectUnit = false,
  initialPlayback = null,
  fallbackDurationSeconds = 0,
  stageRef,
  videoRef,
  onPersistProgress,
  onAbLoopTick,
}: UseVideoEngineOptions): VideoEngineApi {
  const [capabilities, setCapabilities] = useState<VideoBackendCapabilities | null>(
    null,
  );
  const [backend, setBackend] = useState<"libmpv" | "html5">("html5");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [streamUrl, setStreamUrl] = useState<string | null>(null);
  const [isTorrentStream, setIsTorrentStream] = useState(false);
  const [isConnectHostStream, setIsConnectHostStream] = useState(isConnectUnit);
  const [connectVideoQuality, setConnectVideoQuality] =
    useState<ConnectVideoQuality>("original");
  const [supportsTranscode, setSupportsTranscode] = useState(isConnectUnit);
  const [changingQuality, setChangingQuality] = useState(false);
  const qualityResumePosRef = useRef<number | null>(null);
  const qualityResumePlayRef = useRef(false);

  const [isPlaying, setIsPlaying] = useState(false);
  const [currentTime, setCurrentTime] = useState(initialPlayback?.positionSeconds ?? 0);
  const [duration, setDuration] = useState(
    initialPlayback?.durationSeconds || fallbackDurationSeconds || 0,
  );
  const [playbackRate, setPlaybackRate] = useState(initialPlayback?.playbackRate ?? 1.0);
  const [pausedForCache, setPausedForCache] = useState(false);
  const [bufferingPercent, setBufferingPercent] = useState(0);
  const [tracks, setTracks] = useState<NativeMediaTrack[]>([]);
  const [chapters, setChapters] = useState<NativeChapter[]>([]);
  const [selectedAudioTrackId, setSelectedAudioTrackId] = useState<number | null>(
    null,
  );
  const [selectedSubtitleTrackId, setSelectedSubtitleTrackId] = useState<
    number | null
  >(null);
  const [liveSubText, setLiveSubText] = useState<string | null>(null);
  const [liveSubStart, setLiveSubStart] = useState<number | null>(null);
  const [liveSubEnd, setLiveSubEnd] = useState<number | null>(null);

  const initialSeekDoneRef = useRef(false);
  const initialAudioAppliedRef = useRef(false);
  const initialPlaybackRef = useRef<MediaPlaybackProgress | null>(initialPlayback);
  const latestAudioTrackRef = useRef<string | null>(initialPlayback?.audioTrack ?? null);
  const fallbackDurationRef = useRef(fallbackDurationSeconds);
  const prevUnitUidRef = useRef(unitUid);

  if (prevUnitUidRef.current !== unitUid) {
    prevUnitUidRef.current = unitUid;
    initialPlaybackRef.current = initialPlayback;
  } else if (!initialPlaybackRef.current && initialPlayback) {
    initialPlaybackRef.current = initialPlayback;
  }
  latestAudioTrackRef.current = initialPlayback?.audioTrack ?? null;
  fallbackDurationRef.current = fallbackDurationSeconds;

  const onPersistRef = useRef(onPersistProgress);
  const onAbLoopTickRef = useRef(onAbLoopTick);
  onPersistRef.current = onPersistProgress;
  onAbLoopTickRef.current = onAbLoopTick;

  const currentAudioLabel = useCallback(
    (audioId: number | null) => {
      if (audioId == null) return latestAudioTrackRef.current;
      const t = tracks.find((tr) => tr.trackType === "audio" && tr.id === audioId);
      if (!t) return String(audioId);
      return t.title || t.lang || String(t.id);
    },
    [tracks],
  );

  // 1. Detect backend & load unit source
  useEffect(() => {
    let active = true;
    let unsubNative: (() => void) | null = null;
    let mountedNative = false;

    const unitInitialPlayback = initialPlaybackRef.current;

    setLoading(true);
    setError(null);
    setStreamUrl(null);
    setIsTorrentStream(false);
    setIsConnectHostStream(isConnectUnit);
    setConnectVideoQuality("original");
    setSupportsTranscode(isConnectUnit);
    setChangingQuality(false);
    qualityResumePosRef.current = null;
    qualityResumePlayRef.current = false;
    setIsPlaying(false);
    setCurrentTime(unitInitialPlayback?.positionSeconds ?? 0);
    setDuration(unitInitialPlayback?.durationSeconds || fallbackDurationRef.current || 0);
    setPlaybackRate(unitInitialPlayback?.playbackRate ?? 1.0);
    setTracks([]);
    setChapters([]);
    setLiveSubText(null);
    setLiveSubStart(null);
    setLiveSubEnd(null);
    setPausedForCache(false);
    setBufferingPercent(0);
    setSelectedAudioTrackId(null);
    setSelectedSubtitleTrackId(null);
    initialSeekDoneRef.current = false;
    initialAudioAppliedRef.current = false;

    const applyNativeState = (st: NativeVideoState) => {
      if (!active) return;
      if (st.unitUid && st.unitUid !== unitUid) return;
      if (st.error) setError(st.error);
      setIsTorrentStream(st.isTorrentStream);
      setIsPlaying(st.loaded && !st.paused && !st.eofReached);
      if (Number.isFinite(st.duration) && st.duration > 0) {
        setDuration(st.duration);
      }
      setPausedForCache(st.pausedForCache);
      setBufferingPercent(st.bufferingPercent);
      if (Number.isFinite(st.speed) && st.speed > 0) {
        setPlaybackRate(st.speed);
      }
      setTracks(st.tracks);
      if (Array.isArray(st.chapters)) {
        setChapters(st.chapters);
      }
      setSelectedAudioTrackId(st.audioTrackId);
      setSelectedSubtitleTrackId(st.subtitleTrackId);
      setLiveSubText(st.liveSubText);
      setLiveSubStart(st.liveSubStart ?? null);
      setLiveSubEnd(st.liveSubEnd ?? null);

      // Handle A-B loop inside native mode
      const loopTarget = onAbLoopTickRef.current?.(st.timePos);
      if (loopTarget != null) {
        setCurrentTime(loopTarget);
        void services
          .nativeVideoCommand({ type: "seek", seconds: loopTarget })
          .catch(() => {});
      } else {
        setCurrentTime(st.timePos);
      }

      // Restore initial playback position, speed & audio track once loaded
      const initPlayback = initialPlaybackRef.current;
      if (st.loaded && !initialSeekDoneRef.current) {
        initialSeekDoneRef.current = true;
        if (initPlayback?.playbackRate && initPlayback.playbackRate !== 1) {
          void services
            .nativeVideoCommand({
              type: "setSpeed",
              speed: initPlayback.playbackRate,
            })
            .catch(() => {});
        }
        if (initPlayback && initPlayback.positionSeconds > 1) {
          void services
            .nativeVideoCommand({
              type: "seek",
              seconds: initPlayback.positionSeconds,
            })
            .catch(() => {});
        }
      }
      if (
        st.loaded &&
        !initialAudioAppliedRef.current &&
        initPlayback?.audioTrack &&
        st.tracks.length > 0
      ) {
        const wanted = initPlayback.audioTrack.toLowerCase();
        const match = st.tracks.find(
          (t) =>
            t.trackType === "audio" &&
            (String(t.id) === wanted ||
              t.title?.toLowerCase() === wanted ||
              t.lang?.toLowerCase() === wanted),
        );
        if (match) {
          initialAudioAppliedRef.current = true;
          if (match.id !== st.audioTrackId) {
            void services
              .nativeVideoCommand({ type: "setAudioTrack", trackId: match.id })
              .catch(() => {});
          }
        }
      }
    };

    const boot = async () => {
      let caps: VideoBackendCapabilities | null = null;
      try {
        caps = await services.getVideoBackendCapabilities();
      } catch {
        caps = {
          activeBackend: "html5",
          libmpvAvailable: false,
          libmpvVersion: null,
          loadedPath: null,
          surfaceBackend: "html5",
          fallbackReason: "Capabilities check unavailable",
        };
      }
      if (!active) return;
      setCapabilities(caps);

      if (!isConnectUnit && caps.activeBackend === "libmpv" && caps.libmpvAvailable) {
        try {
          const rect = readStageRect(stageRef.current) ?? {
            x: 0,
            y: 0,
            width: 640,
            height: 360,
            dpr: typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1,
          };
          unsubNative = await services.subscribeNativeVideoState(applyNativeState);
          if (!active) {
            unsubNative?.();
            unsubNative = null;
            return;
          }
          await services.nativeVideoMount(rect);
          mountedNative = true;
          if (!active) {
            document.documentElement.removeAttribute("data-native-video-active");
            await services.nativeVideoUnmount().catch(() => {});
            mountedNative = false;
            return;
          }
          document.documentElement.setAttribute("data-native-video-active", "true");
          setBackend("libmpv");
          const loaded = await services.nativeVideoLoad(unitUid);
          if (!active) return;
          setIsTorrentStream(loaded.isTorrentStream);
          applyNativeState(loaded.state);
          return;
        } catch {
          // Graceful runtime fallback to HTML5 <video> if native mount/load fails
          if (mountedNative) {
            await services.nativeVideoUnmount().catch(() => {});
            mountedNative = false;
          }
          document.documentElement.removeAttribute("data-native-video-active");
          unsubNative?.();
          unsubNative = null;
        }
      }

      // HTML5 fallback path
      setBackend("html5");
      try {
        const resolved = await services.resolveUnitVideoStream(unitUid);
        if (!active) return;
        setStreamUrl(resolved.streamUrl || null);
        setIsConnectHostStream(
          Boolean(resolved.isConnectHostStream ?? isConnectUnit),
        );
        setConnectVideoQuality(resolved.connectVideoQuality ?? "original");
        setSupportsTranscode(
          Boolean(resolved.supportsTranscode ?? resolved.isConnectHostStream),
        );
      } catch (err) {
        if (active) {
          setError(err instanceof Error ? err.message : String(err));
        }
      }
    };

    void boot().finally(() => {
      if (active) setLoading(false);
    });

    return () => {
      active = false;
      unsubNative?.();
      if (mountedNative) {
        document.documentElement.removeAttribute("data-native-video-active");
        void services.nativeVideoUnmount().catch(() => {});
      }
    };
  }, [isConnectUnit, services, stageRef, unitUid]);

  // 2. Sync native underlay geometry on resize / fullscreen
  useEffect(() => {
    if (backend !== "libmpv") return;
    const syncRect = () => {
      const rect = readStageRect(stageRef.current);
      if (rect && rect.width > 0 && rect.height > 0) {
        void services.nativeVideoSetRect(rect).catch(() => {});
      }
    };
    syncRect();
    let ro: ResizeObserver | null = null;
    if (typeof ResizeObserver !== "undefined" && stageRef.current) {
      ro = new ResizeObserver(syncRect);
      ro.observe(stageRef.current);
    }
    let fullscreenTimer: number | null = null;
    const onFullscreenChange = () => {
      syncRect();
      window.requestAnimationFrame(syncRect);
      if (fullscreenTimer !== null) window.clearTimeout(fullscreenTimer);
      fullscreenTimer = window.setTimeout(syncRect, 120);
    };
    window.addEventListener("resize", syncRect);
    document.addEventListener("fullscreenchange", onFullscreenChange);
    return () => {
      ro?.disconnect();
      if (fullscreenTimer !== null) window.clearTimeout(fullscreenTimer);
      window.removeEventListener("resize", syncRect);
      document.removeEventListener("fullscreenchange", onFullscreenChange);
    };
  }, [backend, services, stageRef]);

  const sendNative = useCallback(
    (cmd: NativeVideoCommand) => {
      void services.nativeVideoCommand(cmd).catch((err) => {
        setError(err instanceof Error ? err.message : String(err));
      });
    },
    [services],
  );

  const play = useCallback(() => {
    if (backend === "libmpv") {
      sendNative({ type: "play" });
    } else if (videoRef.current) {
      void videoRef.current.play().catch(() => {});
    }
  }, [backend, sendNative, videoRef]);

  const pause = useCallback(() => {
    if (backend === "libmpv") {
      sendNative({ type: "pause" });
    } else if (videoRef.current) {
      videoRef.current.pause();
    }
  }, [backend, sendNative, videoRef]);

  const togglePlayPause = useCallback(() => {
    if (backend === "libmpv") {
      sendNative({ type: "togglePause" });
      return;
    }
    const v = videoRef.current;
    if (!v) return;
    if (v.paused) void v.play().catch(() => {});
    else v.pause();
  }, [backend, sendNative, videoRef]);

  const seekTo = useCallback(
    (seconds: number) => {
      const clamped = Math.max(0, duration > 0 ? Math.min(duration, seconds) : seconds);
      setCurrentTime(clamped);
      if (backend === "libmpv") {
        sendNative({ type: "seek", seconds: clamped });
      } else if (videoRef.current) {
        videoRef.current.currentTime = clamped;
      }
      onPersistRef.current(
        clamped,
        duration,
        playbackRate,
        currentAudioLabel(selectedAudioTrackId),
      );
    },
    [backend, currentAudioLabel, duration, playbackRate, selectedAudioTrackId, sendNative, videoRef],
  );

  const setSpeed = useCallback(
    (speed: number) => {
      setPlaybackRate(speed);
      if (backend === "libmpv") {
        sendNative({ type: "setSpeed", speed });
      } else if (videoRef.current) {
        videoRef.current.playbackRate = speed;
      }
    },
    [backend, sendNative, videoRef],
  );

  const setAudioTrack = useCallback(
    (trackId: number) => {
      setSelectedAudioTrackId(trackId);
      if (backend === "libmpv") {
        sendNative({ type: "setAudioTrack", trackId });
      }
      const match = tracks.find((t) => t.trackType === "audio" && t.id === trackId);
      onPersistRef.current(
        currentTime,
        duration,
        playbackRate,
        match ? match.title || match.lang || String(match.id) : String(trackId),
      );
    },
    [backend, currentTime, duration, playbackRate, sendNative, tracks],
  );

  const setNativeSubtitleTrack = useCallback(
    (trackId: number | null) => {
      setSelectedSubtitleTrackId(trackId);
      if (trackId == null) {
        setLiveSubText(null);
      }
      if (backend === "libmpv") {
        sendNative({ type: "setSubtitleTrack", trackId });
      }
    },
    [backend, sendNative],
  );

  const sendKeypress = useCallback(
    (key: string) => {
      if (backend === "libmpv") {
        void services.nativeVideoCommand({ type: "keypress", key }).catch(() => {});
      }
    },
    [backend, services],
  );

  const triggerScriptBinding = useCallback(
    (name: string) => {
      if (backend === "libmpv") {
        void services
          .nativeVideoCommand({ type: "scriptBinding", name })
          .catch(() => {});
      }
    },
    [backend, services],
  );

  const captureFrame = useCallback(async (): Promise<string | null> => {
    if (backend === "libmpv") {
      try {
        return await services.captureNativeVideoFrame(1280);
      } catch {
        return null;
      }
    }
    return captureHtml5Frame(videoRef.current);
  }, [backend, services, videoRef]);

  const audioTracks = useMemo(
    () => tracks.filter((t) => t.trackType === "audio"),
    [tracks],
  );
  const embeddedSubtitleTracks = useMemo(
    () => tracks.filter((t) => t.trackType === "sub" && !t.external),
    [tracks],
  );

  const setConnectQuality = useCallback(
    async (quality: ConnectVideoQuality): Promise<void> => {
      setChangingQuality(true);
      setError(null);
      const pos = Math.max(0, currentTime);
      const wasPlaying = isPlaying;
      try {
        const resolved = await services.resolveUnitVideoStream(
          unitUid,
          quality,
          pos > 0 ? pos : undefined,
        );
        setConnectVideoQuality(resolved.connectVideoQuality ?? quality);
        setIsConnectHostStream(
          Boolean(resolved.isConnectHostStream ?? true),
        );
        setSupportsTranscode(
          Boolean(resolved.supportsTranscode ?? true),
        );
        if (resolved.streamUrl) {
          qualityResumePosRef.current = quality === "original" ? pos : null;
          qualityResumePlayRef.current = wasPlaying;
          setStreamUrl(resolved.streamUrl);
        }
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setChangingQuality(false);
      }
    },
    [currentTime, isPlaying, services, unitUid],
  );

  const html5Handlers = useMemo(
    () => ({
      onLoadedMetadata: (v: HTMLVideoElement) => {
        if (Number.isFinite(v.duration) && v.duration > 0) {
          setDuration(v.duration);
        }
        v.playbackRate = playbackRate;
        if (qualityResumePosRef.current != null) {
          const target = qualityResumePosRef.current;
          qualityResumePosRef.current = null;
          if (target > 0) {
            v.currentTime = target;
          }
          if (qualityResumePlayRef.current) {
            qualityResumePlayRef.current = false;
            void v.play().catch(() => {});
          }
          return;
        }
        if (qualityResumePlayRef.current) {
          qualityResumePlayRef.current = false;
          void v.play().catch(() => {});
        }
        const initPlayback = initialPlaybackRef.current;
        if (
          !initialSeekDoneRef.current &&
          initPlayback &&
          initPlayback.positionSeconds > 1
        ) {
          v.currentTime = initPlayback.positionSeconds;
          initialSeekDoneRef.current = true;
        }
      },
      onPlay: () => setIsPlaying(true),
      onPause: (v: HTMLVideoElement) => {
        setIsPlaying(false);
        onPersistRef.current(
          v.currentTime,
          v.duration || duration,
          playbackRate,
          latestAudioTrackRef.current,
        );
      },
      onTimeUpdate: (v: HTMLVideoElement) => {
        const t = v.currentTime;
        const loopTarget = onAbLoopTickRef.current?.(t);
        if (loopTarget != null) {
          v.currentTime = loopTarget;
          setCurrentTime(loopTarget);
          return;
        }
        setCurrentTime(t);
      },
    }),
    [duration, playbackRate],
  );

  return {
    backend,
    capabilities,
    loading,
    error,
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
    togglePlayPause,
    play,
    pause,
    seekTo,
    setSpeed,
    setConnectQuality,
    setAudioTrack,
    setNativeSubtitleTrack,
    sendKeypress,
    triggerScriptBinding,
    captureFrame,
    html5Handlers,
  };
}
