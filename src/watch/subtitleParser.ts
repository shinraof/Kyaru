import type { SubtitleCue } from "../services/types";

function parseTimestamp(raw: string): number | null {
  const clean = raw.trim().split(/\s+/)[0]?.replace(",", ".");
  if (!clean) return null;
  const parts = clean.split(":");
  if (parts.length === 3) {
    const h = Number(parts[0]);
    const m = Number(parts[1]);
    const s = Number(parts[2]);
    if (Number.isFinite(h) && Number.isFinite(m) && Number.isFinite(s)) {
      return h * 3600 + m * 60 + s;
    }
  } else if (parts.length === 2) {
    const m = Number(parts[0]);
    const s = Number(parts[1]);
    if (Number.isFinite(m) && Number.isFinite(s)) {
      return m * 60 + s;
    }
  }
  return null;
}

function stripTags(raw: string): string {
  return raw
    .replace(/<[^>]+>/g, "")
    .replace(/&nbsp;/g, " ")
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'");
}

function stripAssTags(raw: string): string {
  return raw
    .replace(/\{[^}]*\}/g, "")
    .replace(/\\N/g, " ")
    .replace(/\\n/g, " ")
    .replace(/\\h/g, " ");
}

function collapseWs(raw: string): string {
  return raw.replace(/\s+/g, " ").trim();
}

function dedupeRollingCues(rawCues: SubtitleCue[]): SubtitleCue[] {
  const out: SubtitleCue[] = [];
  for (const cue of rawCues) {
    const text = cue.text.trim();
    if (!text) continue;
    const prev = out[out.length - 1];
    if (prev) {
      if (prev.text === text) {
        if (cue.endSeconds > prev.endSeconds) prev.endSeconds = cue.endSeconds;
        continue;
      }
      if (text.startsWith(prev.text)) {
        const rem = text.slice(prev.text.length).trim();
        if (!rem) {
          if (cue.endSeconds > prev.endSeconds) prev.endSeconds = cue.endSeconds;
          continue;
        }
        if (Math.abs(cue.startSeconds - prev.startSeconds) < 0.15) {
          prev.text = text;
          if (cue.endSeconds > prev.endSeconds) prev.endSeconds = cue.endSeconds;
          continue;
        }
        out.push({
          index: out.length,
          startSeconds: cue.startSeconds,
          endSeconds: cue.endSeconds,
          text: rem,
        });
        continue;
      }
    }
    out.push({
      index: out.length,
      startSeconds: cue.startSeconds,
      endSeconds: cue.endSeconds,
      text,
    });
  }
  return out;
}

/**
 * Parses `.srt`, `.vtt` (including YouTube rolling auto-caption deduplication),
 * and `.ass`/`.ssa` subtitle content into normalized `SubtitleCue[]`.
 */
export function parseSubtitleText(
  raw: string,
  formatHint = "srt",
): SubtitleCue[] {
  const normalized = raw.replace(/^\uFEFF/, "").replace(/\r\n/g, "\n");
  const fmt = formatHint.trim().toLowerCase();

  if (fmt === "ass" || fmt === "ssa" || normalized.includes("[Events]")) {
    const cues: SubtitleCue[] = [];
    for (const line of normalized.split("\n")) {
      const trimmed = line.trim();
      if (!trimmed.startsWith("Dialogue:")) continue;
      const rest = trimmed.slice("Dialogue:".length);
      const parts = rest.split(",");
      if (parts.length < 10) continue;
      const start = parseTimestamp(parts[1]);
      const end = parseTimestamp(parts[2]);
      if (start === null || end === null || end < start) continue;
      const body = parts.slice(9).join(",");
      const text = collapseWs(stripAssTags(body));
      if (text) {
        cues.push({
          index: cues.length,
          startSeconds: start,
          endSeconds: end,
          text,
        });
      }
    }
    cues.sort((a, b) => a.startSeconds - b.startSeconds);
    return dedupeRollingCues(cues);
  }

  const cues: SubtitleCue[] = [];
  for (const block of normalized.split(/\n{2,}/)) {
    const lines = block
      .split("\n")
      .map((l) => l.trim())
      .filter(Boolean);
    if (lines.length === 0) continue;
    if (
      lines[0].startsWith("WEBVTT") ||
      lines[0].startsWith("NOTE") ||
      lines[0].startsWith("STYLE") ||
      lines[0].startsWith("REGION")
    ) {
      continue;
    }
    const timeIdx = lines.findIndex((l) => l.includes("-->"));
    if (timeIdx === -1) continue;
    const [startRaw, endRaw] = lines[timeIdx].split("-->");
    const start = parseTimestamp(startRaw ?? "");
    const end = parseTimestamp(endRaw ?? "");
    if (start === null || end === null || end < start) continue;
    const text = collapseWs(
      lines
        .slice(timeIdx + 1)
        .map(stripTags)
        .join(" "),
    );
    if (text) {
      cues.push({
        index: cues.length,
        startSeconds: start,
        endSeconds: end,
        text,
      });
    }
  }
  return dedupeRollingCues(cues);
}
