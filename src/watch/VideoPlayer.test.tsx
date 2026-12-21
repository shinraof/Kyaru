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

  it("mounts libmpv underlay, switches audio/embedded MKV subs, captures frames, and cleans up", async () => {
    let listener: ((s: NativeVideoState) => void) | null = null;
    const base = createMockServices();
    const state = makeLibmpvState({ liveSubText: "十年という歳月は長い。" });
    const nativeVideoCommand = vi.fn().mockResolvedValue(state);
    const nativeVideoUnmount = vi.fn().mockResolvedValue(undefined);
    const extractEmbeddedUnitSubtitle = vi.fn().mockResolvedValue({
      unitUid: SAMPLE_UNIT.uid,
      subtitleAssetUri: null,
      fileName: "Japanese ASS.ass",
      format: "ass",
      source: "embedded",
      cues: [{ index: 0, startSeconds: 0, endSeconds: 10, text: "冒険の終わり" }],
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
      nativeVideoMount: vi.fn().mockResolvedValue(state),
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

    const { container, unmount } = render(
      <VideoPlayer
        services={services}
        workUid="work-frieren"
        workTitle="葬送のフリーレン"
        workCategory="Watching"
        workSubcategory="Anime"
        unit={SAMPLE_UNIT}
        onSavePlayback={onSavePlayback}
        onClose={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("video-backend-badge").textContent).toBe("libmpv");
    });
    expect(document.documentElement.getAttribute("data-native-video-active")).toBe("true");
    expect(container.querySelector("video")).toBeNull();
    // Live mpv sub-text renders before any cue track is extracted.
    expect(screen.getByText("十年という歳月は長い。")).toBeTruthy();

    // Switch audio track
    fireEvent.change(screen.getByLabelText("Audio track"), {
      target: { value: "2" },
    });
    expect(nativeVideoCommand).toHaveBeenCalledWith({
      type: "setAudioTrack",
      trackId: 2,
    });
    expect(onSavePlayback).toHaveBeenCalled();

    // Select embedded ASS subtitle track -> extracts text cues
    fireEvent.change(screen.getByLabelText("Subtitle track"), {
      target: { value: "embedded:1" },
    });
    await waitFor(() => {
      expect(extractEmbeddedUnitSubtitle).toHaveBeenCalledWith(SAMPLE_UNIT.uid, 0);
    });
    await waitFor(() => {
      expect(screen.getAllByText("冒険の終わり").length).toBeGreaterThan(0);
    });

    // Click subtitle overlay -> captures native WebP frame
    fireEvent.click(screen.getAllByText("冒険の終わり")[0]);
    await waitFor(() => {
      expect(captureNativeVideoFrame).toHaveBeenCalledWith(1280);
    });

    // Selecting bitmap track surfaces clear non-text warning
    fireEvent.change(screen.getByLabelText("Subtitle track"), {
      target: { value: "embedded:2" },
    });
    await waitFor(() => {
      expect(screen.getByText(/bitmap \(PGS\/VobSub\)/i)).toBeTruthy();
    });

    // Emit state update ensures subscription stays live
    expect(listener).not.toBeNull();

    // Unmounting clears cutout attribute and unmounts native underlay
    unmount();
    expect(document.documentElement.getAttribute("data-native-video-active")).toBeNull();
    expect(nativeVideoUnmount).toHaveBeenCalled();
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
});
