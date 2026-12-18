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

describe("Milestone 5 backup, OCC CSV & sync workflows", () => {
  it("supports two-phase OCC CSV analyze/apply and rejects stale reviewToken", async () => {
    const services = createMockServices();
    const initialWorks = (await services.getLibrarySnapshot()).works;
    const firstWithDesc = await services.getWorkDetail(initialWorks[0].uid);
    expect(firstWithDesc.work.description.length).toBeGreaterThan(0);

    const exported = await services.exportMediaCsv();
    expect(exported.rowCount).toBe(initialWorks.length);

    // Mutate description of one existing row and append a brand new row
    const edited = `${exported.content.replace(
      firstWithDesc.work.description,
      "Modified Description via CSV",
    )}CSV Imported Manga,Vol 1,Reading,Manga,Active,Ongoing,Japanese,Added from CSV,45000,1,genre:Comedy,"{}"\n`;

    const analysis = await services.analyzeMediaCsv(edited);
    expect(analysis.newRows).toHaveLength(1);
    expect(analysis.conflicts).toHaveLength(1);
    const conflict = analysis.conflicts[0];
    expect(conflict.differingFields).toContain("description");

    // Mutate the work in-place after analyze -> reviewToken must become stale!
    const snap = await services.getLibrarySnapshot();
    const targetWork = snap.works.find((w) => w.title === conflict.title)!;
    const detail = await services.getWorkDetail(targetWork.uid);
    await services.updateWork({
      uid: detail.work.uid,
      title: detail.work.title,
      variant: detail.work.variant,
      category: detail.work.category,
      subcategory: detail.work.subcategory,
      status: detail.work.status,
      trackingStatus: detail.work.trackingStatus,
      language: detail.work.language,
      description: "Concurrent UI edit",
      coverBlobSha256: detail.work.coverBlobSha256,
      characterCountTarget: detail.work.characterCountTarget,
      unitCountTarget: detail.work.unitCountTarget,
      extraData: detail.work.extraData,
    });

    await expect(
      services.applyMediaCsv({
        csvContent: edited,
        selections: [
          {
            title: conflict.title,
            variant: conflict.variant,
            reviewToken: conflict.reviewToken,
            action: "overwrite",
          },
          {
            title: analysis.newRows[0].title,
            variant: analysis.newRows[0].variant,
            reviewToken: analysis.newRows[0].reviewToken,
            action: "create",
          },
        ],
      }),
    ).rejects.toThrow(/Concurrent edit/);

    // Re-analyze produces valid fresh token
    const analysis2 = await services.analyzeMediaCsv(edited);
    const freshConflict = analysis2.conflicts[0];
    const applyRes = await services.applyMediaCsv({
      csvContent: edited,
      selections: [
        {
          title: freshConflict.title,
          variant: freshConflict.variant,
          reviewToken: freshConflict.reviewToken,
          action: "overwrite",
        },
        {
          title: analysis2.newRows[0].title,
          variant: analysis2.newRows[0].variant,
          reviewToken: analysis2.newRows[0].reviewToken,
          action: "create",
        },
      ],
    });
    expect(applyRes.createdCount).toBe(1);
    expect(applyRes.overwrittenCount).toBe(1);
  });

  it("supports full backup export/restore and 3-way sync conflict resolution", async () => {
    const services = createMockServices();
    const initialCount = (await services.getLibrarySnapshot()).works.length;
    const backup = await services.exportFullBackup();
    expect(backup.worksCount).toBe(initialCount);

    await services.createWork({
      title: "Temporary Work Before Restore",
      variant: "",
      category: "Playing",
      subcategory: "Visual Novel",
      status: "Active",
      trackingStatus: "Ongoing",
      language: "Japanese",
      description: "",
      coverBlobSha256: null,
      characterCountTarget: 0,
      unitCountTarget: 0,
      extraData: {},
      tagUids: [],
    });
    expect((await services.getLibrarySnapshot()).works.length).toBe(initialCount + 1);

    const restored = await services.importFullBackup(backup.zipBase64);
    expect(restored.worksCount).toBe(initialCount);
    expect((await services.getLibrarySnapshot()).works.length).toBe(initialCount);

    // Sync config, test connection, and conflict resolution lifecycle
    const status = await services.updateSyncConfig({
      enabled: true,
      transportKind: "webdav",
      profileId: "conflict-demo",
      localFolderPath: "",
      endpointUrl: "https://dav.example.com/kyaru",
      bucket: "",
      region: "auto",
      prefix: "profile",
      username: "user",
      secret: "pass",
      forcePathStyle: false,
      autoSyncIntervalMinutes: 15,
    });
    expect(status.config.hasSecret).toBe(true);
    expect(status.state).toBe("conflict");

    const connTest = await services.testSyncConnection();
    expect(connTest.ok).toBe(true);

    const pausedRun = await services.runSync();
    expect(pausedRun.conflicts).toHaveLength(1);
    const resolvedRun = await services.resolveSyncConflict({
      conflictId: pausedRun.conflicts[0].id,
      resolution: { action: "keep_remote" },
    });
    expect(resolvedRun.conflicts).toHaveLength(0);
    expect(resolvedRun.status.state).toBe("clean");
    expect(resolvedRun.pushedGeneration).toBeGreaterThan(0);
  });

  it("emits camelCase differingFields and matches CSV (title, variant) case-insensitively", async () => {
    const services = createMockServices();
    await services.createWork({
      title: "Steins;Gate",
      variant: "VN",
      category: "Playing",
      subcategory: "Visual Novel",
      status: "Active",
      trackingStatus: "Ongoing",
      language: "Japanese",
      description: "El Psy Kongroo",
      coverBlobSha256: null,
      characterCountTarget: 500000,
      unitCountTarget: 1,
      extraData: {},
      tagUids: [],
    });

    const csvHeader =
      "title,variant,category,subcategory,status,tracking_status,language,description,character_count_target,unit_count_target,tags,extra_data\n";
    const ciCsv = `${csvHeader}steins;gate,vn,Playing,Visual Novel,Active,Complete,Japanese,El Psy Kongroo,123456,1,,"{""Rating"":""10""}"\n`;

    const analysis = await services.analyzeMediaCsv(ciCsv);
    expect(analysis.newRows).toHaveLength(0);
    expect(analysis.conflicts).toHaveLength(1);
    expect(analysis.conflicts[0].differingFields).toEqual(
      expect.arrayContaining(["trackingStatus", "characterCountTarget", "extraData"]),
    );

    await expect(
      services.analyzeMediaCsv(
        `${csvHeader}Steins;Gate,VN,Playing,Visual Novel,Active,Ongoing,Japanese,A,1,1,,"{}"\nsteins;gate,vn,Playing,Visual Novel,Active,Ongoing,Japanese,B,1,1,,"{}"\n`,
      ),
    ).rejects.toThrow(/Duplicate work identity/);

    const countBefore = (await services.getLibrarySnapshot()).works.length;
    const applied = await services.applyMediaCsv({
      csvContent: ciCsv,
      selections: [
        {
          title: analysis.conflicts[0].title,
          variant: analysis.conflicts[0].variant,
          reviewToken: analysis.conflicts[0].reviewToken,
          action: "overwrite",
        },
      ],
    });
    expect(applied.overwrittenCount).toBe(1);
    expect((await services.getLibrarySnapshot()).works.length).toBe(countBefore);
  });

  it("supports M6 media upload, Hoshi progress persistence, Continue Immersion, and live telemetry", async () => {
    const services = createMockServices();

    const initialContinue = await services.listContinueImmersion(6);
    expect(initialContinue.length).toBeGreaterThanOrEqual(3);

    const work = await services.createWork({
      title: "魔女の旅々",
      variant: "",
      category: "Reading",
      subcategory: "Light Novel",
      status: "Active",
      trackingStatus: "Ongoing",
      language: "Japanese",
      description: "",
      characterCountTarget: 95000,
      unitCountTarget: 1,
      extraData: {},
      tagUids: [],
    });
    const unit = await services.upsertUnit({
      workUid: work.work.uid,
      unitKind: "volume",
      sortIndex: 1,
      numberLabel: "1",
      title: "魔女の旅々 1",
      characterCount: 95000,
      pageCount: 0,
      durationSeconds: 0,
      trackingStatus: "Not Started",
    });

    const epubPayload = new Uint8Array([80, 75, 3, 4, 1, 2, 3, 4]);
    const uploaded = await services.uploadUnitMediaFile(
      unit.uid,
      "majotabi_01.epub",
      epubPayload,
    );
    expect(uploaded.sourceKind).toBe("managed");
    expect(uploaded.assetKind).toBe("epub");
    expect(uploaded.mediaAssetSha256).toHaveLength(64);

    const saved = await services.saveUnitReaderProgress({
      unitUid: unit.uid,
      markOpened: true,
      autoSetOngoing: true,
      progress: {
        schemaVersion: 1,
        activeSurface: "epub",
        percentComplete: 0,
        epub: {
          bookmark: {
            chapterIndex: 2,
            progress: 0.3,
            characterCount: 28500,
          },
          highlights: [
            {
              id: "hl-test",
              character: 400,
              offset: 2,
              text: "灰の魔女",
              color: "purple",
              createdAt: Date.now(),
            },
          ],
        },
        updatedAt: 0,
      },
    });
    expect(saved.trackingStatus).toBe("Ongoing");

    const afterContinue = await services.listContinueImmersion(8);
    expect(afterContinue[0].unit.uid).toBe(unit.uid);
    expect(afterContinue[0].progress.percentComplete).toBeCloseTo(30);

    const live = await services.ingestReadingEvents([
      {
        workUid: work.work.uid,
        unitUid: unit.uid,
        category: "Reading",
        subcategory: "Light Novel",
        rawText: "旅を続けよう。",
        source: "kyaru:reader",
      },
    ]);
    expect(live.todayTotalCharacters).toBeGreaterThanOrEqual(7);

    const unbound = await services.unbindUnitMedia(unit.uid);
    expect(unbound.mediaAssetUri).toBeNull();
    expect(JSON.parse(unbound.readerProgressJson).epub.highlights).toHaveLength(
      1,
    );
  });
});
