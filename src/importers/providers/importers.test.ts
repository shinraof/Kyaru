import { describe, expect, it, vi } from "vitest";
import { parseAniListDetailJson, parseAniListSearchJson } from "./anilist";
import { parseBackloggdDetailHtml } from "./backloggd";
import { parseBookmeterDetailHtml, parseBookmeterSearchHtml } from "./bookmeter";
import { DMM_HEADERS, dmmProvider, parseDmmDetailHtml } from "./dmm";
import { parseJitenDetailResponse, parseJitenSearchJson } from "./jiten";
import {
  parseVndbDetailJson,
  parseVndbSearchJson,
  sanitizeVndbBbcode,
} from "./vndb";

describe("Metadata importers (6 providers)", () => {
  it("Jiten: parses search, parentDeckId entireSeries fallback, and child-volume unit scaffolding", () => {
    const searchHits = parseJitenSearchJson(
      JSON.stringify({
        data: [
          {
            deckId: 42,
            originalTitle: "本好きの下剋上 1",
            mediaType: 4,
            characterCount: 110000,
            difficulty: 3.4,
            coverName: "42/cover.jpg",
          },
        ],
      }),
    );
    expect(searchHits).toHaveLength(1);
    expect(searchHits[0].coverUrl).toBe("https://cdn.jiten.moe/42/cover.jpg");

    const childDetail = JSON.stringify({
      data: {
        mainDeck: {
          deckId: 101,
          parentDeckId: 100,
          originalTitle: "本好きの下剋上 第一部",
          mediaType: "Novel",
          characterCount: 320000,
          uniqueWordCount: 8400,
          uniqueKanjiCount: 1850,
        },
        subDecks: [
          {
            deckId: 102,
            originalTitle: "兵士の娘 1",
            characterCount: 105000,
            difficulty: 3.2,
          },
          {
            deckId: 103,
            originalTitle: "兵士の娘 2",
            characterCount: 112000,
            difficulty: 3.5,
          },
        ],
      },
    });
    const parentDetail = JSON.stringify({
      data: {
        mainDeck: {
          deckId: 100,
          description: "<p>Series synopsis from parent deck</p>",
          coverName: "100/series.jpg",
          difficulty: 3.3,
          releaseDate: "2015-01-25T00:00:00Z",
        },
      },
    });

    const meta = parseJitenDetailResponse(childDetail, parentDetail);
    expect(meta.description).toBe("Series synopsis from parent deck");
    expect(meta.coverUrl).toBe("https://cdn.jiten.moe/100/series.jpg");
    expect(meta.fieldSources.description).toBe("entireSeries");
    expect(meta.fieldSources.cover).toBe("entireSeries");
    expect(meta.fieldSources["extra:Jiten Difficulty"]).toBe("entireSeries");
    expect(meta.units).toHaveLength(2);
    expect(meta.units[0]).toMatchObject({
      unitKind: "volume",
      sortIndex: 1,
      numberLabel: "1",
      title: "兵士の娘 1",
      characterCount: 105000,
    });
    expect(meta.extraData["Source (Jiten)"]).toBe(
      "https://jiten.moe/decks/media/101",
    );
  });

  it("AniList: maps NOVEL/MANGA/ANIME formats, strips HTML, and skips spoiler tags", () => {
    const search = parseAniListSearchJson(
      JSON.stringify({
        data: {
          Page: {
            media: [
              {
                id: 99,
                type: "MANGA",
                format: "NOVEL",
                title: { native: "狼と香辛料", romaji: "Ookami to Koushinryou" },
                volumes: 24,
              },
            ],
          },
        },
      }),
    );
    expect(search[0].category).toBe("Reading");
    expect(search[0].subcategory).toBe("Light Novel");

    const detail = parseAniListDetailJson(
      JSON.stringify({
        data: {
          Media: {
            id: 99,
            type: "MANGA",
            format: "NOVEL",
            title: {
              native: "狼と香辛料",
              romaji: "Ookami to Koushinryou",
              english: "Spice and Wolf",
            },
            description: "Merchant travels.<br><br><i>Classic</i> story.",
            coverImage: { extraLarge: "https://s4.anilist.co/file/cover.jpg" },
            volumes: 24,
            averageScore: 86,
            startDate: { year: 2006, month: 2, day: 10 },
            genres: ["Adventure", "Fantasy"],
            tags: [
              { name: "Economics", isMediaSpoiler: false, rank: 90 },
              { name: "Ending Twist", isMediaSpoiler: true, rank: 95 },
            ],
            siteUrl: "https://anilist.co/manga/99",
          },
        },
      }),
    );

    expect(detail.category).toBe("Reading");
    expect(detail.unitCountTarget).toBe(24);
    expect(detail.description).toBe("Merchant travels.\n\nClassic story.");
    expect(detail.extraData["Release Date"]).toBe("2006-02-10");
    expect(detail.tags.map((t) => t.name)).toEqual([
      "Adventure",
      "Fantasy",
      "Economics",
    ]);
  });

  it("VNDB: strips BBCode/spoilers and extracts earliest release developer & publisher", () => {
    expect(
      sanitizeVndbBbcode(
        "Intro [b]bold[/b] [url=https://vndb.org]link[/url].[spoiler]Secret[/spoiler]",
      ),
    ).toBe("Intro bold link.");

    const hits = parseVndbSearchJson(
      JSON.stringify({
        results: [
          {
            id: "v17",
            title: "Ever17",
            alttitle: "Ever17 -the out of infinity-",
            released: "2002-08-29",
            developers: [{ name: "KID", original: "KID" }],
          },
        ],
      }),
    );
    expect(hits[0].externalId).toBe("v17");

    const detail = parseVndbDetailJson(
      JSON.stringify({
        results: [
          {
            id: "v17",
            title: "Ever17",
            alttitle: "Ever17 -the out of infinity-",
            released: "2002-08-29",
            description: "Underwater theme park.[spoiler]Twist[/spoiler]",
            image: { url: "https://t.vndb.org/cv/17.jpg" },
            developers: [{ name: "KID" }],
            tags: [
              { name: "Mystery", spoiler: 0, lie: false, rating: 2.8 },
              { name: "Major Spoiler", spoiler: 2, lie: false, rating: 3.0 },
            ],
          },
        ],
      }),
      JSON.stringify({
        results: [
          {
            id: "r2",
            released: "2003-05-16",
            producers: [{ name: "CyberFront", publisher: true }],
          },
          {
            id: "r1",
            released: "2002-08-29",
            producers: [
              { name: "KID", original: "キッド", developer: true, publisher: true },
            ],
          },
        ],
      }),
    );

    expect(detail.description).toBe("Underwater theme park.");
    expect(detail.extraData["Developer"]).toContain("キッド");
    expect(detail.extraData["Publisher"]).toBe("キッド");
    expect(detail.extraData["Release Date"]).toBe("2002-08-29");
    expect(detail.tags.map((t) => t.name)).toEqual(["Mystery"]);
  });

  it("Bookmeter: scrapes search HTML and book detail page", () => {
    const hits = parseBookmeterSearchHtml(`
      <ul>
        <li class="book-list__item">
          <div class="detail__title"><a href="/books/12345">コンビニ人間</a></div>
          <div class="detail__authors">村田 沙耶香</div>
          <img src="https://cover.bookmeter.com/12345.jpg" />
        </li>
      </ul>
    `);
    expect(hits).toHaveLength(1);
    expect(hits[0].externalId).toBe("12345");

    const detail = parseBookmeterDetailHtml(
      `
      <html>
        <head>
          <meta property="og:image" content="https://cover.bookmeter.com/12345.jpg" />
        </head>
        <body>
          <h1 class="inner__title">コンビニ人間</h1>
          <div class="header__authors"><a href="/authors/1">村田 沙耶香</a></div>
          <div class="bm-details-side__summary">36歳未婚、コンビニバイト歴18年。</div>
          <div class="bm-details-side__item">160ページ</div>
          <div class="bm-details-side__item">出版社: 文藝春秋</div>
          <div class="bm-details-side__item">発売日: 2016/07/27</div>
        </body>
      </html>
    `,
      "https://bookmeter.com/books/12345",
    );

    expect(detail.title).toBe("コンビニ人間");
    expect(detail.extraData["Author"]).toBe("村田 沙耶香");
    expect(detail.extraData["Pages"]).toBe("160");
    expect(detail.extraData["Publisher"]).toBe("文藝春秋");
    expect(detail.extraData["Release Date"]).toBe("2016-07-27");
  });

  it("Backloggd: scrapes game HTML metadata, platforms, and genres", () => {
    const detail = parseBackloggdDetailHtml(
      `
      <html>
        <head>
          <meta property="og:image" content="https://images.igdb.com/cover.jpg" />
        </head>
        <body>
          <h1>Persona 5 Royal</h1>
          <div class="game-summary">Phantom Thieves RPG.</div>
          <a href="/platforms/ps5/">PS5</a>
          <a href="/platforms/pc/">PC</a>
          <a href="/company/atlus/">Atlus</a>
          <a href="/genres/rpg/">RPG</a>
          <a href="/released/2019/">2019-10-31</a>
        </body>
      </html>
    `,
      "https://www.backloggd.com/games/persona-5-royal/",
    );

    expect(detail.category).toBe("Playing");
    expect(detail.subcategory).toBe("Videogame");
    expect(detail.title).toBe("Persona 5 Royal");
    expect(detail.extraData["Platforms"]).toBe("PS5, PC");
    expect(detail.extraData["Developer"]).toBe("Atlus");
    expect(detail.tags.map((t) => t.name)).toEqual(["RPG"]);
  });

  it("DMM: sends age_check_done=1 cookie header and parses Japanese spec table", async () => {
    const fetchMock = vi.fn().mockResolvedValue(`
      <html>
        <head>
          <meta property="og:image" content="https://pics.dmm.co.jp/sample.jpg" />
        </head>
        <body>
          <h1 id="title">サンプル作品</h1>
          <div class="mg-b20 lh4">あらすじテキスト</div>
          <table>
            <tr><th>ブランド</th><td>テストブランド</td></tr>
            <tr><th>配信開始日</th><td>2024/03/15</td></tr>
            <tr><th>ジャンル</th><td><a href="#">ADV</a><a href="#">純愛</a></td></tr>
          </table>
        </body>
      </html>
    `);

    const detail = await dmmProvider.fetchDetails(
      "https://dlsoft.dmm.co.jp/detail/sample_001/",
      fetchMock,
    );

    expect(fetchMock).toHaveBeenCalledWith(
      "https://dlsoft.dmm.co.jp/detail/sample_001/",
      "GET",
      undefined,
      DMM_HEADERS,
    );
    expect(detail.coverHeaders).toEqual(DMM_HEADERS);
    expect(detail.title).toBe("サンプル作品");
    expect(detail.extraData["Brand"]).toBe("テストブランド");
    expect(detail.extraData["Release Date"]).toBe("2024-03-15");
    expect(detail.tags.map((t) => t.name)).toEqual(["ADV", "純愛"]);

    // Also verify parseDmmDetailHtml works directly
    const direct = parseDmmDetailHtml(
      "<html><body><h1>Test</h1></body></html>",
      "https://dlsoft.dmm.co.jp/detail/x/",
    );
    expect(direct.title).toBe("Test");
  });
});
