import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { createMockServices } from "../services/mock";
import { StatsView, type StatsTabId } from "./StatsView";
import { useState } from "react";

afterEach(() => {
  cleanup();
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
    <StatsView
      services={services}
      activeSubTab={tab}
      onSubTabChange={setTab}
    />
  );
}

describe("StatsView", () => {
  it("renders unified Stats tabs, formats source badges, and switches cleanly between Overview, Vocab, Sentences, Kanji, and Anki Stats", async () => {
    const services = createMockServices();
    render(<ControlledStatsView services={services} />);

    // All 7 tab buttons are rendered in the top Stats bar
    for (const label of [
      "Overview",
      "Goals",
      "Vocab",
      "Sentences",
      "Kanji",
      "Novelty",
      "Anki Stats",
    ]) {
      expect(screen.getByRole("button", { name: label })).toBeTruthy();
    }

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

    // Switch to Goals tab
    fireEvent.click(screen.getByRole("button", { name: "Goals" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Goals")).toBeTruthy();
      expect(screen.getByRole("button", { name: /New Goal/i })).toBeTruthy();
    });

    // Switch to Vocab tab
    fireEvent.click(screen.getByRole("button", { name: "Vocab" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Vocab & Comprehension")).toBeTruthy();
      expect(screen.getByText("Unique Words")).toBeTruthy();
    });

    // Switch to Sentences tab
    fireEvent.click(screen.getByRole("button", { name: "Sentences" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Sentences")).toBeTruthy();
    });

    // Switch to Kanji tab
    fireEvent.click(screen.getByRole("button", { name: "Kanji" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Kanji")).toBeTruthy();
    });

    // Switch to Anki Stats tab
    fireEvent.click(screen.getByRole("button", { name: "Anki Stats" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Anki Stats")).toBeTruthy();
      expect(screen.getByText("Total Anki Retention")).toBeTruthy();
      expect(screen.getByText("Post-Mining Lookup")).toBeTruthy();
    });
    expect(screen.queryByText(/Relookup/i)).toBeNull();
  });
});
