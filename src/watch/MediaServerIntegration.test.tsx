import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import type { AppServices, Unit } from "../services/types";
import { MediaServersSettingsPanel } from "../settings/MediaServersSettingsPanel";
import { MediaServerImportPanel } from "./MediaServerImportPanel";
import { VideoPlayer } from "./VideoPlayer";

describe("Media Server integration (Jellyfin & Plex)", () => {
  it("supports Jellyfin sign-in, Plex PIN flow, and per-server two-way sync toggle without Emby", async () => {
    const base = createMockServices();
    const signInJellyfinServer = vi.spyOn(base, "signInJellyfinServer");
    const saveMediaServer = vi.spyOn(base, "saveMediaServer");

    render(<MediaServersSettingsPanel services={base} />);

    await waitFor(() => {
      expect(screen.getByText(/No media servers connected yet/i)).toBeTruthy();
    });

    expect(screen.queryByRole("button", { name: /Add Server/i })).toBeNull();
    expect(
      screen.getByRole("button", { name: /Connect Jellyfin/i }),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: /Connect Plex/i })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /Connect Jellyfin/i }));
    expect(screen.queryByText(/Emby/i)).toBeNull();

    fireEvent.change(screen.getByPlaceholderText("Home Jellyfin"), {
      target: { value: "Living Room Jellyfin" },
    });
    fireEvent.change(screen.getByPlaceholderText("http://192.168.1.10:8096"), {
      target: { value: "http://192.168.1.25:8096" },
    });
    fireEvent.change(screen.getByPlaceholderText("Your Jellyfin username"), {
      target: { value: "kyaru" },
    });
    fireEvent.click(screen.getByRole("button", { name: /Sign In & Save/i }));

    await waitFor(() => {
      expect(signInJellyfinServer).toHaveBeenCalledTimes(1);
      expect(screen.getByText("Living Room Jellyfin")).toBeTruthy();
    });

    expect(screen.queryByRole("button", { name: /Add Server/i })).toBeNull();
    expect(
      screen.getByRole("button", { name: /Connect Jellyfin/i }),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: /Connect Plex/i })).toBeTruthy();

    const syncToggle = screen.getByLabelText(
      /Two-way playback & watched status sync/i,
    ) as HTMLInputElement;
    expect(syncToggle.checked).toBe(true);
    fireEvent.click(syncToggle);

    await waitFor(() => {
      expect(saveMediaServer).toHaveBeenCalledWith(
        expect.objectContaining({
          name: "Living Room Jellyfin",
          syncProgressTwoWay: false,
        }),
      );
    });

    // Header Connect Plex button still opens the Plex guided flow when a server exists
    fireEvent.click(screen.getByRole("button", { name: /Connect Plex/i }));
    expect(
      screen.getByRole("button", { name: /Start Plex Sign-In/i }),
    ).toBeTruthy();
  });

  it("browses connected server libraries and imports selected episodes", async () => {
    const base = createMockServices();
    await base.signInJellyfinServer({
      name: "Anime Box",
      baseUrl: "http://192.168.1.30:8096",
      username: "kyaru",
      password: "",
      syncProgressTwoWay: true,
    });
    const onImported = vi.fn();

    render(
      <MediaServerImportPanel
        services={base}
        existingShows={[]}
        onCancel={vi.fn()}
        onImported={onImported}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText("葬送のフリーレン")).toBeTruthy();
    });

    fireEvent.click(screen.getByText("葬送のフリーレン"));

    await waitFor(() => {
      expect(screen.getByText("冒険の終わり")).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: /Import 2 Episodes/i }));

    await waitFor(() => {
      expect(onImported).toHaveBeenCalledWith(
        expect.objectContaining({
          title: "葬送のフリーレン",
          importedCount: 2,
        }),
      );
    });
  });

  it("auto-fetches Japanese subtitles and lists server subtitle tracks in VideoPlayer", async () => {
    const base = createMockServices();
    const prepareMediaServerPlayback = vi.spyOn(
      base,
      "prepareMediaServerPlayback",
    );
    const fetchMediaServerSubtitle = vi.spyOn(
      base,
      "fetchMediaServerSubtitle",
    );

    const mediaUnit: Unit = {
      uid: "unit-ms-ep1",
      workUid: "work-ms-frieren",
      unitKind: "episode",
      sortIndex: 1001,
      numberLabel: "S01E01",
      title: "冒険の終わり",
      characterCount: 0,
      pageCount: 0,
      durationSeconds: 1440,
      coverBlobSha256: null,
      trackingStatus: "Ongoing",
      mediaAssetUri: "kyaru-mediaserver://srv-1/item-1",
      mediaAssetSha256: null,
      readerProgressJson: "{}",
      createdAt: 1000,
      updatedAt: 1000,
      updatedByDeviceId: "test",
    };

    const services: AppServices = {
      ...base,
      resolveUnitVideoStream: vi.fn().mockResolvedValue({
        unitUid: mediaUnit.uid,
        streamUrl: "http://127.0.0.1:43210/stream/tok/unit/unit-ms-ep1",
        isExternal: false,
      }),
    };

    render(
      <VideoPlayer
        services={services}
        workUid={mediaUnit.workUid}
        workTitle="葬送のフリーレン"
        workCategory="Watching"
        workSubcategory="Anime"
        unit={mediaUnit}
        onSavePlayback={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(prepareMediaServerPlayback).toHaveBeenCalledWith(mediaUnit.uid);
      expect(screen.getByText(/Japanese\.srt \(4 cues\)/i)).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: /^Subtitles$/i }));

    await waitFor(() => {
      expect(screen.getByText(/Jellyfin Subtitles:/i)).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: /日本語 \(ASS\) · ASS/i }));

    await waitFor(() => {
      expect(fetchMediaServerSubtitle).toHaveBeenCalledWith({
        unitUid: mediaUnit.uid,
        trackId: "0:2",
      });
    });
  });
});
