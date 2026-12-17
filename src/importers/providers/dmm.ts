import type { CreateTagInput } from "../../services/types";
import { getMetaContent, parseHtml } from "../html";
import type {
  FetchTextFn,
  MetadataProvider,
  ProposedMetadata,
} from "../types";

export const DMM_HEADERS: Record<string, string> = {
  Cookie: "age_check_done=1; cklg=ja",
};

const SPEC_KEY_MAP: Array<{ match: string; key: string }> = [
  { match: "サークル", key: "Circle" },
  { match: "ブランド", key: "Brand" },
  { match: "メーカー", key: "Maker" },
  { match: "配信開始日", key: "Release Date" },
  { match: "発売日", key: "Release Date" },
  { match: "シナリオ", key: "Scenario" },
  { match: "原画", key: "Illustration" },
];

export function parseDmmDetailHtml(
  html: string,
  sourceUrl: string,
): ProposedMetadata {
  const doc = parseHtml(html);
  const title =
    doc.querySelector("h1#title, h1.productTitle__txt, h1")?.textContent?.trim() ||
    getMetaContent(doc, "og:title")?.trim();

  const coverUrl = getMetaContent(doc, "og:image");
  const descEl = doc.querySelector(
    ".mg-b20.lh4, .productSummary__txt, .summary__txt",
  );
  const description =
    descEl?.textContent?.trim() || getMetaContent(doc, "og:description");

  const extraData: Record<string, string> = {
    "Source (DMM)": sourceUrl,
  };
  const tags: CreateTagInput[] = [];
  const seenTags = new Set<string>();

  const rows = Array.from(doc.querySelectorAll("table tr"));
  for (const tr of rows) {
    const th = tr.querySelector("th, td:first-child")?.textContent?.trim() ?? "";
    const td = tr.querySelector("td:last-child, td:nth-child(2)");
    const val = td?.textContent?.replace(/\s+/g, " ").trim() ?? "";
    if (!th || !val) continue;

    if (th.includes("ジャンル") && td) {
      const links = Array.from(td.querySelectorAll("a"));
      const names =
        links.length > 0
          ? links.map((a) => a.textContent?.trim() ?? "")
          : val.split(/[、,・/]/).map((s) => s.trim());
      for (const name of names) {
        if (!name || seenTags.has(name.toLowerCase())) continue;
        seenTags.add(name.toLowerCase());
        tags.push({ namespace: "genre", name, color: "" });
      }
      continue;
    }

    for (const spec of SPEC_KEY_MAP) {
      if (th.includes(spec.match) && !extraData[spec.key]) {
        extraData[spec.key] =
          spec.key === "Release Date"
            ? val.replace(/\//g, "-").replace(/[年月日]/g, "-").replace(/-+$/, "")
            : val;
      }
    }
  }

  return {
    provider: "dmm",
    providerLabel: "DMM",
    sourceKey: "Source (DMM)",
    sourceUrl,
    title: title || undefined,
    category: "Playing",
    subcategory: "Visual Novel",
    language: "Japanese",
    description: description || undefined,
    coverUrl,
    coverHeaders: DMM_HEADERS,
    extraData,
    tags,
    units: [],
    fieldSources: {},
  };
}

export const dmmProvider: MetadataProvider = {
  id: "dmm",
  label: "DMM",
  sourceKey: "Source (DMM)",
  supportsSearch: false,
  placeholder: "Paste DMM product URL (e.g. https://dlsoft.dmm.co.jp/detail/...)",
  matchesUrl(url: string) {
    return /(?:^|\.)dmm\.(?:co\.jp|com)\//i.test(url);
  },
  async search() {
    return [];
  },
  async fetchDetails(idOrUrl: string, fetchText: FetchTextFn) {
    const url = idOrUrl.trim();
    if (!dmmProvider.matchesUrl(url)) {
      throw new Error("Paste a valid dmm.co.jp or dmm.com product URL");
    }
    const html = await fetchText(url, "GET", undefined, DMM_HEADERS);
    return parseDmmDetailHtml(html, url);
  },
};
