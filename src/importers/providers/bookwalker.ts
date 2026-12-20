import { getMetaContent, parseHtml } from "../html";
import type {
  FetchTextFn,
  MetadataProvider,
  ProposedMetadata,
  ProposedUnit,
} from "../types";

function toHalfWidthDigits(s: string): string {
  return s.replace(/[０-９]/g, (ch) =>
    String.fromCodePoint(ch.codePointAt(0)! - 0xfee0),
  );
}

function inferBookwalkerSubcategory(
  title: string,
  extraData: Record<string, string>,
): string {
  const combined = `${title} ${extraData["Label"] ?? ""} ${extraData["Series Name"] ?? ""}`.toLowerCase();
  if (combined.includes("文庫") || combined.includes("ラノベ") || combined.includes("ライトノベル")) {
    return "Light Novel";
  }
  if (combined.includes("小説") || combined.includes("単行本") || combined.includes("novel")) {
    return "Novel";
  }
  return "Manga";
}

export function parseBookwalkerDetailHtml(
  html: string,
  sourceUrl: string,
): ProposedMetadata {
  const doc = parseHtml(html);
  const rawTitle =
    doc
      .querySelector("h1.p-main__title, h1.detail-book-title, h1")
      ?.textContent?.trim() ||
    getMetaContent(doc, "og:title")
      ?.replace(/\s*[|-｜]\s*BOOK☆?WALKER.*$/i, "")
      .trim() ||
    "";

  const description =
    doc.querySelector(".m-synopsis")?.textContent?.trim() ||
    getMetaContent(doc, "og:description")?.trim() ||
    "";

  const coverUrl =
    getMetaContent(doc, "og:image")?.trim() ||
    doc.querySelector(".m-main-cover__img")?.getAttribute("src")?.trim() ||
    undefined;

  const extraData: Record<string, string> = {
    "Source (BookWalker)": sourceUrl,
  };

  for (const dt of Array.from(doc.querySelectorAll("dt"))) {
    const header = dt.textContent?.trim() ?? "";
    const dd = dt.nextElementSibling;
    if (!header || !dd || dd.tagName.toLowerCase() !== "dd") continue;

    if (header === "シリーズ") {
      const val = (dd.querySelector("a")?.textContent ?? dd.textContent ?? "")
        .replace(/\(著者\)/g, "")
        .trim();
      if (val) extraData["Series Name"] = val;
    } else if (header === "著者") {
      const links = Array.from(dd.querySelectorAll("a"))
        .map((a) => a.textContent?.replace(/\([^()]*\)/g, "").trim() ?? "")
        .filter(Boolean);
      const unique = Array.from(new Set(links));
      if (unique.length > 0) extraData["Author"] = unique.join(", ");
    } else if (header === "出版社") {
      const val = (dd.querySelector("a")?.textContent ?? dd.textContent ?? "").trim();
      if (val) extraData["Publisher"] = val;
    } else if (header === "レーベル") {
      const val = (dd.querySelector("a")?.textContent ?? dd.textContent ?? "").trim();
      if (val) extraData["Label"] = val;
    } else if (header === "配信開始日") {
      const text = dd.textContent?.trim() ?? "";
      const m = /(\d{4})[/-](\d{1,2})/.exec(text);
      if (m) extraData["Publication Date"] = `${m[1]}年${m[2]}月`;
      else if (text) extraData["Publication Date"] = text;
    } else if (header === "ページ概数" || header === "ページ数") {
      const m = /(\d[\d,]*)/.exec(dd.textContent?.trim() ?? "");
      if (m) extraData["Pages"] = m[1].replace(/,/g, "");
    }
  }

  const units: ProposedUnit[] = [];
  const volumeLinks = Array.from(doc.querySelectorAll(".m-book-item__title a"));
  volumeLinks.forEach((link, idx) => {
    const unitTitle = link.textContent?.trim() ?? "";
    if (!unitTitle) return;
    const norm = toHalfWidthDigits(unitTitle);
    const numMatch = /(?:第\s*(\d+)|[(\s（](\d+)[)\s）巻]|(\d+)\s*$)/.exec(norm);
    const numberLabel = numMatch?.[1] ?? numMatch?.[2] ?? numMatch?.[3] ?? String(idx + 1);
    units.push({
      unitKind: "volume",
      sortIndex: idx + 1,
      numberLabel,
      title: unitTitle,
      characterCount: 0,
      pageCount: 0,
      durationSeconds: 0,
    });
  });

  return {
    provider: "bookwalker",
    providerLabel: "BookWalker",
    sourceKey: "Source (BookWalker)",
    sourceUrl,
    title: rawTitle || undefined,
    category: "Reading",
    subcategory: inferBookwalkerSubcategory(rawTitle, extraData),
    language: "Japanese",
    description: description || undefined,
    coverUrl,
    unitCountTarget: units.length > 0 ? units.length : undefined,
    extraData,
    tags: [],
    units,
    fieldSources: {},
  };
}

export const bookwalkerProvider: MetadataProvider = {
  id: "bookwalker",
  label: "BookWalker",
  sourceKey: "Source (BookWalker)",
  supportsSearch: false,
  placeholder: "Paste BookWalker URL (e.g. https://bookwalker.jp/de.../ or /series/.../list/)",
  matchesUrl(url: string) {
    try {
      const u = new URL(url);
      if (u.protocol !== "https:" && u.protocol !== "http:") return false;
      const host = u.hostname.toLowerCase();
      return host === "bookwalker.jp" || host.endsWith(".bookwalker.jp");
    } catch {
      return false;
    }
  },
  async search() {
    return [];
  },
  async fetchDetails(idOrUrl: string, fetchText: FetchTextFn) {
    const url = idOrUrl.trim();
    if (!bookwalkerProvider.matchesUrl(url)) {
      throw new Error("Paste a valid bookwalker.jp URL");
    }
    const html = await fetchText(url, "GET");
    return parseBookwalkerDetailHtml(html, url);
  },
};
