import type { SubtitleCue } from "../services/types";

export interface CueTimingInput {
  cues: SubtitleCue[];
  selectedRange: { startIdx: number; endIdx: number } | null;
  activeCueIndex: number | null;
  subOffsetMs: number;
  audioPadStartMs: number;
  audioPadEndMs: number;
  liveSubStartSec: number | null;
  liveSubEndSec: number | null;
  currentTimeSec: number;
  durationSec: number;
  startNudgeMs?: number;
  endNudgeMs?: number;
}

export interface ResolvedCueTiming {
  startSeconds: number;
  endSeconds: number;
  source: "selected_range" | "active_cue" | "live_sub" | "fallback";
}

/**
 * Mirrors Rust `watch_mining::resolve_cue_timing`:
 * 1. Selected multi-cue range (compensated by `subOffsetMs` + merged overlaps)
 * 2. Active cue bounds compensated by `subOffsetMs` + merged overlapping cues
 * 3. Live `libmpv` `sub-start` / `sub-end`
 * 4. Short fallback window around `currentTimeSec`
 * Always applies padding, user nudges, and clamps to `[0, durationSec]`.
 */
export function resolveCueTiming(input: CueTimingInput): ResolvedCueTiming {
  const offsetSec = (Number.isFinite(input.subOffsetMs) ? input.subOffsetMs : 0) / 1000;
  const padStartSec =
    Math.max(0, Number.isFinite(input.audioPadStartMs) ? input.audioPadStartMs : 0) /
    1000;
  const padEndSec =
    Math.max(0, Number.isFinite(input.audioPadEndMs) ? input.audioPadEndMs : 0) / 1000;
  const startNudgeSec =
    (Number.isFinite(input.startNudgeMs ?? 0) ? (input.startNudgeMs ?? 0) : 0) / 1000;
  const endNudgeSec =
    (Number.isFinite(input.endNudgeMs ?? 0) ? (input.endNudgeMs ?? 0) : 0) / 1000;

  let rawStart: number;
  let rawEnd: number;
  let source: ResolvedCueTiming["source"];

  if (input.selectedRange && input.cues.length > 0) {
    const lo = Math.max(
      0,
      Math.min(input.selectedRange.startIdx, input.selectedRange.endIdx),
    );
    const hi = Math.min(
      input.cues.length - 1,
      Math.max(input.selectedRange.startIdx, input.selectedRange.endIdx),
    );
    const slice = input.cues.slice(lo, hi + 1);
    if (slice.length > 0) {
      rawStart = Math.min(...slice.map((c) => c.startSeconds)) - offsetSec;
      rawEnd = Math.max(...slice.map((c) => c.endSeconds)) - offsetSec;
      source = "selected_range";
    } else {
      rawStart = Math.max(0, input.currentTimeSec - 1.5);
      rawEnd = input.currentTimeSec + 1.5;
      source = "fallback";
    }
  } else if (
    input.activeCueIndex != null &&
    input.activeCueIndex >= 0 &&
    input.activeCueIndex < input.cues.length
  ) {
    const active = input.cues[input.activeCueIndex];
    let minStart = active.startSeconds;
    let maxEnd = active.endSeconds;
    for (const c of input.cues) {
      if (c.startSeconds < maxEnd && c.endSeconds > minStart) {
        minStart = Math.min(minStart, c.startSeconds);
        maxEnd = Math.max(maxEnd, c.endSeconds);
      }
    }
    rawStart = minStart - offsetSec;
    rawEnd = maxEnd - offsetSec;
    source = "active_cue";
  } else if (
    input.liveSubStartSec != null &&
    input.liveSubEndSec != null &&
    Number.isFinite(input.liveSubStartSec) &&
    Number.isFinite(input.liveSubEndSec) &&
    input.liveSubEndSec > input.liveSubStartSec
  ) {
    rawStart = input.liveSubStartSec;
    rawEnd = input.liveSubEndSec;
    source = "live_sub";
  } else {
    rawStart = Math.max(0, input.currentTimeSec - 1.5);
    rawEnd = input.currentTimeSec + 1.5;
    source = "fallback";
  }

  let start = rawStart - padStartSec + startNudgeSec;
  let end = rawEnd + padEndSec + endNudgeSec;

  const hasDur = Number.isFinite(input.durationSec) && input.durationSec > 0;
  start = Math.max(0, start);
  if (hasDur) {
    start = Math.min(start, input.durationSec);
    end = Math.min(end, input.durationSec);
  }
  if (end <= start) {
    end = hasDur ? Math.min(input.durationSec, start + 0.5) : start + 0.5;
  }

  return { startSeconds: start, endSeconds: end, source };
}

export function formatCueRangeLabel(startSeconds: number, endSeconds: number): string {
  const fmt = (s: number) => {
    const safe = Math.max(0, Number.isFinite(s) ? s : 0);
    const m = Math.floor(safe / 60);
    const sec = safe % 60;
    return `${m}:${sec < 10 ? "0" : ""}${sec.toFixed(1)}`;
  };
  return `${fmt(startSeconds)} – ${fmt(endSeconds)}`;
}
