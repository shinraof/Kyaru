import {
  cleanEpubTitle,
  DEFAULT_EPUB_STRIP_OPTIONS,
  type EpubStripOptions,
} from "../reader/epub/publisherTagStripper";
import type {
  EpubBookManifest,
  EpubChapterContent,
  EpubSearchMatch,
  EpubSpineChapter,
  EpubTocEntry,
} from "./types";

export interface MockParsedChapter {
  index: number;
  href: string;
  id: string;
  mediaType: string;
  title: string | null;
  baseDir: string;
  bodyHtml: string;
  scopedStyles: string;
  plainText: string;
  charCount: number;
  cumulativeCharStart: number;
  cumulativeCharEnd: number;
  fragmentOffsets: Record<string, number>;
}

export interface MockParsedEpub {
  manifest: EpubBookManifest;
  chapters: MockParsedChapter[];
  resourceUrls: Map<string, string>;
  objectUrlsToRevoke: string[];
  series?: string | null;
  seriesIndex?: string | null;
  coverDataUrl?: string | null;
}

export function isMockHoshiCountableChar(ch: string): boolean {
  if (!ch) return false;
  if (ch === "\u3000" || ch === "\uFEFF" || /\s/.test(ch)) {
    return false;
  }
  const code = ch.codePointAt(0) ?? 0;
  if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) {
    return false;
  }
  if ((code >= 0x30 && code <= 0x39) || (code >= 0x41 && code <= 0x5a) || (code >= 0x61 && code <= 0x7a)) {
    return true;
  }
  if (
    (code >= 0x3001 && code <= 0x303f) ||
    (code >= 0x3040 && code <= 0x309f) ||
    (code >= 0x30a0 && code <= 0x30ff) ||
    (code >= 0x31f0 && code <= 0x31ff) ||
    (code >= 0x3400 && code <= 0x4dbf) ||
    (code >= 0x4e00 && code <= 0x9fff) ||
    (code >= 0xf900 && code <= 0xfaff) ||
    (code >= 0xff01 && code <= 0xff60) ||
    (code >= 0xff65 && code <= 0xff9f) ||
    (code >= 0xffe0 && code <= 0xffe6) ||
    (code >= 0x20000 && code <= 0x2fa1f)
  ) {
    return true;
  }
  return "…‥―—─‼⁉⁇⁈・※".includes(ch);
}

export function countMockHoshiChars(text: string): number {
  let total = 0;
  for (const ch of text) {
    if (isMockHoshiCountableChar(ch)) {
      total += 1;
    }
  }
  return total;
}

function buildIllustrationSvgDataUrl(title: string, subtitle: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="520" height="320" viewBox="0 0 520 320">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#3b2f4a"/>
      <stop offset="100%" stop-color="#1e293b"/>
    </linearGradient>
  </defs>
  <rect width="520" height="320" rx="18" fill="url(#bg)"/>
  <circle cx="410" cy="86" r="54" fill="#f59e0b" opacity="0.22"/>
  <rect x="34" y="44" width="452" height="232" rx="12" fill="none" stroke="#e2e8f0" stroke-opacity="0.25" stroke-width="1.5"/>
  <text x="58" y="148" fill="#f8fafc" font-family="serif" font-size="28" font-weight="700">${title}</text>
  <text x="58" y="190" fill="#cbd5e1" font-family="serif" font-size="16">${subtitle}</text>
</svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

function normalizeEpubPathBrowser(rawPath: string): string | null {
  if (!rawPath || rawPath.includes("\0")) return null;
  const noQuery = rawPath.split("#")[0]?.split("?")[0] ?? "";
  let decoded = noQuery;
  try {
    decoded = decodeURIComponent(noQuery);
  } catch {
    decoded = noQuery;
  }
  const unified = decoded.replace(/\\/g, "/");
  const stack: string[] = [];
  for (const seg of unified.split("/")) {
    if (!seg || seg === ".") continue;
    if (seg === "..") {
      if (stack.length === 0) return null;
      stack.pop();
    } else {
      stack.push(seg);
    }
  }
  return stack.length > 0 ? stack.join("/") : null;
}

function parentDir(path: string): string {
  const idx = path.lastIndexOf("/");
  return idx >= 0 ? path.slice(0, idx) : "";
}

function resolveEpubHrefBrowser(
  baseDir: string,
  rawHref: string,
): { path: string; fragment: string | null } | null {
  const trimmed = rawHref.trim();
  if (!trimmed || trimmed.startsWith("#")) return null;
  if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(trimmed)) return null;
  const hashIdx = trimmed.indexOf("#");
  const pathPart = hashIdx >= 0 ? trimmed.slice(0, hashIdx) : trimmed;
  const fragRaw = hashIdx >= 0 ? trimmed.slice(hashIdx + 1).trim() : "";
  const combined = pathPart.startsWith("/")
    ? pathPart.slice(1)
    : baseDir
      ? `${baseDir}/${pathPart}`
      : pathPart;
  const norm = normalizeEpubPathBrowser(combined);
  if (!norm) return null;
  let fragment: string | null = fragRaw || null;
  if (fragment) {
    try {
      fragment = decodeURIComponent(fragment);
    } catch {
      // keep raw
    }
  }
  return { path: norm, fragment };
}

function extractBodyTextAndFragments(rawXhtml: string): {
  charCount: number;
  plainText: string;
  fragmentOffsets: Record<string, number>;
} {
  const parser = new DOMParser();
  const doc = parser.parseFromString(rawXhtml, "text/html");
  const root = doc.body ?? doc.documentElement;
  let charCount = 0;
  let plainText = "";
  const fragmentOffsets: Record<string, number> = {};

  const excludedTags = new Set([
    "HEAD",
    "SCRIPT",
    "STYLE",
    "NOSCRIPT",
    "TEMPLATE",
    "SVG",
    "RT",
    "RP",
  ]);
  const blockTags = new Set([
    "P",
    "DIV",
    "BR",
    "HR",
    "H1",
    "H2",
    "H3",
    "H4",
    "H5",
    "H6",
    "LI",
    "BLOCKQUOTE",
    "TR",
    "SECTION",
    "ARTICLE",
  ]);

  const walk = (node: Node) => {
    if (node.nodeType === Node.TEXT_NODE) {
      const value = node.nodeValue ?? "";
      for (const ch of value) {
        if (isMockHoshiCountableChar(ch)) {
          charCount += 1;
        }
        if (ch === "\r") continue;
        if (ch === "\n" || ch === "\t") {
          if (!plainText.endsWith("\n") && !plainText.endsWith(" ")) {
            plainText += " ";
          }
        } else {
          plainText += ch;
        }
      }
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    const el = node as Element;
    const tag = el.tagName.toUpperCase();
    if (excludedTags.has(tag)) return;
    const id = el.getAttribute("id")?.trim();
    if (id && !(id in fragmentOffsets)) {
      fragmentOffsets[id] = charCount;
    }
    if (blockTags.has(tag) && plainText && !plainText.endsWith("\n")) {
      plainText += "\n";
    }
    for (const child of Array.from(el.childNodes)) {
      walk(child);
    }
    if (blockTags.has(tag) && plainText && !plainText.endsWith("\n")) {
      plainText += "\n";
    }
  };

  walk(root);
  return { charCount, plainText, fragmentOffsets };
}

function lookupResourceUrl(
  resourceUrls: Map<string, string>,
  path: string,
): string | undefined {
  return resourceUrls.get(path) ?? resourceUrls.get(path.toLowerCase());
}

function getZipEntry(
  files: Map<string, Uint8Array>,
  path: string,
): Uint8Array | undefined {
  const direct = files.get(path);
  if (direct) return direct;
  const lower = path.toLowerCase();
  for (const [k, v] of files.entries()) {
    if (k.toLowerCase() === lower) return v;
  }
  return undefined;
}

function rewriteCssUrlsMock(
  rawCss: string,
  cssDir: string,
  resourceUrls: Map<string, string>,
): string {
  return rawCss.replace(
    /url\(\s*(?:'([^']*)'|"([^"]*)"|([^)\s'"]+))\s*\)/gi,
    (...args: unknown[]) => {
      const q1 = args[1] as string | undefined;
      const q2 = args[2] as string | undefined;
      const q3 = args[3] as string | undefined;
      const raw = q1 ?? q2 ?? q3 ?? "";
      if (/^data:image\/(png|jpeg|jpg|gif|webp|avif|bmp)/i.test(raw)) {
        return `url('${raw}')`;
      }
      const res = resolveEpubHrefBrowser(cssDir, raw);
      if (res) {
        const mapped = lookupResourceUrl(resourceUrls, res.path);
        if (mapped) return `url('${mapped}')`;
      }
      return "none";
    },
  );
}

function sanitizeChapterHtmlMock(
  rawXhtml: string,
  chapterDir: string,
  resourceUrls: Map<string, string>,
): { bodyHtml: string; linkedCssPaths: string[]; inlineCss: string[] } {
  const parser = new DOMParser();
  const doc = parser.parseFromString(rawXhtml, "text/html");
  const linkedCssPaths: string[] = [];
  const inlineCss: string[] = [];

  for (const link of Array.from(doc.querySelectorAll("link"))) {
    const rel = (link.getAttribute("rel") ?? "").toLowerCase();
    const type = (link.getAttribute("type") ?? "").toLowerCase();
    if (rel.includes("stylesheet") || type === "text/css") {
      const href = link.getAttribute("href");
      if (href) {
        const res = resolveEpubHrefBrowser(chapterDir, href);
        if (res && !linkedCssPaths.includes(res.path)) {
          linkedCssPaths.push(res.path);
        }
      }
    }
  }
  for (const styleEl of Array.from(doc.querySelectorAll("style"))) {
    const txt = styleEl.textContent?.trim();
    if (txt) inlineCss.push(txt);
    styleEl.remove();
  }

  const forbidden = new Set([
    "SCRIPT",
    "IFRAME",
    "OBJECT",
    "EMBED",
    "APPLET",
    "BASE",
    "META",
    "LINK",
    "NOSCRIPT",
    "TEMPLATE",
    "FRAME",
    "FRAMESET",
    "FORM",
    "INPUT",
    "TEXTAREA",
    "SELECT",
    "BUTTON",
    "AUDIO",
    "VIDEO",
  ]);
  const root = doc.body ?? doc.documentElement;

  const cleanElement = (el: Element) => {
    const tag = el.tagName.toUpperCase();
    if (forbidden.has(tag)) {
      el.remove();
      return;
    }
    for (const attr of Array.from(el.attributes)) {
      const name = attr.name.toLowerCase();
      if (name.startsWith("on") || name === "srcdoc" || name === "formaction") {
        el.removeAttribute(attr.name);
        continue;
      }
      if (
        (name === "src" ||
          name === "data-src" ||
          name === "href" ||
          name === "xlink:href") &&
        attr.value
      ) {
        const val = attr.value.trim();
        const lower = val.toLowerCase();
        if (lower.startsWith("javascript:") || lower.startsWith("vbscript:")) {
          el.removeAttribute(attr.name);
          continue;
        }
        if (lower.startsWith("data:")) {
          const safeRaster = /^data:image\/(png|jpeg|jpg|gif|webp|avif|bmp|svg\+xml);/i.test(lower);
          if (!safeRaster) {
            el.removeAttribute(attr.name);
          } else if (tag === "IMAGE" && name === "xlink:href") {
            el.removeAttribute(attr.name);
            el.setAttribute("href", val);
          } else if (tag === "IMG" && name === "data-src" && !el.getAttribute("src")) {
            el.setAttribute("src", val);
          }
          continue;
        }
        if (tag === "A") {
          if (val.startsWith("#")) continue;
          if (lower.startsWith("http://") || lower.startsWith("https://")) {
            el.setAttribute("target", "_blank");
            el.setAttribute("rel", "noopener noreferrer");
            continue;
          }
          const resolved = resolveEpubHrefBrowser(chapterDir, val);
          if (resolved) {
            const target = resolved.fragment
              ? `${resolved.path}#${resolved.fragment}`
              : resolved.path;
            el.setAttribute("data-kyaru-href", target);
            el.setAttribute("href", `#kyaru-nav:${target}`);
          } else {
            el.removeAttribute(attr.name);
          }
          continue;
        }
        if (tag === "IMG" || tag === "IMAGE") {
          const resolved = resolveEpubHrefBrowser(chapterDir, val);
          if (resolved) {
            const mapped = lookupResourceUrl(resourceUrls, resolved.path) ?? "";
            if (mapped) {
              if (tag === "IMAGE") {
                if (name === "xlink:href") {
                  el.removeAttribute(attr.name);
                }
                el.setAttribute("href", mapped);
              } else if (name === "src" || !el.getAttribute("src")) {
                el.setAttribute("src", mapped);
              }
            } else {
              el.removeAttribute(attr.name);
            }
          } else {
            el.removeAttribute(attr.name);
          }
        }
      }
      if (name === "style") {
        if (attr.value.toLowerCase().includes("expression(")) {
          el.removeAttribute("style");
        } else if (/url\(/i.test(attr.value)) {
          el.setAttribute(
            "style",
            rewriteCssUrlsMock(attr.value, chapterDir, resourceUrls),
          );
        }
      }
    }
    for (const child of Array.from(el.children)) {
      cleanElement(child);
    }
  };

  for (const child of Array.from(root.children)) {
    cleanElement(child);
  }

  return {
    bodyHtml: root.innerHTML,
    linkedCssPaths,
    inlineCss,
  };
}

function sanitizeAndScopeCssMock(
  rawCss: string,
  cssDir: string,
  resourceUrls: Map<string, string>,
  scopeSelector = ".kyaru-epub-content",
): string {
  const withoutComments = rawCss.replace(/\/\*[\s\S]*?\*\//g, "");
  const cleanedUrl = rewriteCssUrlsMock(withoutComments, cssDir, resourceUrls);
  // Scope simple rule blocks cleanly
  return cleanedUrl.replace(
    /(^|\})\s*([^@}{][^{]*)\{([^}]*)\}/g,
    (...args: unknown[]) => {
      const prefix = args[1] as string;
      const selList = args[2] as string;
      const body = args[3] as string;
      const cleanDecls = body
        .split(";")
        .map((d) => d.trim())
        .filter((d) => {
          if (!d) return false;
          const lower = d.toLowerCase();
          if (lower.includes("javascript:") || lower.includes("expression(")) return false;
          if (/^(behavior|-moz-binding)\s*:/.test(lower)) return false;
          if (/^position\s*:\s*(fixed|sticky)/.test(lower)) return false;
          return true;
        })
        .join("; ");
      if (!cleanDecls) return prefix;
      const scoped = selList
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean)
        .map((s) => {
          const sl = s.toLowerCase();
          if (sl === "html" || sl === "body" || sl === ":root") return scopeSelector;
          return `${scopeSelector} ${s}`;
        })
        .join(", ");
      return `${prefix}\n${scoped} { ${cleanDecls} }`;
    },
  );
}

function buildSeededBookwormChapters(): Array<{
  href: string;
  id: string;
  title: string;
  rawXhtml: string;
}> {
  const coverImg = buildIllustrationSvgDataUrl(
    "本好きの下剋上 第一部",
    "兵士の娘 3 — 植物紙と洗礼式の章",
  );
  const workshopImg = buildIllustrationSvgDataUrl(
    "挿絵：冬の紙漉き工房",
    "トロロの粘液と植物の繊維",
  );

  const sp = "\u3000";
  return [
    {
      href: "OEBPS/Text/ch01.xhtml",
      id: "ch1",
      title: "プロローグ 冬の準備",
      rawXhtml: `<html xmlns="http://www.w3.org/1999/xhtml"><body>
        <h2 id="top">プロローグ 冬の準備</h2>
        <img src="kyaru-demo://cover" alt="表紙イラスト"/>
        <p>${sp}<ruby>秋<rt>あき</rt></ruby>の終わりが近づき、<ruby>エーレンフェスト<rt>えーれんふぇすと</rt></ruby>の下町にも冷たい風が吹き始めた。マインはルッツと一緒に川辺の<ruby>作業場<rt>さぎょうば</rt></ruby>へ向かい、冬の間に試す新しい<ruby>植物紙<rt>しょくぶつし</rt></ruby>の材料を集めていた。</p>
        <p id="sec2">${sp}「ルッツ、今年の冬は絶対に本物の紙を作ろうね」とマインは目を輝かせて言った。二人は第<span style="text-combine-upright: all">3</span>回目の試作をノートに記録した。</p>
      </body></html>`,
    },
    {
      href: "OEBPS/Text/ch02.xhtml",
      id: "ch2",
      title: "第一章 植物紙の試行錯誤",
      rawXhtml: `<html xmlns="http://www.w3.org/1999/xhtml"><body>
        <h2 id="top">第一章 植物紙の試行錯誤</h2>
        <p>${sp}<ruby>木皮<rt>きかわ</rt></ruby>を煮て灰汁で洗い、木槌で根気よく叩き続ける作業は、病弱なマインの体力では到底やりきれない。それでも家族やルッツの助けを借りながら、少しずつ繊維が白く滑らかになっていった。</p>
        <img src="kyaru-demo://workshop" alt="紙漉き工房の挿絵"/>
        <p>${sp}とろりとした植物の粘液を<ruby>水舟<rt>みずぶね</rt></ruby>に混ぜると、繊維が均一に広がり、これまでのどんな<ruby>粘土板<rt>ねんどばん</rt></ruby>や木札よりも薄い紙の層が簀桁の上に残った。</p>
      </body></html>`,
    },
    {
      href: "OEBPS/Text/ch03.xhtml",
      id: "ch3",
      title: "第二章 ギルド長と商談",
      rawXhtml: `<html xmlns="http://www.w3.org/1999/xhtml"><body>
        <h2 id="top">第二章 ギルド長と商談</h2>
        <p>${sp}ベンノの店に持ち込まれた一枚の試作品は、高価な<ruby>羊皮紙<rt>ようひし</rt></ruby>とはまったく異なる軽さと白さを持っていた。ベンノは目を細め、指先で紙の端を確かめる。</p>
        <p>${sp}「これほどの品を冬のうちに量産できるというのか。ならば、商業ギルドへの登録と<ruby>契約<rt>けいやく</rt></ruby>を急ぐ必要があるな」とベンノは低く笑った。物語はいよいよ街の外側へと動き始める。</p>
      </body></html>`,
    },
    {
      href: "OEBPS/Text/ch04.xhtml",
      id: "ch4",
      title: "第三章 身食いの熱と選択",
      rawXhtml: `<html xmlns="http://www.w3.org/1999/xhtml"><body>
        <h2 id="top">第三章 身食いの熱と選択</h2>
        <p>${sp}春が近づいたある夜、マインの体内に溜まっていた<ruby>魔力<rt>まりょく</rt></ruby>が再び熱となって溢れ出した。<ruby>身食<rt>みぐ</rt></ruby>いの苦しみを和らげる方法は、貴族の魔術具か、神殿での特別な処置しかないという現実が突きつけられる。</p>
        <p>${sp}家族の温かい手を握りながら、マインは自分がこの町で生きる意味と、どうしても諦められない本への思いを再確認した。</p>
      </body></html>`,
    },
    {
      href: "OEBPS/Text/ch05.xhtml",
      id: "ch5",
      title: "第四章 洗礼式と神殿",
      rawXhtml: `<html xmlns="http://www.w3.org/1999/xhtml"><body>
        <h2 id="top">第四章 洗礼式と神殿</h2>
        <p>${sp}七歳を迎えた初夏の朝、マインは晴れて<ruby>洗礼式<rt>せんれいしき</rt></ruby>の日を迎えた。母エーファが心を込めて縫い上げた青い晴れ着を身にまとい、家族と一緒に神殿の大きな階段を上っていく。</p>
        <p>${sp}<ruby>神官長<rt>しんかんちょう</rt></ruby>の静かな視線を受けながら、マインは神殿の奥に眠る<ruby>書庫<rt>しょこ</rt></ruby>の存在を知る。数え切れないほど多くの本と<ruby>羊皮紙<rt>ようひし</rt></ruby>が並ぶその部屋を見た瞬間、新しい世界の扉が大きく開かれたのだった。</p>
        <p>${sp}「これから私は、神殿の<ruby>青色巫女見習<rt>あおいろみこみなら</rt></ruby>いとして、本に囲まれて生きていく」——その決意は、冬の寒さを越えた植物紙のように凛として強かった。</p>
      </body></html>`,
    },
  ].map((ch) => ({
    ...ch,
    rawXhtml: ch.rawXhtml
      .replace("kyaru-demo://cover", coverImg)
      .replace("kyaru-demo://workshop", workshopImg),
  }));
}

export function buildSeededBookwormEpub(
  unitUid: string,
  stripOptions: EpubStripOptions = DEFAULT_EPUB_STRIP_OPTIONS,
): {
  parsed: MockParsedEpub;
  plantPaperGlobalOffset: number;
  baptismGlobalOffset: number;
  chapter4StartOffset: number;
} {
  const coverUrl = buildIllustrationSvgDataUrl(
    "本好きの下剋上 第一部",
    "兵士の娘 3",
  );
  const resourceUrls = new Map<string, string>([["OEBPS/Images/cover.svg", coverUrl]]);
  const rawChapters = buildSeededBookwormChapters();
  const chapters: MockParsedChapter[] = [];
  let cumulative = 0;

  for (let i = 0; i < rawChapters.length; i += 1) {
    const src = rawChapters[i];
    const baseDir = parentDir(src.href);
    const { charCount, plainText, fragmentOffsets } = extractBodyTextAndFragments(
      src.rawXhtml,
    );
    const { bodyHtml } = sanitizeChapterHtmlMock(src.rawXhtml, baseDir, resourceUrls);
    const start = cumulative;
    const end = start + charCount;
    cumulative = end;

    chapters.push({
      index: i,
      href: src.href,
      id: src.id,
      mediaType: "application/xhtml+xml",
      title: src.title,
      baseDir,
      bodyHtml,
      scopedStyles:
        ".kyaru-epub-content p { text-indent: 1em; margin: 0.4em 0; }\n.kyaru-epub-content img { max-width: 100%; border-radius: 0.75rem; }",
      plainText,
      charCount,
      cumulativeCharStart: start,
      cumulativeCharEnd: end,
      fragmentOffsets,
    });
  }

  const spine: EpubSpineChapter[] = chapters.map((ch) => ({
    index: ch.index,
    href: ch.href,
    id: ch.id,
    mediaType: ch.mediaType,
    title: ch.title,
    charCount: ch.charCount,
    cumulativeCharStart: ch.cumulativeCharStart,
    cumulativeCharEnd: ch.cumulativeCharEnd,
  }));

  const ch0 = chapters[0];
  const toc: EpubTocEntry[] = [
    {
      label: ch0.title ?? "プロローグ",
      href: ch0.href,
      chapterIndex: 0,
      charOffset: 0,
      children: [
        {
          label: "冬の誓い",
          href: `${ch0.href}#sec2`,
          chapterIndex: 0,
          charOffset: ch0.fragmentOffsets.sec2 ?? 0,
          children: [],
        },
      ],
    },
    ...chapters.slice(1).map((ch) => ({
      label: ch.title ?? `第${ch.index}章`,
      href: ch.href,
      chapterIndex: ch.index,
      charOffset: ch.cumulativeCharStart,
      children: [],
    })),
  ];

  // Find exact countable global offsets for seeded Hoshi highlights
  const findGlobalWordOffset = (word: string, chIndex: number): number => {
    const ch = chapters[chIndex];
    const idx = ch.plainText.indexOf(word);
    if (idx < 0) return ch.cumulativeCharStart;
    return ch.cumulativeCharStart + countMockHoshiChars(ch.plainText.slice(0, idx));
  };

  const seededRawTitle = "本好きの下剋上 第一部 兵士の娘 3【電子特典付き】 (TOブックス)";
  const cleanedSeed = cleanEpubTitle(seededRawTitle, "TOブックス", stripOptions);

  return {
    parsed: {
      manifest: {
        unitUid,
        bookId: "urn:uuid:kyaru-demo-bookworm-1-3",
        title: cleanedSeed.cleaned,
        rawTitle: cleanedSeed.raw,
        strippedTags: cleanedSeed.strippedTags,
        author: "香月美夜",
        publisher: "TOブックス",
        language: "ja",
        direction: "rtl",
        coverHref: coverUrl,
        totalChars: cumulative,
        spine,
        toc,
        stylesheetHrefs: [],
      },
      chapters,
      resourceUrls,
      objectUrlsToRevoke: [],
      coverDataUrl: coverUrl,
    },
    plantPaperGlobalOffset: findGlobalWordOffset("植物紙", 0),
    baptismGlobalOffset: findGlobalWordOffset("洗礼式", 4),
    chapter4StartOffset: chapters[4].cumulativeCharStart,
  };
}

interface ZipEntryRecord {
  name: string;
  compressionMethod: number;
  compressedSize: number;
  uncompressedSize: number;
  localHeaderOffset: number;
}

function readUint16LE(view: DataView, offset: number): number {
  return view.getUint16(offset, true);
}

function readUint32LE(view: DataView, offset: number): number {
  return view.getUint32(offset, true);
}

async function decompressDeflateRaw(compressed: Uint8Array): Promise<Uint8Array> {
  if (typeof DecompressionStream !== "function") {
    throw new Error("Browser DecompressionStream API unavailable for deflate EPUB entries");
  }
  const ds = new DecompressionStream("deflate-raw");
  const stream = new Blob([compressed as BlobPart]).stream().pipeThrough(ds);
  const ab = await new Response(stream).arrayBuffer();
  return new Uint8Array(ab);
}

export async function extractZipMapFromBytes(
  bytes: Uint8Array,
): Promise<Map<string, Uint8Array>> {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const minEocdSize = 22;
  const searchStart = Math.max(0, bytes.length - 65_557);
  let eocdOffset = -1;
  for (let i = bytes.length - minEocdSize; i >= searchStart; i -= 1) {
    if (readUint32LE(view, i) === 0x06054b50) {
      eocdOffset = i;
      break;
    }
  }
  if (eocdOffset < 0) {
    throw new Error("Invalid EPUB ZIP archive (missing End of Central Directory)");
  }

  const totalEntries = readUint16LE(view, eocdOffset + 10);
  const centralDirOffset = readUint32LE(view, eocdOffset + 16);
  const decoder = new TextDecoder("utf-8", { fatal: false });
  const records: ZipEntryRecord[] = [];
  let cursor = centralDirOffset;

  for (let idx = 0; idx < totalEntries; idx += 1) {
    if (cursor + 46 > bytes.length || readUint32LE(view, cursor) !== 0x02014b50) {
      break;
    }
    const compressionMethod = readUint16LE(view, cursor + 10);
    const compressedSize = readUint32LE(view, cursor + 20);
    const uncompressedSize = readUint32LE(view, cursor + 24);
    const fileNameLen = readUint16LE(view, cursor + 28);
    const extraLen = readUint16LE(view, cursor + 30);
    const commentLen = readUint16LE(view, cursor + 32);
    const localHeaderOffset = readUint32LE(view, cursor + 42);
    const rawName = decoder.decode(bytes.subarray(cursor + 46, cursor + 46 + fileNameLen));
    cursor += 46 + fileNameLen + extraLen + commentLen;
    if (rawName.endsWith("/")) continue;
    const norm = normalizeEpubPathBrowser(rawName);
    if (!norm) continue;
    records.push({
      name: norm,
      compressionMethod,
      compressedSize,
      uncompressedSize,
      localHeaderOffset,
    });
  }

  const files = new Map<string, Uint8Array>();
  for (const rec of records) {
    if (rec.uncompressedSize > 32 * 1024 * 1024) continue;
    const lh = rec.localHeaderOffset;
    if (lh + 30 > bytes.length || readUint32LE(view, lh) !== 0x04034b50) continue;
    const nameLen = readUint16LE(view, lh + 26);
    const extraLen = readUint16LE(view, lh + 28);
    const dataStart = lh + 30 + nameLen + extraLen;
    const dataEnd = dataStart + rec.compressedSize;
    if (dataEnd > bytes.length) continue;
    const compressed = bytes.subarray(dataStart, dataEnd);
    let data: Uint8Array;
    if (rec.compressionMethod === 0) {
      data = compressed;
    } else if (rec.compressionMethod === 8) {
      data = await decompressDeflateRaw(compressed);
    } else {
      continue;
    }
    files.set(rec.name, data);
  }
  return files;
}

function inferMimeMock(path: string): string {
  const ext = path.split(".").pop()?.toLowerCase() ?? "";
  switch (ext) {
    case "png":
      return "image/png";
    case "jpg":
    case "jpeg":
    case "jfif":
      return "image/jpeg";
    case "gif":
      return "image/gif";
    case "webp":
      return "image/webp";
    case "avif":
      return "image/avif";
    case "bmp":
      return "image/bmp";
    case "ico":
      return "image/x-icon";
    case "svg":
      return "image/svg+xml";
    case "css":
      return "text/css";
    case "woff2":
      return "font/woff2";
    case "woff":
      return "font/woff";
    case "ttf":
      return "font/ttf";
    case "otf":
      return "font/otf";
    default:
      return "application/octet-stream";
  }
}

function uint8ToDataUrl(bytes: Uint8Array, mime: string): string | null {
  if (typeof btoa !== "function" || bytes.length === 0) return null;
  let binary = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunkSize));
  }
  return `data:${mime};base64,${btoa(binary)}`;
}

export async function parseUploadedEpubInBrowser(
  unitUid: string,
  bytes: Uint8Array,
  fileName = "EPUB Volume",
  stripOptions: EpubStripOptions = DEFAULT_EPUB_STRIP_OPTIONS,
): Promise<MockParsedEpub> {
  const files = await extractZipMapFromBytes(bytes);
  const decoder = new TextDecoder("utf-8", { fatal: false });
  const xmlParser = new DOMParser();

  const containerBytes = files.get("META-INF/container.xml");
  if (!containerBytes) {
    throw new Error("EPUB is missing META-INF/container.xml");
  }
  const containerDoc = xmlParser.parseFromString(decoder.decode(containerBytes), "application/xml");
  const rootfile = containerDoc.querySelector("rootfile");
  const opfPath = normalizeEpubPathBrowser(rootfile?.getAttribute("full-path") ?? "");
  if (!opfPath || !files.has(opfPath)) {
    throw new Error("EPUB package OPF file could not be resolved");
  }
  const opfDir = parentDir(opfPath);
  const opfDoc = xmlParser.parseFromString(decoder.decode(files.get(opfPath)!), "application/xml");

  const manifestMap = new Map<
    string,
    { id: string; href: string; mediaType: string; properties: string[] }
  >();
  for (const item of Array.from(opfDoc.querySelectorAll("manifest > item"))) {
    const id = item.getAttribute("id") ?? "";
    const hrefRaw = item.getAttribute("href") ?? "";
    const resolved = resolveEpubHrefBrowser(opfDir, hrefRaw);
    if (!id || !resolved) continue;
    manifestMap.set(id, {
      id,
      href: resolved.path,
      mediaType: item.getAttribute("media-type") ?? "",
      properties: (item.getAttribute("properties") ?? "").split(/\s+/).filter(Boolean),
    });
  }

  const spineEl = opfDoc.querySelector("spine");
  const ppd = (spineEl?.getAttribute("page-progression-direction") ?? "ltr").toLowerCase();
  const direction = ppd === "rtl" ? "rtl" : "ltr";

  const manifestMimeByPath = new Map<string, string>();
  for (const item of manifestMap.values()) {
    if (item.mediaType) {
      const normalizedMime =
        item.mediaType.toLowerCase() === "image/jpg" ? "image/jpeg" : item.mediaType;
      manifestMimeByPath.set(item.href, normalizedMime);
      manifestMimeByPath.set(item.href.toLowerCase(), normalizedMime);
    }
  }

  const resourceUrls = new Map<string, string>();
  const objectUrlsToRevoke: string[] = [];
  for (const [path, fileBytes] of files.entries()) {
    const extMime = inferMimeMock(path);
    const mime =
      extMime !== "application/octet-stream"
        ? extMime
        : manifestMimeByPath.get(path) ??
          manifestMimeByPath.get(path.toLowerCase()) ??
          "application/octet-stream";
    if (mime !== "application/octet-stream" && !mime.startsWith("text/css")) {
      if (typeof URL.createObjectURL === "function") {
        const blobUrl = URL.createObjectURL(new Blob([fileBytes as BlobPart], { type: mime }));
        resourceUrls.set(path, blobUrl);
        resourceUrls.set(path.toLowerCase(), blobUrl);
        objectUrlsToRevoke.push(blobUrl);
      }
    }
  }

  const stylesheetTexts = new Map<string, string>();
  const stylesheetHrefs: string[] = [];
  for (const item of manifestMap.values()) {
    if (item.mediaType === "text/css" || item.href.toLowerCase().endsWith(".css")) {
      stylesheetHrefs.push(item.href);
      const cssBytes = getZipEntry(files, item.href);
      if (cssBytes) {
        const cssText = decoder.decode(cssBytes);
        stylesheetTexts.set(item.href, cssText);
        stylesheetTexts.set(item.href.toLowerCase(), cssText);
      }
    }
  }

  const chapters: MockParsedChapter[] = [];
  const hrefToChapterIdx = new Map<string, number>();
  let cumulative = 0;

  for (const itemref of Array.from(opfDoc.querySelectorAll("spine > itemref"))) {
    const idref = itemref.getAttribute("idref") ?? "";
    const item = manifestMap.get(idref);
    if (!item) continue;
    const rawBytes = getZipEntry(files, item.href);
    if (!rawBytes) continue;
    const rawXhtml = decoder.decode(rawBytes);
    const { charCount, plainText, fragmentOffsets } = extractBodyTextAndFragments(rawXhtml);
    const baseDir = parentDir(item.href);
    const { bodyHtml, linkedCssPaths, inlineCss } = sanitizeChapterHtmlMock(
      rawXhtml,
      baseDir,
      resourceUrls,
    );

    let scopedStyles = "";
    for (const cssPath of linkedCssPaths) {
      const cssRaw =
        stylesheetTexts.get(cssPath) ?? stylesheetTexts.get(cssPath.toLowerCase());
      if (cssRaw) {
        scopedStyles += `${sanitizeAndScopeCssMock(cssRaw, parentDir(cssPath), resourceUrls)}\n`;
      }
    }
    for (const inline of inlineCss) {
      scopedStyles += `${sanitizeAndScopeCssMock(inline, baseDir, resourceUrls)}\n`;
    }

    const index = chapters.length;
    const start = cumulative;
    const end = start + charCount;
    cumulative = end;
    hrefToChapterIdx.set(item.href, index);

    const htmlTitle =
      xmlParser.parseFromString(rawXhtml, "text/html").querySelector("title")?.textContent?.trim() ||
      null;

    chapters.push({
      index,
      href: item.href,
      id: item.id,
      mediaType: item.mediaType || "application/xhtml+xml",
      title: htmlTitle,
      baseDir,
      bodyHtml,
      scopedStyles,
      plainText,
      charCount,
      cumulativeCharStart: start,
      cumulativeCharEnd: end,
      fragmentOffsets,
    });
  }

  // Parse TOC (EPUB 3 nav or fallback NCX)
  const toc: EpubTocEntry[] = [];
  const navItem = Array.from(manifestMap.values()).find((it) => it.properties.includes("nav"));
  if (navItem && files.has(navItem.href)) {
    const navDoc = xmlParser.parseFromString(decoder.decode(files.get(navItem.href)!), "text/html");
    const navEl = navDoc.querySelector('nav[epub\\:type="toc"], nav[role="doc-toc"], nav');
    const navDir = parentDir(navItem.href);
    const walkOl = (ol: Element | null): EpubTocEntry[] => {
      if (!ol) return [];
      const items: EpubTocEntry[] = [];
      for (const li of Array.from(ol.children)) {
        if (li.tagName.toUpperCase() !== "LI") continue;
        const anchor = Array.from(li.children).find((c) => c.tagName.toUpperCase() === "A");
        const clone = anchor?.cloneNode(true) as Element | undefined;
        clone?.querySelectorAll("rt, rp").forEach((n) => n.remove());
        const label = clone?.textContent?.replace(/\s+/g, " ").trim() ?? "";
        const rawHref = anchor?.getAttribute("href") ?? "";
        const resolved = rawHref ? resolveEpubHrefBrowser(navDir, rawHref) : null;
        const chapterIdx = resolved ? hrefToChapterIdx.get(resolved.path) ?? null : null;
        let charOffset: number | null = null;
        if (chapterIdx !== null && chapters[chapterIdx]) {
          const ch = chapters[chapterIdx];
          const rel = resolved?.fragment ? ch.fragmentOffsets[resolved.fragment] ?? 0 : 0;
          charOffset = ch.cumulativeCharStart + rel;
        }
        const nestedOl = Array.from(li.children).find((c) => c.tagName.toUpperCase() === "OL") ?? null;
        if (label) {
          items.push({
            label,
            href: resolved ? (resolved.fragment ? `${resolved.path}#${resolved.fragment}` : resolved.path) : "",
            chapterIndex: chapterIdx,
            charOffset,
            children: walkOl(nestedOl),
          });
        }
      }
      return items;
    };
    toc.push(...walkOl(navEl?.querySelector("ol") ?? null));
  }

  const titleEl = opfDoc.getElementsByTagName("dc:title")[0] ?? opfDoc.querySelector("metadata title");
  const creatorEl = opfDoc.getElementsByTagName("dc:creator")[0] ?? opfDoc.querySelector("metadata creator");
  const publisherEl =
    opfDoc.getElementsByTagName("dc:publisher")[0] ??
    opfDoc.querySelector("metadata publisher");
  const langEl = opfDoc.getElementsByTagName("dc:language")[0] ?? opfDoc.querySelector("metadata language");

  let series: string | null = null;
  let seriesIndex: string | null = null;
  let metaCoverId: string | null = null;
  for (const meta of Array.from(opfDoc.querySelectorAll("metadata meta"))) {
    const name = (meta.getAttribute("name") ?? "").toLowerCase();
    const content = meta.getAttribute("content")?.trim() ?? "";
    const prop = (meta.getAttribute("property") ?? "").toLowerCase();
    const text = meta.textContent?.trim() ?? "";
    if (name === "cover" && content && !metaCoverId) {
      metaCoverId = content;
    } else if (name === "calibre:series" && content && !series) {
      series = content;
    } else if (name === "calibre:series_index" && content && !seriesIndex) {
      seriesIndex = content;
    } else if (prop === "belongs-to-collection" && text && !series) {
      series = text;
    } else if (prop === "group-position" && text && !seriesIndex) {
      seriesIndex = text;
    }
  }

  const coverItem =
    Array.from(manifestMap.values()).find((it) => it.properties.includes("cover-image")) ??
    (metaCoverId ? manifestMap.get(metaCoverId) : undefined) ??
    Array.from(manifestMap.values()).find((it) => it.id.toLowerCase().includes("cover") && it.mediaType.startsWith("image/"));

  const coverBytes = coverItem ? files.get(coverItem.href) : undefined;
  const coverDataUrl =
    coverItem && coverBytes
      ? uint8ToDataUrl(coverBytes, inferMimeMock(coverItem.href))
      : null;

  const fallbackStem =
    fileName
      .replace(/^.*[\\/]/, "")
      .replace(/\.[^.]+$/, "")
      .trim() || "EPUB Volume";
  const rawTitle = titleEl?.textContent?.trim() || fallbackStem;
  const publisher = publisherEl?.textContent?.trim() || null;
  const cleaned = cleanEpubTitle(rawTitle, publisher, stripOptions);

  return {
    manifest: {
      unitUid,
      bookId: `kyaru-epub-${unitUid}`,
      title: cleaned.cleaned,
      rawTitle: cleaned.raw,
      strippedTags: cleaned.strippedTags,
      author: creatorEl?.textContent?.trim() || null,
      publisher,
      language: langEl?.textContent?.trim() || "ja",
      direction,
      coverHref: coverItem ? resourceUrls.get(coverItem.href) ?? coverDataUrl : null,
      totalChars: cumulative,
      spine: chapters.map((ch) => ({
        index: ch.index,
        href: ch.href,
        id: ch.id,
        mediaType: ch.mediaType,
        title: ch.title,
        charCount: ch.charCount,
        cumulativeCharStart: ch.cumulativeCharStart,
        cumulativeCharEnd: ch.cumulativeCharEnd,
      })),
      toc,
      stylesheetHrefs,
    },
    chapters,
    resourceUrls,
    objectUrlsToRevoke,
    series,
    seriesIndex,
    coverDataUrl,
  };
}

export function searchMockParsedEpub(
  parsed: MockParsedEpub,
  query: string,
  limit = 50,
): EpubSearchMatch[] {
  const needle = query.trim();
  if (!needle) return [];
  const lowerNeedle = needle.toLowerCase();
  const maxHits = Math.max(1, Math.min(200, limit));
  const results: EpubSearchMatch[] = [];

  for (const ch of parsed.chapters) {
    if (results.length >= maxHits) break;
    const text = ch.plainText;
    const lowerText = text.toLowerCase();
    let pos = 0;
    while (results.length < maxHits) {
      const idx = lowerText.indexOf(lowerNeedle, pos);
      if (idx < 0) break;
      const charOffset = countMockHoshiChars(text.slice(0, idx));
      const sliceStart = Math.max(0, idx - 24);
      const sliceEnd = Math.min(text.length, idx + needle.length + 24);
      const snippet = `${sliceStart > 0 ? "…" : ""}${text
        .slice(sliceStart, sliceEnd)
        .replace(/\n+/g, " ")
        .trim()}${sliceEnd < text.length ? "…" : ""}`;

      results.push({
        chapterIndex: ch.index,
        chapterTitle: ch.title,
        charOffset,
        globalCharOffset: ch.cumulativeCharStart + charOffset,
        snippet,
        matchText: text.slice(idx, idx + needle.length),
      });
      pos = idx + Math.max(1, needle.length);
    }
  }
  return results;
}

export function extractMockChapterSlice(ch: MockParsedChapter): EpubChapterContent {
  return {
    unitUid: "",
    chapterIndex: ch.index,
    href: ch.href,
    baseDir: ch.baseDir,
    bodyHtml: ch.bodyHtml,
    scopedStyles: ch.scopedStyles,
    charCount: ch.charCount,
    cumulativeCharStart: ch.cumulativeCharStart,
    cumulativeCharEnd: ch.cumulativeCharEnd,
  };
}
