import { describe, expect, it } from "vitest";
import {
  cleanEpubTitle,
  DEFAULT_EPUB_STRIP_OPTIONS,
  deriveWorkAndUnitFromTitle,
} from "./publisherTagStripper";

describe("publisherTagStripper", () => {
  it("strips publisher, imprint, store, and bonus bracketed tags while keeping title text", () => {
    const r1 = cleanEpubTitle(
      "転生したらスライムだった件 第12巻【電子特典付き】",
      null,
      DEFAULT_EPUB_STRIP_OPTIONS,
    );
    expect(r1.cleaned).toBe("転生したらスライムだった件 第12巻");
    expect(r1.strippedTags).toEqual(["【電子特典付き】"]);

    const r2 = cleanEpubTitle(
      "青春ブタ野郎はバニーガール先輩の夢を見ない (電撃文庫)",
      null,
      DEFAULT_EPUB_STRIP_OPTIONS,
    );
    expect(r2.cleaned).toBe("青春ブタ野郎はバニーガール先輩の夢を見ない");
    expect(r2.strippedTags).toEqual(["(電撃文庫)"]);

    const r3 = cleanEpubTitle(
      "【電子版限定特典付き】異世界迷宮でハーレムを 1 [ヒーロー文庫]",
      null,
      DEFAULT_EPUB_STRIP_OPTIONS,
    );
    expect(r3.cleaned).toBe("異世界迷宮でハーレムを 1");
    expect(r3.strippedTags).toEqual(["【電子版限定特典付き】", "[ヒーロー文庫]"]);

    const r4 = cleanEpubTitle(
      "魔法使いの嫁\u3000（ＫＡＤＯＫＡＷＡ）",
      null,
      DEFAULT_EPUB_STRIP_OPTIONS,
    );
    expect(r4.cleaned).toBe("魔法使いの嫁");
  });

  it("preserves legitimate bracketed titles and volume labels", () => {
    const narou = cleanEpubTitle(
      "【悲報】お嬢様系底辺ダンジョン配信者 (1)",
      null,
      DEFAULT_EPUB_STRIP_OPTIONS,
    );
    expect(narou.cleaned).toBe("【悲報】お嬢様系底辺ダンジョン配信者 (1)");
    expect(narou.strippedTags).toEqual([]);

    const part = cleanEpubTitle(
      "物語シリーズ (上)",
      null,
      DEFAULT_EPUB_STRIP_OPTIONS,
    );
    expect(part.cleaned).toBe("物語シリーズ (上)");
    expect(part.strippedTags).toEqual([]);
  });

  it("supports OPF dc:publisher matching, custom regex/literals, disable flag, and empty fallback", () => {
    const pubMatched = cleanEpubTitle(
      "マイナー作品 [インディーズ出版社X]",
      "株式会社インディーズ出版社X",
      DEFAULT_EPUB_STRIP_OPTIONS,
    );
    expect(pubMatched.cleaned).toBe("マイナー作品");
    expect(pubMatched.strippedTags).toEqual(["[インディーズ出版社X]"]);

    const custom = cleanEpubTitle("作品名【特別小冊子】 [MyStore-42]", null, {
      enabled: true,
      customPatterns: ["特別小冊子", "/\\s*\\[MyStore-\\d+\\]/"],
    });
    expect(custom.cleaned).toBe("作品名");
    expect(custom.strippedTags).toHaveLength(2);

    const disabled = cleanEpubTitle("作品名 (電撃文庫)", null, {
      enabled: false,
      customPatterns: [],
    });
    expect(disabled.cleaned).toBe("作品名 (電撃文庫)");
    expect(disabled.strippedTags).toEqual([]);

    const allTags = cleanEpubTitle(
      "【電子特典付き】",
      null,
      DEFAULT_EPUB_STRIP_OPTIONS,
    );
    expect(allTags.cleaned).toBe("【電子特典付き】");
    expect(allTags.strippedTags).toEqual([]);
  });

  it("derives work title and unit metadata from cleaned titles and OPF series tags", () => {
    const d1 = deriveWorkAndUnitFromTitle(
      "異世界食堂 第12巻",
      null,
      null,
      "file.epub",
    );
    expect(d1.suggestedWorkTitle).toBe("異世界食堂");
    expect(d1.suggestedNumberLabel).toBe("12");
    expect(d1.suggestedUnitKind).toBe("volume");

    const d2 = deriveWorkAndUnitFromTitle(
      "無職転生 10",
      null,
      null,
      "file.epub",
    );
    expect(d2.suggestedWorkTitle).toBe("無職転生");
    expect(d2.suggestedNumberLabel).toBe("10");

    const d3 = deriveWorkAndUnitFromTitle(
      "サブタイトル",
      "本好きの下剋上 (TOブックス)",
      "4.0",
      "file.epub",
    );
    expect(d3.suggestedWorkTitle).toBe("本好きの下剋上");
    expect(d3.suggestedNumberLabel).toBe("4");
  });
});
