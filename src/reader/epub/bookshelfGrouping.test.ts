import { describe, expect, it } from "vitest";
import {
  deduplicateVolumeLabels,
  detectBookshelfGrouping,
  extractSeriesStem,
} from "./bookshelfGrouping";

describe("extractSeriesStem", () => {
  it("strips Japanese trailing numbers, kanji volumes, and part markers", () => {
    expect(extractSeriesStem("無職転生 1")).toEqual({
      stem: "無職転生",
      volumeLabel: "1",
    });
    expect(extractSeriesStem("無職転生 02")).toEqual({
      stem: "無職転生",
      volumeLabel: "2",
    });
    expect(extractSeriesStem("リゼロ 第一巻")).toEqual({
      stem: "リゼロ",
      volumeLabel: "1",
    });
    expect(extractSeriesStem("リゼロ 第十二巻")).toEqual({
      stem: "リゼロ",
      volumeLabel: "12",
    });
    expect(extractSeriesStem("転生したらスライムだった件 第1巻")).toEqual({
      stem: "転生したらスライムだった件",
      volumeLabel: "1",
    });
    expect(extractSeriesStem("本好きの下剋上 上")).toEqual({
      stem: "本好きの下剋上",
      volumeLabel: "上",
    });
    expect(extractSeriesStem("本好きの下剋上 下")).toEqual({
      stem: "本好きの下剋上",
      volumeLabel: "下",
    });
    expect(extractSeriesStem("物語シリーズ 前編")).toEqual({
      stem: "物語シリーズ",
      volumeLabel: "前編",
    });
    expect(extractSeriesStem("物語シリーズ 後編")).toEqual({
      stem: "物語シリーズ",
      volumeLabel: "後編",
    });
    expect(extractSeriesStem("とある魔術の禁書目録（1）")).toEqual({
      stem: "とある魔術の禁書目録",
      volumeLabel: "1",
    });
  });

  it("strips English/Latin volume markers, embedded subtitles, and trailing separators", () => {
    expect(extractSeriesStem("Spice and Wolf Vol. 1")).toEqual({
      stem: "Spice and Wolf",
      volumeLabel: "1",
    });
    expect(extractSeriesStem("Spice and Wolf Volume 02")).toEqual({
      stem: "Spice and Wolf",
      volumeLabel: "2",
    });
    expect(extractSeriesStem("Spice and Wolf v3")).toEqual({
      stem: "Spice and Wolf",
      volumeLabel: "3",
    });
    expect(extractSeriesStem("Spice and Wolf #4")).toEqual({
      stem: "Spice and Wolf",
      volumeLabel: "4",
    });
    expect(extractSeriesStem("Overlord (2)")).toEqual({
      stem: "Overlord",
      volumeLabel: "2",
    });
    expect(
      extractSeriesStem("Spice and Wolf - Vol. 1: Merchant Meets the Wise Wolf"),
    ).toEqual({
      stem: "Spice and Wolf",
      volumeLabel: "1",
    });
    expect(extractSeriesStem("無職転生：第1巻 — 異世界行ったら本気だす")).toEqual({
      stem: "無職転生",
      volumeLabel: "1",
    });
  });

  it("preserves standalone titles without falsely stripping characters like trailing 上 or years", () => {
    expect(extractSeriesStem("本好きの下剋上")).toEqual({
      stem: "本好きの下剋上",
      volumeLabel: null,
    });
    expect(extractSeriesStem("人間失格")).toEqual({
      stem: "人間失格",
      volumeLabel: null,
    });
    expect(extractSeriesStem("1984")).toEqual({
      stem: "1984",
      volumeLabel: null,
    });
    expect(extractSeriesStem("Re:Zero Vol. 1")).toEqual({
      stem: "Re:Zero",
      volumeLabel: "1",
    });
    expect(extractSeriesStem("無職転生 ～異世界行ったら本気だす～ 1")).toEqual({
      stem: "無職転生 ～異世界行ったら本気だす～",
      volumeLabel: "1",
    });
  });
});

describe("detectBookshelfGrouping", () => {
  it("groups Japanese numbered LNs into one bookshelf", () => {
    const res = detectBookshelfGrouping([
      {
        title: "無職転生 1",
        suggestedWorkTitle: "無職転生",
        suggestedNumberLabel: "1",
        matchedWorkUid: null,
      },
      {
        title: "無職転生 2",
        suggestedWorkTitle: "無職転生",
        suggestedNumberLabel: "2",
        matchedWorkUid: null,
      },
    ]);

    expect(res).toEqual({
      isSimilar: true,
      suggestedBookshelfName: "無職転生",
      matchedWorkUid: null,
      volumeLabels: ["1", "2"],
    });
  });

  it("groups Japanese kanji-numbered volumes cleanly", () => {
    const res = detectBookshelfGrouping([
      {
        title: "リゼロ 第一巻",
        suggestedWorkTitle: "リゼロ 第一巻",
        suggestedNumberLabel: "1",
        matchedWorkUid: null,
      },
      {
        title: "リゼロ 第二巻",
        suggestedWorkTitle: "リゼロ 第二巻",
        suggestedNumberLabel: "1",
        matchedWorkUid: null,
      },
    ]);

    expect(res).toEqual({
      isSimilar: true,
      suggestedBookshelfName: "リゼロ",
      matchedWorkUid: null,
      volumeLabels: ["1", "2"],
    });
  });

  it("groups 上/下 volumes while preserving 上 and 下 labels", () => {
    const res = detectBookshelfGrouping([
      {
        title: "本好きの下剋上 上",
        suggestedWorkTitle: "本好きの下剋上",
        suggestedNumberLabel: "上",
        matchedWorkUid: null,
      },
      {
        title: "本好きの下剋上 下",
        suggestedWorkTitle: "本好きの下剋上",
        suggestedNumberLabel: "下",
        matchedWorkUid: null,
      },
    ]);

    expect(res).toEqual({
      isSimilar: true,
      suggestedBookshelfName: "本好きの下剋上",
      matchedWorkUid: null,
      volumeLabels: ["上", "下"],
    });
  });

  it("groups English Vol. series even with differing subtitles", () => {
    const res = detectBookshelfGrouping([
      {
        title: "Spice and Wolf Vol. 1",
        suggestedWorkTitle: "Spice and Wolf",
        suggestedNumberLabel: "1",
        matchedWorkUid: null,
      },
      {
        title: "Spice and Wolf Vol. 2",
        suggestedWorkTitle: "Spice and Wolf",
        suggestedNumberLabel: "2",
        matchedWorkUid: null,
      },
    ]);

    expect(res).toEqual({
      isSimilar: true,
      suggestedBookshelfName: "Spice and Wolf",
      matchedWorkUid: null,
      volumeLabels: ["1", "2"],
    });
  });

  it("detects similarity via non-trivial common prefix and infers volume labels", () => {
    const res = detectBookshelfGrouping([
      {
        title: "本好きの下剋上 第一部 兵士の娘",
        suggestedWorkTitle: "本好きの下剋上 第一部 兵士の娘",
        suggestedNumberLabel: "1",
        matchedWorkUid: null,
      },
      {
        title: "本好きの下剋上 第二部 神殿の巫女見習い",
        suggestedWorkTitle: "本好きの下剋上 第二部 神殿の巫女見習い",
        suggestedNumberLabel: "1",
        matchedWorkUid: null,
      },
    ]);

    expect(res.isSimilar).toBe(true);
    expect(res.suggestedBookshelfName).toBe("本好きの下剋上");
    expect(res.volumeLabels).toEqual(["1", "2"]);
  });

  it("detects similarity when items match the same existing work UID", () => {
    const res = detectBookshelfGrouping([
      {
        title: "Prologue Arc",
        suggestedWorkTitle: "Prologue Arc",
        suggestedNumberLabel: "1",
        matchedWorkUid: "work-bookworm",
      },
      {
        title: "Epilogue Arc",
        suggestedWorkTitle: "Epilogue Arc",
        suggestedNumberLabel: "1",
        matchedWorkUid: "work-bookworm",
      },
    ]);

    expect(res.isSimilar).toBe(true);
    expect(res.matchedWorkUid).toBe("work-bookworm");
    expect(res.volumeLabels).toEqual(["1", "2"]);
  });

  it("returns isSimilar=false for unrelated books while still suggesting a default bookshelf name", () => {
    const jpUnrelated = detectBookshelfGrouping([
      {
        title: "人間失格",
        suggestedWorkTitle: "人間失格",
        suggestedNumberLabel: "1",
        matchedWorkUid: null,
      },
      {
        title: "走れメロス",
        suggestedWorkTitle: "走れメロス",
        suggestedNumberLabel: "1",
        matchedWorkUid: null,
      },
    ]);

    expect(jpUnrelated.isSimilar).toBe(false);
    expect(jpUnrelated.suggestedBookshelfName).toBe("人間失格");
    expect(jpUnrelated.matchedWorkUid).toBeNull();
    expect(jpUnrelated.volumeLabels).toEqual(["1", "2"]);

    const enUnrelated = detectBookshelfGrouping([
      {
        title: "The Great Gatsby",
        suggestedWorkTitle: "The Great Gatsby",
        suggestedNumberLabel: "1",
        matchedWorkUid: null,
      },
      {
        title: "The Catcher in the Rye",
        suggestedWorkTitle: "The Catcher in the Rye",
        suggestedNumberLabel: "1",
        matchedWorkUid: null,
      },
    ]);

    expect(enUnrelated.isSimilar).toBe(false);
    expect(enUnrelated.suggestedBookshelfName).toBe("The Great Gatsby");
  });
});

describe("deduplicateVolumeLabels", () => {
  it("deduplicates colliding or blank labels sequentially while respecting reserved labels", () => {
    expect(deduplicateVolumeLabels(["1", "1", "1"])).toEqual(["1", "2", "3"]);
    expect(deduplicateVolumeLabels(["上", "下"])).toEqual(["上", "下"]);
    expect(deduplicateVolumeLabels(["", null, "1"])).toEqual(["1", "2", "3"]);
    expect(deduplicateVolumeLabels(["1", "2"], ["1"])).toEqual(["2", "3"]);
  });
});
