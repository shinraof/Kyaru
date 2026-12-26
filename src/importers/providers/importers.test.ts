import { describe, expect, it, vi } from "vitest";
import { detectProviderFromUrl, METADATA_PROVIDERS } from "../index";
import { parseAniListDetailJson, parseAniListSearchJson } from "./anilist";
import { parseBackloggdDetailHtml } from "./backloggd";
import {
  BOOKMETER_HTML_HEADERS,
  BOOKMETER_JSON_HEADERS,
  bookmeterProvider,
  extractBookmeterLoadPath,
  parseBookmeterDetailHtml,
  parseBookmeterSearchHtml,
  parseBookmeterSearchJson,
  simplifyBookmeterQuery,
} from "./bookmeter";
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

  it("Bookmeter: parses structured search JSON (resources/books, author_and_roles, nested book, placeholders)", () => {
    const hits = parseBookmeterSearchJson(
      JSON.stringify({
        metadata: { count: 3, offset: 0, limit: 20 },
        resources: [
          {
            id: 10906241,
            path: "/books/10906241",
            title: "コンビニ人間",
            image_url: "https://m.media-amazon.com/images/I/51abc._SL500_.jpg",
            page: 160,
            author_and_roles: [
              { author: { id: 1, name: "村田 沙耶香" }, role: { id: 1, name: "著者" } },
            ],
          },
          {
            // Duplicate ID should be deduplicated
            id: 10906241,
            title: "コンビニ人間 (dup)",
          },
          {
            book: {
              path: "/books/576954",
              title: "ノルウェイの森 上",
              image_url: "https://bookmeter.com/images/common/book.png",
              pages: "304",
              author: { name: "村上 春樹" },
            },
          },
        ],
      }),
    );

    expect(hits).toHaveLength(2);
    expect(hits[0]).toMatchObject({
      provider: "bookmeter",
      externalId: "10906241",
      title: "コンビニ人間",
      subtitle: "村田 沙耶香 · 160p",
      url: "https://bookmeter.com/books/10906241",
      coverUrl: "https://m.media-amazon.com/images/I/51abc._SL500_.jpg",
    });
    expect(hits[1]).toMatchObject({
      externalId: "576954",
      title: "ノルウェイの森 上",
      subtitle: "村上 春樹 · 304p",
      coverUrl: undefined,
    });

    const booksAlias = parseBookmeterSearchJson(
      JSON.stringify({
        books: [
          {
            url: "https://bookmeter.com/books/8966902?from=search",
            title: "本好きの下剋上 第一部 兵士の娘1",
            authors: [{ name: "香月 美夜" }, { name: "椎名 優" }],
            cover_url: "//m.media-amazon.com/images/I/61xyz.jpg",
          },
        ],
      }),
    );
    expect(booksAlias).toHaveLength(1);
    expect(booksAlias[0]).toMatchObject({
      externalId: "8966902",
      subtitle: "香月 美夜, 椎名 優",
      coverUrl: "https://m.media-amazon.com/images/I/61xyz.jpg",
    });
  });

  it("Bookmeter: parses modern li.group__book HTML, embedded JSON props, and fallback anchors safely", () => {
    const modernHtml = `
      <ul class="book-list__group">
        <li class="group__book">
          <div class="book__thumbnail">
            <div class="thumbnail__cover">
              <a href="/books/8095831?from=search">
                <img
                  class="cover__image lazyload"
                  alt="高校数学でわかる流体力学 (ブルーバックス)"
                  src="data:image/gif;base64,R0lGODlhAQABAAAAACw="
                  data-src="https://m.media-amazon.com/images/I/51xDl2z9K+L._SL500_.jpg"
                />
              </a>
            </div>
          </div>
          <div class="book__detail">
            <div class="detail__title"><a href="/books/8095831">高校数学でわかる流体力学 (ブル…</a></div>
            <ul class="detail__authors"><li><a href="/search?author=竹内">竹内 淳</a></li></ul>
            <div class="detail__page">288ページ</div>
          </div>
        </li>
      </ul>
    `;
    const modernHits = parseBookmeterSearchHtml(modernHtml);
    expect(modernHits).toHaveLength(1);
    expect(modernHits[0]).toMatchObject({
      externalId: "8095831",
      title: "高校数学でわかる流体力学 (ブルーバックス)",
      subtitle: "竹内 淳 · 288p",
      coverUrl: "https://m.media-amazon.com/images/I/51xDl2z9K+L._SL500_.jpg",
    });

    const embeddedPropsHtml = `
      <div
        id="search-root"
        data-props='${JSON.stringify({
          resources: [
            { id: 23418425, title: "ONE PIECE 115", author: { name: "尾田 栄一郎" } },
          ],
        })}'
      ></div>
    `;
    const propHits = parseBookmeterSearchHtml(embeddedPropsHtml);
    expect(propHits).toHaveLength(1);
    expect(propHits[0].externalId).toBe("23418425");
    expect(propHits[0].title).toBe("ONE PIECE 115");

    // General anchor fallback: handles absolute URLs, query-param titles, skips non-book links,
    // and avoids misattribution when a single <article> wraps multiple books.
    const fallbackHtml = `
      <article>
        <a href="/books/search?keyword=test">Search Again</a>
        <a href="/books/new">Register Original Book</a>
        <a href="/books/576602/reviews">Reviews</a>
        <a href="https://example.com/books/999999">External Link</a>
        <a href="https://bookmeter.com/books/576602?title=%E3%83%8F%E3%82%B5%E3%83%9F%E7%94%B7">
          <img data-original="https://images-na.ssl-images-amazon.com/images/I/51P9BTYWETL._SL75_.jpg" alt="ハサミ男 (講談社文庫)" />
        </a>
        <a href="https://bookmeter.com/books/576602">ハサミ男</a>
        <a href="https://i.bookmeter.com/books/6998834?from=list" title="占星術殺人事件"></a>
      </article>
    `;
    const fallbackHits = parseBookmeterSearchHtml(fallbackHtml);
    expect(fallbackHits.map((h) => h.externalId)).toEqual(["576602", "6998834"]);
    expect(fallbackHits[0]).toMatchObject({
      title: "ハサミ男 (講談社文庫)",
      coverUrl: "https://images-na.ssl-images-amazon.com/images/I/51P9BTYWETL._SL75_.jpg",
      url: "https://bookmeter.com/books/576602",
    });
    expect(fallbackHits[1]).toMatchObject({
      title: "占星術殺人事件",
      url: "https://bookmeter.com/books/6998834",
    });
  });

  it("Bookmeter: search tries JSON API, falls back across japanese/kindle types, data-load-path, and simplified queries", async () => {
    // 1) Primary search.json succeeds immediately in 1 request.
    const primaryMock = vi.fn().mockResolvedValueOnce(
      JSON.stringify({
        metadata: { count: 1, offset: 0, limit: 20 },
        resources: [{ id: 10906241, title: "コンビニ人間", author: { name: "村田 沙耶香" } }],
      }),
    );
    const primaryHits = await bookmeterProvider.search("  コンビニ人間\u3000 ", primaryMock);
    expect(primaryHits).toHaveLength(1);
    expect(primaryMock).toHaveBeenCalledTimes(1);
    expect(primaryMock).toHaveBeenCalledWith(
      "https://bookmeter.com/search.json?keyword=%E3%82%B3%E3%83%B3%E3%83%93%E3%83%8B%E4%BA%BA%E9%96%93&offset=0&limit=20",
      "GET",
      undefined,
      BOOKMETER_JSON_HEADERS,
    );

    // 2) Default japanese_v2 returns empty -> falls back to type=japanese / type=kindle.
    const kindleMock = vi
      .fn()
      .mockResolvedValueOnce(JSON.stringify({ metadata: { count: 0 }, resources: [] }))
      .mockResolvedValueOnce(JSON.stringify({ metadata: { count: 0 }, resources: [] }))
      .mockResolvedValueOnce(
        JSON.stringify({
          metadata: { count: 1 },
          resources: [{ id: 19990820, title: "Kindle限定ノベル" }],
        }),
      );
    const kindleHits = await bookmeterProvider.search("Kindle限定ノベル", kindleMock);
    expect(kindleHits).toHaveLength(1);
    expect(kindleHits[0].externalId).toBe("19990820");
    expect(kindleMock).toHaveBeenNthCalledWith(
      2,
      expect.stringContaining("type=japanese"),
      "GET",
      undefined,
      BOOKMETER_JSON_HEADERS,
    );
    expect(kindleMock).toHaveBeenNthCalledWith(
      3,
      expect.stringContaining("type=kindle"),
      "GET",
      undefined,
      BOOKMETER_JSON_HEADERS,
    );

    // 3) search.json errors -> falls back to HTML /search?keyword=... and follows data-load-path.
    expect(
      extractBookmeterLoadPath(
        '<div class="react-generic-book-list" data-load-path="/books/search?keyword=test"></div>',
      ),
    ).toBe("https://bookmeter.com/books/search.json?keyword=test&offset=0&limit=20");

    const loadPathMock = vi
      .fn()
      .mockRejectedValueOnce(new Error("HTTP 404"))
      .mockResolvedValueOnce(
        '<html><body><div class="react-generic-book-list" data-load-path="/books/search?keyword=%E9%AD%94%E5%A5%B3"></div></body></html>',
      )
      .mockResolvedValueOnce(
        JSON.stringify({
          resources: [{ id: 123456, title: "魔女の宅急便", author: { name: "角野 栄子" } }],
        }),
      );
    const loadPathHits = await bookmeterProvider.search("魔女", loadPathMock);
    expect(loadPathHits).toHaveLength(1);
    expect(loadPathHits[0].externalId).toBe("123456");
    expect(loadPathMock).toHaveBeenNthCalledWith(
      2,
      "https://bookmeter.com/search?keyword=%E9%AD%94%E5%A5%B3",
      "GET",
      undefined,
      BOOKMETER_HTML_HEADERS,
    );

    // 4) Exact bracketed/subtitled query returns 0 hits -> retries with cleaned core query.
    expect(
      simplifyBookmeterQuery("【小説1巻】本好きの下剋上～司書になるためには～ (TOブックス)"),
    ).toBe("本好きの下剋上");

    const retryMock = vi.fn().mockImplementation(async (url: string) => {
      if (url.includes(encodeURIComponent("本好きの下剋上")) && !url.includes(encodeURIComponent("小説1巻"))) {
        return JSON.stringify({
          resources: [{ id: 8966902, title: "【小説1巻】本好きの下剋上" }],
        });
      }
      return url.includes(".json")
        ? JSON.stringify({ metadata: { count: 0 }, resources: [] })
        : "<html><body></body></html>";
    });
    const retryHits = await bookmeterProvider.search(
      "【小説1巻】本好きの下剋上～司書になるためには～ (TOブックス)",
      retryMock,
    );
    expect(retryHits).toHaveLength(1);
    expect(retryHits[0].externalId).toBe("8966902");

    // 5) Propagates upstream error when every endpoint fails (e.g. HTTP 503).
    const outageMock = vi.fn().mockRejectedValue(new Error("Upstream HTTP 503"));
    await expect(bookmeterProvider.search("コンビニ人間", outageMock)).rejects.toThrow(
      "Upstream HTTP 503",
    );
  });

  it("Bookmeter: parses live 2026 detail HTML structure (.current-book-detail, dt/dd, boilerplate cleanup, multi-author)", () => {
    const html = `
      <html>
        <head>
          <meta property="og:title" content="『本好きの下剋上』｜本のあらすじ・感想・レビュー - 読書メーター" />
          <meta property="og:description" content="香月美夜『本好きの下剋上』の感想・レビュー一覧です。ネタバレを含む感想・レビューは、ネタバレフィルターがあるので安心。本が大好きな女子大生が異世界転生。読書メーターに投稿された約5,517件の感想・レビューで本の評判を確認、読書記録を管理することもできます。" />
          <meta property="og:image" content="https://bookmeter.com/images/common/book.png" />
        </head>
        <body>
          <header class="show__header">
            <div class="header__inner">
              <ul class="header__authors">
                <li><a href="/search?author=香月美夜">香月美夜</a></li>
                <li><a href="/search?author=椎名優">椎名優</a></li>
              </ul>
            </div>
          </header>
          <section class="sidebar__group">
            <div class="group__image">
              <a class="image__cover" href="https://www.amazon.co.jp/dp/4864723427">
                <img src="https://m.media-amazon.com/images/I/61OPjqnu2KL._SL500_.jpg" />
              </a>
            </div>
            <div class="current-book-detail">
              <p class="current-book-detail__binding-name">形式：ライトノベル</p>
              <p class="current-book-detail__publisher">出版社：TOブックス</p>
            </div>
            <section class="group__detail">
              <dl class="bm-details-side">
                <dt class="bm-details-side__title">登録数</dt>
                <dd class="bm-details-side__item"><span>5517</span><span>登録</span></dd>
                <dt class="bm-details-side__title">ページ数</dt>
                <dd class="bm-details-side__item"><span>350</span><span>ページ</span></dd>
                <dt class="bm-details-side__title">あらすじ</dt>
                <dd class="bm-details-side__item">
                  <div class="toggle-text">
                    <div class="book-summary__default"><p>幼い頃から本が大好きな女子大生が異世界へ転生した。</p></div>
                  </div>
                  <p><a href="#">あらすじ・内容をもっと見る</a></p>
                </dd>
              </dl>
            </section>
            <section class="sidebars book-list">
              <ul class="detail__author"><li><a href="/search?author=別著者">別の関連本著者</a></li></ul>
            </section>
            <div class="group__series"><a href="/series/123">本好きの下剋上シリーズ</a></div>
          </section>
        </body>
      </html>
    `;

    const detail = parseBookmeterDetailHtml(html, "https://bookmeter.com/books/8966902");
    expect(detail.title).toBe("本好きの下剋上");
    expect(detail.subcategory).toBe("Light Novel");
    expect(detail.coverUrl).toBe("https://m.media-amazon.com/images/I/61OPjqnu2KL._SL500_.jpg");
    expect(detail.description).toBe("幼い頃から本が大好きな女子大生が異世界へ転生した。");
    expect(detail.extraData["Author"]).toBe("香月美夜, 椎名優");
    expect(detail.extraData["Publisher"]).toBe("TOブックス");
    expect(detail.extraData["Pages"]).toBe("350");
    expect(detail.extraData["Series"]).toBe("本好きの下剋上シリーズ");

    // Also verify og:description boilerplate stripping when .book-summary__default is absent
    const ogOnly = parseBookmeterDetailHtml(
      `<html><head>
        <meta property="og:title" content="『ノルウェイの森 上』｜本のあらすじ・感想・レビュー - 読書メーター" />
        <meta property="og:description" content="村上 春樹『ノルウェイの森 上』の感想・レビュー一覧です。ネタバレを含む感想・レビューは、ネタバレフィルターがあるので安心。限りない喪失と再生を描いた長編小説。読書メーターに投稿された約56,718件の感想・レビューで本の評判を確認、読書記録を管理することもできます。" />
      </head><body></body></html>`,
      "https://bookmeter.com/books/576954",
    );
    expect(ogOnly.title).toBe("ノルウェイの森 上");
    expect(ogOnly.description).toBe("限りない喪失と再生を描いた長編小説。");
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
