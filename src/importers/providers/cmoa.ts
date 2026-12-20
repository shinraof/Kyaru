import type { CreateTagInput } from "../../services/types";
import { getMetaContent, parseHtml } from "../html";
import type {
  FetchTextFn,
  MetadataProvider,
  ProposedMetadata,
} from "../types";

const CMOA_PROMO_PREFIX_RE =
  /^コミックシーモアなら(?:無料で試し読み|期間限定\d+巻無料)！.*?[｜巻][\s｜]*/g;

function normalizeCoverUrl(raw: string | null | undefined): string | undefined {
  const trimmed = raw?.trim();
  if (!trimmed) return undefined;
  return trimmed.startsWith("//") ? `https:${trimmed}` : trimmed;
}

function addTagsUnique(
  tags: CreateTagInput[],
  namespace: CreateTagInput["namespace"],
  names: string[],
) {
  const seen = new Set(tags.map((t) => `${t.namespace}:${t.name.toLowerCase()}`));
  for (const name of names) {
    const clean = name.trim();
    if (!clean) continue;
    const key = `${namespace}:${clean.toLowerCase()}`;
    if (seen.has(key)) continue;
    seen.add(key);
    tags.push({ namespace, name: clean, color: "" });
  }
}

export function parseCmoaDetailHtml(
  html: string,
  sourceUrl: string,
): ProposedMetadata {
  const doc = parseHtml(html);
  const title =
    doc
      .querySelector(".title_details_title_name, h1")
      ?.textContent?.trim() ||
    getMetaContent(doc, "og:title")
      ?.replace(/\s*[｜|]\s*コミックシーモア.*$/, "")
      .trim() ||
    "";

  const descEl = doc.querySelector(".title_detail_text");
  let description = "";
  if (descEl) {
    description = descEl.innerHTML.replace(/<br\s*\/?>/gi, "\n");
    const tmp = parseHtml(description);
    description = tmp.body.textContent ?? "";
  } else {
    description = getMetaContent(doc, "og:description") ?? "";
  }
  description = description.replace(CMOA_PROMO_PREFIX_RE, "").trim();

  const coverUrl = normalizeCoverUrl(
    doc.querySelector(".title_detail_img img")?.getAttribute("src") ??
      getMetaContent(doc, "og:image"),
  );

  const extraData: Record<string, string> = {
    "Source (Cmoa)": sourceUrl,
  };
  const tags: CreateTagInput[] = [];
  let genreText = "";

  for (const line of Array.from(doc.querySelectorAll(".category_line"))) {
    const header = line.querySelector(".category_line_f_l_l")?.textContent?.trim();
    const dataEl = line.querySelector(".category_line_f_r_l");
    if (!header || !dataEl) continue;

    if (header === "ジャンル") {
      const genres = Array.from(dataEl.querySelectorAll("a"))
        .map((a) => a.textContent?.trim() ?? "")
        .filter((t) => t && !t.includes("位)"));
      if (genres.length > 0) {
        extraData["Genres"] = genres.join(", ");
        genreText = genres.join(" ");
        addTagsUnique(tags, "genre", genres);
      }
    } else if (header === "作品タグ") {
      const tagNames = Array.from(dataEl.querySelectorAll("a"))
        .map((a) => a.textContent?.trim() ?? "")
        .filter(Boolean);
      if (tagNames.length > 0) {
        extraData["Tags"] = tagNames.join(", ");
        addTagsUnique(tags, "tag", tagNames);
      }
    } else if (header === "出版社") {
      const pub = dataEl.querySelector("a")?.textContent?.trim();
      if (pub) extraData["Publisher"] = pub;
    } else if (header === "出版年月") {
      const val = dataEl.textContent?.replace("：", "").trim();
      if (val) extraData["Publication Date"] = val;
    } else if (header === "配信開始日" && !extraData["Publication Date"]) {
      const val = dataEl.textContent?.replace("：", "").trim() ?? "";
      const match = /(\d{4})年(\d{1,2})月/.exec(val);
      if (match) extraData["Publication Date"] = `${match[1]}年${match[2]}月`;
      else if (val) extraData["Publication Date"] = val;
    } else if (header === "ISBN") {
      const isbn = dataEl.querySelector("pre")?.textContent?.trim();
      if (isbn) extraData["ISBN"] = isbn;
    }
  }

  for (const script of Array.from(doc.querySelectorAll('script[type="application/ld+json"]'))) {
    if (!/aggregaterating/i.test(script.textContent ?? "")) continue;
    try {
      const json = JSON.parse(script.textContent) as Record<string, unknown>;
      const rating = (json.aggregateRating ?? json.AggregateRating) as
        | { ratingValue?: string | number }
        | undefined;
      if (rating?.ratingValue !== undefined) {
        extraData["Rating"] = `${rating.ratingValue} Stars`;
        break;
      }
    } catch {
      // skip malformed json-ld
    }
  }

  const authors = Array.from(
    new Set(
      Array.from(
        doc.querySelectorAll(".title_detail_item_name_author, .title_details_author_name a"),
      )
        .map((a) => a.textContent?.trim() ?? "")
        .filter(Boolean),
    ),
  );
  if (authors.length > 0) {
    extraData["Author"] = authors.join(", ");
  }

  let subcategory = "Manga";
  if (genreText.includes("ラノベ") || genreText.includes("ライトノベル")) {
    subcategory = "Light Novel";
  } else if (genreText.includes("小説")) {
    subcategory = "Novel";
  }

  return {
    provider: "cmoa",
    providerLabel: "Cmoa",
    sourceKey: "Source (Cmoa)",
    sourceUrl,
    title: title || undefined,
    category: "Reading",
    subcategory,
    language: "Japanese",
    description: description || undefined,
    coverUrl,
    extraData,
    tags,
    units: [],
    fieldSources: {},
  };
}

export const cmoaProvider: MetadataProvider = {
  id: "cmoa",
  label: "Cmoa",
  sourceKey: "Source (Cmoa)",
  supportsSearch: false,
  placeholder: "Paste Comic Cmoa URL (e.g. https://www.cmoa.jp/title/.../)",
  matchesUrl(url: string) {
    try {
      const u = new URL(url);
      if (u.protocol !== "https:" && u.protocol !== "http:") return false;
      const host = u.hostname.toLowerCase();
      return host === "cmoa.jp" || host === "www.cmoa.jp";
    } catch {
      return false;
    }
  },
  async search() {
    return [];
  },
  async fetchDetails(idOrUrl: string, fetchText: FetchTextFn) {
    const url = idOrUrl.trim();
    if (!cmoaProvider.matchesUrl(url)) {
      throw new Error("Paste a valid cmoa.jp URL");
    }
    const html = await fetchText(url, "GET");
    return parseCmoaDetailHtml(html, url);
  },
};
