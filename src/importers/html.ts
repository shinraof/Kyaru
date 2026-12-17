export function parseHtml(html: string): Document {
  return new DOMParser().parseFromString(html, "text/html");
}

export function getMetaContent(doc: Document, propertyOrName: string): string | undefined {
  const el =
    doc.querySelector(`meta[property="${propertyOrName}"]`) ??
    doc.querySelector(`meta[name="${propertyOrName}"]`);
  const content = el?.getAttribute("content")?.trim();
  return content ? content : undefined;
}

export function stripHtmlTags(raw: string): string {
  if (!raw) return "";
  const doc = parseHtml(raw.replace(/<br\s*\/?>/gi, "\n"));
  return (doc.body.textContent ?? "")
    .replace(/\r\n/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}
