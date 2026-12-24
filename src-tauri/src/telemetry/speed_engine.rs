use std::collections::{HashMap, HashSet};

use crate::db::models::MediaCategory;

use super::config::TelemetryConfig;
use super::text_cleaner::audiovisual_cue_key;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakKind {
    Pause,
    LookupOpen,
    LookupClose,
    WindowUnfocus,
}

impl BreakKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::LookupOpen => "lookup_open",
            Self::LookupClose => "lookup_close",
            Self::WindowUnfocus => "window_unfocus",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, String> {
        match s {
            "pause" => Ok(Self::Pause),
            "lookup_open" => Ok(Self::LookupOpen),
            "lookup_close" => Ok(Self::LookupClose),
            "window_unfocus" => Ok(Self::WindowUnfocus),
            other => Err(format!("Unknown break kind: {other}")),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ReadingLedgerEntry {
    pub event_uid: String,
    pub timestamp_ms: i64,
    pub cleaned_char_count: i64,
    pub pages_delta: i64,
    pub media_position_ms: Option<i64>,
    pub revision: i64,
    pub is_replay: bool,
    pub cue_key: Option<(i64, u64)>,
}

#[derive(Debug, Clone, Default)]
pub struct SessionTotals {
    pub active_reading_seconds: f64,
    pub lookup_seconds: f64,
    pub raw_seconds: f64,
    pub media_duration_seconds: f64,
    pub characters_read: i64,
    pub pages_read: i64,
    pub lines_count: i64,
    pub credited_events: usize,
    pub live_cph: f64,
    pub live_pph: f64,
    pub clock_paced: bool,
}

#[derive(Debug, Clone)]
struct LookupInterval {
    start_ms: i64,
    end_ms: i64,
}

#[derive(Debug, Clone)]
pub struct SessionAccumulator {
    category: MediaCategory,
    events: HashMap<String, ReadingLedgerEntry>,
    seen_cues: HashSet<(i64, u64)>,
    breaks: Vec<(i64, BreakKind)>,
    standalone_lookups: Vec<(i64, i64)>, // (timestamp_ms, dwell_ms)
    clock_paced: bool,
    heartbeat_active_seconds: f64,
    heartbeat_media_seconds: f64,
    heartbeat_raw_seconds: f64,
}

impl SessionAccumulator {
    pub fn new(category: MediaCategory) -> Self {
        Self {
            category,
            events: HashMap::new(),
            seen_cues: HashSet::new(),
            breaks: Vec::new(),
            standalone_lookups: Vec::new(),
            clock_paced: category.is_clock_paced(),
            heartbeat_active_seconds: 0.0,
            heartbeat_media_seconds: 0.0,
            heartbeat_raw_seconds: 0.0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_reading_event(
        &mut self,
        event_uid: String,
        timestamp_ms: i64,
        cleaned_text: &str,
        raw_char_count: i64,
        pages_delta: i64,
        media_position_ms: Option<i64>,
        revision: i64,
    ) -> (bool, bool) {
        let char_count = raw_char_count.max(0);
        let pages = pages_delta.max(0);
        if let Some(existing) = self.events.get_mut(&event_uid) {
            if revision <= existing.revision {
                return (false, existing.is_replay);
            }
            existing.timestamp_ms = timestamp_ms;
            existing.cleaned_char_count = if existing.is_replay { 0 } else { char_count };
            existing.pages_delta = pages;
            existing.media_position_ms = media_position_ms;
            existing.revision = revision;
            return (true, existing.is_replay);
        }

        let cue_key = if self.category.is_clock_paced() {
            audiovisual_cue_key(media_position_ms, cleaned_text)
        } else {
            None
        };
        let is_replay = cue_key
            .map(|k| !self.seen_cues.insert(k))
            .unwrap_or(false);

        self.events.insert(
            event_uid.clone(),
            ReadingLedgerEntry {
                event_uid,
                timestamp_ms,
                cleaned_char_count: if is_replay { 0 } else { char_count },
                pages_delta: pages,
                media_position_ms,
                revision,
                is_replay,
                cue_key,
            },
        );
        (true, is_replay)
    }

    pub fn add_break(&mut self, timestamp_ms: i64, kind: BreakKind) {
        self.breaks.push((timestamp_ms, kind));
    }

    pub fn add_lookup(&mut self, timestamp_ms: i64, dwell_ms: i64) {
        if dwell_ms > 0 {
            self.standalone_lookups.push((timestamp_ms, dwell_ms));
        }
    }

    pub fn restore_clock_paced_state(
        &mut self,
        active_reading_seconds: f64,
        media_duration_seconds: f64,
        raw_seconds: f64,
    ) {
        if active_reading_seconds > 0.0 || media_duration_seconds > 0.0 || raw_seconds > 0.0 {
            self.clock_paced = true;
            self.heartbeat_active_seconds = active_reading_seconds.max(0.0);
            self.heartbeat_media_seconds = media_duration_seconds.max(0.0);
            self.heartbeat_raw_seconds = raw_seconds.max(active_reading_seconds).max(0.0);
        }
    }

    pub fn add_heartbeat(
        &mut self,
        timestamp_ms: i64,
        wall_delta_ms: i64,
        media_duration_delta_ms: i64,
        paused: bool,
        focused: bool,
        config: &TelemetryConfig,
    ) {
        if !self.category.is_clock_paced() || paused || !focused {
            return;
        }
        let wall_s = (wall_delta_ms as f64 / 1000.0).clamp(0.0, 60.0);
        let media_s = (media_duration_delta_ms as f64 / 1000.0).clamp(0.0, 120.0);
        if wall_s <= 0.0 && media_s <= 0.0 {
            return;
        }
        self.clock_paced = true;
        let intervals = self.merged_lookup_intervals(config);
        let span_start = timestamp_ms.saturating_sub(wall_delta_ms.max(0));
        let lookup_overlap = interval_overlap_seconds(&intervals, span_start, timestamp_ms);
        let net_active = (wall_s - lookup_overlap).max(0.0);
        self.heartbeat_raw_seconds += wall_s;
        self.heartbeat_active_seconds += net_active;
        self.heartbeat_media_seconds += media_s;
    }

    fn merged_lookup_intervals(&self, config: &TelemetryConfig) -> Vec<LookupInterval> {
        let max_credit_ms = (config.max_lookup_credit_seconds.max(0.0) * 1000.0).round() as i64;
        if max_credit_ms <= 0 {
            return Vec::new();
        }
        let mut sorted_breaks = self.breaks.clone();
        sorted_breaks.sort_by_key(|(ts, _)| *ts);

        let mut break_intervals = Vec::new();
        let mut open_ts: Option<i64> = None;
        for (ts, kind) in &sorted_breaks {
            match kind {
                BreakKind::LookupOpen => {
                    if open_ts.is_none() {
                        open_ts = Some(*ts);
                    }
                }
                BreakKind::LookupClose | BreakKind::Pause | BreakKind::WindowUnfocus => {
                    if let Some(start) = open_ts.take() {
                        if *ts > start {
                            break_intervals.push(LookupInterval {
                                start_ms: start,
                                end_ms: (*ts).min(start.saturating_add(max_credit_ms)),
                            });
                        }
                    }
                }
            }
        }

        let mut raw_intervals = break_intervals.clone();
        for &(ts, dwell_ms) in &self.standalone_lookups {
            let clamped = dwell_ms.min(max_credit_ms);
            if clamped > 0 {
                // Suppress standalone dwell covered by or bordering an explicit [LookupOpen, ...] bout.
                let covered_by_break = break_intervals
                    .iter()
                    .any(|b| ts >= b.start_ms && ts <= b.end_ms);
                if !covered_by_break {
                    raw_intervals.push(LookupInterval {
                        start_ms: ts.saturating_sub(clamped),
                        end_ms: ts,
                    });
                }
            }
        }

        if raw_intervals.is_empty() {
            return Vec::new();
        }
        raw_intervals.sort_by_key(|i| (i.start_ms, i.end_ms));

        let mut merged: Vec<LookupInterval> = Vec::with_capacity(raw_intervals.len());
        for iv in raw_intervals {
            if let Some(last) = merged.last_mut() {
                if iv.start_ms <= last.end_ms {
                    last.end_ms = last
                        .end_ms
                        .max(iv.end_ms)
                        .min(last.start_ms.saturating_add(max_credit_ms));
                    continue;
                }
            }
            merged.push(iv);
        }
        merged
    }

    pub fn compute_totals(&self, config: &TelemetryConfig) -> SessionTotals {
        let lookup_intervals = self.merged_lookup_intervals(config);
        let lookup_seconds: f64 = lookup_intervals
            .iter()
            .map(|iv| (iv.end_ms - iv.start_ms) as f64 / 1000.0)
            .sum();

        let mut ordered: Vec<&ReadingLedgerEntry> = self.events.values().collect();
        ordered.sort_by(|a, b| a.timestamp_ms.cmp(&b.timestamp_ms).then(a.event_uid.cmp(&b.event_uid)));

        if self.clock_paced {
            let mut chars = 0i64;
            let mut pages = 0i64;
            let mut lines = 0i64;
            for ev in &ordered {
                if !ev.is_replay {
                    chars += ev.cleaned_char_count;
                    pages += ev.pages_delta;
                    lines += 1;
                }
            }
            let active = self.heartbeat_active_seconds;
            let live_cph = if active > 5.0 && chars > 0 {
                (chars as f64 * 3600.0) / active
            } else {
                0.0
            };
            let live_pph = if active > 5.0 && pages > 0 {
                (pages as f64 * 3600.0) / active
            } else {
                0.0
            };
            return SessionTotals {
                active_reading_seconds: active,
                lookup_seconds,
                raw_seconds: self.heartbeat_raw_seconds,
                media_duration_seconds: self.heartbeat_media_seconds,
                characters_read: chars,
                pages_read: pages,
                lines_count: lines,
                credited_events: lines as usize,
                live_cph,
                live_pph,
                clock_paced: true,
            };
        }

        if ordered.is_empty() {
            return SessionTotals {
                lookup_seconds,
                ..SessionTotals::default()
            };
        }

        let mut stop_breaks: Vec<i64> = self
            .breaks
            .iter()
            .filter(|(_, k)| matches!(k, BreakKind::Pause | BreakKind::WindowUnfocus))
            .map(|(ts, _)| *ts)
            .collect();
        stop_breaks.sort_unstable();
        stop_breaks.dedup();

        let session_gap_ms = (config.session_gap_seconds * 1000.0).round() as i64;
        let max_span_s = 300.0_f64.min(config.session_gap_seconds.max(2.0));

        // Build spans using deferred next-event attribution (or explicit closing Pause/Unfocus).
        struct Span {
            chars: i64,
            pages: i64,
            net_gap: f64,
            raw_gap: f64,
            unbroken: bool,
        }

        let mut spans = Vec::with_capacity(ordered.len());
        let mut usable_cps = Vec::new();
        let mut lines_count = 0i64;

        for idx in 0..ordered.len() {
            let cur = ordered[idx];
            let next_ev_ts = ordered.get(idx + 1).map(|e| e.timestamp_ms);
            // Check if a pause/unfocus break occurs strictly after cur.timestamp_ms.
            let next_break_pos = stop_breaks.partition_point(|&b| b <= cur.timestamp_ms);
            let next_break_ts = stop_breaks.get(next_break_pos).copied();

            let (end_ts, unbroken) = match (next_ev_ts, next_break_ts) {
                (Some(nt), Some(bt)) if bt < nt => {
                    let gap_ms = bt - cur.timestamp_ms;
                    (bt, gap_ms > 0 && gap_ms <= session_gap_ms)
                }
                (Some(nt), _) => {
                    let gap_ms = nt - cur.timestamp_ms;
                    (nt, gap_ms > 0 && gap_ms <= session_gap_ms)
                }
                (None, Some(bt)) => {
                    let gap_ms = bt - cur.timestamp_ms;
                    (bt, gap_ms > 0 && gap_ms <= session_gap_ms)
                }
                (None, None) => {
                    // Trailing event without a following event or closing break: deferred.
                    continue;
                }
            };

            if !cur.is_replay {
                lines_count += 1;
            }
            let raw_gap = if unbroken {
                ((end_ts - cur.timestamp_ms) as f64 / 1000.0).max(0.0)
            } else {
                0.0
            };
            let overlap = if unbroken {
                interval_overlap_seconds(&lookup_intervals, cur.timestamp_ms, end_ts)
            } else {
                0.0
            };
            let net_gap = (raw_gap - overlap).max(0.0);

            if unbroken
                && cur.cleaned_char_count >= 5
                && (1.0..=300.0).contains(&raw_gap)
                && (1.0..=300.0).contains(&net_gap)
            {
                usable_cps.push(cur.cleaned_char_count as f64 / net_gap);
            }

            spans.push(Span {
                chars: cur.cleaned_char_count,
                pages: cur.pages_delta,
                net_gap,
                raw_gap,
                unbroken,
            });
        }

        let median_cps = if usable_cps.is_empty() {
            1.0 / 3.0 // 3.0s/char fallback until usable samples exist
        } else {
            usable_cps.sort_by(|a, b| a.total_cmp(b));
            let mid = usable_cps.len() / 2;
            if usable_cps.len() % 2 == 1 {
                usable_cps[mid]
            } else {
                (usable_cps[mid - 1] + usable_cps[mid]) / 2.0
            }
        };

        let mut active_reading_seconds = 0.0;
        let mut raw_seconds = 0.0;
        let mut characters_read = 0i64;
        let mut pages_read = 0i64;

        for span in &spans {
            characters_read += span.chars;
            pages_read += span.pages;
            if !span.unbroken {
                continue;
            }
            raw_seconds += span.raw_gap;
            let cap = if span.chars > 0 {
                ((span.chars as f64 / median_cps) * config.adaptive_tolerance).clamp(2.0, max_span_s)
            } else if span.pages > 0 {
                (60.0 * span.pages as f64).clamp(2.0, max_span_s)
            } else {
                0.0
            };
            active_reading_seconds += span.net_gap.min(cap);
        }

        let credited_events = spans.len();
        let anti_spike_ready = credited_events >= 5 && active_reading_seconds > 5.0;
        let live_cph = if anti_spike_ready && characters_read > 0 {
            (characters_read as f64 * 3600.0) / active_reading_seconds
        } else {
            0.0
        };
        let live_pph = if anti_spike_ready && pages_read > 0 {
            (pages_read as f64 * 3600.0) / active_reading_seconds
        } else {
            0.0
        };

        SessionTotals {
            active_reading_seconds,
            lookup_seconds,
            raw_seconds,
            media_duration_seconds: 0.0,
            characters_read,
            pages_read,
            lines_count,
            credited_events,
            live_cph,
            live_pph,
            clock_paced: false,
        }
    }
}

fn interval_overlap_seconds(intervals: &[LookupInterval], start_ms: i64, end_ms: i64) -> f64 {
    if end_ms <= start_ms || intervals.is_empty() {
        return 0.0;
    }
    let mut overlap_ms = 0i64;
    for iv in intervals {
        if iv.end_ms <= start_ms {
            continue;
        }
        if iv.start_ms >= end_ms {
            break;
        }
        let s = iv.start_ms.max(start_ms);
        let e = iv.end_ms.min(end_ms);
        if e > s {
            overlap_ms += e - s;
        }
    }
    overlap_ms as f64 / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn adaptive_cap_reprices_afk_spike_and_separates_lookup_time() {
        let cfg = TelemetryConfig::default();
        let mut acc = SessionAccumulator::new(MediaCategory::Reading);
        let mut t = 1_000_000i64;
        // 5 steady lines of 30 chars every 6s -> median_cps = 5.0 -> cap = (30/5)*2.5 = 15s
        for i in 0..5 {
            acc.upsert_reading_event(format!("e{i}"), t, "x", 30, 0, None, 1);
            t += 6_000;
        }
        // Line 5 sits for 100s (AFK/slow), with a 10s lookup in the middle.
        acc.upsert_reading_event("e5".into(), t, "x", 30, 0, None, 1);
        acc.add_break(t + 2_000, BreakKind::LookupOpen);
        acc.add_break(t + 12_000, BreakKind::LookupClose);
        // Closing line 6 (deferred attribution means line 6 itself isn't credited yet)
        acc.upsert_reading_event("e6".into(), t + 100_000, "x", 30, 0, None, 1);

        let totals = acc.compute_totals(&cfg);
        assert_eq!(totals.characters_read, 180); // 6 * 30
        assert!((totals.lookup_seconds - 10.0).abs() < 1e-6);
        // 5 * 6.0 + min(100 - 10, 15.0) = 45.0s
        assert!((totals.active_reading_seconds - 45.0).abs() < 1e-6);
        assert!(totals.live_cph > 0.0);
    }

    #[test]
    fn audiovisual_heartbeats_and_cue_replay_deduplicate_chars() {
        let cfg = TelemetryConfig::default();
        let mut acc = SessionAccumulator::new(MediaCategory::Watching);
        // First time hearing cue at 10s
        let (_, r1) = acc.upsert_reading_event("c1".into(), 10_000, "ありがとう", 5, 0, Some(10_000), 1);
        assert!(!r1);
        // Rewind and replay same cue at 10s under a new event_uid
        let (_, r2) = acc.upsert_reading_event("c2".into(), 22_000, "ありがとう", 5, 0, Some(10_100), 1);
        assert!(r2);
        // Heartbeats during dialogue-free action scene
        acc.add_heartbeat(30_000, 10_000, 10_000, false, true, &cfg);
        acc.add_heartbeat(40_000, 10_000, 12_000, false, true, &cfg);
        acc.add_heartbeat(50_000, 10_000, 10_000, true, true, &cfg); // paused -> 0 credit

        let totals = acc.compute_totals(&cfg);
        assert!(totals.clock_paced);
        assert_eq!(totals.characters_read, 5, "replayed cue must not double-count chars");
        assert!((totals.active_reading_seconds - 20.0).abs() < 1e-6);
        assert!((totals.media_duration_seconds - 22.0).abs() < 1e-6);
    }

    #[test]
    fn watching_credits_subtitle_lines_before_first_heartbeat() {
        let cfg = TelemetryConfig::default();
        let mut acc = SessionAccumulator::new(MediaCategory::Watching);
        let (applied, replay) = acc.upsert_reading_event(
            "c1".into(),
            10_000,
            "旅の始まり",
            5,
            0,
            Some(5_000),
            1,
        );
        assert!(applied);
        assert!(!replay);

        let totals = acc.compute_totals(&cfg);
        assert!(totals.clock_paced);
        assert_eq!(totals.lines_count, 1);
        assert_eq!(totals.characters_read, 5);
        assert_eq!(totals.active_reading_seconds, 0.0);
    }

    proptest! {
        #[test]
        fn proptest_adaptive_time_bounds_and_revision_idempotency(
            gaps_ms in prop::collection::vec(1000i64..400_000, 2..15),
            chars in prop::collection::vec(5i64..200, 2..15),
            lookup_dwell in 0i64..150_000,
        ) {
            let cfg = TelemetryConfig::default();
            let count = gaps_ms.len().min(chars.len());
            let mut acc = SessionAccumulator::new(MediaCategory::Reading);
            let mut t = 10_000_000i64;
            for i in 0..count {
                acc.upsert_reading_event(format!("ev-{i}"), t, "あ", chars[i], 0, None, 1);
                t += gaps_ms[i];
            }
            let base = acc.compute_totals(&cfg);
            prop_assert!(base.active_reading_seconds >= 0.0);
            prop_assert!(base.active_reading_seconds <= base.raw_seconds + 1e-9);
            prop_assert!(base.active_reading_seconds <= (count as f64) * 300.0 + 1e-9);

            // Re-ingesting identical revision must be idempotent.
            let mut acc_dup = acc.clone();
            acc_dup.upsert_reading_event("ev-0".into(), 10_000_000, "あ", chars[0] + 50, 0, None, 1);
            let after_dup = acc_dup.compute_totals(&cfg);
            prop_assert_eq!(after_dup.characters_read, base.characters_read);

            // Adding a lookup interval must keep active_reading_seconds bounded and record lookup_seconds.
            let mut acc_lookup = acc.clone();
            acc_lookup.add_lookup(10_000_000 + gaps_ms[0], lookup_dwell);
            let with_lookup = acc_lookup.compute_totals(&cfg);
            prop_assert!(with_lookup.active_reading_seconds >= 0.0);
            prop_assert!(with_lookup.active_reading_seconds <= with_lookup.raw_seconds + 1e-9);
            prop_assert!(with_lookup.lookup_seconds <= cfg.max_lookup_credit_seconds + 1e-9);
        }
    }
}
