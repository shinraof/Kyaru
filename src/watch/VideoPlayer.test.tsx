import { afterEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createMockServices } from "../services/mock";
import type {
  AppServices,
  NativeVideoState,
  Unit,
} from "../services/types";
import { VideoPlayer } from "./VideoPlayer";

const SAMPLE_UNIT: Unit = {
  uid: "unit-ep-1",
  workUid: "work-frieren",
  unitKind: "episode",
  sortIndex: 0,
  numberLabel: "Ep. 1",
  title: "冒険の終わり",
  characterCount: 0,
  pageCount: 0,
  durationSeconds: 1440,
  coverBlobSha256: null,
  trackingStatus: "Ongoing",
  mediaAssetUri: "/anime/frieren_01.mkv",
  mediaAssetSha256: null,
  readerProgressJson: "{}",
  createdAt: 1,
  updatedAt: 1,
  updatedByDeviceId: "dev-test",
};

function makeLibmpvState(overrides: Partial<NativeVideoState> = {}): NativeVideoState {
  return {
    unitUid: SAMPLE_UNIT.uid,
    sourceUri: "/anime/frieren_01.mkv",
    isTorrentStream: false,
    mounted: true,
    loaded: true,
    timePos: 5,
    duration: 1440,
    paused: false,
    eofReached: false,
    pausedForCache: false,
    bufferingPercent: 0,
    speed: 1,
    volume: 100,
    muted: false,
    audioTrackId: 1,
    subtitleTrackId: null,
    liveSubText: null,
    tracks: [
      {
        id: 1,
        trackType: "audio",
        title: "Japanese",
        lang: "jpn",
        codec: "aac",
        external: false,
        selected: true,
        isBitmap: false,
      },
      {
        id: 2,
        trackType: "audio",
        title: "Commentary",
        lang: "jpn",
        codec: "aac",
        external: false,
        selected: false,
        isBitmap: false,
      },
      {
        id: 1,
        trackType: "sub",
        title: "Japanese ASS",
        lang: "jpn",
        codec: "ass",
        external: false,
        selected: false,
        isBitmap: false,
      },
      {
        id: 2,
        trackType: "sub",
        title: "PGS",
        lang: "jpn",
        codec: "hdmv_pgs_subtitle",
        external: false,
        selected: false,
        isBitmap: true,
      },
    ],
    error: null,
    ...overrides,
  };
}

afterEach(() => {
  document.documentElement.removeAttribute("data-native-video-active");
});

describe("VideoPlayer (libmpv native underlay & HTML5 fallback)", () => {
  it("falls back to HTML5 <video> when libmpv is unavailable", async () => {
    const services: AppServices = {
      ...createMockServices(),
      resolveUnitVideoStream: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        streamUrl: "https://example.invalid/frieren_01.mp4",
        isExternal: true,
      }),
    };
    const { container } = render(
      <VideoPlayer
        services={services}
        workUid="work-frieren"
        workTitle="葬送のフリーレン"
        workCategory="Watching"
        workSubcategory="Anime"
        unit={SAMPLE_UNIT}
        onSavePlayback={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("video-backend-badge").textContent).toBe("HTML5");
    });
    expect(document.documentElement.getAttribute("data-native-video-active")).toBeNull();
    expect(container.querySelector("video")).not.toBeNull();
  });

  it("mounts libmpv underlay, auto-extracts Japanese MKV subs, switches audio/subs, captures frames, and cleans up", async () => {
    let listener: ((s: NativeVideoState) => void) | null = null;
    const base = createMockServices();
    const state = makeLibmpvState({
      tracks: [
        {
          id: 1,
          trackType: "audio",
          title: "Japanese",
          lang: "jpn",
          codec: "aac",
          external: false,
          selected: true,
          isBitmap: false,
        },
        {
          id: 2,
          trackType: "audio",
          title: "Commentary",
          lang: "jpn",
          codec: "aac",
          external: false,
          selected: false,
          isBitmap: false,
        },
        {
          id: 5,
          trackType: "sub",
          title: "Japanese ASS",
          lang: "jpn",
          codec: "ass",
          external: false,
          selected: false,
          isBitmap: false,
        },
        {
          id: 7,
          trackType: "sub",
          title: "PGS",
          lang: "jpn",
          codec: "hdmv_pgs_subtitle",
          external: false,
          selected: false,
          isBitmap: true,
        },
      ],
    });
    const nativeVideoMount = vi.fn().mockResolvedValue(state);
    const nativeVideoCommand = vi.fn().mockResolvedValue(state);
    const nativeVideoUnmount = vi.fn().mockResolvedValue(undefined);
    const extractEmbeddedUnitSubtitle = vi.fn().mockResolvedValue({
      unitUid: SAMPLE_UNIT.uid,
      subtitleAssetUri: null,
      fileName: "Japanese ASS.ass",
      format: "ass",
      source: "embedded",
      cues: [{ index: 0, startSeconds: 0, endSeconds: 10, text: "旅の始まり" }],
    });
    const captureNativeVideoFrame = vi
      .fn()
      .mockResolvedValue("data:image/webp;base64,UklGRh4=");
    const onSavePlayback = vi.fn();

    const services: AppServices = {
      ...base,
      getUnitSubtitles: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        subtitleAssetUri: null,
        fileName: null,
        format: null,
        cues: [],
      }),
      getVideoBackendCapabilities: vi.fn().mockResolvedValue({
        activeBackend: "libmpv",
        libmpvAvailable: true,
        libmpvVersion: "2.3",
        loadedPath: "/usr/lib/libmpv.so.2",
        surfaceBackend: "gtk-glarea",
        fallbackReason: null,
      }),
      nativeVideoMount,
      nativeVideoSetRect: vi.fn().mockResolvedValue(undefined),
      nativeVideoLoad: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        sourceUri: "/anime/frieren_01.mkv",
        isTorrentStream: false,
        state,
      }),
      nativeVideoCommand,
      nativeVideoUnmount,
      subscribeNativeVideoState: vi.fn().mockImplementation(async (cb) => {
        listener = cb;
        return () => {
          listener = null;
        };
      }),
      extractEmbeddedUnitSubtitle,
      captureNativeVideoFrame,
    };

    const { container, rerender, unmount } = render(
      <VideoPlayer
        services={services}
        workUid="work-frieren"
        workTitle="葬送のフリーレン"
        workCategory="Watching"
        workSubcategory="Anime"
        unit={SAMPLE_UNIT}
        initialPlayback={{
          positionSeconds: 5,
          durationSeconds: 1440,
          playbackRate: 1,
          subtitleTrack: null,
          audioTrack: "Japanese",
          subtitleOffsetSeconds: 0,
          subtitleAssetUri: null,
        }}
        onSavePlayback={onSavePlayback}
        onClose={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("video-backend-badge").textContent).toBe("libmpv");
    });
    expect(document.documentElement.getAttribute("data-native-video-active")).toBe("true");
    expect(container.querySelector("video")).toBeNull();

    // Auto-extracts the Japanese embedded ASS track using its 0-based embedded index (0, not trackId-1=4)
    await waitFor(() => {
      expect(extractEmbeddedUnitSubtitle).toHaveBeenCalledWith(SAMPLE_UNIT.uid, 0);
    });
    await waitFor(() => {
      expect(screen.getAllByText("旅の始まり").length).toBeGreaterThan(0);
    });

    // Updating initialPlayback reference (like ReaderShell saving progress) must NOT remount libmpv
    rerender(
      <VideoPlayer
        services={services}
        workUid="work-frieren"
        workTitle="葬送のフリーレン"
        workCategory="Watching"
        workSubcategory="Anime"
        unit={SAMPLE_UNIT}
        initialPlayback={{
          positionSeconds: 42,
          durationSeconds: 1440,
          playbackRate: 1,
          subtitleTrack: "Japanese ASS.ass",
          audioTrack: "Commentary",
          subtitleOffsetSeconds: 0,
          subtitleAssetUri: null,
        }}
        onSavePlayback={onSavePlayback}
        onClose={vi.fn()}
      />,
    );
    expect(nativeVideoMount).toHaveBeenCalledTimes(1);
    expect(nativeVideoUnmount).not.toHaveBeenCalled();

    // Switch audio track
    fireEvent.change(screen.getByLabelText("Audio track"), {
      target: { value: "2" },
    });
    expect(nativeVideoCommand).toHaveBeenCalledWith({
      type: "setAudioTrack",
      trackId: 2,
    });
    expect(onSavePlayback).toHaveBeenCalled();

    // Click subtitle overlay -> captures native WebP frame
    fireEvent.click(screen.getAllByText("旅の始まり")[0]);
    await waitFor(() => {
      expect(captureNativeVideoFrame).toHaveBeenCalledWith(1280);
    });
    fireEvent.click(screen.getByLabelText("Close lookup"));

    // Selecting CC: Off clears extracted subtitles and disables native track
    fireEvent.change(screen.getByLabelText("Subtitle track"), {
      target: { value: "none" },
    });
    expect(nativeVideoCommand).toHaveBeenCalledWith({
      type: "setSubtitleTrack",
      trackId: null,
    });
    await waitFor(() => {
      expect(screen.queryAllByText("旅の始まり")).toHaveLength(0);
    });

    // Selecting bitmap track surfaces a dismissible warning banner without interrupting playback
    fireEvent.change(screen.getByLabelText("Subtitle track"), {
      target: { value: "embedded:7" },
    });
    await waitFor(() => {
      expect(screen.getByRole("alert").textContent).toMatch(/bitmap \(PGS\/VobSub\)/i);
    });
    fireEvent.click(screen.getByLabelText("Dismiss subtitle warning"));
    expect(screen.queryByRole("alert")).toBeNull();

    // Emit state update ensures subscription stays live
    expect(listener).not.toBeNull();

    // Unmounting clears cutout attribute and unmounts native underlay
    unmount();
    expect(document.documentElement.getAttribute("data-native-video-active")).toBeNull();
    expect(nativeVideoUnmount).toHaveBeenCalledTimes(1);
  });

  it("defers full MKV extraction during torrent streaming and displays live mpv sub-text", async () => {
    const base = createMockServices();
    const state = makeLibmpvState({
      isTorrentStream: true,
      liveSubText: "十年という歳月は長い。",
    });
    const extractEmbeddedUnitSubtitle = vi.fn();

    const services: AppServices = {
      ...base,
      getUnitSubtitles: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        subtitleAssetUri: null,
        fileName: null,
        format: null,
        cues: [],
      }),
      getVideoBackendCapabilities: vi.fn().mockResolvedValue({
        activeBackend: "libmpv",
        libmpvAvailable: true,
        libmpvVersion: "2.3",
        loadedPath: "/usr/lib/libmpv.so.2",
        surfaceBackend: "gtk-glarea",
        fallbackReason: null,
      }),
      nativeVideoMount: vi.fn().mockResolvedValue(state),
      nativeVideoSetRect: vi.fn().mockResolvedValue(undefined),
      nativeVideoLoad: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        sourceUri: "kyaru-torrent://hash/0",
        isTorrentStream: true,
        state,
      }),
      nativeVideoCommand: vi.fn().mockResolvedValue(state),
      nativeVideoUnmount: vi.fn().mockResolvedValue(undefined),
      subscribeNativeVideoState: vi.fn().mockResolvedValue(() => {}),
      extractEmbeddedUnitSubtitle,
    };

    render(
      <VideoPlayer
        services={services}
        workUid="work-frieren"
        workTitle="葬送のフリーレン"
        workCategory="Watching"
        workSubcategory="Anime"
        unit={SAMPLE_UNIT}
        onSavePlayback={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText("十年という歳月は長い。")).toBeTruthy();
    });
    expect(extractEmbeddedUnitSubtitle).not.toHaveBeenCalled();
  });

  it("falls back to HTML5 at runtime when nativeVideoMount fails", async () => {
    const base = createMockServices();
    const services: AppServices = {
      ...base,
      resolveUnitVideoStream: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        streamUrl: "https://example.invalid/frieren_01.mp4",
        isExternal: true,
      }),
      getVideoBackendCapabilities: vi.fn().mockResolvedValue({
        activeBackend: "libmpv",
        libmpvAvailable: true,
        libmpvVersion: "2.3",
        loadedPath: "/usr/lib/libmpv.so.2",
        surfaceBackend: "gtk-glarea",
        fallbackReason: null,
      }),
      nativeVideoMount: vi.fn().mockRejectedValue(new Error("GLArea init failed")),
      nativeVideoUnmount: vi.fn().mockResolvedValue(undefined),
    };

    const { container } = render(
      <VideoPlayer
        services={services}
        workUid="work-frieren"
        workTitle="葬送のフリーレン"
        workCategory="Watching"
        workSubcategory="Anime"
        unit={SAMPLE_UNIT}
        onSavePlayback={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("video-backend-badge").textContent).toBe("HTML5");
    });
    expect(document.documentElement.getAttribute("data-native-video-active")).toBeNull();
    expect(container.querySelector("video")).not.toBeNull();
  });

  it("ingests overlapping subtitle cues with mediaPositionMs and retries after transient errors", async () => {
    const listenerRef: { current: ((s: NativeVideoState) => void) | null } = {
      current: null,
    };
    const base = createMockServices();
    const state = makeLibmpvState({ timePos: 6, paused: false, loaded: true });
    const ingestReadingEvents = vi
      .fn()
      .mockRejectedValueOnce(new Error("transient db busy"))
      .mockImplementation(async () => base.getLiveStats());

    const services: AppServices = {
      ...base,
      ingestReadingEvents,
      getUnitSubtitles: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        subtitleAssetUri: "sub://ep1.ass",
        fileName: "ep1.ass",
        format: "ass",
        source: "external",
        cues: [
          { index: 0, startSeconds: 0, endSeconds: 20, text: "第一話 冒険の終わり" },
          { index: 1, startSeconds: 5, endSeconds: 9, text: "勇者ヒンメルの死から数十年。" },
        ],
      }),
      getVideoBackendCapabilities: vi.fn().mockResolvedValue({
        activeBackend: "libmpv",
        libmpvAvailable: true,
        libmpvVersion: "2.3",
        loadedPath: "/usr/lib/libmpv.so.2",
        surfaceBackend: "gtk-glarea",
        fallbackReason: null,
      }),
      nativeVideoMount: vi.fn().mockResolvedValue(state),
      nativeVideoSetRect: vi.fn().mockResolvedValue(undefined),
      nativeVideoLoad: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        sourceUri: "/anime/frieren_01.mkv",
        isTorrentStream: false,
        state,
      }),
      nativeVideoCommand: vi.fn().mockResolvedValue(state),
      nativeVideoUnmount: vi.fn().mockResolvedValue(undefined),
      subscribeNativeVideoState: vi.fn().mockImplementation(async (cb) => {
        listenerRef.current = cb;
        return () => {
          listenerRef.current = null;
        };
      }),
    };

    render(
      <VideoPlayer
        services={services}
        workUid="work-frieren"
        workTitle="葬送のフリーレン"
        workCategory="Watching"
        workSubcategory="Anime"
        unit={SAMPLE_UNIT}
        onSavePlayback={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    // First attempt fails transiently and must include BOTH overlapping cues
    await waitFor(() => {
      expect(ingestReadingEvents).toHaveBeenCalledTimes(1);
    });
    expect(ingestReadingEvents.mock.calls[0][0]).toEqual([
      {
        workUid: "work-frieren",
        unitUid: SAMPLE_UNIT.uid,
        category: "Watching",
        subcategory: "Anime",
        rawText: "第一話 冒険の終わり",
        mediaPositionMs: 0,
        source: "kyaru:video",
        externalLineId: `${SAMPLE_UNIT.uid}:cue:0`,
      },
      {
        workUid: "work-frieren",
        unitUid: SAMPLE_UNIT.uid,
        category: "Watching",
        subcategory: "Anime",
        rawText: "勇者ヒンメルの死から数十年。",
        mediaPositionMs: 5000,
        source: "kyaru:video",
        externalLineId: `${SAMPLE_UNIT.uid}:cue:1`,
      },
    ]);

    // Next playback tick retries the failed batch because seenCuesRef was not poisoned
    listenerRef.current?.({ ...state, timePos: 6.5 });
    await waitFor(() => {
      expect(ingestReadingEvents).toHaveBeenCalledTimes(2);
    });

    // Subsequent tick at the same cues must NOT duplicate once succeeded
    listenerRef.current?.({ ...state, timePos: 7.0 });
    await new Promise((r) => setTimeout(r, 25));
    expect(ingestReadingEvents).toHaveBeenCalledTimes(2);
  });

  it("auto-selects Japanese subtitle track and ingests liveSubText during torrent streaming", async () => {
    const base = createMockServices();
    const state = makeLibmpvState({
      isTorrentStream: true,
      loaded: true,
      paused: false,
      timePos: 12.5,
      liveSubStart: 12.2,
      liveSubText: "十年という歳月は長い。",
    });
    const nativeVideoCommand = vi.fn().mockResolvedValue(state);
    const ingestReadingEvents = vi
      .fn()
      .mockImplementation(async () => base.getLiveStats());
    const extractEmbeddedUnitSubtitle = vi.fn();

    const services: AppServices = {
      ...base,
      ingestReadingEvents,
      getUnitSubtitles: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        subtitleAssetUri: null,
        fileName: null,
        format: null,
        cues: [],
      }),
      getVideoBackendCapabilities: vi.fn().mockResolvedValue({
        activeBackend: "libmpv",
        libmpvAvailable: true,
        libmpvVersion: "2.3",
        loadedPath: "/usr/lib/libmpv.so.2",
        surfaceBackend: "gtk-glarea",
        fallbackReason: null,
      }),
      nativeVideoMount: vi.fn().mockResolvedValue(state),
      nativeVideoSetRect: vi.fn().mockResolvedValue(undefined),
      nativeVideoLoad: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        sourceUri: "kyaru-torrent://hash/0",
        isTorrentStream: true,
        state,
      }),
      nativeVideoCommand,
      nativeVideoUnmount: vi.fn().mockResolvedValue(undefined),
      subscribeNativeVideoState: vi.fn().mockResolvedValue(() => {}),
      extractEmbeddedUnitSubtitle,
    };

    render(
      <VideoPlayer
        services={services}
        workUid="work-frieren"
        workTitle="葬送のフリーレン"
        workCategory="Watching"
        workSubcategory="Anime"
        unit={SAMPLE_UNIT}
        onSavePlayback={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(nativeVideoCommand).toHaveBeenCalledWith({
        type: "setSubtitleTrack",
        trackId: 1,
      });
    });
    expect(extractEmbeddedUnitSubtitle).not.toHaveBeenCalled();

    await waitFor(() => {
      expect(ingestReadingEvents).toHaveBeenCalledWith([
        {
          workUid: "work-frieren",
          unitUid: SAMPLE_UNIT.uid,
          category: "Watching",
          subcategory: "Anime",
          rawText: "十年という歳月は長い。",
          mediaPositionMs: 12200,
          source: "kyaru:video",
          externalLineId: `${SAMPLE_UNIT.uid}:live:十年という歳月は長い。`,
        },
      ]);
    });
  });

  it("hides both the top bar and bottom OSC in fullscreen (even when paused) and syncs with OS fullscreen", async () => {
    const base = createMockServices();
    const state = makeLibmpvState({ paused: true });
    let osFullscreen = false;
    const isWindowFullscreen = vi.fn().mockImplementation(async () => osFullscreen);
    const setWindowFullscreen = vi
      .fn()
      .mockImplementation(async (next: boolean) => {
        osFullscreen = next;
        return next;
      });

    const services: AppServices = {
      ...base,
      isWindowFullscreen,
      setWindowFullscreen,
      getVideoBackendCapabilities: vi.fn().mockResolvedValue({
        activeBackend: "libmpv",
        libmpvAvailable: true,
        libmpvVersion: "2.3",
        loadedPath: "/usr/lib/libmpv.so.2",
        surfaceBackend: "gtk-glarea",
        fallbackReason: null,
      }),
      nativeVideoMount: vi.fn().mockResolvedValue(state),
      nativeVideoSetRect: vi.fn().mockResolvedValue(undefined),
      nativeVideoLoad: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        sourceUri: "/anime/frieren_01.mkv",
        isTorrentStream: false,
        state,
      }),
      nativeVideoCommand: vi.fn().mockResolvedValue(state),
      nativeVideoUnmount: vi.fn().mockResolvedValue(undefined),
      subscribeNativeVideoState: vi.fn().mockResolvedValue(() => {}),
    };

    const { container, unmount } = render(
      <VideoPlayer
        services={services}
        workUid="work-frieren"
        workTitle="葬送のフリーレン"
        workCategory="Watching"
        workSubcategory="Anime"
        unit={SAMPLE_UNIT}
        onSavePlayback={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    const playerRoot = container.firstElementChild as HTMLElement;
    vi.spyOn(playerRoot, "getBoundingClientRect").mockReturnValue({
      top: 0,
      left: 0,
      right: 1920,
      bottom: 1080,
      width: 1920,
      height: 1080,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });

    const fsBtn = await screen.findByTestId("video-fullscreen-btn");
    expect(fsBtn.getAttribute("aria-label")).toBe("Fullscreen");
    expect(screen.getByTestId("video-player-osc").getAttribute("data-osc-visible")).toBe("true");

    // Click OSC fullscreen button to enter fullscreen — both top bar and bottom OSC hide immediately even while paused
    fireEvent.click(fsBtn);
    await waitFor(() => {
      expect(setWindowFullscreen).toHaveBeenLastCalledWith(true);
      expect(fsBtn.getAttribute("aria-label")).toBe("Exit fullscreen");
    });

    const osc = screen.getByTestId("video-player-osc");
    const topbar = screen.getByTestId("video-player-topbar");
    expect(osc.className).toContain("absolute");
    expect(osc.getAttribute("data-osc-visible")).toBe("false");
    expect(osc.className).toContain("invisible");
    expect(topbar.getAttribute("data-osc-visible")).toBe("false");

    // Wait past the 300ms post-enter grace window
    await new Promise((r) => setTimeout(r, 320));

    // Moving the mouse in the middle of the screen keeps bars hidden
    fireEvent.mouseMove(playerRoot, { clientX: 960, clientY: 540 });
    expect(osc.getAttribute("data-osc-visible")).toBe("false");
    expect(topbar.getAttribute("data-osc-visible")).toBe("false");

    // Moving the mouse to the bottom edge reveals the bars
    fireEvent.mouseMove(playerRoot, { clientX: 960, clientY: 1040 });
    expect(osc.getAttribute("data-osc-visible")).toBe("true");
    expect(topbar.getAttribute("data-osc-visible")).toBe("true");

    // Moving back to the middle hides them again
    fireEvent.mouseMove(playerRoot, { clientX: 960, clientY: 540 });
    expect(osc.getAttribute("data-osc-visible")).toBe("false");
    expect(topbar.getAttribute("data-osc-visible")).toBe("false");

    // Moving the mouse to the very top edge reveals the bars
    fireEvent.mouseMove(playerRoot, { clientX: 960, clientY: 20 });
    expect(osc.getAttribute("data-osc-visible")).toBe("true");
    expect(topbar.getAttribute("data-osc-visible")).toBe("true");

    // Pressing Escape exits fullscreen and restores OSC visibility
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => {
      expect(setWindowFullscreen).toHaveBeenLastCalledWith(false);
      expect(fsBtn.getAttribute("aria-label")).toBe("Fullscreen");
      expect(screen.getByTestId("video-player-osc").getAttribute("data-osc-visible")).toBe("true");
    });

    // Pressing 'f' enters fullscreen again, hides OSC, and unmounting exits fullscreen
    fireEvent.keyDown(window, { key: "f" });
    await waitFor(() => {
      expect(setWindowFullscreen).toHaveBeenLastCalledWith(true);
      expect(screen.getByTestId("video-player-osc").getAttribute("data-osc-visible")).toBe("false");
    });

    unmount();
    expect(setWindowFullscreen).toHaveBeenLastCalledWith(false);
  });
});
