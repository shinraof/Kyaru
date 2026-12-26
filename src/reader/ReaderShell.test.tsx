import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { HachidoriRuntimeProvider } from "../dictionary/embeddedRuntime";
import { createMockServices } from "../services/mock";
import type { AppServices, NativeVideoState } from "../services/types";
import { ThemeProvider } from "../theme/ThemeContext";
import { ReaderShell } from "./ReaderShell";

function createDeferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

afterEach(() => {
  cleanup();
  document.documentElement.removeAttribute("data-native-video-active");
});

describe("ReaderShell audio stream resolution", () => {
  it("resolves <audio> through resolveUnitVideoStream without mounting kyaru-media:// and masks loopback tokens in diagnostics", async () => {
    const base = createMockServices();
    const audioUnit = await base.upsertUnit({
      workUid: "work-yurugengo",
      unitKind: "episode",
      sortIndex: 1,
      numberLabel: "01",
      title: "Episode 1",
      characterCount: 0,
      pageCount: 0,
      durationSeconds: 1800,
      trackingStatus: "Ongoing",
    });
    await base.bindUnitLocalMedia(audioUnit.uid, "/podcasts/yurugengo_01.mp3");

    const deferred = createDeferred<{
      unitUid: string;
      streamUrl: string;
      isExternal: boolean;
    }>();
    const resolveUnitVideoStream = vi.fn().mockReturnValue(deferred.promise);
    const services: AppServices = {
      ...base,
      resolveUnitMediaStreamUrl: vi
        .fn()
        .mockReturnValue(`kyaru-media://localhost/unit/${audioUnit.uid}`),
      resolveUnitVideoStream,
    };

    const { container } = render(
      <ReaderShell
        services={services}
        workUid="work-yurugengo"
        unitUid={audioUnit.uid}
        onClose={vi.fn()}
        onSelectUnit={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(resolveUnitVideoStream).toHaveBeenCalledTimes(1);
      expect(resolveUnitVideoStream).toHaveBeenCalledWith(audioUnit.uid);
    });

    // Never mount <audio> transiently with kyaru-media:// while resolving
    expect(container.querySelector("audio")).toBeNull();

    const secretToken = "secret123token";
    const resolvedUrl = `http://127.0.0.1:43210/stream/${secretToken}/unit/${audioUnit.uid}`;
    deferred.resolve({
      unitUid: audioUnit.uid,
      streamUrl: resolvedUrl,
      isExternal: false,
    });

    await waitFor(() => {
      const audio = container.querySelector("audio");
      expect(audio).not.toBeNull();
      expect(audio?.getAttribute("src")).toBe(resolvedUrl);
    });

    // Diagnostics mask the per-process loopback token
    expect(
      screen.getByText(`http://127.0.0.1:43210/stream/•••/unit/${audioUnit.uid}`),
    ).toBeTruthy();
    expect(document.body.textContent).not.toContain(secretToken);
  });

  it("displays an error banner and omits <audio> when resolveUnitVideoStream rejects", async () => {
    const base = createMockServices();
    const audioUnit = await base.upsertUnit({
      workUid: "work-yurugengo",
      unitKind: "episode",
      sortIndex: 2,
      numberLabel: "02",
      title: "Episode 2",
      characterCount: 0,
      pageCount: 0,
      durationSeconds: 1800,
      trackingStatus: "Ongoing",
    });
    await base.bindUnitLocalMedia(audioUnit.uid, "/podcasts/yurugengo_02.mp3");

    const services: AppServices = {
      ...base,
      resolveUnitMediaStreamUrl: vi
        .fn()
        .mockReturnValue(`kyaru-media://localhost/unit/${audioUnit.uid}`),
      resolveUnitVideoStream: vi
        .fn()
        .mockRejectedValue(new Error("Stream server failed")),
    };

    const { container } = render(
      <ReaderShell
        services={services}
        workUid="work-yurugengo"
        unitUid={audioUnit.uid}
        onClose={vi.fn()}
        onSelectUnit={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText("Stream server failed")).toBeTruthy();
    });
    expect(container.querySelector("audio")).toBeNull();
  });

  it("does not double-resolve resolveUnitVideoStream when handing bound video units to VideoPlayer", async () => {
    const base = createMockServices();
    const state: NativeVideoState = {
      unitUid: "unit-fr-2",
      sourceUri: "/anime/frieren_02.mkv",
      isTorrentStream: false,
      mounted: true,
      loaded: true,
      timePos: 12,
      duration: 1440,
      paused: true,
      eofReached: false,
      pausedForCache: false,
      bufferingPercent: 0,
      speed: 1,
      volume: 100,
      muted: false,
      audioTrackId: 1,
      subtitleTrackId: null,
      liveSubText: null,
      tracks: [],
      error: null,
    };
    const resolveUnitVideoStream = vi.fn();
    const nativeVideoMount = vi.fn().mockResolvedValue(state);
    const nativeVideoLoad = vi.fn().mockResolvedValue({
      unitUid: "unit-fr-2",
      sourceUri: "/anime/frieren_02.mkv",
      isTorrentStream: false,
      state,
    });
    const services: AppServices = {
      ...base,
      resolveUnitVideoStream,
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
      nativeVideoLoad,
      nativeVideoCommand: vi.fn().mockResolvedValue(state),
      nativeVideoUnmount: vi.fn().mockResolvedValue(undefined),
      subscribeNativeVideoState: vi.fn().mockResolvedValue(() => {}),
    };

    render(
      <ReaderShell
        services={services}
        workUid="work-frieren"
        unitUid="unit-fr-2"
        onClose={vi.fn()}
        onSelectUnit={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(nativeVideoMount).toHaveBeenCalledTimes(1);
      expect(nativeVideoLoad).toHaveBeenCalledWith("unit-fr-2");
    });
    expect(resolveUnitVideoStream).not.toHaveBeenCalled();
  });

  it("opens the seeded EPUB in HoshiEpubReader without triggering Maximum update depth exceeded", async () => {
    const consoleErrorSpy = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});
    try {
      const services = createMockServices();
      render(
        <ThemeProvider services={services}>
          <HachidoriRuntimeProvider services={services}>
            <ReaderShell
              services={services}
              workUid="work-bookworm"
              unitUid="unit-bw-3"
              onClose={vi.fn()}
              onSelectUnit={vi.fn()}
            />
          </HachidoriRuntimeProvider>
        </ThemeProvider>,
      );

      await waitFor(() => {
        expect(screen.getByText(/本好きの下剋上/)).toBeTruthy();
      });

      const depthErrors = consoleErrorSpy.mock.calls.filter((args) =>
        args.some(
          (arg) =>
            typeof arg === "string" &&
            arg.includes("Maximum update depth exceeded"),
        ),
      );
      expect(depthErrors).toHaveLength(0);
    } finally {
      consoleErrorSpy.mockRestore();
    }
  });

  it("mounts VideoPlayer for a Connect Host video with null local mediaAssetUri, skips libmpv mount, and supports quality switching", async () => {
    const base = createMockServices();
    const detail = await base.getWorkDetail("work-frieren");
    const unboundUnits = detail.units.map((u) =>
      u.uid === "unit-fr-2" ? { ...u, mediaAssetUri: null } : u,
    );
    const nativeVideoMount = vi.fn();
    const nativeVideoLoad = vi.fn();
    const resolveUnitVideoStream = vi.fn(
      async (unitUid: string, quality?: "original" | "720p" | "480p") => ({
        unitUid,
        streamUrl: `http://127.0.0.1:19641/stream/tok/connect-video/${unitUid}?quality=${quality ?? "original"}`,
        isExternal: false,
        isConnectHostStream: true,
        connectVideoQuality: quality ?? ("original" as const),
        supportsTranscode: true,
      }),
    );

    const services: AppServices = {
      ...base,
      getWorkDetail: vi.fn().mockResolvedValue({ ...detail, units: unboundUnits }),
      inspectUnitMediaAsset: vi.fn().mockResolvedValue({
        unitUid: "unit-fr-2",
        workUid: "work-frieren",
        sourceKind: "remote_stream",
        mediaAssetUri: "kyaru-connect://host-pc-1/unit/unit-fr-2",
        mediaAssetSha256: null,
        assetKind: "video",
        mimeType: "video/mp4",
        fileName: "frieren_02.mkv",
        sizeBytes: 512 * 1024 * 1024,
        exists: true,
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
      nativeVideoLoad,
      resolveUnitVideoStream,
    };

    render(
      <ReaderShell
        services={services}
        workUid="work-frieren"
        unitUid="unit-fr-2"
        onClose={vi.fn()}
        onSelectUnit={vi.fn()}
      />,
    );

    const qualitySelect = (await screen.findByLabelText(
      "Stream quality",
    )) as HTMLSelectElement;
    expect(qualitySelect.value).toBe("original");
    expect(nativeVideoMount).not.toHaveBeenCalled();
    expect(nativeVideoLoad).not.toHaveBeenCalled();
    expect(resolveUnitVideoStream).toHaveBeenCalledTimes(1);

    // Switch stream quality to 720p
    const { fireEvent } = await import("@testing-library/react");
    fireEvent.change(qualitySelect, { target: { value: "720p" } });
    await waitFor(() => {
      expect(resolveUnitVideoStream).toHaveBeenLastCalledWith(
        "unit-fr-2",
        "720p",
        615,
      );
    });
  });
});
