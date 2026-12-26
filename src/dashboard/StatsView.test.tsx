import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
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
  it("renders all 6 Stats tabs in order, keeps Overview log/reader-free, and folds Media catalog and WorkDetail without reader controls", async () => {
    const services = createMockServices();
    render(<ControlledStatsView services={services} />);

    // All 6 tab buttons are rendered in exact order in the top Stats nav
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

  it("switches cleanly between Goals, Vocab (with folded Kanji & Novelty), Sentences, and Anki Stats", async () => {
    const services = createMockServices();
    render(<ControlledStatsView services={services} initialTab="goals" />);
    const nav = screen.getByRole("navigation", { name: "Stats sections" });

    // Goals tab
    await waitFor(() => {
      expect(screen.getByText("Stats — Goals")).toBeTruthy();
      expect(screen.getByRole("button", { name: /Add Custom Goal|New Goal/i })).toBeTruthy();
    });

    // Switch to Vocab tab (includes folded Kanji Grid & Novelty)
    fireEvent.click(within(nav).getByRole("button", { name: "Vocab" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Vocab, Kanji & Novelty")).toBeTruthy();
      expect(screen.getByText("Unique Words")).toBeTruthy();
      expect(screen.getByText(/Kanji Grid/i)).toBeTruthy();
    });

    // Switch to Sentences tab
    fireEvent.click(within(nav).getByRole("button", { name: "Sentences" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Sentences")).toBeTruthy();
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

  it("unblocks Sentences immediately without calling getLinguisticsSnapshot or getComprehensionSummary", async () => {
    const base = createMockServices();
    let linguisticsCalls = 0;
    let comprehensionCalls = 0;
    let sentenceCalls = 0;
    const services = {
      ...base,
      getLinguisticsSnapshot: async (req?: Parameters<typeof base.getLinguisticsSnapshot>[0]) => {
        linguisticsCalls += 1;
        return base.getLinguisticsSnapshot(req);
      },
      getComprehensionSummary: async (req?: Parameters<typeof base.getComprehensionSummary>[0]) => {
        comprehensionCalls += 1;
        return base.getComprehensionSummary(req);
      },
      searchSentences: async (req?: Parameters<typeof base.searchSentences>[0]) => {
        sentenceCalls += 1;
        return base.searchSentences(req);
      },
    };

    render(<ControlledStatsView services={services} initialTab="sentences" />);

    await waitFor(() => {
      expect(screen.getByLabelText("Search Japanese immersion sentences")).toBeTruthy();
      expect(sentenceCalls).toBe(1);
    });
    expect(linguisticsCalls).toBe(0);
    expect(comprehensionCalls).toBe(0);
  });

  it("scopes getLinguisticsSnapshot by section, decouples kanjiSort & familiarity, and caches across tab switches", async () => {
    const base = createMockServices();
    const linguisticsReqs: Array<Parameters<typeof base.getLinguisticsSnapshot>[0]> = [];
    const comprehensionReqs: Array<Parameters<typeof base.getComprehensionSummary>[0]> = [];
    let libraryCalls = 0;

    const services = {
      ...base,
      getLinguisticsSnapshot: async (req?: Parameters<typeof base.getLinguisticsSnapshot>[0]) => {
        linguisticsReqs.push(req);
        return base.getLinguisticsSnapshot(req);
      },
      getComprehensionSummary: async (req?: Parameters<typeof base.getComprehensionSummary>[0]) => {
        comprehensionReqs.push(req);
        return base.getComprehensionSummary(req);
      },
      getLibrarySnapshot: async (req?: Parameters<typeof base.getLibrarySnapshot>[0]) => {
        libraryCalls += 1;
        return base.getLibrarySnapshot(req);
      },
    };

    render(<ControlledStatsView services={services} initialTab="vocab" />);
    const nav = screen.getByRole("navigation", { name: "Stats sections" });

    // 1. Vocab skips Anki queries
    await waitFor(() => {
      expect(screen.getByText(/Kanji Grid/i)).toBeTruthy();
      expect(comprehensionReqs.length).toBe(1);
    });
    expect(linguisticsReqs.length).toBe(1);
    expect(linguisticsReqs[0]?.includeAnki).toBe(false);
    expect(linguisticsReqs[0]?.includeKanji).toBe(true);
    expect(libraryCalls).toBe(1);

    // 2. Switching Kanji sort presets triggers ZERO backend calls
    fireEvent.click(screen.getByText("JLPT Level"));
    fireEvent.click(screen.getByText("Corpus Seen"));
    expect(linguisticsReqs.length).toBe(1);
    expect(comprehensionReqs.length).toBe(1);
    expect(libraryCalls).toBe(1);

    // 3. Changing familiarityMinOccurrences refetches ONLY getComprehensionSummary
    const familiaritySelect = screen.getByLabelText(
      /Known words/i,
    ) as HTMLSelectElement;
    fireEvent.change(familiaritySelect, { target: { value: "5" } });
    await waitFor(() => {
      expect(comprehensionReqs.length).toBe(2);
    });
    expect(comprehensionReqs[1]?.familiarityMinOccurrences).toBe(5);
    expect(linguisticsReqs.length).toBe(1);
    expect(libraryCalls).toBe(1);

    // 4. Switching to Anki Stats passes includeAnki: true & skips non-Anki sections + comprehension
    fireEvent.click(within(nav).getByText("Anki Stats"));
    await waitFor(() => {
      expect(screen.getByText("Total Anki Retention")).toBeTruthy();
    });
    expect(linguisticsReqs.length).toBe(2);
    expect(linguisticsReqs[1]?.includeAnki).toBe(true);
    expect(linguisticsReqs[1]?.includeKanji).toBe(false);
    expect(linguisticsReqs[1]?.includeNovelty).toBe(false);
    expect(linguisticsReqs[1]?.includeMining).toBe(false);
    expect(linguisticsReqs[1]?.includeLookupDensity).toBe(false);
    expect(comprehensionReqs.length).toBe(2);
    expect(libraryCalls).toBe(1);

    // 5. Switching Overview (unmount LinguisticsView) -> Vocab (remount) hits WeakMap cache with 0 new RPCs
    fireEvent.click(within(nav).getByText("Overview"));
    await waitFor(() => {
      expect(screen.getByText("Stats — Overview")).toBeTruthy();
    });
    const prevLingCalls = linguisticsReqs.length;
    const prevCompCalls = comprehensionReqs.length;
    const prevLibCalls = libraryCalls;

    fireEvent.click(within(nav).getByText("Vocab"));
    // Cached snapshot renders synchronously with no spinner
    expect(screen.getByText("Unique Words")).toBeTruthy();
    expect(linguisticsReqs.length).toBe(prevLingCalls);
    expect(comprehensionReqs.length).toBe(prevCompCalls);
    expect(libraryCalls).toBe(prevLibCalls);
  });

  it("avoids double-fetching on Sentences deep-link and bulk delete, and skips summary on Load more pagination", async () => {
    const base = createMockServices();
    const searchCalls: Array<Parameters<typeof base.searchSentences>[0]> = [];
    const baseResp = await base.searchSentences({ limit: 100, offset: 0 });
    // Expand mock dataset past PAGE_SIZE=100 so "Load more" is exercised
    const syntheticItems = Array.from({ length: 120 }, (_, idx) => ({
      ...baseResp.items[idx % baseResp.items.length],
      uid: `sent-page-${idx}`,
      rawText: `例文テスト${idx}：これは日本語の文です。`,
      timestampMs: Date.now() - idx * 1000,
    }));

    const services = {
      ...base,
      searchSentences: async (req?: Parameters<typeof base.searchSentences>[0]) => {
        searchCalls.push(req);
        const offset = req?.offset ?? 0;
        const limit = req?.limit ?? 100;
        const includeSummary = req?.includeSummary ?? true;
        return {
          totalCount: includeSummary ? syntheticItems.length : 0,
          totalChars: includeSummary ? 2400 : 0,
          minedCount: includeSummary ? 18 : 0,
          i1Count: includeSummary ? 42 : 0,
          searchMode: "browse" as const,
          items: syntheticItems.slice(offset, offset + limit),
        };
      },
      bulkModifySentences: async () => ({
        affectedSentences: 1,
        affectedSessions: 0,
        invalidatedDates: [],
      }),
    };

    render(<ControlledStatsView services={services} initialTab="vocab" />);
    await waitFor(() => {
      expect(screen.getByText(/Comprehension & i\+1 Readability/i)).toBeTruthy();
    });

    // Deep-link from ComprehensionPanel i+1 bucket -> exactly ONE searchSentences call
    const i1Button = screen.getByText("i+1 Target").closest("button");
    expect(i1Button).toBeTruthy();
    fireEvent.click(i1Button!);

    await waitFor(() => {
      expect(screen.getByText("Stats — Sentences")).toBeTruthy();
      expect(screen.getByText("120")).toBeTruthy();
    });
    expect(searchCalls.length).toBe(1);
    expect(searchCalls[0]?.readabilityBucket).toBe("i1");
    expect(searchCalls[0]?.includeSummary).toBe(true);

    // Load more pagination passes includeSummary: false and preserves page-0 summary strip (120 / 2,400 / 18 / 42)
    const loadMoreBtn = screen.getByText(/Load more/i).closest("button");
    expect(loadMoreBtn).toBeTruthy();
    fireEvent.click(loadMoreBtn!);

    await waitFor(() => {
      expect(searchCalls.length).toBe(2);
      expect(screen.getByText(/120 shown/i)).toBeTruthy();
    });
    expect(searchCalls[1]?.offset).toBe(100);
    expect(searchCalls[1]?.includeSummary).toBe(false);
    // Page-0 summary strip must stay preserved (not reset to 0)
    expect(screen.getByText("2,400")).toBeTruthy();
    expect(screen.getByText("18")).toBeTruthy();

    // Bulk delete fires exactly ONE follow-up searchSentences call (not two)
    const rowCheckboxes = screen.getAllByLabelText(/Select sentence from/i);
    fireEvent.click(rowCheckboxes[0]);
    fireEvent.click(screen.getByText("Delete Selected").closest("button")!);
    fireEvent.click(screen.getByText(/Confirm Delete/i).closest("button")!);

    await waitFor(() => {
      expect(searchCalls.length).toBe(3);
    });
    // Wait a tick to ensure no duplicate 4th search call fires
    await new Promise((r) => setTimeout(r, 30));
    expect(searchCalls.length).toBe(3);
  });

  it("formats mock bookshelf progress labels and bookmark summaries as percentage-only (no Ch. or p.)", async () => {
    const services = createMockServices();
    const shelf = await services.getReadingBookshelf();
    expect(shelf.length).toBeGreaterThan(0);

    for (const work of shelf) {
      expect(work.bookmarkSummary).not.toMatch(/\bCh\.\s*\d+/);
      expect(work.bookmarkSummary).not.toMatch(/\bp\.\s*\d+/);
      for (const unit of work.units) {
        expect(unit.progressLabel).not.toMatch(/\bCh\.\s*\d+/);
        expect(unit.progressLabel).not.toMatch(/\bp\.\s*\d+/);
        expect(unit.progressLabel).toMatch(/^(Finished|No file|Unread|\d+%)$/);
      }
    }
  });

  it("returns from an open WorkDetailView to the main Media catalog when clicking the active Media tab, restores title, and allows reopening works", async () => {
    const services = createMockServices();
    const onTitleChange = vi.fn();

    function TestHarness() {
      const [tab, setTab] = useState<StatsTabId>("media");
      const [externalWorkUid, setExternalWorkUid] = useState<string | null>(null);
      return (
        <ThemeProvider services={services}>
          <button
            type="button"
            onClick={() => {
              setTab("media");
              setExternalWorkUid("work-frieren");
            }}
          >
            Jump to Frieren
          </button>
          <StatsView
            services={services}
            activeSubTab={tab}
            onSubTabChange={setTab}
            onTitleChange={onTitleChange}
            externalOpenWorkUid={externalWorkUid}
            onExternalWorkHandled={() => setExternalWorkUid(null)}
          />
        </ThemeProvider>
      );
    }

    render(<TestHarness />);
    const nav = screen.getByRole("navigation", { name: "Stats sections" });

    // 1. Main Media catalog loads
    await waitFor(() => {
      expect(screen.getByText("本好きの下剋上")).toBeTruthy();
      expect(screen.getByText("葬送のフリーレン")).toBeTruthy();
    });

    // 2. Click a media card to open WorkDetailView
    fireEvent.click(screen.getByText("本好きの下剋上"));
    await waitFor(() => {
      expect(screen.getByRole("heading", { level: 1, name: "本好きの下剋上" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "Log Session" })).toBeTruthy();
    });

    // 3. Click the active Media tab button -> WorkDetailView closes without clicking Back
    onTitleChange.mockClear();
    fireEvent.click(within(nav).getByRole("button", { name: "Media" }));
    await waitFor(() => {
      expect(screen.queryByRole("heading", { level: 1, name: "本好きの下剋上" })).toBeNull();
      expect(screen.queryByRole("button", { name: "Log Session" })).toBeNull();
      expect(screen.getByPlaceholderText(/Search titles, variants, tags, or facets/i)).toBeTruthy();
    });
    expect(onTitleChange).toHaveBeenCalledWith("Stats");

    // 4. Clicking a media card again afterwards opens WorkDetailView normally
    fireEvent.click(screen.getByText("葬送のフリーレン"));
    await waitFor(() => {
      expect(screen.getByRole("heading", { level: 1, name: "葬送のフリーレン" })).toBeTruthy();
    });

    // 5. Clicking Media again closes the second WorkDetailView too
    fireEvent.click(within(nav).getByRole("button", { name: "Media" }));
    await waitFor(() => {
      expect(screen.queryByRole("heading", { level: 1, name: "葬送のフリーレン" })).toBeNull();
    });

    // 6. Switching away to Overview and jumping to a work via externalOpenWorkUid is not clobbered by prior resetSelectionNonce
    fireEvent.click(within(nav).getByRole("button", { name: "Overview" }));
    await waitFor(() => {
      expect(screen.getByText("Stats — Overview")).toBeTruthy();
    });
    fireEvent.click(screen.getByRole("button", { name: "Jump to Frieren" }));
    await waitFor(() => {
      expect(screen.getByRole("heading", { level: 1, name: "葬送のフリーレン" })).toBeTruthy();
    });
  });
});
