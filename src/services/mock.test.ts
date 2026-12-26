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

  it("supports full backup export/restore, conflict-free sync, and on-demand synced media download", async () => {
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

    // Conflict-free local folder sync lifecycle with media policy & preferences
    const status = await services.updateSyncConfig({
      enabled: true,
      transportKind: "local_folder",
      profileId: "default",
      localFolderPath: "/tmp/kyaru-sync",
      syncCovers: true,
      syncMediaPolicy: "auto_novels_ondemand_manga",
      syncPreferences: true,
      autoSyncIntervalMinutes: 15,
    });
    expect(status.config.localFolderPath).toBe("/tmp/kyaru-sync");
    expect(status.config.syncMediaPolicy).toBe("auto_novels_ondemand_manga");
    expect(status.config.syncPreferences).toBe(true);
    expect(status.state).toBe("clean");

    const connTest = await services.testSyncConnection();
    expect(connTest.ok).toBe(true);

    const runRes = await services.runSync();
    expect(runRes.status.state).toBe("clean");
    expect(runRes.pushedGeneration).toBeGreaterThan(0);

    // Google Drive OAuth & sync lifecycle
    const gdStatus = await services.updateSyncConfig({
      enabled: true,
      transportKind: "google_drive",
      profileId: "default",
      localFolderPath: "",
      syncCovers: false,
      syncMediaPolicy: "auto_all",
      syncPreferences: false,
      autoSyncIntervalMinutes: 15,
    });
    expect(gdStatus.state).toBe("unconfigured");
    expect(gdStatus.googleDrive.connected).toBe(false);
    await expect(services.testSyncConnection()).rejects.toThrow("Google Drive is not connected");

    const started = await services.startGoogleDriveAuth();
    expect(started.authUrl).toContain("oauth2");
    const connected = await services.getSyncStatus();
    expect(connected.googleDrive.connected).toBe(true);
    expect(connected.state).toBe("clean");
    expect(connected.config.syncCovers).toBe(false);
    expect(connected.config.syncMediaPolicy).toBe("auto_all");
    expect(connected.config.syncPreferences).toBe(false);

    expect((await services.testSyncConnection()).ok).toBe(true);
    expect((await services.runSync()).pushedGeneration).toBeGreaterThan(0);

    // On-demand synced media download emits progress ticks and binds the unit
    const progressEvents: number[] = [];
    const unsubscribe = await services.subscribeMediaDownloadProgress((evt) => {
      if (evt.unitUid === "unit-yt-1") {
        progressEvents.push(evt.bytesTransferred);
      }
    });
    const downloaded = await services.downloadSyncedUnitMedia("unit-yt-1");
    unsubscribe();
    expect(downloaded.unitUid).toBe("unit-yt-1");
    expect(downloaded.mediaAssetUri).toMatch(/^managed:\/\/[a-f0-9]+\.cbz$/);
    expect(downloaded.mokuroAssetUri).toMatch(/^managed:\/\/.*\.mokuro$/);
    expect(downloaded.bytesDownloaded).toBeGreaterThan(0);
    expect(progressEvents.length).toBeGreaterThanOrEqual(2);
    expect(progressEvents[progressEvents.length - 1]).toBe(downloaded.bytesDownloaded);

    const shelfAfter = await services.getReadingBookshelf();
    const yotsuba = shelfAfter.find((w) => w.uid === "work-yotsuba");
    const yt1 = yotsuba?.units.find((u) => u.uid === "unit-yt-1");
    expect(yt1?.isBound).toBe(true);
    expect(yt1?.cloudAvailable).toBe(false);

    const disconnected = await services.disconnectGoogleDrive();
    expect(disconnected.googleDrive.connected).toBe(false);
    expect(disconnected.state).toBe("unconfigured");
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

  it("opens seeded Bookworm EPUB, loads chapters, excludes furigana from counts, and searches text", async () => {
    const services = createMockServices();
    const manifest = await services.openUnitEpub("unit-bw-3");

    expect(manifest.title).toContain("本好きの下剋上");
    expect(manifest.direction).toBe("rtl");
    expect(manifest.spine).toHaveLength(5);
    expect(manifest.totalChars).toBeGreaterThan(200);
    expect(manifest.toc.length).toBeGreaterThanOrEqual(5);

    const ch0 = await services.loadUnitEpubChapter("unit-bw-3", 0);
    expect(ch0.bodyHtml).toContain("<ruby>");
    expect(ch0.bodyHtml).not.toContain("<script");
    // Furigana "あき" / "さぎょうば" inside <rt> must not inflate countable chapter chars
    expect(ch0.bodyHtml).toContain("作業場");
    expect(ch0.charCount).toBe(manifest.spine[0].charCount);

    const ch4 = await services.loadUnitEpubChapter("unit-bw-3", 4);
    expect(ch4.cumulativeCharStart).toBe(manifest.spine[4].cumulativeCharStart);
    expect(ch4.bodyHtml).toContain("洗礼式");

    const hits = await services.searchUnitEpub("unit-bw-3", "植物紙");
    expect(hits.length).toBeGreaterThanOrEqual(2);
    expect(hits[0].chapterIndex).toBe(0);
    expect(hits[0].matchText).toBe("植物紙");

    const currentCfg = await services.getTelemetryConfig();
    expect(currentCfg.config.epubStripPublisherTags).toBe(true);
    expect(manifest.strippedTags.length).toBeGreaterThan(0);

    await services.updateTelemetryConfig({
      ...currentCfg.config,
      epubStripPublisherTags: false,
    });
    const rawManifest = await services.openUnitEpub("unit-bw-3");
    expect(rawManifest.title).toContain("TOブックス");
    expect(rawManifest.strippedTags).toEqual([]);
  });

  it("inspects and imports uploaded EPUB files with stripped tags and series grouping", async () => {
    const services = createMockServices();
    const buildStoredZip = (entries: Array<{ name: string; data: Uint8Array }>): Uint8Array => {
      const enc = new TextEncoder();
      const crcTable = new Uint32Array(256);
      for (let i = 0; i < 256; i += 1) {
        let c = i;
        for (let k = 0; k < 8; k += 1) {
          c = (c & 1) ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
        }
        crcTable[i] = c >>> 0;
      }
      const crc32 = (buf: Uint8Array): number => {
        let c = 0xffffffff;
        for (const b of buf) {
          c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8);
        }
        return (c ^ 0xffffffff) >>> 0;
      };

      const localChunks: Uint8Array[] = [];
      const cdChunks: Uint8Array[] = [];
      let offset = 0;
      for (const entry of entries) {
        const nameBytes = enc.encode(entry.name);
        const crc = crc32(entry.data);
        const local = new Uint8Array(30 + nameBytes.length);
        const lv = new DataView(local.buffer);
        lv.setUint32(0, 0x04034b50, true);
        lv.setUint16(4, 20, true);
        lv.setUint16(8, 0, true);
        lv.setUint32(14, crc, true);
        lv.setUint32(18, entry.data.length, true);
        lv.setUint32(22, entry.data.length, true);
        lv.setUint16(26, nameBytes.length, true);
        local.set(nameBytes, 30);

        const cd = new Uint8Array(46 + nameBytes.length);
        const cv = new DataView(cd.buffer);
        cv.setUint32(0, 0x02014b50, true);
        cv.setUint16(4, 20, true);
        cv.setUint16(6, 20, true);
        cv.setUint32(16, crc, true);
        cv.setUint32(20, entry.data.length, true);
        cv.setUint32(24, entry.data.length, true);
        cv.setUint16(28, nameBytes.length, true);
        cv.setUint32(42, offset, true);
        cd.set(nameBytes, 46);

        localChunks.push(local, entry.data);
        cdChunks.push(cd);
        offset += local.length + entry.data.length;
      }
      const cdSize = cdChunks.reduce((acc, b) => acc + b.length, 0);
      const eocd = new Uint8Array(22);
      const ev = new DataView(eocd.buffer);
      ev.setUint32(0, 0x06054b50, true);
      ev.setUint16(8, entries.length, true);
      ev.setUint16(10, entries.length, true);
      ev.setUint32(12, cdSize, true);
      ev.setUint32(16, offset, true);

      const all = new Uint8Array(offset + cdSize + eocd.length);
      let cursor = 0;
      for (const b of [...localChunks, ...cdChunks, eocd]) {
        all.set(b, cursor);
        cursor += b.length;
      }
      return all;
    };

    const enc = new TextEncoder();
    const epubBytes = buildStoredZip([
      {
        name: "META-INF/container.xml",
        data: enc.encode(
          '<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>',
        ),
      },
      {
        name: "content.opf",
        data: enc.encode(
          '<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>魔法の料理店 第1巻【電子特典付き】 (GA文庫)</dc:title><dc:language>ja</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>',
        ),
      },
      {
        name: "ch1.xhtml",
        data: enc.encode(
          '<html xmlns="http://www.w3.org/1999/xhtml"><body><p>おいしいスープを作る。</p></body></html>',
        ),
      },
    ]);

    const file = new File([epubBytes as BlobPart], "料理店1【電子特典付き】.epub", {
      type: "application/epub+zip",
    });
    const preview = await services.inspectUploadedEpubFile(file);
    expect(preview.rawTitle).toBe("魔法の料理店 第1巻【電子特典付き】 (GA文庫)");
    expect(preview.cleanedTitle).toBe("魔法の料理店 第1巻");
    expect(preview.strippedTags).toEqual(["【電子特典付き】", "(GA文庫)"]);
    expect(preview.suggestedWorkTitle).toBe("魔法の料理店");
    expect(preview.suggestedNumberLabel).toBe("1");

    const imported = await services.importUploadedEpubFile(file);
    expect(imported.createdWork).toBe(true);
    expect(imported.work.work.title).toBe("魔法の料理店");
    expect(imported.unit.title).toBe("魔法の料理店 第1巻");
    expect(imported.unit.characterCount).toBe(11);
  });

  it("stores split kyaru:epub sentences and deduplicates duplicate (source, externalLineId) events", async () => {
    const services = createMockServices();
    const before = await services.getLiveStats();

    const first = await services.ingestReadingEvents([
      {
        workUid: "work-bookworm",
        unitUid: "unit-bw-3",
        category: "Reading",
        subcategory: "Light Novel",
        rawText: "植物紙の試作を始める。",
        pagesDelta: 1,
        source: "kyaru:epub",
        externalLineId: "unit-bw-3:ch0:0",
        timestampMs: 1_700_000_000_000,
      },
      {
        workUid: "work-bookworm",
        unitUid: "unit-bw-3",
        category: "Reading",
        subcategory: "Light Novel",
        rawText: "　次は洗礼式だ！",
        pagesDelta: 0,
        source: "kyaru:epub",
        externalLineId: "unit-bw-3:ch0:11",
        timestampMs: 1_700_000_005_000,
      },
    ]);

    // 11 + 7 = 18 countable non-whitespace chars
    expect(first.todayTotalCharacters).toBe(before.todayTotalCharacters + 18);

    const stored = await services.searchSentences({
      workUid: "work-bookworm",
      unitUid: "unit-bw-3",
    });
    const epubItems = stored.items.filter((s) => s.source === "kyaru:epub");
    expect(epubItems).toHaveLength(2);
    expect(epubItems.map((s) => s.rawText)).toEqual([
      "　次は洗礼式だ！",
      "植物紙の試作を始める。",
    ]);
    expect(epubItems[0].cleanedCharCount).toBe(7);
    expect(epubItems[1].cleanedCharCount).toBe(11);
    expect(epubItems[0].readabilityBucket).toBe("untokenized");

    // Re-submitting the same (source, externalLineId) must be idempotent
    const afterDup = await services.ingestReadingEvents([
      {
        workUid: "work-bookworm",
        unitUid: "unit-bw-3",
        category: "Reading",
        subcategory: "Light Novel",
        rawText: "植物紙の試作を始める。",
        pagesDelta: 1,
        source: "kyaru:epub",
        externalLineId: "unit-bw-3:ch0:0",
        timestampMs: 1_700_000_010_000,
      },
    ]);
    expect(afterDup.todayTotalCharacters).toBe(first.todayTotalCharacters);
    const storedAfterDup = await services.searchSentences({
      workUid: "work-bookworm",
      unitUid: "unit-bw-3",
    });
    expect(
      storedAfterDup.items.filter((s) => s.source === "kyaru:epub"),
    ).toHaveLength(2);
  });

  it("supports WorkSummary activity metrics, library prefs, cover upload validation, and work sessions", async () => {
    const services = createMockServices();
    const snap = await services.getLibrarySnapshot({ includeArchived: true });
    const loggedWork = snap.works.find((w) => w.sessionCount > 0)!;
    expect(loggedWork).toBeTruthy();
    expect(loggedWork.firstActivityDate).toBeTruthy();
    expect(loggedWork.lastActivityDate).toBeTruthy();
    expect(loggedWork.loggedSeconds).toBeGreaterThan(0);

    const workSessions = await services.listWorkSessions(loggedWork.uid, 5);
    expect(workSessions.length).toBeGreaterThan(0);
    expect(workSessions.every((s) => s.workUid === loggedWork.uid)).toBe(true);

    const savedPrefs = await services.saveLibraryPreferences({
      viewMode: "poster",
      gridZoom: 200,
      includeArchived: true,
      groupByCategory: true,
      sortConfig: null,
    });
    expect(savedPrefs.gridZoom).toBe(150);
    expect(savedPrefs.viewMode).toBe("poster");
    const loadedPrefs = await services.getLibraryPreferences();
    expect(loadedPrefs).toEqual(savedPrefs);

    const pngHeader = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    const sha = await services.uploadCoverBytes(pngHeader);
    expect(sha).toBeTruthy();
    const loadedCover = await services.loadCoverUrl(sha);
    expect(loadedCover?.startsWith("data:image/png;base64,")).toBe(true);

    await expect(
      services.uploadCoverBytes(new TextEncoder().encode("<html>bad</html>")),
    ).rejects.toThrow(/Unsupported or invalid image format/);
  });

  it("returns only bound active Reading EPUB/Manga works from getReadingBookshelf without telemetry fields", async () => {
    const services = createMockServices();
    const shelf = await services.getReadingBookshelf();
    const titles = shelf.map((w) => w.title);

    expect(titles).toContain("本好きの下剋上");
    expect(titles).toContain("よつばと!");
    expect(titles).not.toContain("葬送のフリーレン");
    expect(titles).not.toContain("ゆる言語学ラジオ");
    expect(titles).not.toContain("STEINS;GATE");
    expect(titles).not.toContain("ペルソナ5 ザ・ロイヤル");

    for (const work of shelf) {
      expect(work.boundUnitCount).toBeGreaterThanOrEqual(1);
      expect(Object.keys(work)).not.toContain("loggedSeconds");
      expect(Object.keys(work)).not.toContain("totalCharacters");
      expect(Object.keys(work)).not.toContain("sessionCount");
    }
  });

  it("supports seeded Mokuro manga manifest, search, CBZ import, and sidecar attach/detach", async () => {
    const services = createMockServices();

    const manifest = await services.openUnitManga("unit-yt-2");
    expect(manifest.pageCount).toBe(6);
    expect(manifest.hasMokuro).toBe(true);
    expect(manifest.totalChars).toBeGreaterThan(0);

    const hits = await services.searchUnitManga("unit-yt-2", "アイス", 20);
    expect(hits.length).toBeGreaterThan(0);

    // Build minimal uncompressed stored ZIP (.cbz) with two 1x1 PNG entries
    const crcTable = new Uint32Array(256);
    for (let i = 0; i < 256; i++) {
      let c = i;
      for (let k = 0; k < 8; k++) c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
      crcTable[i] = c >>> 0;
    }
    const crc32 = (data: Uint8Array) => {
      let c = 0xffffffff;
      for (let i = 0; i < data.length; i++) c = crcTable[(c ^ data[i]) & 0xff] ^ (c >>> 8);
      return (c ^ 0xffffffff) >>> 0;
    };
    const tinyPng = new Uint8Array([
      0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d,
      0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
      0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00,
      0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
      0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49,
      0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ]);
    const buildStoredZip = (entries: Array<[string, Uint8Array]>) => {
      const enc = new TextEncoder();
      const parts: Uint8Array[] = [];
      const central: Uint8Array[] = [];
      let offset = 0;
      for (const [name, data] of entries) {
        const nameBytes = enc.encode(name);
        const crc = crc32(data);
        const lfh = new Uint8Array(30 + nameBytes.length);
        const lv = new DataView(lfh.buffer);
        lv.setUint32(0, 0x04034b50, true);
        lv.setUint16(4, 20, true);
        lv.setUint16(8, 0, true);
        lv.setUint32(14, crc, true);
        lv.setUint32(18, data.length, true);
        lv.setUint32(22, data.length, true);
        lv.setUint16(26, nameBytes.length, true);
        lfh.set(nameBytes, 30);
        parts.push(lfh, data);

        const cdh = new Uint8Array(46 + nameBytes.length);
        const cv = new DataView(cdh.buffer);
        cv.setUint32(0, 0x02014b50, true);
        cv.setUint16(4, 20, true);
        cv.setUint16(6, 20, true);
        cv.setUint16(10, 0, true);
        cv.setUint32(16, crc, true);
        cv.setUint32(20, data.length, true);
        cv.setUint32(24, data.length, true);
        cv.setUint16(28, nameBytes.length, true);
        cv.setUint32(42, offset, true);
        cdh.set(nameBytes, 46);
        central.push(cdh);
        offset += lfh.length + data.length;
      }
      const cdSize = central.reduce((sum, b) => sum + b.length, 0);
      const eocd = new Uint8Array(22);
      const ev = new DataView(eocd.buffer);
      ev.setUint32(0, 0x06054b50, true);
      ev.setUint16(8, entries.length, true);
      ev.setUint16(10, entries.length, true);
      ev.setUint32(12, cdSize, true);
      ev.setUint32(16, offset, true);
      const all = [...parts, ...central, eocd];
      const total = all.reduce((sum, b) => sum + b.length, 0);
      const out = new Uint8Array(total);
      let pos = 0;
      for (const b of all) {
        out.set(b, pos);
        pos += b.length;
      }
      return out;
    };

    const cbzBytes = buildStoredZip([
      ["001.png", tinyPng],
      ["002.png", tinyPng],
    ]);
    const cbzFile = new File([cbzBytes], "テスト漫画 1.cbz", {
      type: "application/zip",
    });

    const preview = await services.inspectUploadedMangaFile(cbzFile);
    expect(preview.pageCount).toBe(2);
    expect(preview.hasMokuro).toBe(false);

    const imported = await services.importUploadedMangaFile(cbzFile, {
      workTitle: "テスト漫画",
      subcategory: "Manga",
      numberLabel: "1",
    });
    expect(imported.createdWork).toBe(true);
    expect(imported.manifest.pageCount).toBe(2);

    const mokuroFile = new File(
      [
        JSON.stringify({
          title: "テスト漫画",
          volume: "1",
          pages: [
            {
              img_path: "001.png",
              img_width: 1,
              img_height: 1,
              blocks: [{ box: [0, 0, 1, 1], vertical: true, lines: ["こんにちは"] }],
            },
          ],
        }),
      ],
      "テスト漫画 1.mokuro",
      { type: "application/json" },
    );

    const attached = await services.attachUnitUploadedMokuro(
      imported.unit.uid,
      mokuroFile,
    );
    expect(attached.hasMokuro).toBe(true);
    expect(attached.mokuroSource).toBe("attached");

    const detached = await services.detachUnitMokuro(imported.unit.uid);
    expect(detached.hasMokuro).toBe(false);
    expect(detached.mokuroSource).toBe("none");
  });

  it("supports Kyaru Connect host ticket, URI/PIN pairing, LAN discovery, sync, host switching, video download, and remote dictionary lookup", async () => {
    const services = createMockServices();

    // Enable Host mode and mint a 5-min pairing ticket
    const hostStatus = await services.updateConnectConfig({
      role: "host",
      deviceName: "Meiya PC",
      hostPort: 19640,
    });
    expect(hostStatus.hostRunning).toBe(true);
    expect(hostStatus.hostBindAddr).toBe("[::]:19640");

    const ticket = await services.createConnectPairingTicket();
    expect(ticket.pairingUri.startsWith("kyaru://pair?")).toBe(true);
    expect(ticket.expiresAtMs).toBeGreaterThan(Date.now());

    // Pair as Client using the minted URI
    const paired = await services.pairConnectWithUri({
      pairingUri: ticket.pairingUri,
    });
    expect(paired.deviceName).toBe("Meiya PC");

    const clientStatus = await services.getConnectStatus();
    expect(clientStatus.config.role).toBe("client");
    expect(clientStatus.activeHost?.hostId).toBe(paired.hostId);
    expect(clientStatus.hostReachable).toBe(true);

    // Run sync & remote dictionary lookup
    const syncRes = await services.runConnectSyncNow("resume");
    expect(syncRes.pushedGeneration).toBeGreaterThanOrEqual(1);

    const dictRes = await services.lookupConnectHostDictionary("勉強", 16);
    expect(dictRes.entries.length).toBeGreaterThan(0);

    // Discover LAN hosts & request PIN pairing for a remote URL
    const discovered = await services.discoverConnectLanHosts();
    expect(discovered.length).toBeGreaterThan(0);

    const pinReq = await services.requestConnectPairing({
      hostUrl: "https://100.64.0.99:19640",
    });
    expect(pinReq.requiresPin).toBe(true);

    const secondHost = await services.completeConnectPinPairing({
      hostUrl: "https://100.64.0.99:19640",
      requestId: pinReq.requestId,
      pin: "482910",
    });
    expect(secondHost.activeRouteTier).toBe("overlay");

    // Switch back to first host and remove second host
    const switched = await services.switchConnectHost(paired.hostId);
    expect(switched.activeHost?.hostId).toBe(paired.hostId);

    const afterRemove = await services.removeConnectHost(secondHost.hostId);
    expect(
      afterRemove.savedHosts.some((h) => h.hostId === secondHost.hostId),
    ).toBe(false);

    // Video download emits progress and returns managed URI
    const progressEvents: number[] = [];
    const unsub = await services.subscribeMediaDownloadProgress((p) => {
      progressEvents.push(p.bytesTransferred);
    });
    const dl = await services.downloadConnectVideo("unit-connect-ep1");
    unsub();
    expect(dl.mediaAssetUri).toContain("managed://connect-unit-connect-ep1");
    expect(progressEvents.length).toBeGreaterThanOrEqual(2);
  });

  it("exposes kind and pickLocalFile and resolves cleanly with or without options", async () => {
    const services = createMockServices();
    expect(services.kind).toBe("mock");
    expect(typeof services.pickLocalFile).toBe("function");
    await expect(services.pickLocalFile()).resolves.toBeNull();
    await expect(
      services.pickLocalFile({
        title: "Select EPUB",
        filters: [{ name: "EPUB Books", extensions: ["epub"] }],
      }),
    ).resolves.toBeNull();

    const fetchMock = vi.fn().mockRejectedValue(new Error("ECONNREFUSED"));
    const autoServices = createAutoWebServices({
      fetchImpl: fetchMock as unknown as typeof fetch,
    });
    expect(autoServices.kind).toBe("web");
    await expect(
      autoServices.pickLocalFile({
        title: "Select Subtitle",
        filters: [{ name: "Subtitles", extensions: ["srt", "ass", "vtt"] }],
      }),
    ).resolves.toBeNull();
    expect(autoServices.kind).toBe("mock");
  });
});
