import { describe, expect, it, vi } from "vitest";
import { detectProviderFromUrl, METADATA_PROVIDERS } from "../index";
import { parseAniListDetailJson, parseAniListSearchJson } from "./anilist";
import { parseBackloggdDetailHtml } from "./backloggd";
import { parseBookmeterDetailHtml, parseBookmeterSearchHtml } from "./bookmeter";
import { parseBookwalkerDetailHtml } from "./bookwalker";
import { parseCmoaDetailHtml } from "./cmoa";
import { DMM_HEADERS, dmmProvider, parseDmmDetailHtml } from "./dmm";
import { imdbProvider, parseImdbDetailHtml, parseImdbGraphQlJson } from "./imdb";
import { parseJitenDetailResponse, parseJitenSearchJson } from "./jiten";
import {
  parseShonenJumpPlusHtml,
  parseShonenJumpPlusRss,
  shonenjumpplusProvider,
} from "./shonenjumpplus";
import {
  parseVndbDetailJson,
  parseVndbSearchJson,
  sanitizeVndbBbcode,
} from "./vndb";

describe("Metadata importers (10 providers)", () => {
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

  it("IMDb: parses JSON-LD, GraphQL fallback, and matches title URLs", async () => {
    const html = `
      <html><head>
        <script type="application/ld+json">${JSON.stringify({
          "@type": "Movie",
          name: "Spirited Away",
          description: "A girl enters a spirit world.",
          image: "https://m.media-amazon.com/images/spirited.jpg",
          datePublished: "2001-07-20",
          duration: "PT2H5M",
          inLanguage: "Japanese",
          genre: ["Animation", "Adventure"],
          director: [{ name: "Hayao Miyazaki" }],
          aggregateRating: { ratingValue: 8.6 },
        })}</script>
      </head><body></body></html>
    `;
    const meta = parseImdbDetailHtml(html, "https://www.imdb.com/title/tt0245429/");
    expect(meta.title).toBe("Spirited Away");
    expect(meta.category).toBe("Watching");
    expect(meta.subcategory).toBe("Movie");
    expect(meta.extraData["Director"]).toBe("Hayao Miyazaki");
    expect(meta.extraData["Total Runtime"]).toBe("2h 5m");
    expect(meta.extraData["Release Year"]).toBe("2001");
    expect(meta.extraData["IMDb Rating"]).toBe("8.6");
    expect(meta.tags.map((t) => t.name)).toEqual(["Animation", "Adventure"]);

    const gql = parseImdbGraphQlJson(
      JSON.stringify({
        data: {
          title: {
            titleText: { text: "Fallback Show" },
            titleType: { id: "tvSeries" },
            plot: { plotText: { plainText: "GraphQL synopsis" } },
            primaryImage: { url: "https://m.media-amazon.com/fallback.jpg" },
            releaseYear: { year: 2024 },
            runtime: { seconds: 5400 },
            genres: { genres: [{ text: "Drama" }] },
            ratingsSummary: { aggregateRating: 8.2 },
            principalCredits: [
              { category: { text: "Director" }, credits: [{ name: { nameText: { text: "Kenji Sato" } } }] },
            ],
          },
        },
      }),
      "https://www.imdb.com/title/tt9999999/",
    );
    expect(gql?.title).toBe("Fallback Show");
    expect(gql?.extraData["Total Runtime"]).toBe("1h 30m");
    expect(gql?.extraData["Director"]).toBe("Kenji Sato");

    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce("<html><head><title>Empty</title></head><body></body></html>")
      .mockResolvedValueOnce(
        JSON.stringify({
          data: {
            title: {
              titleText: { text: "GQL Title" },
              plot: { plotText: { plainText: "From GraphQL" } },
              primaryImage: { url: "https://m.media-amazon.com/gql.jpg" },
            },
          },
        }),
      );
    const fetched = await imdbProvider.fetchDetails(
      "https://www.imdb.com/title/tt0245429/",
      fetchMock,
    );
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(fetched.description).toBe("From GraphQL");
  });

  it("BookWalker: parses book specs and scaffolds series list units", () => {
    const html = `
      <html>
        <head>
          <meta property="og:title" content="葬送のフリーレン １｜BOOK☆WALKER" />
          <meta property="og:image" content="https://rimg.bookwalker.jp/cover.jpg" />
        </head>
        <body>
          <div class="m-synopsis">魔王を倒したその後の物語。</div>
          <dl>
            <dt>シリーズ</dt><dd><a href="#">葬送のフリーレン</a></dd>
            <dt>著者</dt><dd><a href="#">山田鐘人(原作)</a><a href="#">アベツカサ(作画)</a></dd>
            <dt>出版社</dt><dd><a href="#">小学館</a></dd>
            <dt>配信開始日</dt><dd>2020/08/18</dd>
            <dt>ページ概数</dt><dd>192ページ</dd>
          </dl>
          <div class="m-book-item__title"><a href="/de1">葬送のフリーレン １</a></div>
          <div class="m-book-item__title"><a href="/de2">葬送のフリーレン 2</a></div>
        </body>
      </html>
    `;
    const meta = parseBookwalkerDetailHtml(html, "https://bookwalker.jp/series/123/list/");
    expect(meta.title).toBe("葬送のフリーレン １");
    expect(meta.extraData["Series Name"]).toBe("葬送のフリーレン");
    expect(meta.extraData["Author"]).toBe("山田鐘人, アベツカサ");
    expect(meta.extraData["Publisher"]).toBe("小学館");
    expect(meta.extraData["Publication Date"]).toBe("2020年08月");
    expect(meta.extraData["Pages"]).toBe("192");
    expect(meta.units).toHaveLength(2);
    expect(meta.units[0].numberLabel).toBe("1");
    expect(meta.units[1].numberLabel).toBe("2");
  });

  it("Cmoa: strips promo prefix, normalizes cover URL, parses categories and rating", () => {
    const html = `
      <html>
        <head>
          <meta property="og:image" content="//cmoa.akamaized.net/cover.jpg" />
          <script type="application/ld+json">${JSON.stringify({
            aggregateRating: { ratingValue: 4.5 },
          })}</script>
        </head>
        <body>
          <h1 class="title_details_title_name">ダンジョン飯</h1>
          <div class="title_detail_text">コミックシーモアなら無料で試し読み！ダンジョン飯 1巻｜魔物を食べながら旅をする。<br/>冒険ファンタジー。</div>
          <div class="title_details_author_name"><a href="#">九井諒子</a></div>
          <div class="category_line">
            <div class="category_line_f_l_l">ジャンル</div>
            <div class="category_line_f_r_l"><a href="#">青年マンガ</a><a href="#">(1位)</a></div>
          </div>
          <div class="category_line">
            <div class="category_line_f_l_l">作品タグ</div>
            <div class="category_line_f_r_l"><a href="#">ファンタジー</a></div>
          </div>
          <div class="category_line">
            <div class="category_line_f_l_l">出版社</div>
            <div class="category_line_f_r_l"><a href="#">KADOKAWA</a></div>
          </div>
          <div class="category_line">
            <div class="category_line_f_l_l">出版年月</div>
            <div class="category_line_f_r_l">：2015年1月</div>
          </div>
          <div class="category_line">
            <div class="category_line_f_l_l">ISBN</div>
            <div class="category_line_f_r_l"><pre>978-4047301535</pre></div>
          </div>
        </body>
      </html>
    `;
    const meta = parseCmoaDetailHtml(html, "https://www.cmoa.jp/title/12345/");
    expect(meta.title).toBe("ダンジョン飯");
    expect(meta.coverUrl).toBe("https://cmoa.akamaized.net/cover.jpg");
    expect(meta.description).toBe("魔物を食べながら旅をする。\n冒険ファンタジー。");
    expect(meta.extraData["Author"]).toBe("九井諒子");
    expect(meta.extraData["Publisher"]).toBe("KADOKAWA");
    expect(meta.extraData["Publication Date"]).toBe("2015年1月");
    expect(meta.extraData["ISBN"]).toBe("978-4047301535");
    expect(meta.extraData["Rating"]).toBe("4.5 Stars");
    expect(meta.tags.map((t) => `${t.namespace}:${t.name}`)).toEqual([
      "genre:青年マンガ",
      "tag:ファンタジー",
    ]);
  });

  it("Shonen Jump+: parses HTML cover/RSS link and extracts oldest pubDate from RSS", async () => {
    const html = `
      <html>
        <head>
          <link rel="alternate" type="application/rss+xml" href="/rss/series/999" />
          <meta property="og:title" content="SPY×FAMILY - 少年ジャンプ＋" />
        </head>
        <body>
          <div class="series-header-image-wrapper">
            <img data-src="https://cdn.shonenjumpplus.com/header.jpg" />
          </div>
        </body>
      </html>
    `;
    const rss = `
      <rss version="2.0"><channel>
        <description>秘密を抱えた仮初めの家族。</description>
        <item><author>遠藤達哉</author><pubDate>Mon, 15 May 2023 00:00:00 +0900</pubDate></item>
        <item><author>遠藤達哉</author><pubDate>Mon, 25 Mar 2019 00:00:00 +0900</pubDate></item>
      </channel></rss>
    `;
    const parsedHtml = parseShonenJumpPlusHtml(html, "https://shonenjumpplus.com/episode/123");
    expect(parsedHtml.title).toBe("SPY×FAMILY");
    expect(parsedHtml.coverUrl).toBe("https://cdn.shonenjumpplus.com/header.jpg");
    expect(parsedHtml.rssUrl).toBe("https://shonenjumpplus.com/rss/series/999");

    const parsedRss = parseShonenJumpPlusRss(rss);
    expect(parsedRss.description).toBe("秘密を抱えた仮初めの家族。");
    expect(parsedRss.author).toBe("遠藤達哉");
    expect(parsedRss.pubDate).toBe("2019-03-24");

    const fetchMock = vi.fn().mockResolvedValueOnce(html).mockResolvedValueOnce(rss);
    const detail = await shonenjumpplusProvider.fetchDetails(
      "https://shonenjumpplus.com/episode/123",
      fetchMock,
    );
    expect(detail.extraData["Author"]).toBe("遠藤達哉");
    expect(detail.description).toBe("秘密を抱えた仮初めの家族。");
  });

  it("registers all 10 providers and detects URLs for the 4 new providers", () => {
    expect(METADATA_PROVIDERS).toHaveLength(10);
    expect(detectProviderFromUrl("https://www.imdb.com/title/tt0245429/")?.id).toBe("imdb");
    expect(detectProviderFromUrl("https://bookwalker.jp/de12345/")?.id).toBe("bookwalker");
    expect(detectProviderFromUrl("https://www.cmoa.jp/title/12345/")?.id).toBe("cmoa");
    expect(detectProviderFromUrl("https://shonenjumpplus.com/episode/123")?.id).toBe("shonenjumpplus");
  });
});
