import type { CreateTagInput } from "../../services/types";
import type {
  FetchTextFn,
  ImporterSearchHit,
  MetadataProvider,
  ProposedMetadata,
} from "../types";

const VNDB_VN_ENDPOINT = "https://api.vndb.org/kana/vn";
const VNDB_RELEASE_ENDPOINT = "https://api.vndb.org/kana/release";

interface VndbVnResult {
  id: string;
  title?: string;
  alttitle?: string | null;
  released?: string | null;
  description?: string | null;
  image?: { url?: string | null } | null;
  developers?: Array<{ name?: string; original?: string | null }> | null;
  tags?: Array<{
    name?: string;
    spoiler?: number;
    lie?: boolean;
    rating?: number;
  }> | null;
}

interface VndbReleaseResult {
  id: string;
  released?: string | null;
  producers?: Array<{
    name?: string;
    original?: string | null;
    developer?: boolean;
    publisher?: boolean;
  }> | null;
}

export function extractVndbId(input: string): string | null {
  const trimmed = input.trim();
  if (/^v\d+$/i.test(trimmed)) return trimmed.toLowerCase();
  if (/^\d+$/.test(trimmed)) return `v${trimmed}`;
  const match = trimmed.match(/vndb\.org\/(v\d+)/i);
  return match ? match[1].toLowerCase() : null;
}

export function sanitizeVndbBbcode(raw: string): string {
  if (!raw) return "";
  return raw
    .replace(/\[spoiler\][\s\S]*?\[\/spoiler\]/gi, "")
    .replace(/\[url=([^\]]+)\]([\s\S]*?)\[\/url\]/gi, "$2")
    .replace(/\[(?:\/?(?:b|i|u|s|code|quote|raw))\]/gi, "")
    .replace(/\r\n/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

export function parseVndbSearchJson(jsonText: string): ImporterSearchHit[] {
  const parsed = JSON.parse(jsonText) as { results?: VndbVnResult[] };
  return (parsed.results ?? []).map((vn) => {
    const title = vn.alttitle?.trim() || vn.title?.trim() || vn.id;
    const dev = vn.developers?.[0]?.original || vn.developers?.[0]?.name;
    const parts = ["Visual Novel"];
    if (dev) parts.push(dev);
    if (vn.released) parts.push(vn.released);
    return {
      provider: "vndb",
      externalId: vn.id,
      title,
      subtitle: parts.join(" • "),
      url: `https://vndb.org/${vn.id}`,
      coverUrl: vn.image?.url ?? undefined,
      category: "Playing",
      subcategory: "Visual Novel",
    };
  });
}

export function parseVndbDetailJson(
  vnJson: string,
  releaseJson?: string,
): ProposedMetadata {
  const parsed = JSON.parse(vnJson) as { results?: VndbVnResult[] };
  const vn = parsed.results?.[0];
  if (!vn) {
    throw new Error("VNDB entry not found");
  }

  const title = vn.alttitle?.trim() || vn.title?.trim() || vn.id;
  const sourceUrl = `https://vndb.org/${vn.id}`;
  const extraData: Record<string, string> = {
    "Source (VNDB)": sourceUrl,
  };
  if (vn.title && vn.title !== title) {
    extraData["Romaji Title"] = vn.title;
  }

  let earliestDate = vn.released ?? undefined;
  const developers = new Set<string>();
  const publishers = new Set<string>();

  for (const d of vn.developers ?? []) {
    const name = d.original?.trim() || d.name?.trim();
    if (name) developers.add(name);
  }

  if (releaseJson) {
    const relParsed = JSON.parse(releaseJson) as {
      results?: VndbReleaseResult[];
    };
    const sorted = [...(relParsed.results ?? [])].sort((a, b) =>
      (a.released ?? "9999").localeCompare(b.released ?? "9999"),
    );
    const earliest = sorted[0];
    if (earliest) {
      if (earliest.released && earliest.released !== "TBA") {
        earliestDate = earliest.released;
      }
      for (const p of earliest.producers ?? []) {
        const name = p.original?.trim() || p.name?.trim();
        if (!name) continue;
        if (p.developer) developers.add(name);
        if (p.publisher) publishers.add(name);
      }
    }
  }

  if (developers.size > 0) {
    extraData["Developer"] = Array.from(developers).join(", ");
  }
  if (publishers.size > 0) {
    extraData["Publisher"] = Array.from(publishers).join(", ");
  }
  if (earliestDate) {
    extraData["Release Date"] = earliestDate;
  }

  const tags: CreateTagInput[] = [];
  for (const t of vn.tags ?? []) {
    if (
      t.name &&
      (t.spoiler ?? 0) === 0 &&
      !t.lie &&
      (t.rating ?? 0) >= 2.0
    ) {
      tags.push({ namespace: "tag", name: t.name.trim(), color: "" });
    }
  }

  return {
    provider: "vndb",
    providerLabel: "VNDB",
    sourceKey: "Source (VNDB)",
    sourceUrl,
    title,
    category: "Playing",
    subcategory: "Visual Novel",
    language: "Japanese",
    description: vn.description
      ? sanitizeVndbBbcode(vn.description)
      : undefined,
    coverUrl: vn.image?.url ?? undefined,
    extraData,
    tags: tags.slice(0, 15),
    units: [],
    fieldSources: {},
  };
}

export const vndbProvider: MetadataProvider = {
  id: "vndb",
  label: "VNDB",
  sourceKey: "Source (VNDB)",
  supportsSearch: true,
  placeholder: "Search visual novel or paste https://vndb.org/v17",
  matchesUrl(url: string) {
    return /vndb\.org\/v\d+/i.test(url);
  },
  async search(query: string, fetchText: FetchTextFn) {
    const body = JSON.stringify({
      filters: ["search", "=", query.trim()],
      fields: "id, title, alttitle, released, image.url, developers{name, original}",
      results: 12,
    });
    const raw = await fetchText(VNDB_VN_ENDPOINT, "POST", body, {
      "Content-Type": "application/json",
    });
    return parseVndbSearchJson(raw);
  },
  async fetchDetails(idOrUrl: string, fetchText: FetchTextFn) {
    const id = extractVndbId(idOrUrl);
    if (!id) {
      throw new Error("Invalid VNDB ID or URL");
    }
    const vnBody = JSON.stringify({
      filters: ["id", "=", id],
      fields:
        "id, title, alttitle, released, description, image.url, developers{name, original}, tags{name, spoiler, lie, rating}",
    });
    const relBody = JSON.stringify({
      filters: ["vn", "=", ["id", "=", id]],
      fields: "id, released, producers{name, original, developer, publisher}",
      results: 25,
    });
    const [vnJson, relJson] = await Promise.all([
      fetchText(VNDB_VN_ENDPOINT, "POST", vnBody, {
        "Content-Type": "application/json",
      }),
      fetchText(VNDB_RELEASE_ENDPOINT, "POST", relBody, {
        "Content-Type": "application/json",
      }).catch(() => undefined),
    ]);
    return parseVndbDetailJson(vnJson, relJson);
  },
};
