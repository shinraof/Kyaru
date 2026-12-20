import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../../services/mock";
import type { MangaReaderProgress, Unit } from "../../services/types";
import { ThemeProvider } from "../../theme/ThemeContext";
import { MangaReader } from "./MangaReader";

class MockResizeObserver {
  observe() {}
  unobserve() {}
  disconnect() {}
}

function makeMangaUnit(): Unit {
  return {
    uid: "unit-yt-2",
    workUid: "work-yotsuba",
    unitKind: "volume",
    sortIndex: 1,
    numberLabel: "2",
    title: "よつばと! 2",
    characterCount: 0,
    pageCount: 6,
    durationSeconds: 0,
    coverBlobSha256: null,
    trackingStatus: "Ongoing",
    mediaAssetUri: "managed://yotsuba-vol2.cbz",
    mediaAssetSha256: null,
    readerProgressJson: "{}",
    createdAt: 0,
    updatedAt: 0,
    updatedByDeviceId: "test-device",
  };
}

describe("MangaReader", () => {
  beforeEach(() => {
    window.localStorage.clear();
    vi.stubGlobal("ResizeObserver", MockResizeObserver);
  });

  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("renders seeded Mokuro OCR volume, advances RTL pages with high-water telemetry, and exits via Back FAB", async () => {
    const services = createMockServices();
    const ingestSpy = vi.spyOn(services, "ingestReadingEvents");
    const onBack = vi.fn();
    let progress: MangaReaderProgress = {
      currentPage: 1,
      totalPages: 6,
      pageMode: "spread",
      readingDirection: "rtl",
      firstPageSingle: true,
      mokuroVisible: true,
      mokuroDisplayMode: "hover",
      readerTheme: "kyaru-dark",
    };

    render(
      <ThemeProvider services={services}>
        <MangaReader
          services={services}
          workUid="work-yotsuba"
          workCategory="Reading"
          workSubcategory="Manga"
          unit={makeMangaUnit()}
          mangaProgress={progress}
          onUpdateMangaProgress={(updater) => {
            progress = updater(progress);
          }}
          onFlushProgress={vi.fn()}
          onLiveStats={vi.fn()}
          onBack={onBack}
        />
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByText(/よつばと!/)).toBeTruthy();
      expect(screen.getByText(/p\. 1 \/ 6/)).toBeTruthy();
    });
    expect(screen.queryByRole("button", { name: "Mokuro" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Import/i })).toBeNull();

    // Opening at cover page does not double-credit telemetry
    expect(ingestSpy).not.toHaveBeenCalled();

    // RTL ArrowLeft advances from cover [0] to spread [1, 2] and emits kyaru:manga events
    fireEvent.keyDown(window, { key: "ArrowLeft" });
    await waitFor(() => {
      expect(progress.currentPage).toBe(2);
      expect(ingestSpy).toHaveBeenCalled();
    });
    const emitted = ingestSpy.mock.calls.flatMap((call) => call[0]);
    expect(emitted.some((ev) => ev.source === "kyaru:manga")).toBe(true);
    expect(document.querySelectorAll(".mokuro-textbox").length).toBeGreaterThan(
      0,
    );

    fireEvent.click(screen.getByRole("button", { name: "Back to Bookshelf" }));
    await waitFor(() => {
      expect(onBack).toHaveBeenCalledTimes(1);
    });
  });

  it("searches OCR lines, jumps to matching page, and updates Mokuro display mode and Kyaru theme", async () => {
    const services = createMockServices();
    let progress: MangaReaderProgress = {
      currentPage: 1,
      totalPages: 6,
      pageMode: "single",
      readingDirection: "rtl",
      mokuroVisible: true,
      mokuroDisplayMode: "hover",
      readerTheme: "kyaru-dark",
    };

    render(
      <ThemeProvider services={services}>
        <MangaReader
          services={services}
          workUid="work-yotsuba"
          workCategory="Reading"
          workSubcategory="Manga"
          unit={makeMangaUnit()}
          mangaProgress={progress}
          onUpdateMangaProgress={(updater) => {
            progress = updater(progress);
          }}
          onFlushProgress={vi.fn()}
          onLiveStats={vi.fn()}
          onBack={vi.fn()}
        />
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Reader menu" })).toBeTruthy();
      expect(screen.getByText(/p\. 1 \/ 6/)).toBeTruthy();
    });

    // Open Pages & Search sheet and search OCR for アイス
    fireEvent.click(screen.getByRole("button", { name: "Reader menu" }));
    fireEvent.click(screen.getByRole("button", { name: "Pages & Search" }));
    fireEvent.click(screen.getByRole("tab", { name: "Search OCR" }));
    fireEvent.change(screen.getByLabelText("Search OCR dialogue"), {
      target: { value: "アイス" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Search" }));

    await waitFor(() => {
      const matches = screen.getAllByText(/アイス/);
      expect(matches.length).toBeGreaterThan(0);
    });
    fireEvent.click(screen.getAllByText(/アイス/)[0]);

    await waitFor(() => {
      expect(
        document.querySelector('[data-highlighted="true"]'),
      ).not.toBeNull();
    });

    // Switch Mokuro bubble display mode to Always
    fireEvent.click(screen.getByRole("button", { name: "Reader menu" }));
    fireEvent.click(screen.getByRole("button", { name: "Layout & Mokuro" }));
    fireEvent.click(screen.getByRole("button", { name: "Always" }));
    expect(progress.mokuroDisplayMode).toBe("always");
    fireEvent.click(screen.getByRole("button", { name: "Close Layout & Mokuro" }));

    // Toggle theme to Kyaru Light
    fireEvent.click(screen.getByRole("button", { name: "Reader menu" }));
    fireEvent.click(screen.getByRole("button", { name: "Display" }));
    fireEvent.click(screen.getByRole("button", { name: /Kyaru Light/i }));
    expect(progress.readerTheme).toBe("kyaru-light");
  });
});
