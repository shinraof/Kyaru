import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createMockServices } from "../../services/mock";
import { KYARU_THEMES } from "../../theme/colorEngine";
import { ThemeProvider } from "../../theme/ThemeContext";
import type { HoshiEpubProgress, Unit } from "../../services/types";
import { HoshiEpubReader } from "./HoshiEpubReader";

function makeUnit(): Unit {
  return {
    uid: "unit-bw-3",
    workUid: "work-bookworm",
    unitKind: "volume",
    sortIndex: 2,
    numberLabel: "3",
    title: "本好きの下剋上 第一部 III",
    characterCount: 1200,
    pageCount: 10,
    durationSeconds: 0,
    coverBlobSha256: null,
    trackingStatus: "Ongoing",
    mediaAssetUri: "managed://bookworm-vol3.epub",
    mediaAssetSha256: null,
    readerProgressJson: "{}",
    createdAt: 0,
    updatedAt: 0,
    updatedByDeviceId: "test-device",
  };
}

describe("HoshiEpubReader Android UI", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  afterEach(() => {
    cleanup();
  });

  it("renders Android top/bottom chrome, switches Kyaru Light/Dark palettes, navigates jump history, and exits via Back FAB", async () => {
    const services = createMockServices();
    let progress: HoshiEpubProgress = {
      bookmark: { chapterIndex: 0, progress: 0, characterCount: 0 },
      highlights: [],
      readerTheme: "kyaru-light",
    };

    const onUpdateEpubProgress = vi.fn(
      (updater: (prev: HoshiEpubProgress) => HoshiEpubProgress) => {
        progress = updater(progress);
      },
    );
    const onBack = vi.fn();

    const { container } = render(
      <ThemeProvider services={services}>
        <HoshiEpubReader
          services={services}
          workUid="work-bookworm"
          workCategory="Reading"
          workSubcategory="Light Novel"
          unit={makeUnit()}
          epubProgress={progress}
          onUpdateEpubProgress={onUpdateEpubProgress}
          onFlushProgress={vi.fn()}
          onLiveStats={vi.fn()}
          onBack={onBack}
        />
      </ThemeProvider>,
    );

    // Wait for seeded Bookworm EPUB manifest & initial chapter to load
    await waitFor(() => {
      expect(screen.getByText(/本好きの下剋上/)).toBeTruthy();
      expect(screen.queryByText("Loading chapter…")).toBeNull();
      expect(screen.getByRole("button", { name: "Reader menu" })).toBeTruthy();
    });

    // Top chrome timer toggle + bottom Back FAB + draggable scrubber
    expect(
      screen.getByRole("button", { name: "Pause statistics tracking" }),
    ).toBeTruthy();
    expect(screen.getByLabelText("Reading progress scrubber")).toBeTruthy();
    const backFab = screen.getByRole("button", { name: "Back to Dashboard" });

    // Open expanding ReaderFabMenu
    fireEvent.click(screen.getByRole("button", { name: "Reader menu" }));
    expect(screen.getByRole("button", { name: "Display" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Appearance" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Go To" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Statistics" })).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Media & Sasayaki" }),
    ).toBeTruthy();

    // Open Display sheet: strictly Kyaru Light & Kyaru Dark (no Sepia / E-ink / Paper / Night / OLED)
    fireEvent.click(screen.getByRole("button", { name: "Display" }));
    const lightBtn = screen.getByRole("button", { name: /^Kyaru Light\b/i });
    const darkBtn = screen.getByRole("button", { name: /^Kyaru Dark\b/i });
    expect(lightBtn).toBeTruthy();
    expect(darkBtn).toBeTruthy();
    expect(screen.queryByText(/\bSepia\b/i)).toBeNull();
    expect(screen.queryByText(/\bE-ink\b/i)).toBeNull();
    expect(screen.queryByText(/\bOLED\b/i)).toBeNull();

    const readerRoot = container.querySelector(
      "[data-reader-theme]",
    ) as HTMLElement | null;
    expect(readerRoot?.getAttribute("data-reader-theme")).toBe("kyaru-light");
    expect(readerRoot?.style.getPropertyValue("--m3-primary")).toBe(
      KYARU_THEMES["kyaru-light"].tokens["--m3-primary"],
    );

    // Switch to Kyaru Dark & verify exact token + persistence
    fireEvent.click(darkBtn);
    await waitFor(() => {
      expect(readerRoot?.getAttribute("data-reader-theme")).toBe("kyaru-dark");
      expect(readerRoot?.style.getPropertyValue("--m3-primary")).toBe(
        KYARU_THEMES["kyaru-dark"].tokens["--m3-primary"],
      );
      expect(progress.readerTheme).toBe("kyaru-dark");
    });

    // Close Display sheet
    fireEvent.click(screen.getByRole("button", { name: "Close Display" }));

    // Open Go To sheet & jump to another chapter to exercise Jump Back / Forward history
    fireEvent.click(screen.getByRole("button", { name: "Reader menu" }));
    fireEvent.click(screen.getByRole("button", { name: "Go To" }));
    const tocButtons = await screen.findAllByRole("button", {
      name: /chars/i,
    });
    expect(tocButtons.length).toBeGreaterThanOrEqual(2);
    fireEvent.click(tocButtons[2]);

    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: /Jump back to character/i }),
      ).toBeTruthy();
    });

    // Jump back reveals Jump Forward pill
    fireEvent.click(
      screen.getByRole("button", { name: /Jump back to character/i }),
    );
    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: /Jump forward to character/i }),
      ).toBeTruthy();
    });

    // Back FAB exits via onBack
    fireEvent.click(backFab);
    expect(onBack).toHaveBeenCalledTimes(1);
  });
});
