import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { EpubImportModal } from "../reader/EpubImportModal";
import { createMockServices } from "../services/mock";
import type {
  BookshelfWork,
  DownloadSyncedMediaResult,
  EpubImportPreview,
  ImportedEpubResult,
  ImportEpubTargetInput,
  SyncTransferProgress,
} from "../services/types";
import { BookshelfView } from "./BookshelfView";

afterEach(() => {
  cleanup();
  try {
    localStorage.clear();
  } catch {
    // ignore
  }
});

function makePreview(overrides: Partial<EpubImportPreview>): EpubImportPreview {
  return {
    fileName: "book.epub",
    sizeBytes: 120_000,
    sha256: "sha-default",
    rawTitle: "Book 1",
    cleanedTitle: "Book 1",
    strippedTags: [],
    author: "Author",
    publisher: null,
    language: "ja",
    bookId: "book-id",
    totalChars: 80_000,
    chapterCount: 10,
    direction: "rtl",
    suggestedWorkTitle: "Book",
    suggestedUnitTitle: "Book 1",
    suggestedNumberLabel: "1",
    suggestedUnitKind: "volume",
    matchedWorkUid: null,
    matchedWorkTitle: null,
    coverPreviewDataUrl: null,
    ...overrides,
  };
}

function makeImportedResult(
  workUid: string,
  workTitle: string,
  unitUid: string,
  numberLabel: string,
  unitTitle: string,
): ImportedEpubResult {
  const now = Date.now();
  return {
    work: {
      work: {
        uid: workUid,
        title: workTitle,
        variant: "",
        category: "Reading",
        subcategory: "Light Novel",
        status: "Active",
        trackingStatus: "Ongoing",
        language: "Japanese",
        description: "",
        coverBlobSha256: null,
        characterCountTarget: 0,
        unitCountTarget: 0,
        extraData: {},
        createdAt: now,
        updatedAt: now,
        updatedByDeviceId: "test-device",
      },
      tags: [],
      units: [],
    },
    unit: {
      uid: unitUid,
      workUid,
      unitKind: "volume",
      sortIndex: 1,
      numberLabel,
      title: unitTitle,
      characterCount: 80_000,
      pageCount: 0,
      durationSeconds: 0,
      coverBlobSha256: null,
      trackingStatus: "Ongoing",
      mediaAssetUri: `managed://${unitUid}.epub`,
      mediaAssetSha256: unitUid,
      readerProgressJson: "{}",
      createdAt: now,
      updatedAt: now,
      updatedByDeviceId: "test-device",
    },
    mediaAsset: {
      unitUid,
      workUid,
      sourceKind: "managed",
      mediaAssetUri: `managed://${unitUid}.epub`,
      mediaAssetSha256: unitUid,
      assetKind: "epub",
      mimeType: "application/epub+zip",
      fileName: `${unitUid}.epub`,
      sizeBytes: 120_000,
      exists: true,
    },
    manifest: {
      unitUid,
      bookId: unitUid,
      title: unitTitle,
      rawTitle: unitTitle,
      strippedTags: [],
      direction: "rtl",
      totalChars: 80_000,
      spine: [],
      toc: [],
      stylesheetHrefs: [],
    },
    createdWork: false,
    createdUnit: true,
  };
}

describe("BookshelfView", () => {
  it("lists only bound active Reading works without telemetry stats, drills into Volumes, opens Reader, and launches EPUB import", async () => {
    const services = createMockServices();
    const onTitleChange = vi.fn();
    const onOpenReader = vi.fn();

    render(
      <BookshelfView
        services={services}
        onTitleChange={onTitleChange}
        onOpenReader={onOpenReader}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText("本好きの下剋上")).toBeTruthy();
      expect(screen.getByText("よつばと!")).toBeTruthy();
    });

    // Non-Reading works never appear on the Reading bookshelf
    expect(screen.queryByText("葬送のフリーレン")).toBeNull();
    expect(screen.queryByText("ゆる言語学ラジオ")).toBeNull();
    expect(screen.queryByText("STEINS;GATE")).toBeNull();
    expect(screen.queryByText("ペルソナ5 ザ・ロイヤル")).toBeNull();

    // Shelf root stays 100% stat-free and sets Hyprland-safe title
    expect(onTitleChange).toHaveBeenCalledWith("Bookshelf");
    expect(document.body.textContent).not.toMatch(/\b(chars|cph|pph|lookup)\b/i);
    expect(screen.queryByRole("button", { name: /Log Session/i })).toBeNull();

    // Percentage-only progress on grid cards (never Ch. X or p. X / Y)
    expect(document.body.textContent).not.toMatch(/\bCh\.\s*\d+/i);
    expect(document.body.textContent).not.toMatch(/\bp\.\s*\d+\s*\/\s*\d+/i);

    // Format filter isolates Manga vs Novels
    fireEvent.click(screen.getByRole("button", { name: "Manga" }));
    await waitFor(() => {
      expect(screen.queryByText("本好きの下剋上")).toBeNull();
      expect(screen.getByText("よつばと!")).toBeTruthy();
    });
    // Two "All" buttons exist (format + bookmark filters); click format group's "All"
    const formatAll = screen
      .getByRole("group", { name: "Format filter" })
      .querySelector("button")!;
    fireEvent.click(formatAll);
    await waitFor(() => {
      expect(screen.getByText("本好きの下剋上")).toBeTruthy();
    });

    // Open multi-volume series view
    fireEvent.click(screen.getByText("本好きの下剋上"));
    await waitFor(() => {
      expect(screen.getByRole("heading", { name: "Volumes" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "Relink Folder" })).toBeTruthy();
      expect(screen.getAllByRole("button", { name: "Bind File" }).length).toBeGreaterThan(0);
    });
    expect(onTitleChange).toHaveBeenCalledWith("本好きの下剋上");
    expect(document.body.textContent).not.toMatch(/\b(chars|cph|pph|lookup)\b/i);
    expect(screen.queryByRole("button", { name: /Log Session/i })).toBeNull();

    // Volume rows display percentage-only progress (42%, never Ch. 5 · 42%)
    expect(screen.getByText("42%")).toBeTruthy();
    expect(document.body.textContent).not.toMatch(/\bCh\.\s*\d+/i);
    expect(document.body.textContent).not.toMatch(/\bp\.\s*\d+\s*\/\s*\d+/i);

    // Launching Read calls onOpenReader with bound unit
    const readBtns = screen
      .getAllByRole("button", { name: /^Read/i })
      .filter((btn) => !(btn as HTMLButtonElement).disabled);
    fireEvent.click(readBtns[0]);
    expect(onOpenReader).toHaveBeenCalledTimes(1);
    expect(onOpenReader).toHaveBeenCalledWith("work-bookworm", expect.any(String));

    // Import Novel modal opens from the Bookworm series header
    fireEvent.click(screen.getByRole("button", { name: "Import Novel" }));
    await waitFor(() => {
      expect(screen.getByRole("heading", { name: /Import Novel/i })).toBeTruthy();
    });
    expect(document.body.textContent).not.toMatch(/\b(chars|cph|pph|lookup)\b/i);
  });

  it("displays percentage-only progress for novels and manga even if legacy Ch. X or p. X / Y labels arrive from storage", async () => {
    const services = createMockServices();
    const legacyBookshelf: BookshelfWork[] = [
      {
        uid: "work-single-novel",
        title: "無職転生 1",
        variant: "",
        subcategory: "Light Novel",
        description: "",
        coverBlobSha256: null,
        updatedAt: 2000,
        lastReadAt: 2000,
        resumeUnitUid: "u-novel-1",
        resumeUnitLabel: "Vol. 1",
        overallPercentComplete: 42,
        bookmarkSummary: "Ch. 4 · 42%",
        isFinished: false,
        boundUnitCount: 1,
        units: [
          {
            uid: "u-novel-1",
            workUid: "work-single-novel",
            unitKind: "volume",
            sortIndex: 1,
            numberLabel: "1",
            title: "無職転生 1",
            coverBlobSha256: null,
            mediaAssetUri: "managed://novel1.epub",
            mediaAssetSha256: "sha-n1",
            surface: "epub",
            assetBadge: "EPUB",
            percentComplete: 42,
            progressLabel: "Ch. 4 · 42%",
            lastOpenedAt: 2000,
            isBound: true,
            isFinished: false,
          },
        ],
      },
      {
        uid: "work-single-manga",
        title: "よつばと! 1",
        variant: "",
        subcategory: "Manga",
        description: "",
        coverBlobSha256: null,
        updatedAt: 1000,
        lastReadAt: 1000,
        resumeUnitUid: "u-manga-1",
        resumeUnitLabel: "Vol. 1",
        overallPercentComplete: 0,
        bookmarkSummary: "p. 45 / 180",
        isFinished: false,
        boundUnitCount: 1,
        units: [
          {
            uid: "u-manga-1",
            workUid: "work-single-manga",
            unitKind: "volume",
            sortIndex: 1,
            numberLabel: "1",
            title: "よつばと! 1",
            coverBlobSha256: null,
            mediaAssetUri: "managed://yotsuba1.cbz",
            mediaAssetSha256: "sha-m1",
            surface: "manga",
            assetBadge: "CBZ",
            percentComplete: 0,
            progressLabel: "p. 45 / 180",
            lastOpenedAt: 1000,
            isBound: true,
            isFinished: false,
          },
        ],
      },
    ];

    vi.spyOn(services, "getReadingBookshelf").mockResolvedValue(legacyBookshelf);

    render(
      <BookshelfView
        services={services}
        onTitleChange={vi.fn()}
        onOpenReader={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText("無職転生 1")).toBeTruthy();
      expect(screen.getByText("よつばと! 1")).toBeTruthy();
    });

    expect(screen.getByText("42%")).toBeTruthy();
    expect(screen.getByText("25%")).toBeTruthy();
    expect(document.body.textContent).not.toMatch(/\bCh\.\s*\d+/i);
    expect(document.body.textContent).not.toMatch(/\bp\.\s*\d+\s*\/\s*\d+/i);
  });

  it("exposes separate Import Novel and Import Manga buttons in the bookshelf toolbar", async () => {
    const services = createMockServices();
    render(
      <BookshelfView
        services={services}
        onTitleChange={vi.fn()}
        onOpenReader={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText("本好きの下剋上")).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: "Import Novel" }));
    await waitFor(() => {
      expect(screen.getByRole("heading", { name: /Import Novel/i })).toBeTruthy();
    });
    expect(document.body.textContent).not.toMatch(/\b(chars|cph|pph|lookup)\b/i);
    fireEvent.click(screen.getByRole("button", { name: "Close import modal" }));

    fireEvent.click(screen.getByRole("button", { name: "Import Manga" }));
    await waitFor(() => {
      expect(screen.getByRole("heading", { name: /Import Manga/i })).toBeTruthy();
      expect(screen.getByText(/popup dictionary/i)).toBeTruthy();
    });
    expect(document.body.textContent).not.toMatch(/\b(chars|cph|pph|lookup)\b/i);
  });

  it("shows synced digital books without local URI with a 'Bind file' badge and opens bind modal, while excluding manually tracked physical books", async () => {
    const services = createMockServices();
    const onOpenReader = vi.fn();

    // Create a manually tracked physical book (no URI, no SHA-256, no reader progress)
    const physical = await services.createWork({
      title: "紙の文庫本",
      variant: "",
      category: "Reading",
      subcategory: "Light Novel",
      status: "Active",
      trackingStatus: "Ongoing",
      language: "Japanese",
      description: "",
      characterCountTarget: 100_000,
      unitCountTarget: 1,
      extraData: {},
      tagUids: [],
    });
    await services.upsertUnit({
      workUid: physical.work.uid,
      unitKind: "volume",
      sortIndex: 1,
      numberLabel: "1",
      title: "紙の文庫本 1",
      characterCount: 100_000,
      pageCount: 250,
      durationSeconds: 0,
      trackingStatus: "Ongoing",
    });

    // Create a synced digital book (has reader progress from another device, but no local mediaAssetUri)
    const syncedDigital = await services.createWork({
      title: "同期された電子書籍",
      variant: "",
      category: "Reading",
      subcategory: "Light Novel",
      status: "Active",
      trackingStatus: "Ongoing",
      language: "Japanese",
      description: "",
      characterCountTarget: 90_000,
      unitCountTarget: 1,
      extraData: {},
      tagUids: [],
    });
    const syncedUnit = await services.upsertUnit({
      workUid: syncedDigital.work.uid,
      unitKind: "volume",
      sortIndex: 1,
      numberLabel: "1",
      title: "同期された電子書籍 1",
      characterCount: 90_000,
      pageCount: 0,
      durationSeconds: 0,
      trackingStatus: "Ongoing",
    });
    await services.saveUnitReaderProgress({
      unitUid: syncedUnit.uid,
      progress: {
        schemaVersion: 1,
        activeSurface: "epub",
        percentComplete: 35,
        epub: {
          bookmark: { chapterIndex: 2, progress: 0.35, characterCount: 31_500 },
          highlights: [],
        },
        updatedAt: Date.now(),
        lastOpenedAt: Date.now(),
      },
    });

    render(
      <BookshelfView
        services={services}
        onTitleChange={vi.fn()}
        onOpenReader={onOpenReader}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText("同期された電子書籍")).toBeTruthy();
    });

    // Manually tracked physical book stays excluded from Bookshelf
    expect(screen.queryByText("紙の文庫本")).toBeNull();

    // Synced-but-unbound digital book displays 'Bind file' cover badge and hover CTA
    const bindBadges = screen.getAllByText("Bind file");
    expect(bindBadges.length).toBeGreaterThanOrEqual(2);
    expect(document.body.textContent).not.toMatch(/\b(chars|cph|pph|lookup)\b/i);

    // Clicking the card opens MediaAssetBindModal instead of launching the reader
    fireEvent.click(screen.getByText("同期された電子書籍"));
    await waitFor(() => {
      expect(
        screen.getByRole("region", { name: /Bind unit media asset/i }),
      ).toBeTruthy();
    });
    expect(onOpenReader).not.toHaveBeenCalled();
  });

  it("hydrates and persists bookshelf preferences via portable UI prefs without clobbering sibling keys", async () => {
    const services = createMockServices();
    await services.savePortableUiPrefs({
      themeMode: "kyaru-light",
      bookshelfPrefs: {
        formatFilter: "manga",
        progressFilter: "all",
        sortBy: "title",
        gridZoom: 115,
      },
    });

    render(
      <BookshelfView
        services={services}
        onTitleChange={vi.fn()}
        onOpenReader={vi.fn()}
      />,
    );

    // Hydrates manga filter & 115% zoom from portable UI prefs
    await waitFor(() => {
      expect(screen.getByText("115%")).toBeTruthy();
      expect(screen.getByText("よつばと!")).toBeTruthy();
      expect(screen.queryByText("本好きの下剋上")).toBeNull();
    });

    // Changing zoom saves merged bookshelfPrefs while preserving themeMode
    fireEvent.click(screen.getByRole("button", { name: "Zoom in covers" }));
    await waitFor(async () => {
      const saved = await services.getPortableUiPrefs();
      expect(saved.themeMode).toBe("kyaru-light");
      expect(saved.bookshelfPrefs).toEqual(
        expect.objectContaining({
          formatFilter: "manga",
          sortBy: "title",
          gridZoom: 130,
        }),
      );
    });
  });

  it("displays unboxed Cloud size with tabular-nums on cloud-available single-book cards, shows live download progress, and opens the reader on completion", async () => {
    const services = createMockServices();
    const onOpenReader = vi.fn();
    const onShelfMutated = vi.fn();

    const cloudSize = Math.round(4.2 * 1024 * 1024);
    let isDownloaded = false;

    vi.spyOn(services, "getReadingBookshelf").mockImplementation(async () => [
      {
        uid: "work-cloud-manga",
        title: "クラウド漫画 1",
        variant: "",
        subcategory: "Manga",
        description: "",
        coverBlobSha256: null,
        updatedAt: 3000,
        lastReadAt: 3000,
        resumeUnitUid: "unit-cloud-1",
        resumeUnitLabel: "Vol. 1",
        overallPercentComplete: 0,
        bookmarkSummary: "Unread",
        isFinished: false,
        boundUnitCount: isDownloaded ? 1 : 0,
        units: [
          {
            uid: "unit-cloud-1",
            workUid: "work-cloud-manga",
            unitKind: "volume",
            sortIndex: 1,
            numberLabel: "1",
            title: "クラウド漫画 1",
            coverBlobSha256: null,
            mediaAssetUri: isDownloaded ? "managed://abc123.cbz" : null,
            mediaAssetSha256: "abc123",
            surface: "manga",
            assetBadge: isDownloaded ? "CBZ · Managed" : null,
            percentComplete: 0,
            progressLabel: "Unread",
            lastOpenedAt: null,
            isBound: isDownloaded,
            isFinished: false,
            cloudAvailable: !isDownloaded,
            cloudSizeBytes: isDownloaded ? null : cloudSize,
            cloudMokuroSha256: isDownloaded ? null : "mokuro-abc123",
          },
        ],
      },
    ]);

    let progressCb: ((p: SyncTransferProgress) => void) | null = null;
    vi.spyOn(services, "subscribeMediaDownloadProgress").mockImplementation(
      async (cb) => {
        progressCb = cb;
        return () => {
          progressCb = null;
        };
      },
    );

    let resolveDownload!: (res: DownloadSyncedMediaResult) => void;
    const downloadSpy = vi
      .spyOn(services, "downloadSyncedUnitMedia")
      .mockImplementation(
        () =>
          new Promise<DownloadSyncedMediaResult>((resolve) => {
            resolveDownload = resolve;
          }),
      );

    render(
      <BookshelfView
        services={services}
        onTitleChange={vi.fn()}
        onOpenReader={onOpenReader}
        onShelfMutated={onShelfMutated}
      />,
    );

    const cloudIndicator = await screen.findByText("Cloud · 4.2 MB");
    expect(cloudIndicator.closest("span")?.parentElement?.className).toContain(
      "tabular-nums",
    );
    expect(screen.queryByText("Bind file")).toBeNull();
    expect(document.body.textContent).not.toMatch(/\b(chars|cph|pph|lookup)\b/i);

    // Clicking the card starts on-demand download
    fireEvent.click(screen.getByText("クラウド漫画 1"));

    await waitFor(() => {
      expect(downloadSpy).toHaveBeenCalledWith("unit-cloud-1");
      expect(progressCb).not.toBeNull();
    });

    // Emit live progress tick and verify tabular-nums progress display
    await act(async () => {
      progressCb?.({
        unitUid: "unit-cloud-1",
        sha256: "abc123",
        bytesTransferred: Math.round(2.1 * 1024 * 1024),
        totalBytes: cloudSize,
      });
    });

    const progressMatches = await screen.findAllByText("Downloading · 2.1 / 4.2 MB");
    expect(progressMatches.length).toBeGreaterThanOrEqual(1);
    expect(
      progressMatches.some(
        (el) => el.closest("span")?.parentElement?.className.includes("tabular-nums"),
      ),
    ).toBe(true);

    // Complete download -> refreshes bookshelf and opens reader
    isDownloaded = true;
    await act(async () => {
      resolveDownload({
        unitUid: "unit-cloud-1",
        mediaAssetUri: "managed://abc123.cbz",
        mediaAssetSha256: "abc123",
        mokuroAssetUri: "managed://mokuro-abc123.mokuro",
        bytesDownloaded: cloudSize,
      });
    });

    await waitFor(() => {
      expect(onShelfMutated).toHaveBeenCalledTimes(1);
      expect(onOpenReader).toHaveBeenCalledWith("work-cloud-manga", "unit-cloud-1");
    });
  });

  it("shows unboxed Cloud indicator and Download & Read button on series drill-down volume rows while keeping Bind File available", async () => {
    const services = createMockServices();
    const onOpenReader = vi.fn();

    const cloudSize = Math.round(6.5 * 1024 * 1024);
    let vol2Downloaded = false;

    vi.spyOn(services, "getReadingBookshelf").mockImplementation(async () => [
      {
        uid: "work-series-cloud",
        title: "クラウド連載",
        variant: "",
        subcategory: "Manga",
        description: "",
        coverBlobSha256: null,
        updatedAt: 3000,
        lastReadAt: 3000,
        resumeUnitUid: "u-series-1",
        resumeUnitLabel: "Vol. 1",
        overallPercentComplete: 50,
        bookmarkSummary: "Vol. 1 · 100%",
        isFinished: false,
        boundUnitCount: vol2Downloaded ? 2 : 1,
        units: [
          {
            uid: "u-series-1",
            workUid: "work-series-cloud",
            unitKind: "volume",
            sortIndex: 1,
            numberLabel: "1",
            title: "クラウド連載 1",
            coverBlobSha256: null,
            mediaAssetUri: "managed://v1.cbz",
            mediaAssetSha256: "sha-v1",
            surface: "manga",
            assetBadge: "CBZ · Managed",
            percentComplete: 100,
            progressLabel: "Finished",
            lastOpenedAt: 3000,
            isBound: true,
            isFinished: true,
            cloudAvailable: false,
            cloudSizeBytes: null,
            cloudMokuroSha256: null,
          },
          {
            uid: "u-series-2",
            workUid: "work-series-cloud",
            unitKind: "volume",
            sortIndex: 2,
            numberLabel: "2",
            title: "クラウド連載 2",
            coverBlobSha256: null,
            mediaAssetUri: vol2Downloaded ? "managed://v2.cbz" : null,
            mediaAssetSha256: "sha-v2",
            surface: "manga",
            assetBadge: vol2Downloaded ? "CBZ · Managed" : null,
            percentComplete: 0,
            progressLabel: "Unread",
            lastOpenedAt: null,
            isBound: vol2Downloaded,
            isFinished: false,
            cloudAvailable: !vol2Downloaded,
            cloudSizeBytes: vol2Downloaded ? null : cloudSize,
            cloudMokuroSha256: vol2Downloaded ? null : "mokuro-v2",
          },
        ],
      },
    ]);

    const downloadSpy = vi
      .spyOn(services, "downloadSyncedUnitMedia")
      .mockImplementation(async (unitUid) => {
        vol2Downloaded = true;
        return {
          unitUid,
          mediaAssetUri: "managed://v2.cbz",
          mediaAssetSha256: "sha-v2",
          mokuroAssetUri: "managed://mokuro-v2.mokuro",
          bytesDownloaded: cloudSize,
        };
      });

    render(
      <BookshelfView
        services={services}
        onTitleChange={vi.fn()}
        onOpenReader={onOpenReader}
      />,
    );

    fireEvent.click(await screen.findByText("クラウド連載"));

    expect(await screen.findByText("Cloud · 6.5 MB")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Bind File" })).toHaveLength(2);

    fireEvent.click(screen.getByRole("button", { name: "Download & Read" }));
    await waitFor(() => {
      expect(downloadSpy).toHaveBeenCalledWith("u-series-2");
      expect(onOpenReader).toHaveBeenCalledWith("work-series-cloud", "u-series-2");
    });
  });

  it("relinks a series folder directly via native pickLocalFolder on desktop and links local files in-place via pickLocalFile in MediaAssetBindModal", async () => {
    const services = createMockServices();
    const pickFolderSpy = vi
      .spyOn(services, "pickLocalFolder")
      .mockResolvedValueOnce(null)
      .mockResolvedValueOnce("/mnt/books/bookworm");
    const relinkSpy = vi
      .spyOn(services, "relinkWorkMediaFolder")
      .mockResolvedValue({
        workUid: "work-bookworm",
        folderPath: "/mnt/books/bookworm",
        matchedCount: 2,
        skippedCount: 0,
        unmatchedUnitUids: [],
        matches: [],
      });
    const pickFileSpy = vi
      .spyOn(services, "pickLocalFile")
      .mockResolvedValue("/mnt/books/bookworm/vol2.epub");
    const bindLocalSpy = vi.spyOn(services, "bindUnitLocalMedia");

    render(
      <BookshelfView
        services={services}
        onTitleChange={vi.fn()}
        onOpenReader={vi.fn()}
      />,
    );

    fireEvent.click(await screen.findByText("本好きの下剋上"));
    const relinkBtn = await screen.findByRole("button", {
      name: "Relink Folder",
    });

    // Cancel picker -> no manual input shown and no relink invoked
    fireEvent.click(relinkBtn);
    await waitFor(() => {
      expect(pickFolderSpy).toHaveBeenCalledWith(
        "Select Bookshelf Folder to Relink",
      );
    });
    expect(
      screen.queryByPlaceholderText(/\/path\/to\/bookshelf\/folder/i),
    ).toBeNull();
    expect(relinkSpy).not.toHaveBeenCalled();

    // Pick folder -> relinks immediately and shows status banner
    fireEvent.click(relinkBtn);
    await waitFor(() => {
      expect(relinkSpy).toHaveBeenCalledWith(
        "work-bookworm",
        "/mnt/books/bookworm",
      );
      expect(
        screen.getByText(/Matched 2 unit\(s\), skipped 0, unmatched 0\./i),
      ).toBeTruthy();
    });

    // Open Bind File modal -> Link Local File In-Place uses pickLocalFile with Reading filters
    fireEvent.click(screen.getAllByRole("button", { name: "Bind File" })[0]);
    const linkLocalBtn = await screen.findByRole("button", {
      name: /Link Local File In-Place/i,
    });
    fireEvent.click(linkLocalBtn);

    await waitFor(() => {
      expect(pickFileSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          filters: expect.arrayContaining([
            expect.objectContaining({
              extensions: expect.arrayContaining(["epub", "cbz", "zip"]),
            }),
          ]),
        }),
      );
      expect(bindLocalSpy).toHaveBeenCalledWith(
        expect.any(String),
        "/mnt/books/bookworm/vol2.epub",
      );
    });
  });
});

describe("EpubImportModal Bookshelf grouping", () => {
  it("prompts to group similarly-named EPUBs into one named Bookshelf and chains workUid across sequential imports", async () => {
    const services = createMockServices();
    const onImported = vi.fn();

    const previewByFile: Record<string, EpubImportPreview> = {
      "mushoku_1.epub": makePreview({
        fileName: "mushoku_1.epub",
        sha256: "sha-mushoku-1",
        rawTitle: "無職転生 第一巻",
        cleanedTitle: "無職転生 第一巻",
        suggestedWorkTitle: "無職転生 第一巻",
        suggestedUnitTitle: "無職転生 第一巻",
        suggestedNumberLabel: "1",
      }),
      "mushoku_2.epub": makePreview({
        fileName: "mushoku_2.epub",
        sha256: "sha-mushoku-2",
        rawTitle: "無職転生 第二巻",
        cleanedTitle: "無職転生 第二巻",
        suggestedWorkTitle: "無職転生 第二巻",
        suggestedUnitTitle: "無職転生 第二巻",
        suggestedNumberLabel: "1",
      }),
    };

    vi.spyOn(services, "inspectUploadedEpubFile").mockImplementation(
      async (file: File) => {
        const preview = previewByFile[file.name];
        if (!preview) throw new Error(`Unexpected file: ${file.name}`);
        return preview;
      },
    );

    const capturedTargets: Array<{ fileName: string; target: ImportEpubTargetInput }> = [];
    vi.spyOn(services, "importUploadedEpubFile").mockImplementation(
      async (file: File, target?: ImportEpubTargetInput) => {
        capturedTargets.push({ fileName: file.name, target: target ?? {} });
        const resolvedWorkUid = target?.workUid ?? "work-mushoku-created";
        const resolvedWorkTitle = target?.workTitle ?? "無職転生";
        return makeImportedResult(
          resolvedWorkUid,
          resolvedWorkTitle,
          `unit-${capturedTargets.length}`,
          target?.numberLabel ?? String(capturedTargets.length),
          target?.unitTitle ?? file.name,
        );
      },
    );

    const { container } = render(
      <EpubImportModal
        services={services}
        existingWorks={[]}
        mode="novel"
        onImported={onImported}
        onClose={vi.fn()}
      />,
    );

    const fileInput = container.querySelector('input[type="file"]') as HTMLInputElement;
    const f1 = new File(["epub-1"], "mushoku_1.epub", { type: "application/epub+zip" });
    const f2 = new File(["epub-2"], "mushoku_2.epub", { type: "application/epub+zip" });
    fireEvent.change(fileInput, { target: { files: [f1, f2] } });

    // Grouping card auto-detects similar series and pre-checks grouping
    expect(
      await screen.findByText(
        /These 2 books look like part of the same series — Group them into one Bookshelf\?/i,
      ),
    ).toBeTruthy();

    const groupToggle = screen.getByLabelText(
      /Group into one Bookshelf/i,
    ) as HTMLInputElement;
    expect(groupToggle.checked).toBe(true);

    // Bookshelf Name is pre-filled with the derived series stem and editable
    const nameInput = screen.getByLabelText(/Bookshelf Name/i) as HTMLInputElement;
    expect(nameInput.value).toBe("無職転生");
    fireEvent.change(nameInput, {
      target: { value: "無職転生 異世界行ったら本気だす" },
    });

    // Per-item cards show the unified Bookshelf badge and hide redundant Target Bookshelf selects
    expect(
      screen.getAllByText(/→ Bookshelf: 無職転生 異世界行ったら本気だす/).length,
    ).toBe(2);
    expect(screen.queryByLabelText(/Target Bookshelf/i)).toBeNull();

    // Run grouped import
    fireEvent.click(
      screen.getByRole("button", { name: /Import 2 Books to Bookshelf/i }),
    );

    await waitFor(() => {
      expect(capturedTargets).toHaveLength(2);
      expect(onImported).toHaveBeenCalledTimes(1);
    });

    // Item 1 creates the new Bookshelf with workTitle; Item 2 reuses item 1's created work.uid
    expect(capturedTargets[0]).toEqual({
      fileName: "mushoku_1.epub",
      target: expect.objectContaining({
        workUid: null,
        workTitle: "無職転生 異世界行ったら本気だす",
        subcategory: "Light Novel",
        numberLabel: "1",
      }),
    });
    expect(capturedTargets[1]).toEqual({
      fileName: "mushoku_2.epub",
      target: expect.objectContaining({
        workUid: "work-mushoku-created",
        workTitle: null,
        subcategory: "Light Novel",
        numberLabel: "2",
      }),
    });
  });

  it("leaves grouping unchecked by default for unrelated EPUBs while allowing manual opt-in", async () => {
    const services = createMockServices();
    const previewByFile: Record<string, EpubImportPreview> = {
      "ningen.epub": makePreview({
        fileName: "ningen.epub",
        sha256: "sha-ningen",
        rawTitle: "人間失格",
        cleanedTitle: "人間失格",
        suggestedWorkTitle: "人間失格",
        suggestedUnitTitle: "人間失格",
        suggestedNumberLabel: "1",
      }),
      "melos.epub": makePreview({
        fileName: "melos.epub",
        sha256: "sha-melos",
        rawTitle: "走れメロス",
        cleanedTitle: "走れメロス",
        suggestedWorkTitle: "走れメロス",
        suggestedUnitTitle: "走れメロス",
        suggestedNumberLabel: "1",
      }),
    };

    vi.spyOn(services, "inspectUploadedEpubFile").mockImplementation(
      async (file: File) => previewByFile[file.name],
    );

    const { container } = render(
      <EpubImportModal
        services={services}
        existingWorks={[]}
        mode="novel"
        onImported={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    const fileInput = container.querySelector('input[type="file"]') as HTMLInputElement;
    fireEvent.change(fileInput, {
      target: {
        files: [
          new File(["a"], "ningen.epub", { type: "application/epub+zip" }),
          new File(["b"], "melos.epub", { type: "application/epub+zip" }),
        ],
      },
    });

    const groupToggle = (await screen.findByLabelText(
      /Group into one Bookshelf/i,
    )) as HTMLInputElement;
    expect(groupToggle.checked).toBe(false);

    // User can still manually opt in to group unrelated books
    fireEvent.click(groupToggle);
    expect(groupToggle.checked).toBe(true);
    const nameInput = screen.getByLabelText(/Bookshelf Name/i) as HTMLInputElement;
    expect(nameInput.value).toBe("人間失格");
  });

  it("shows All / On Device chip and unboxed Host · Name label for Host-available books, downloading and opening ReaderShell on tap while staying stat-free", async () => {
    const services = createMockServices();
    const onOpenReader = vi.fn();
    const shelfWorks: BookshelfWork[] = [
      {
        uid: "work-local-book",
        title: "ローカル小説",
        variant: "",
        subcategory: "Light Novel",
        description: "",
        coverBlobSha256: null,
        updatedAt: 2000,
        lastReadAt: 2000,
        resumeUnitUid: "u-local-1",
        resumeUnitLabel: "Vol. 1",
        overallPercentComplete: 25,
        bookmarkSummary: "25%",
        isFinished: false,
        boundUnitCount: 1,
        units: [
          {
            uid: "u-local-1",
            workUid: "work-local-book",
            unitKind: "volume",
            sortIndex: 1,
            numberLabel: "1",
            title: "ローカル小説 1",
            coverBlobSha256: null,
            mediaAssetUri: "managed://local.epub",
            mediaAssetSha256: "sha-local",
            surface: "epub",
            assetBadge: "EPUB",
            percentComplete: 25,
            progressLabel: "25%",
            lastOpenedAt: 2000,
            isBound: true,
            isFinished: false,
          },
        ],
      },
      {
        uid: "work-host-manga",
        title: "ホスト漫画",
        variant: "",
        subcategory: "Manga",
        description: "",
        coverBlobSha256: null,
        updatedAt: 1500,
        lastReadAt: 1500,
        resumeUnitUid: "u-host-m1",
        resumeUnitLabel: "Vol. 1",
        overallPercentComplete: 0,
        bookmarkSummary: "Unread",
        isFinished: false,
        boundUnitCount: 0,
        units: [
          {
            uid: "u-host-m1",
            workUid: "work-host-manga",
            unitKind: "volume",
            sortIndex: 1,
            numberLabel: "1",
            title: "ホスト漫画 1",
            coverBlobSha256: null,
            mediaAssetUri: null,
            mediaAssetSha256: "sha-host-m1",
            surface: "manga",
            assetBadge: "CBZ",
            percentComplete: 0,
            progressLabel: "Unread",
            lastOpenedAt: null,
            isBound: false,
            isFinished: false,
            connectHostAvailable: true,
            connectHostName: "Meiya PC",
            cloudSizeBytes: 42 * 1024 * 1024,
          },
        ],
      },
    ];
    vi.spyOn(services, "getReadingBookshelf").mockResolvedValue(shelfWorks);
    const dlSpy = vi
      .spyOn(services, "downloadSyncedUnitMedia")
      .mockResolvedValue({
        unitUid: "u-host-m1",
        mediaAssetUri: "managed://sha-host-m1.cbz",
        mediaAssetSha256: "sha-host-m1",
        mokuroAssetUri: null,
        bytesDownloaded: 42 * 1024 * 1024,
      });

    render(
      <BookshelfView
        services={services}
        onTitleChange={vi.fn()}
        onOpenReader={onOpenReader}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText("ローカル小説")).toBeTruthy();
      expect(screen.getByText("ホスト漫画")).toBeTruthy();
      expect(screen.getByText(/Host · Meiya PC · 42\.0 MB/i)).toBeTruthy();
    });

    // Shelf stays 100% stat-free
    expect(document.body.textContent).not.toMatch(/\b(chars|cph|pph|lookup)\b/i);

    // Filter to On Device hides remote-only Host book
    const storageGroup = screen.getByRole("group", {
      name: "Bookshelf storage filter",
    });
    const onDeviceBtn = storageGroup.querySelectorAll("button")[1];
    fireEvent.click(onDeviceBtn);
    await waitFor(() => {
      expect(screen.getByText("ローカル小説")).toBeTruthy();
      expect(screen.queryByText("ホスト漫画")).toBeNull();
    });

    // Back to All and tap the Host book -> downloads via downloadSyncedUnitMedia and opens ReaderShell
    fireEvent.click(storageGroup.querySelectorAll("button")[0]);
    await waitFor(() => {
      expect(screen.getByText("ホスト漫画")).toBeTruthy();
    });

    fireEvent.click(screen.getByText("ホスト漫画"));
    await waitFor(() => {
      expect(dlSpy).toHaveBeenCalledWith("u-host-m1");
      expect(onOpenReader).toHaveBeenCalledWith("work-host-manga", "u-host-m1");
    });
  });
});

describe("BookshelfView series linking", () => {
  it("enters selection mode, links 3 separately imported EPUB books into a new series with auto-suggested title, and preserves all 3 bound volumes", async () => {
    const services = createMockServices();
    const onOpenReader = vi.fn();
    const onShelfMutated = vi.fn();

    const seedImportedBook = async (
      title: string,
      fileName: string,
      coverSha: string,
    ) => {
      const created = await services.createWork({
        title,
        variant: "",
        category: "Reading",
        subcategory: "Light Novel",
        status: "Active",
        trackingStatus: "Ongoing",
        language: "Japanese",
        description: "",
        coverBlobSha256: coverSha,
        characterCountTarget: 90_000,
        unitCountTarget: 1,
        extraData: {},
        tagUids: [],
      });
      const unit = await services.upsertUnit({
        workUid: created.work.uid,
        unitKind: "volume",
        sortIndex: 1,
        numberLabel: "1",
        title: "",
        characterCount: 90_000,
        pageCount: 0,
        durationSeconds: 0,
        trackingStatus: "Ongoing",
      });
      await services.uploadUnitMediaFile(
        unit.uid,
        fileName,
        new TextEncoder().encode(`epub-bytes-${fileName}`),
      );
      return { workUid: created.work.uid, unitUid: unit.uid };
    };

    const b1 = await seedImportedBook("無職転生 1", "mushoku_1.epub", "c1".repeat(32));
    const b2 = await seedImportedBook("無職転生 2", "mushoku_2.epub", "c2".repeat(32));
    const b3 = await seedImportedBook("無職転生 3", "mushoku_3.epub", "c3".repeat(32));

    const upsertUnitSpy = vi.spyOn(services, "upsertUnit");
    const updateWorkSpy = vi.spyOn(services, "updateWork");
    const mergeWorksSpy = vi.spyOn(services, "mergeWorks");

    render(
      <BookshelfView
        services={services}
        onTitleChange={vi.fn()}
        onOpenReader={onOpenReader}
        onShelfMutated={onShelfMutated}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText("無職転生 1")).toBeTruthy();
      expect(screen.getByText("無職転生 2")).toBeTruthy();
      expect(screen.getByText("無職転生 3")).toBeTruthy();
    });

    // Enter selection mode
    fireEvent.click(screen.getByRole("button", { name: "Select" }));
    const selectionBar = await screen.findByRole("region", {
      name: "Selection actions",
    });
    expect(within(selectionBar).getByText("0 selected")).toBeTruthy();
    const linkBtn = within(selectionBar).getByRole("button", {
      name: "Link to Series",
    }) as HTMLButtonElement;
    expect(linkBtn.disabled).toBe(true);

    // Click the 3 imported books to select them (must NOT launch reader)
    fireEvent.click(screen.getByText("無職転生 2"));
    fireEvent.click(screen.getByText("無職転生 1"));
    fireEvent.click(screen.getByText("無職転生 3"));

    expect(onOpenReader).not.toHaveBeenCalled();
    expect(within(selectionBar).getByText("3 selected")).toBeTruthy();
    expect(linkBtn.disabled).toBe(false);

    // Open BookshelfSeriesModal
    fireEvent.click(linkBtn);
    const dialog = await screen.findByRole("dialog", { name: "Link to Series" });

    // Auto-suggested series title strips volume numbers
    const nameInput = within(dialog).getByLabelText("Series Name") as HTMLInputElement;
    expect(nameInput.value).toBe("無職転生");

    // Pick Book 2's cover for the series cover
    fireEvent.click(
      within(dialog).getByRole("button", { name: "Use cover from 無職転生 2" }),
    );

    // Modal stays 100% stat-free
    expect(document.body.textContent).not.toMatch(/\b(chars|cph|pph|lookup)\b/i);

    // Confirm New Series creation
    fireEvent.click(within(dialog).getByRole("button", { name: "Create Series" }));

    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: "Link to Series" })).toBeNull();
      expect(screen.getByRole("status").textContent).toContain(
        'Linked 3 books into "無職転生"',
      );
    });

    // Vol 1's original book title preserved before rename, anchor renamed, remaining 2 merged
    expect(upsertUnitSpy).toHaveBeenCalledWith(
      expect.objectContaining({
        uid: b1.unitUid,
        workUid: b1.workUid,
        title: "無職転生 1",
      }),
    );
    expect(updateWorkSpy).toHaveBeenCalledWith(
      expect.objectContaining({
        uid: b1.workUid,
        title: "無職転生",
        coverBlobSha256: "c2".repeat(32),
      }),
    );
    expect(mergeWorksSpy).toHaveBeenCalledTimes(2);
    expect(mergeWorksSpy).toHaveBeenNthCalledWith(1, {
      sourceWorkUid: b2.workUid,
      targetWorkUid: b1.workUid,
    });
    expect(mergeWorksSpy).toHaveBeenNthCalledWith(2, {
      sourceWorkUid: b3.workUid,
      targetWorkUid: b1.workUid,
    });
    expect(onShelfMutated).toHaveBeenCalledTimes(1);

    // Shelf now shows one unified "無職転生" series card with all 3 books preserved
    await waitFor(() => {
      const seriesHeading = screen.getByText("無職転生");
      expect(seriesHeading).toBeTruthy();
      const seriesCard = seriesHeading.closest(".group") as HTMLElement;
      expect(within(seriesCard).getByText("3 books")).toBeTruthy();
      expect(screen.queryByText("無職転生 1")).toBeNull();
      expect(screen.queryByText("無職転生 2")).toBeNull();
      expect(screen.queryByText("無職転生 3")).toBeNull();
    });

    // Clicking the new series card opens the Volumes view with all 3 bound volumes launchable
    fireEvent.click(screen.getByText("無職転生"));
    await waitFor(() => {
      expect(screen.getByRole("heading", { name: "Volumes" })).toBeTruthy();
      expect(screen.getByText("3 volumes")).toBeTruthy();
      expect(screen.getByText("無職転生 1")).toBeTruthy();
      expect(screen.getByText("無職転生 2")).toBeTruthy();
      expect(screen.getByText("無職転生 3")).toBeTruthy();
    });

    const readButtons = screen.getAllByRole("button", { name: "Read" });
    expect(readButtons).toHaveLength(3);
    fireEvent.click(readButtons[1]);
    expect(onOpenReader).toHaveBeenCalledWith(b1.workUid, b2.unitUid);
  });

  it("adds a single standalone book to an existing series via the card overflow menu", async () => {
    const services = createMockServices();
    const onShelfMutated = vi.fn();

    const extraBook = await services.createWork({
      title: "本好きの下剋上 4",
      variant: "",
      category: "Reading",
      subcategory: "Light Novel",
      status: "Active",
      trackingStatus: "Ongoing",
      language: "Japanese",
      description: "",
      characterCountTarget: 95_000,
      unitCountTarget: 1,
      extraData: {},
      tagUids: [],
    });
    const extraUnit = await services.upsertUnit({
      workUid: extraBook.work.uid,
      unitKind: "volume",
      sortIndex: 1,
      numberLabel: "1",
      title: "本好きの下剋上 4",
      characterCount: 95_000,
      pageCount: 0,
      durationSeconds: 0,
      trackingStatus: "Ongoing",
    });
    await services.uploadUnitMediaFile(
      extraUnit.uid,
      "bookworm_4.epub",
      new TextEncoder().encode("epub-bytes-bookworm-4"),
    );

    const mergeWorksSpy = vi.spyOn(services, "mergeWorks");

    render(
      <BookshelfView
        services={services}
        onTitleChange={vi.fn()}
        onOpenReader={vi.fn()}
        onShelfMutated={onShelfMutated}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText("本好きの下剋上")).toBeTruthy();
      expect(screen.getByText("本好きの下剋上 4")).toBeTruthy();
    });

    // Open card overflow menu and click "Add to Series..."
    fireEvent.click(
      screen.getByRole("button", { name: "More actions for 本好きの下剋上 4" }),
    );
    fireEvent.click(
      await screen.findByRole("menuitem", { name: "Add to Series..." }),
    );

    const dialog = await screen.findByRole("dialog", { name: "Link to Series" });

    // Defaults to Existing Series mode for a single selected book
    const existingTab = within(dialog).getByRole("tab", {
      name: "Existing Series",
    });
    expect(existingTab.getAttribute("aria-selected")).toBe("true");

    // Search and select "本好きの下剋上"
    fireEvent.change(within(dialog).getByLabelText("Search existing series"), {
      target: { value: "本好き" },
    });
    fireEvent.click(
      within(dialog).getByRole("option", { name: /本好きの下剋上/ }),
    );
    fireEvent.click(
      within(dialog).getByRole("button", { name: "Add to Series" }),
    );

    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: "Link to Series" })).toBeNull();
      expect(screen.getByRole("status").textContent).toContain(
        'Linked 1 book into "本好きの下剋上"',
      );
    });

    expect(mergeWorksSpy).toHaveBeenCalledWith({
      sourceWorkUid: extraBook.work.uid,
      targetWorkUid: "work-bookworm",
    });
    expect(onShelfMutated).toHaveBeenCalledTimes(1);

    // Standalone card is gone; target series now holds the newly added volume too
    await waitFor(() => {
      expect(screen.queryByText("本好きの下剋上 4")).toBeNull();
    });

    const detail = await services.getWorkDetail("work-bookworm");
    expect(detail.units.some((u) => u.uid === extraUnit.uid)).toBe(true);
    expect(
      detail.units.find((u) => u.uid === extraUnit.uid)?.mediaAssetUri,
    ).toBeTruthy();
  });
});
