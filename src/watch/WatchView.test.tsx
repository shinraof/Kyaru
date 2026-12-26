import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createMockServices } from "../services/mock";
import { WatchView } from "./WatchView";

describe("WatchView (Watch tab & YouTube yt-dlp import)", () => {
  it("inspects and imports a YouTube video via yt-dlp, shows subtitles paired, and opens player", async () => {
    const services = createMockServices();
    const onOpenPlayer = vi.fn();

    render(<WatchView services={services} onOpenPlayer={onOpenPlayer} />);

    // Wait for initial shelf load
    await waitFor(() => {
      expect(screen.getByRole("heading", { name: "Watch" })).toBeTruthy();
    });

    // Open Import Video modal
    fireEvent.click(screen.getAllByRole("button", { name: /Import Video/i })[0]);

    const urlInput = await screen.findByPlaceholderText(
      /https:\/\/www\.youtube\.com\/watch\?v=/i,
    );
    fireEvent.change(urlInput, {
      target: { value: "https://www.youtube.com/watch?v=dQw4w9WgXcQ" },
    });

    fireEvent.click(screen.getByRole("button", { name: /Inspect/i }));
    await waitFor(() => {
      expect(
        screen.getByText(/Manual Japanese Subtitles/i),
      ).toBeTruthy();
    });

    // Import Stream & Subtitles
    fireEvent.click(
      screen.getByRole("button", { name: /Import Stream & Subtitles/i }),
    );

    await waitFor(() => {
      expect(onOpenPlayer).toHaveBeenCalledTimes(1);
    });

    // Verify show appears on Watch shelf with "subtitles paired" wording
    await waitFor(() => {
      expect(screen.getByText(/1\/1 subtitles paired/i)).toBeTruthy();
    });
  });

  it("browses a local folder, reviews detected shows & paired subtitles, edits a title, and imports all shows to the Watch shelf", async () => {
    const services = createMockServices();
    const onOpenPlayer = vi.fn();

    render(<WatchView services={services} onOpenPlayer={onOpenPlayer} />);

    await waitFor(() => {
      expect(screen.getByRole("heading", { name: "Watch" })).toBeTruthy();
    });

    // Open Import Video modal and switch to Local Folder tab
    fireEvent.click(screen.getAllByRole("button", { name: /Import Video/i })[0]);
    fireEvent.click(screen.getByRole("button", { name: /Local Folder/i }));

    // Desktop never shows a manual folder path text input
    expect(screen.queryByPlaceholderText("/path/to/Videos/Anime")).toBeNull();

    // Choose Video Folder -> automatically populates path and scans recursively
    const pickSpy = vi.spyOn(services, "pickLocalFolder");
    fireEvent.click(screen.getByRole("button", { name: /Choose Video Folder/i }));

    await waitFor(() => {
      expect(pickSpy).toHaveBeenCalledWith("Select Video Folder to Scan");
      expect(screen.getByText(/^2 shows$/i)).toBeTruthy();
      expect(screen.getByText(/^5 videos$/i)).toBeTruthy();
      expect(screen.getByText(/^4 paired subtitles$/i)).toBeTruthy();
    });

    // Chosen folder displayed read-only with Change Folder and Rescan buttons
    expect(screen.getByText("/Users/demo/Videos/Anime")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Change Folder/i })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^Rescan$/i })).toBeTruthy();

    // Verify paired subtitle filenames, "No subtitle", and auto-match badge are visible
    expect(
      screen.getByText("[SubsPlease] Frieren - 01 (1080p).ja.ass"),
    ).toBeTruthy();
    expect(screen.getByText("Bocchi_the_Rock_S01E01.ja.srt")).toBeTruthy();
    expect(screen.getByText("No subtitle")).toBeTruthy();
    expect(screen.getByText(/Auto-matched to existing Watch show/i)).toBeTruthy();

    // Edit title of second detected show (new show)
    const bocchiTitleInput = screen.getByLabelText(
      "Show title for ぼっち・ざ・ろっく！",
    );
    fireEvent.change(bocchiTitleInput, {
      target: { value: "Bocchi the Rock!" },
    });

    // Uncheck Ep. 3 (the unsubtitled episode) and verify CTA count updates
    expect(
      screen.getByRole("button", { name: /Import 2 Shows \(5 Episodes\)/i }),
    ).toBeTruthy();
    fireEvent.click(screen.getByLabelText("Select episode Ep. 3"));
    const importBtn = screen.getByRole("button", {
      name: /Import 2 Shows \(4 Episodes\)/i,
    });
    expect(importBtn).toBeTruthy();

    // Import selected shows
    fireEvent.click(importBtn);

    // Both imported shows appear cleanly on the Watch shelf with success toast
    await waitFor(() => {
      expect(
        screen.getByText(/Imported 2 shows \(4 episodes, 4 subtitles paired\)\./i),
      ).toBeTruthy();
      expect(screen.getAllByText("葬送のフリーレン").length).toBeGreaterThanOrEqual(
        1,
      );
      expect(screen.getByText("Bocchi the Rock!")).toBeTruthy();
    });
    expect(screen.getByText(/2\/2 subtitles paired/i)).toBeTruthy();
  });

  it("scans a typed folder path on web fallback and links a detected show into an existing Watch show", async () => {
    const services = { ...createMockServices(), kind: "web" as const };
    const existing = await services.importLocalVideo({
      videoPath: "/Users/demo/Videos/Existing/Existing_00.mkv",
      workTitle: "My Existing Anime",
      numberLabel: "Ep. 0",
      unitTitle: "Prologue",
      subcategory: "Anime",
    });

    render(<WatchView services={services} onOpenPlayer={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByText("My Existing Anime")).toBeTruthy();
    });

    // Open Import Video -> Local Folder -> enter path manually on Web and click Scan Folder
    fireEvent.click(screen.getAllByRole("button", { name: /Import Video/i })[0]);
    fireEvent.click(screen.getByRole("button", { name: /Local Folder/i }));

    const pathInput = screen.getByLabelText("Local video folder path");
    fireEvent.change(pathInput, {
      target: { value: "/Users/demo/Videos/Library" },
    });
    fireEvent.click(screen.getByRole("button", { name: /Scan Folder/i }));

    await waitFor(() => {
      expect(screen.getByText(/^2 shows$/i)).toBeTruthy();
    });

    // Unselect second show and link first show to "My Existing Anime"
    fireEvent.click(screen.getByLabelText("Select show ぼっち・ざ・ろっく！"));
    const linkSelect = screen.getByLabelText("Link 葬送のフリーレン to show");
    fireEvent.change(linkSelect, { target: { value: existing.workUid } });

    expect(screen.getByText(/Linked to existing Watch show/i)).toBeTruthy();

    fireEvent.click(
      screen.getByRole("button", { name: /Import 1 Show \(3 Episodes\)/i }),
    );

    // Existing show now has 1 original + 3 newly linked episodes = 4 eps (3 subtitled)
    await waitFor(() => {
      expect(screen.getByText(/3\/4 subtitles paired/i)).toBeTruthy();
    });
  });

  it("relinks a show folder via native pickLocalFolder without calling window.prompt and handles cancel cleanly", async () => {
    const services = createMockServices();
    await services.importLocalVideo({
      videoPath: "/Users/demo/Videos/RelinkShow/ep01.mkv",
      workTitle: "Relinkable Show",
      numberLabel: "Ep. 1",
      unitTitle: "Episode 1",
      subcategory: "Anime",
    });

    const promptSpy = vi.spyOn(window, "prompt").mockImplementation(() => {
      throw new Error("window.prompt must never be called");
    });
    const pickSpy = vi
      .spyOn(services, "pickLocalFolder")
      .mockResolvedValueOnce(null)
      .mockResolvedValueOnce("/mnt/media/RelinkShow");
    const relinkSpy = vi
      .spyOn(services, "relinkWorkMediaFolder")
      .mockResolvedValue({
        workUid: "work-relink",
        folderPath: "/mnt/media/RelinkShow",
        matchedCount: 1,
        skippedCount: 0,
        unmatchedUnitUids: [],
        matches: [],
      });

    try {
      render(<WatchView services={services} onOpenPlayer={vi.fn()} />);

      fireEvent.click(await screen.findByText("Relinkable Show"));
      const relinkBtn = await screen.findByRole("button", {
        name: /Relink Folder/i,
      });

      // Canceled picker returns cleanly without error or backend call
      fireEvent.click(relinkBtn);
      await waitFor(() => {
        expect(pickSpy).toHaveBeenCalledWith("Select Video Folder to Relink");
      });
      expect(relinkSpy).not.toHaveBeenCalled();
      expect(promptSpy).not.toHaveBeenCalled();

      // Selected folder calls relinkWorkMediaFolder and displays toast
      fireEvent.click(relinkBtn);
      await waitFor(() => {
        expect(relinkSpy).toHaveBeenCalledWith(
          expect.any(String),
          "/mnt/media/RelinkShow",
        );
        expect(screen.getByText(/Relinked 1 episode \(0 skipped\)\./i)).toBeTruthy();
      });
      expect(promptSpy).not.toHaveBeenCalled();
    } finally {
      promptSpy.mockRestore();
    }
  });

  it("filters Host-streamed episodes via All / On Device chip, renders Host · Name label, and downloads episode to device", async () => {
    const services = createMockServices();
    vi.spyOn(services, "listWatchShelf").mockResolvedValue([
      {
        uid: "work-local",
        title: "Local Anime",
        variant: "",
        subcategory: "Anime",
        description: "",
        coverBlobSha256: null,
        updatedAt: Date.now(),
        episodeCount: 1,
        subtitledCount: 1,
        resumeUnitUid: "unit-local-1",
        units: [
          {
            uid: "unit-local-1",
            workUid: "work-local",
            numberLabel: "Ep. 1",
            title: "Local Episode 1",
            sortIndex: 1,
            durationSeconds: 1440,
            positionSeconds: 0,
            percentComplete: 0,
            lastOpenedAt: null,
            hasSubtitles: true,
            subtitleFileName: "ep1.srt",
            mediaAssetUri: "managed://local1.mkv",
            sourceKind: "managed",
            isYoutubeStream: false,
            isConnectHostStream: false,
          },
        ],
      },
      {
        uid: "work-host",
        title: "Host Streamed Show",
        variant: "",
        subcategory: "Anime",
        description: "",
        coverBlobSha256: null,
        updatedAt: Date.now(),
        episodeCount: 1,
        subtitledCount: 1,
        resumeUnitUid: "unit-host-1",
        connectHostId: "host-pc-1",
        connectHostName: "Meiya PC",
        units: [
          {
            uid: "unit-host-1",
            workUid: "work-host",
            numberLabel: "Ep. 1",
            title: "Remote Episode 1",
            sortIndex: 1,
            durationSeconds: 1440,
            positionSeconds: 0,
            percentComplete: 0,
            lastOpenedAt: null,
            hasSubtitles: true,
            subtitleFileName: "ep1.ja.ass",
            mediaAssetUri: "kyaru-connect://host-pc-1/unit-host-1",
            sourceKind: "remote_stream",
            isYoutubeStream: false,
            isConnectHostStream: true,
            connectHostId: "host-pc-1",
            connectHostName: "Meiya PC",
            remoteFileSizeBytes: 512 * 1024 * 1024,
          },
        ],
      },
    ]);
    const downloadSpy = vi.spyOn(services, "downloadConnectVideo");

    render(<WatchView services={services} onOpenPlayer={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByText("Local Anime")).toBeTruthy();
      expect(screen.getByText("Host Streamed Show")).toBeTruthy();
      expect(screen.getByText(/Host · Meiya PC/i)).toBeTruthy();
    });

    // All | On Device chip filters out remote-only shows
    fireEvent.click(screen.getByRole("button", { name: "On Device" }));
    await waitFor(() => {
      expect(screen.getByText("Local Anime")).toBeTruthy();
      expect(screen.queryByText("Host Streamed Show")).toBeNull();
    });

    // Switch back to All, open Host show, and trigger one-tap Download to Device
    fireEvent.click(screen.getByRole("button", { name: "All" }));
    await waitFor(() => {
      expect(screen.getByText("Host Streamed Show")).toBeTruthy();
    });
    fireEvent.click(screen.getByText("Host Streamed Show"));

    await waitFor(() => {
      expect(screen.getByText(/Host · Meiya PC · 512\.0 MB/i)).toBeTruthy();
      expect(
        screen.getByRole("button", { name: /Download to Device/i }),
      ).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: /Download to Device/i }));
    await waitFor(() => {
      expect(downloadSpy).toHaveBeenCalledWith("unit-host-1");
      expect(
        screen.getByText(/Downloaded "Remote Episode 1" to device/i),
      ).toBeTruthy();
    });
  });

  it("renders all shows from a large folder scan, shows a calm truncation notice, and filters without losing selection", async () => {
    const services = createMockServices();
    const shows = Array.from({ length: 25 }, (_, i) => {
      const idx = String(i + 1).padStart(2, "0");
      const title = i === 18 ? "Sousou no Frieren" : `Anime Series ${idx}`;
      const folderPath =
        i === 18
          ? `/mnt/Anime/2024/${title}`
          : `/mnt/Anime/Archive/${title}`;
      return {
        key: `dir:${i === 18 ? "2024" : "Archive"}/${title}`,
        suggestedTitle: title,
        subcategory: "Anime",
        folderPath,
        matchedWorkUid: null,
        matchedWorkTitle: null,
        subtitledCount: 1,
        episodes: [
          {
            videoPath: `${folderPath}/01.mkv`,
            fileName: "01.mkv",
            relativePath: `${i === 18 ? "2024" : "Archive"}/${title}/01.mkv`,
            fileSizeBytes: 512_000_000,
            episodeNumber: 1,
            seasonNumber: null,
            numberLabel: "Ep. 1",
            title: "01",
            sortIndex: 0,
            subtitlePath: `${folderPath}/01.ja.ass`,
            subtitleFileName: "01.ja.ass",
            alreadyImportedUnitUid: null,
          },
        ],
      };
    });

    vi.spyOn(services, "pickLocalFolder").mockResolvedValue("/mnt/Anime");
    vi.spyOn(services, "scanLocalVideoFolder").mockResolvedValue({
      rootFolderPath: "/mnt/Anime",
      shows,
      totalVideoCount: 25,
      totalSubtitleCount: 25,
      matchedSubtitleCount: 25,
      unmatchedSubtitles: [],
      truncated: true,
      scannedEntries: 500_000,
    });

    render(<WatchView services={services} onOpenPlayer={vi.fn()} />);
    await waitFor(() => {
      expect(screen.getByRole("heading", { name: "Watch" })).toBeTruthy();
    });

    fireEvent.click(screen.getAllByRole("button", { name: /Import Video/i })[0]);
    fireEvent.click(screen.getByRole("button", { name: /Local Folder/i }));
    fireEvent.click(screen.getByRole("button", { name: /Choose Video Folder/i }));

    await waitFor(() => {
      expect(screen.getByText(/^25 shows$/i)).toBeTruthy();
      expect(screen.getByText(/Scan reached the safety entry limit/i)).toBeTruthy();
      expect(screen.getByText(/500,000 entries scanned/i)).toBeTruthy();
    });

    // All 25 shows rendered (first, middle, last) and all selected
    expect(screen.getByLabelText("Select show Anime Series 01")).toBeTruthy();
    expect(screen.getByLabelText("Select show Sousou no Frieren")).toBeTruthy();
    expect(screen.getByLabelText("Select show Anime Series 25")).toBeTruthy();
    expect(
      screen.getByRole("button", { name: /Import 25 Shows \(25 Episodes\)/i }),
    ).toBeTruthy();

    // Quick search filter appears when >10 shows and filters by title/folder without dropping selections
    const filterInput = screen.getByLabelText("Filter detected shows");
    fireEvent.change(filterInput, { target: { value: "2024" } });

    expect(screen.getByText("1/25")).toBeTruthy();
    expect(screen.getByLabelText("Select show Sousou no Frieren")).toBeTruthy();
    expect(screen.queryByLabelText("Select show Anime Series 01")).toBeNull();
    // Total selected count still includes all 25 selected shows
    expect(
      screen.getByRole("button", { name: /Import 25 Shows \(25 Episodes\)/i }),
    ).toBeTruthy();

    // Clearing filter restores all 25 shows
    fireEvent.click(screen.getByLabelText("Clear show filter"));
    expect(screen.getByLabelText("Select show Anime Series 01")).toBeTruthy();
    expect(screen.getByLabelText("Select show Anime Series 25")).toBeTruthy();
  });
});
