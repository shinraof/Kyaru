import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { createMockServices } from "../services/mock";
import { ThemeProvider } from "../theme/ThemeContext";
import { StatsView, type StatsTabId } from "./StatsView";
import { useState } from "react";

beforeAll(() => {
  if (typeof globalThis.ResizeObserver === "undefined") {
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    };
  }
  Object.defineProperty(HTMLElement.prototype, "clientWidth", {
    configurable: true,
    get: () => 1100,
  });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get: () => 900,
  });
  HTMLElement.prototype.getBoundingClientRect = () =>
    ({
      width: 1100,
      height: 900,
      top: 0,
      left: 0,
      bottom: 900,
      right: 1100,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    }) as DOMRect;
});

afterEach(() => {
  cleanup();
  try {
    localStorage.clear();
  } catch {
    // ignore
  }
});

function ControlledStatsView({
  services,
  initialTab = "overview",
}: {
  services: ReturnType<typeof createMockServices>;
  initialTab?: StatsTabId;
}) {
  const [tab, setTab] = useState<StatsTabId>(initialTab);
  return (
    <ThemeProvider services={services}>
      <StatsView
        services={services}
        activeSubTab={tab}
        onSubTabChange={setTab}
      />
    </ThemeProvider>
  );
}

describe("StatsView", () => {
  it("renders all 8 Stats tabs in order, keeps Overview log/reader-free, and folds Media catalog and WorkDetail without reader controls", async () => {
    const services = createMockServices();
    render(<ControlledStatsView services={services} />);

    // All 8 tab buttons are rendered in exact order in the top Stats nav
    const nav = screen.getByRole("navigation", { name: "Stats sections" });
    const tabLabels = within(nav)
      .getAllByRole("button")
      .map((btn) => btn.textContent?.trim());
    expect(tabLabels).toEqual([
      "Overview",
      "Media",
      "Goals",
      "Vocab",
      "Sentences",
      "Kanji",
      "Novelty",
      "Anki Stats",
    ]);

    // Overview loads with concise logical-day copy, formatted MANUAL source badges, and no duplicate log/reader controls
    await waitFor(() => {
      expect(screen.getByText("Stats — Overview")).toBeTruthy();
      expect(screen.getByText(/^Logical day \d{4}-\d{2}-\d{2}$/)).toBeTruthy();
    });
    expect(screen.queryByText(/Dual-time accounting/i)).toBeNull();
    expect(screen.queryByRole("button", { name: /Log Session/i })).toBeNull();
    expect(screen.queryByText(/Continue Immersion/i)).toBeNull();
    expect(screen.queryByText(/resume in reader/i)).toBeNull();
    expect(screen.queryByText(/ReaderShell/i)).toBeNull();
    expect(screen.getAllByText(/· MANUAL/).length).toBeGreaterThan(0);

    // Switch to folded Media tab (hosts full tracker catalog & per-work telemetry without reader/import controls)
    fireEvent.click(within(nav).getByRole("button", { name: "Media" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Media")).toBeTruthy();
      expect(screen.getByText("葬送のフリーレン")).toBeTruthy();
    });
    expect(screen.queryByRole("button", { name: /Import EPUB/i })).toBeNull();
    expect(screen.queryByRole("button", { name: /Continue in Reader/i })).toBeNull();
    expect(screen.queryByRole("button", { name: /Open in Reader/i })).toBeNull();
    expect(screen.queryByRole("button", { name: /Bind File/i })).toBeNull();
    expect(screen.queryByRole("button", { name: /Relink Folder/i })).toBeNull();

    // Drill into a work detail view inside Stats -> Media
    fireEvent.click(screen.getByText("本好きの下剋上"));
    await waitFor(() => {
      expect(screen.getByRole("heading", { level: 1, name: "本好きの下剋上" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "Log Session" })).toBeTruthy();
    });
    expect(screen.queryByRole("button", { name: /Continue in Reader/i })).toBeNull();
    expect(screen.queryByRole("button", { name: /Open in Reader/i })).toBeNull();
    expect(screen.queryByRole("button", { name: /Bind File/i })).toBeNull();
    expect(screen.queryByRole("button", { name: /Relink Folder/i })).toBeNull();
  });

  it("switches cleanly between Goals, Vocab, Sentences, Kanji, and Anki Stats", async () => {
    const services = createMockServices();
    render(<ControlledStatsView services={services} initialTab="goals" />);
    const nav = screen.getByRole("navigation", { name: "Stats sections" });

    // Goals tab
    await waitFor(() => {
      expect(screen.getByText("Stats — Goals")).toBeTruthy();
      expect(screen.getByRole("button", { name: /New Goal/i })).toBeTruthy();
    });

    // Switch to Vocab tab
    fireEvent.click(within(nav).getByRole("button", { name: "Vocab" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Vocab & Comprehension")).toBeTruthy();
      expect(screen.getByText("Unique Words")).toBeTruthy();
    });

    // Switch to Sentences tab
    fireEvent.click(within(nav).getByRole("button", { name: "Sentences" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Sentences")).toBeTruthy();
    });

    // Switch to Kanji tab
    fireEvent.click(within(nav).getByRole("button", { name: "Kanji" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Kanji")).toBeTruthy();
    });

    // Switch to Anki Stats tab
    fireEvent.click(within(nav).getByRole("button", { name: "Anki Stats" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Anki Stats")).toBeTruthy();
      expect(screen.getByText("Total Anki Retention")).toBeTruthy();
      expect(screen.getByText("Post-Mining Lookup")).toBeTruthy();
    });
    expect(screen.queryByText(/Relookup/i)).toBeNull();
  });
});
