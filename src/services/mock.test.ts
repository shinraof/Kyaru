import { describe, expect, it, vi } from "vitest";
import { todayIsoDate } from "../dashboard/formatters";
import { createAutoWebServices } from "./index";
import { createMockServices } from "./mock";

describe("createMockServices", () => {
  it("supports library CRUD, manual session overrides, and filtered dashboard queries", async () => {
    const services = createMockServices();
    const initial = await services.getLibrarySnapshot();
    expect(initial.works.length).toBeGreaterThanOrEqual(6);

    const created = await services.createWork({
      title: "テスト小説",
      variant: "",
      category: "Reading",
      subcategory: "Novel",
      status: "Active",
      trackingStatus: "Ongoing",
      language: "Japanese",
      description: "Test description",
      characterCountTarget: 50000,
      unitCountTarget: 1,
      extraData: { Author: "Test" },
      tagUids: [],
    });
    expect(created.work.title).toBe("テスト小説");

    // Log a Listening session on a Reading work (per-session category override)
    const today = todayIsoDate();
    const logged = await services.logManualSession({
      workUid: created.work.uid,
      category: "Listening",
      date: today,
      datePrecision: "day",
      durationMinutes: 30,
      charactersRead: 0,
      pagesRead: 0,
      cardsMined: 2,
      notes: "Audio drama companion",
    });
    expect(logged.category).toBe("Listening");
    expect(logged.workCategory).toBe("Reading");

    const listeningDash = await services.getDashboardSnapshot({
      category: "Listening",
    });
    expect(listeningDash.recentSessions.some((s) => s.uid === logged.uid)).toBe(true);
    expect(
      listeningDash.recentSessions.every((s) => s.category === "Listening"),
    ).toBe(true);

    const range = await services.getDashboardRange({
      startDate: today,
      endDate: today,
      bucket: "day",
      groupBy: "category",
    });
    expect(range.buckets.length).toBe(1);
    expect(range.seriesKeys).toContain("Listening");
  });

  it("supports goals CRUD and linguistics/kanji queries", async () => {
    const services = createMockServices();
    const initialGoals = await services.listGoals();
    expect(initialGoals.length).toBeGreaterThanOrEqual(1);

    const afterCreate = await services.createGoal({
      name: "Read 10 Volumes",
      metricType: "units_completed",
      targetValue: 10,
      startDate: todayIsoDate(),
      endDate: null,
      easyDays: { mon: 1, tue: 1, wed: 1, thu: 1, fri: 1, sat: 1, sun: 1 },
    });
    expect(afterCreate.some((g) => g.name === "Read 10 Volumes")).toBe(true);

    const ling = await services.getLinguisticsSnapshot({ minLookups: 3 });
    expect(ling.kanjiGrid.length).toBeGreaterThan(10);
    expect(ling.miningCandidates.every((c) => c.lookupCount >= 3)).toBe(true);

    const kanji = await services.getKanjiDetail("本");
    expect(kanji.character).toBe("本");
    expect(kanji.words.length).toBeGreaterThan(0);
  });
});

describe("createAutoWebServices", () => {
  it("falls back to mock services when backend probe returns SPA HTML", async () => {
    const fetchMock = vi.fn().mockResolvedValue(
      new Response("<!doctype html><html></html>", {
        status: 200,
        headers: { "content-type": "text/html" },
      }),
    );

    const services = createAutoWebServices({
      fetchImpl: fetchMock as unknown as typeof fetch,
    });
    const lib = await services.getLibrarySnapshot();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(lib.works.length).toBeGreaterThanOrEqual(6);
  });

  it("falls back to mock services when backend probe rejects", async () => {
    const fetchMock = vi.fn().mockRejectedValue(new Error("ECONNREFUSED"));

    const services = createAutoWebServices({
      fetchImpl: fetchMock as unknown as typeof fetch,
    });
    const goals = await services.listGoals();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(goals.length).toBeGreaterThan(0);
  });

  it("delegates to createWebServices when backend probe returns JSON", async () => {
    const fetchMock = vi.fn().mockResolvedValue(
      new Response(JSON.stringify({ source: "noctalia" }), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
    );

    const services = createAutoWebServices({
      baseUrl: "http://127.0.0.1:48721",
      fetchImpl: fetchMock as unknown as typeof fetch,
    });
    // First call triggers the probe once
    await services.setWindowTitle("Dashboard");
    expect(fetchMock).toHaveBeenCalledWith(
      "http://127.0.0.1:48721/api/v1/theme/system",
      expect.objectContaining({
        headers: expect.objectContaining({
          accept: "application/json",
          "x-kyaru-api": "1",
        }),
      }),
    );
  });
});
