import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import type {
  AppServices,
  NativeVideoCommand,
  NativeVideoState,
  Unit,
} from "../services/types";
import { MpvPluginsSettingsPanel } from "../settings/MpvPluginsSettingsPanel";
import { keyboardEventToMpvKey } from "./mpvKeyMap";
import { VideoPlayer } from "./VideoPlayer";

afterEach(() => {
  cleanup();
});

describe("MPV plugins integration (Videoclip & SponsorBlock)", () => {
  it("maps browser keyboard events to mpv keypress names", () => {
    expect(
      keyboardEventToMpvKey({
        key: "c",
        ctrlKey: false,
        altKey: false,
        metaKey: false,
        shiftKey: false,
      }),
    ).toBe("c");
    expect(
      keyboardEventToMpvKey({
        key: "G",
        ctrlKey: false,
        altKey: false,
        metaKey: false,
        shiftKey: true,
      }),
    ).toBe("G");
    expect(
      keyboardEventToMpvKey({
        key: "Escape",
        ctrlKey: false,
        altKey: false,
        metaKey: false,
        shiftKey: false,
      }),
    ).toBe("ESC");
    expect(
      keyboardEventToMpvKey({
        key: "c",
        ctrlKey: true,
        altKey: false,
        metaKey: false,
        shiftKey: false,
      }),
    ).toBe("Ctrl+c");
    expect(
      keyboardEventToMpvKey({
        key: "Shift",
        ctrlKey: false,
        altKey: false,
        metaKey: false,
        shiftKey: true,
      }),
    ).toBeNull();
  });

  it("installs Videoclip and SponsorBlock, edits videoclip.conf, and removes a plugin", async () => {
    const services = createMockServices();
    render(<MpvPluginsSettingsPanel services={services} />);

    const vcCard = await screen.findByTestId("mpv-plugin-card-videoclip");
    const sbCard = screen.getByTestId("mpv-plugin-card-sponsorblock");

    expect(within(vcCard).getByText("Ajatt-Tools/videoclip")).toBeTruthy();
    expect(within(sbCard).getByText("po5/mpv_sponsorblock")).toBeTruthy();

    // Install Videoclip
    fireEvent.click(within(vcCard).getByRole("button", { name: /^install$/i }));
    await waitFor(() => {
      expect(within(vcCard).getByText("Active")).toBeTruthy();
    });

    // Install SponsorBlock
    fireEvent.click(within(sbCard).getByRole("button", { name: /^install$/i }));
    await waitFor(() => {
      expect(within(sbCard).getByText("Active")).toBeTruthy();
    });

    // Open and save script-opts/videoclip.conf
    fireEvent.click(
      within(vcCard).getByRole("button", { name: /videoclip\.conf/i }),
    );
    const editor = await screen.findByTestId("mpv-script-opt-editor");
    const textarea = within(editor).getByRole("textbox");
    fireEvent.change(textarea, {
      target: { value: "video_height=720\nuse_ffmpeg=yes\n" },
    });
    fireEvent.click(
      within(editor).getByRole("button", { name: /^save$/i }),
    );
    await waitFor(() => {
      expect(screen.getByText(/Saved videoclip\.conf/i)).toBeTruthy();
    });

    // Uninstall SponsorBlock via two-step confirmation
    fireEvent.click(within(sbCard).getByRole("button", { name: /^remove$/i }));
    fireEvent.click(
      within(sbCard).getByRole("button", { name: /confirm remove/i }),
    );
    await waitFor(() => {
      expect(within(sbCard).getByText("Not installed")).toBeTruthy();
    });
  });

  it("forwards unbound hotkeys and exposes Videoclip & SponsorBlock controls in libmpv VideoPlayer", async () => {
    const base = createMockServices();
    await base.installMpvPlugin("videoclip");
    await base.installMpvPlugin("sponsorblock");

    const commands: NativeVideoCommand[] = [];
    const nativeState: NativeVideoState = {
      unitUid: "unit-yt-1",
      sourceUri: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
      isTorrentStream: false,
      mounted: true,
      loaded: true,
      timePos: 15,
      duration: 240,
      paused: false,
      eofReached: false,
      pausedForCache: false,
      bufferingPercent: 100,
      speed: 1,
      volume: 100,
      muted: false,
      audioTrackId: 1,
      subtitleTrackId: null,
      liveSubText: null,
      liveSubStart: null,
      liveSubEnd: null,
      tracks: [],
      chapters: [
        { title: "[SponsorBlock]: sponsor", time: 60 },
        { title: "Main Content", time: 90 },
      ],
      error: null,
    };

    const services: AppServices = {
      ...base,
      getVideoBackendCapabilities: vi.fn().mockResolvedValue({
        activeBackend: "libmpv",
        libmpvAvailable: true,
        libmpvVersion: "2.2",
        loadedPath: "/usr/lib/libmpv.so.2",
        surfaceBackend: "linux-gtk-gl",
        fallbackReason: null,
      }),
      nativeVideoMount: vi.fn().mockResolvedValue(nativeState),
      nativeVideoSetRect: vi.fn().mockResolvedValue(undefined),
      nativeVideoLoad: vi.fn().mockResolvedValue({
        unitUid: "unit-yt-1",
        sourceUri: nativeState.sourceUri!,
        isTorrentStream: false,
        state: nativeState,
      }),
      nativeVideoCommand: vi.fn().mockImplementation(async (cmd: NativeVideoCommand) => {
        commands.push(cmd);
        return nativeState;
      }),
      nativeVideoUnmount: vi.fn().mockResolvedValue(undefined),
      subscribeNativeVideoState: vi.fn().mockResolvedValue(() => {}),
    };

    const unit: Unit = {
      uid: "unit-yt-1",
      workUid: "work-yt-1",
      unitKind: "episode",
      numberLabel: "Ep. 1",
      title: "Japanese Immersion Vlog",
      sortIndex: 0,
      characterCount: 0,
      pageCount: 0,
      durationSeconds: 240,
      coverBlobSha256: null,
      mediaAssetUri: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
      mediaAssetSha256: null,
      trackingStatus: "Ongoing",
      readerProgressJson: "{}",
      createdAt: 1,
      updatedAt: 1,
      updatedByDeviceId: "test-device",
    };

    render(
      <VideoPlayer
        services={services}
        workUid="work-yt-1"
        workTitle="Japanese Immersion Vlog"
        workCategory="Watching"
        workSubcategory="YouTube"
        unit={unit}
        onSavePlayback={() => {}}
        onClose={() => {}}
      />,
    );

    const pluginsBtn = await screen.findByTestId("video-player-mpv-plugins-btn");
    expect(pluginsBtn.textContent).toContain("Plugins (2)");

    // Open quick-action bar and trigger Videoclip + SponsorBlock actions
    fireEvent.click(pluginsBtn);
    const bar = await screen.findByTestId("video-player-mpv-plugins-bar");
    fireEvent.click(within(bar).getByRole("button", { name: /videoclip menu/i }));
    fireEvent.click(within(bar).getByRole("button", { name: /mark sponsor/i }));

    // Unbound 'c' keypress forwards to libmpv
    fireEvent.keyDown(window, { key: "c" });

    await waitFor(() => {
      expect(commands).toContainEqual({ type: "keypress", key: "c" });
      expect(commands).toContainEqual({
        type: "scriptBinding",
        name: "sponsorblock/set_segment",
      });
    });

    // SponsorBlock chapter tick renders on timeline
    expect(
      screen.getByTitle(/\[SponsorBlock\]: sponsor/i),
    ).toBeTruthy();
  });
});
