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

  it("supports sentence corpus search, context, i+1 comprehension, cleanup, export, and GSM import", async () => {
    const services = createMockServices();

    const all = await services.searchSentences({});
    expect(all.totalCount).toBeGreaterThanOrEqual(8);
    expect(all.items.length).toBe(all.totalCount);
    expect(all.searchMode).toBe("browse");
    expect(all.items.every((s) => Boolean(s.workCategory))).toBe(true);

    // Media category & subcategory filters
    const readingOnly = await services.searchSentences({ category: "Reading" });
    expect(readingOnly.items.length).toBeGreaterThan(0);
    expect(readingOnly.items.every((s) => s.workCategory === "Reading")).toBe(true);

    const lnOnly = await services.searchSentences({
      category: "Reading",
      subcategory: "Light Novel",
    });
    expect(lnOnly.items.length).toBeGreaterThan(0);
    expect(lnOnly.items.every((s) => s.workSubcategory === "Light Novel")).toBe(true);

    // Multi-term FTS5 + kanji search modes
    const ftsHit = await services.searchSentences({ query: "羊皮紙 粘土板" });
    expect(ftsHit.searchMode).toBe("fts5_trigram");
    expect(ftsHit.totalCount).toBe(1);

    const kanjiHit = await services.searchSentences({ query: "本" });
    expect(kanjiHit.searchMode).toBe("kanji_index");
    expect(kanjiHit.totalCount).toBeGreaterThanOrEqual(1);

    // Kanji & i+1 filtering
    const i1Only = await services.searchSentences({ readabilityBucket: "i1" });
    expect(i1Only.items.length).toBeGreaterThan(0);
    expect(i1Only.items.every((s) => s.readabilityBucket === "i1")).toBe(true);

    // Surrounding context inside a multi-line session
    const target = all.items.find((s) => s.uid === "sent-vn-2") ?? all.items[0];
    const ctx = await services.getSentenceContext(target.uid, 2);
    expect(ctx.target.uid).toBe(target.uid);
    expect(ctx.before.length + ctx.after.length).toBeGreaterThan(0);

    // Comprehension summary responds to familiarity threshold
    const compStrict = await services.getComprehensionSummary({});
    expect(compStrict.totalSentences).toBe(all.totalCount);
    expect(compStrict.byWork.length).toBeGreaterThan(0);
    expect(compStrict.dailyTrend.length).toBeGreaterThan(0);

    const compRelaxed = await services.getComprehensionSummary({
      familiarityMinOccurrences: 3,
    });
    expect(compRelaxed.comprehensiblePct).toBeGreaterThanOrEqual(compStrict.comprehensiblePct);

    // Cleanup dry-run + bulk delete
    const dupPreview = await services.previewSentenceCleanup({
      preset: "consecutive_duplicates",
      windowSeconds: 60,
    });
    expect(dupPreview.matchingCount).toBeGreaterThanOrEqual(1);

    const delRes = await services.bulkModifySentences({
      action: "delete",
      sentenceUids: dupPreview.matchingUids,
    });
    expect(delRes.affectedSentences).toBe(dupPreview.matchingCount);

    const afterDel = await services.searchSentences({});
    expect(afterDel.totalCount).toBe(all.totalCount - dupPreview.matchingCount);

    // Export in CSV, JSONL, and Anki TSV
    const tsv = await services.exportSentences({ format: "anki_tsv" });
    expect(tsv.rowCount).toBe(afterDel.totalCount);
    expect(tsv.filename.endsWith(".tsv")).toBe(true);
    expect(tsv.content.length).toBeGreaterThan(0);

    const jsonl = await services.exportSentences({ format: "jsonl" });
    expect(jsonl.content.trim().split("\n").length).toBe(afterDel.totalCount);

    // GSM preview & apply
    const gsmPrev = await services.previewGsmImport({ dbPath: "/tmp/gsm.db" });
    expect(gsmPrev.works.length).toBeGreaterThan(0);
    const gsmApplied = await services.applyGsmImport({
      dbPath: "/tmp/gsm.db",
      mappings: gsmPrev.works.map((g) => ({
        gameName: g.gameName,
        targetWorkUid: g.matchedWorkUid,
        createTitle: g.matchedWorkUid ? null : g.gameName,
        category: g.suggestedCategory,
        subcategory: g.suggestedSubcategory,
      })),
    });
    expect(gsmApplied.sentencesImported).toBeGreaterThan(0);
    const afterGsm = await services.searchSentences({});
    expect(afterGsm.totalCount).toBe(afterDel.totalCount + gsmApplied.sentencesImported);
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
