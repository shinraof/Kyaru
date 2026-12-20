import type { TagNamespace } from "../services/types";

export const TAG_NAMESPACE_ORDER: TagNamespace[] = ["genre", "tag", "custom"];

export const TAG_NAMESPACE_LABELS: Record<TagNamespace, string> = {
  genre: "Genres",
  tag: "Tags",
  custom: "Custom",
};

export const TAG_NAMESPACE_SINGULAR_LABELS: Record<TagNamespace, string> = {
  genre: "Genre",
  tag: "Tag",
  custom: "Custom",
};

export function groupByTagNamespace<T>(
  items: readonly T[],
  getNamespace: (item: T) => TagNamespace,
): Array<{ namespace: TagNamespace; label: string; items: T[] }> {
  const buckets: Record<TagNamespace, T[]> = {
    genre: [],
    tag: [],
    custom: [],
  };
  for (const item of items) {
    const ns = getNamespace(item);
    if (ns === "genre" || ns === "tag" || ns === "custom") {
      buckets[ns].push(item);
    } else {
      buckets.tag.push(item);
    }
  }
  return TAG_NAMESPACE_ORDER.filter((ns) => buckets[ns].length > 0).map(
    (ns) => ({
      namespace: ns,
      label: TAG_NAMESPACE_LABELS[ns],
      items: buckets[ns],
    }),
  );
}

export function stripTagNamespacePrefix(rawLabel: string): {
  namespace: TagNamespace;
  categoryLabel: string;
  name: string;
} {
  const trimmed = rawLabel.trim();
  const colonIdx = trimmed.indexOf(":");
  if (colonIdx > 0) {
    const prefix = trimmed.slice(0, colonIdx).trim().toLowerCase();
    const rest = trimmed.slice(colonIdx + 1).trim();
    if (
      (prefix === "genre" || prefix === "tag" || prefix === "custom") &&
      rest.length > 0
    ) {
      return {
        namespace: prefix,
        categoryLabel: TAG_NAMESPACE_LABELS[prefix],
        name: rest,
      };
    }
  }
  return {
    namespace: "tag",
    categoryLabel: TAG_NAMESPACE_LABELS.tag,
    name: trimmed,
  };
}
