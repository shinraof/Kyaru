use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::media_assets::{
    parse_unit_progress, HoshiEpubProgress, HoshiHighlight, MangaReaderProgress,
    MediaPlaybackProgress, UnitReaderProgress,
};

use super::snapshot::{
    allowed_sync_setting_keys, tombstone_key, AggregateSnapshot, EventChunkPayload, GoalSnapshot,
    MediaBlobMeta, MilestoneSnapshot, SessionSnapshot, SettingSnapshot, SyncSettingsOptions,
    TagSnapshot, TombstoneSnapshot, UnitSnapshot, WorkSnapshot, OPT_IN_JIMAKU_SETTING_KEY,
    OPT_IN_MEDIA_SERVERS_SETTING_KEY, WHITELISTED_SYNC_SETTINGS,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityUidRemap {
    pub work_uid_map: BTreeMap<String, String>,
    pub unit_uid_map: BTreeMap<String, String>,
}

impl EntityUidRemap {
    pub fn is_empty(&self) -> bool {
        self.work_uid_map.is_empty() && self.unit_uid_map.is_empty()
    }

    pub fn resolve_work<'a>(&'a self, uid: &'a str) -> &'a str {
        let mut cur = uid;
        for _ in 0..16 {
            match self.work_uid_map.get(cur) {
                Some(next) if next != cur => cur = next.as_str(),
                _ => break,
            }
        }
        cur
    }

    pub fn resolve_unit<'a>(&'a self, uid: &'a str) -> &'a str {
        let mut cur = uid;
        for _ in 0..16 {
            match self.unit_uid_map.get(cur) {
                Some(next) if next != cur => cur = next.as_str(),
                _ => break,
            }
        }
        cur
    }
}

#[derive(Debug, Clone)]
pub struct MergeOutcome {
    pub merged: AggregateSnapshot,
    pub uid_remap: EntityUidRemap,
    pub auto_merged_duplicates: usize,
}

fn lww_meta_wins(
    a_ts: i64,
    a_dev: &str,
    a_tie: &str,
    b_ts: i64,
    b_dev: &str,
    b_tie: &str,
) -> bool {
    (a_ts, a_dev, a_tie) >= (b_ts, b_dev, b_tie)
}

fn merge_field_lww<T: Clone + PartialEq + Serialize>(
    base: Option<&T>,
    local: &T,
    remote: &T,
    local_meta: (i64, &str),
    remote_meta: (i64, &str),
) -> T {
    if local == remote {
        return local.clone();
    }
    if let Some(b) = base {
        if local == b {
            return remote.clone();
        }
        if remote == b {
            return local.clone();
        }
    }
    let l_tie = serde_json::to_string(local).unwrap_or_default();
    let r_tie = serde_json::to_string(remote).unwrap_or_default();
    if lww_meta_wins(
        local_meta.0,
        local_meta.1,
        &l_tie,
        remote_meta.0,
        remote_meta.1,
        &r_tie,
    ) {
        local.clone()
    } else {
        remote.clone()
    }
}

fn merge_option_lww<T: Clone + PartialEq + Serialize>(
    base: Option<&Option<T>>,
    local: &Option<T>,
    remote: &Option<T>,
    local_meta: (i64, &str),
    remote_meta: (i64, &str),
) -> Option<T> {
    match (local, remote) {
        (Some(l), None) => {
            if base.is_some_and(|b| b.as_ref() == Some(l)) {
                None
            } else {
                Some(l.clone())
            }
        }
        (None, Some(r)) => {
            if base.is_some_and(|b| b.as_ref() == Some(r)) {
                None
            } else {
                Some(r.clone())
            }
        }
        (None, None) => None,
        (Some(_), Some(_)) => merge_field_lww(base, local, remote, local_meta, remote_meta),
    }
}

fn effective_percent_complete(prog: &UnitReaderProgress) -> f64 {
    let mut pct = if prog.percent_complete.is_finite() {
        prog.percent_complete.clamp(0.0, 100.0)
    } else {
        0.0
    };
    if pct <= 0.0 {
        if let Some(bm) = prog.epub.as_ref().and_then(|e| e.bookmark.as_ref()) {
            if bm.progress.is_finite() && bm.progress > 0.0 {
                pct = (bm.progress * 100.0).clamp(0.0, 100.0);
            }
        }
    }
    if pct <= 0.0 {
        if let Some(m) = prog.manga.as_ref() {
            if m.current_page > 0 && m.total_pages > 0 {
                pct = ((m.current_page as f64 / m.total_pages as f64) * 100.0).clamp(0.0, 100.0);
            }
        }
    }
    if pct <= 0.0 {
        if let Some(p) = prog.playback.as_ref() {
            if p.position_seconds.is_finite()
                && p.duration_seconds.is_finite()
                && p.position_seconds > 0.0
                && p.duration_seconds > 0.0
            {
                pct = ((p.position_seconds / p.duration_seconds) * 100.0).clamp(0.0, 100.0);
            }
        }
    }
    pct
}

fn surface_progress_scalar(prog: &UnitReaderProgress) -> i64 {
    if let Some(bm) = prog.epub.as_ref().and_then(|e| e.bookmark.as_ref()) {
        return bm.character_count.max(bm.chapter_index);
    }
    if let Some(m) = prog.manga.as_ref() {
        return m.current_page;
    }
    if let Some(p) = prog.playback.as_ref() {
        if p.position_seconds.is_finite() && p.position_seconds > 0.0 {
            return (p.position_seconds * 1000.0).round() as i64;
        }
    }
    0
}

fn progress_local_wins(
    lp: &UnitReaderProgress,
    rp: &UnitReaderProgress,
    lm: (i64, &str),
    rm: (i64, &str),
) -> bool {
    let l_pct = (effective_percent_complete(lp) * 10_000.0).round() as i64;
    let r_pct = (effective_percent_complete(rp) * 10_000.0).round() as i64;
    let l_pos = surface_progress_scalar(lp);
    let r_pos = surface_progress_scalar(rp);
    let l_json = serde_json::to_string(lp).unwrap_or_default();
    let r_json = serde_json::to_string(rp).unwrap_or_default();

    (lp.updated_at, l_pct, l_pos, lm.0, lm.1, l_json)
        >= (rp.updated_at, r_pct, r_pos, rm.0, rm.1, r_json)
}

fn merge_highlights(
    base_hl: Option<&[HoshiHighlight]>,
    local_hl: &[HoshiHighlight],
    remote_hl: &[HoshiHighlight],
    local_prog_updated_at: i64,
    remote_prog_updated_at: i64,
    lm: (i64, &str),
    rm: (i64, &str),
) -> Vec<HoshiHighlight> {
    let base_map: HashMap<&str, &HoshiHighlight> = base_hl
        .unwrap_or(&[])
        .iter()
        .map(|h| (h.id.as_str(), h))
        .collect();
    let local_map: HashMap<&str, &HoshiHighlight> =
        local_hl.iter().map(|h| (h.id.as_str(), h)).collect();
    let remote_map: HashMap<&str, &HoshiHighlight> =
        remote_hl.iter().map(|h| (h.id.as_str(), h)).collect();

    let mut all_ids: BTreeSet<&str> = BTreeSet::new();
    all_ids.extend(local_map.keys().copied());
    all_ids.extend(remote_map.keys().copied());

    let mut merged = Vec::with_capacity(all_ids.len());
    for id in all_ids {
        let bh = base_map.get(id).copied();
        let lh = local_map.get(id).copied();
        let rh = remote_map.get(id).copied();

        let chosen: Option<&HoshiHighlight> = match (lh, rh) {
            (Some(l), Some(r)) => {
                if l == r {
                    Some(l)
                } else if bh == Some(l) {
                    Some(r)
                } else if bh == Some(r) {
                    Some(l)
                } else {
                    let l_json = serde_json::to_string(l).unwrap_or_default();
                    let r_json = serde_json::to_string(r).unwrap_or_default();
                    if (local_prog_updated_at, l.created_at, lm.0, lm.1, l_json)
                        >= (remote_prog_updated_at, r.created_at, rm.0, rm.1, r_json)
                    {
                        Some(l)
                    } else {
                        Some(r)
                    }
                }
            }
            (Some(l), None) => match bh {
                None => Some(l),
                Some(b) if b == l => None,
                Some(_) => {
                    if local_prog_updated_at > remote_prog_updated_at {
                        Some(l)
                    } else {
                        None
                    }
                }
            },
            (None, Some(r)) => match bh {
                None => Some(r),
                Some(b) if b == r => None,
                Some(_) => {
                    if remote_prog_updated_at > local_prog_updated_at {
                        Some(r)
                    } else {
                        None
                    }
                }
            },
            (None, None) => None,
        };
        if let Some(h) = chosen {
            merged.push(h.clone());
        }
    }

    merged.sort_by(|a, b| (a.created_at, a.id.as_str()).cmp(&(b.created_at, b.id.as_str())));
    merged
}

#[allow(clippy::too_many_arguments)]
fn merge_epub_progress(
    base: Option<&HoshiEpubProgress>,
    local: Option<&HoshiEpubProgress>,
    remote: Option<&HoshiEpubProgress>,
    local_wins: bool,
    local_prog_updated_at: i64,
    remote_prog_updated_at: i64,
    lm: (i64, &str),
    rm: (i64, &str),
) -> Option<HoshiEpubProgress> {
    match (local, remote) {
        (None, None) => None,
        (Some(le), None) => Some(le.clone()),
        (None, Some(re)) => Some(re.clone()),
        (Some(le), Some(re)) => {
            let (win, lose) = if local_wins { (le, re) } else { (re, le) };
            let highlights = merge_highlights(
                base.map(|b| b.highlights.as_slice()),
                &le.highlights,
                &re.highlights,
                local_prog_updated_at,
                remote_prog_updated_at,
                lm,
                rm,
            );
            Some(HoshiEpubProgress {
                bookmark: win.bookmark.clone().or_else(|| lose.bookmark.clone()),
                highlights,
                sasayaki: win.sasayaki.clone().or_else(|| lose.sasayaki.clone()),
                book_id: win.book_id.clone().or_else(|| lose.book_id.clone()),
                font_size: win.font_size.or(lose.font_size),
                layout_mode: win.layout_mode.clone().or_else(|| lose.layout_mode.clone()),
                flow_mode: win.flow_mode.clone().or_else(|| lose.flow_mode.clone()),
                line_height: win.line_height.or(lose.line_height),
                furigana_mode: win
                    .furigana_mode
                    .clone()
                    .or_else(|| lose.furigana_mode.clone()),
                reader_theme: win
                    .reader_theme
                    .clone()
                    .or_else(|| lose.reader_theme.clone()),
                font_family: win.font_family.clone().or_else(|| lose.font_family.clone()),
                horizontal_padding: win.horizontal_padding.or(lose.horizontal_padding),
            })
        }
    }
}

fn merge_manga_progress(
    local: Option<&MangaReaderProgress>,
    remote: Option<&MangaReaderProgress>,
    local_wins: bool,
) -> Option<MangaReaderProgress> {
    match (local, remote) {
        (None, None) => None,
        (Some(lm), None) => Some(lm.clone()),
        (None, Some(rm)) => Some(rm.clone()),
        (Some(lm), Some(rm)) => {
            let (win, lose) = if local_wins { (lm, rm) } else { (rm, lm) };
            Some(MangaReaderProgress {
                current_page: win.current_page,
                total_pages: lm.total_pages.max(rm.total_pages),
                page_mode: win.page_mode.clone().or_else(|| lose.page_mode.clone()),
                reading_direction: win
                    .reading_direction
                    .clone()
                    .or_else(|| lose.reading_direction.clone()),
                zoom_mode: win.zoom_mode.clone().or_else(|| lose.zoom_mode.clone()),
                first_page_single: win.first_page_single.or(lose.first_page_single),
                mokuro_visible: win.mokuro_visible.or(lose.mokuro_visible),
                mokuro_display_mode: win
                    .mokuro_display_mode
                    .clone()
                    .or_else(|| lose.mokuro_display_mode.clone()),
                mokuro_font_scale: win.mokuro_font_scale.or(lose.mokuro_font_scale),
                reader_theme: win
                    .reader_theme
                    .clone()
                    .or_else(|| lose.reader_theme.clone()),
                mokuro_asset_uri: win
                    .mokuro_asset_uri
                    .clone()
                    .or_else(|| lose.mokuro_asset_uri.clone()),
            })
        }
    }
}

fn merge_playback_progress(
    local: Option<&MediaPlaybackProgress>,
    remote: Option<&MediaPlaybackProgress>,
    local_wins: bool,
) -> Option<MediaPlaybackProgress> {
    match (local, remote) {
        (None, None) => None,
        (Some(lp), None) => Some(lp.clone()),
        (None, Some(rp)) => Some(rp.clone()),
        (Some(lp), Some(rp)) => {
            let (win, lose) = if local_wins { (lp, rp) } else { (rp, lp) };
            Some(MediaPlaybackProgress {
                position_seconds: win.position_seconds,
                duration_seconds: lp.duration_seconds.max(rp.duration_seconds),
                playback_rate: win.playback_rate,
                subtitle_track: win
                    .subtitle_track
                    .clone()
                    .or_else(|| lose.subtitle_track.clone()),
                audio_track: win.audio_track.clone().or_else(|| lose.audio_track.clone()),
                subtitle_offset_seconds: win
                    .subtitle_offset_seconds
                    .or(lose.subtitle_offset_seconds),
                subtitle_asset_uri: win
                    .subtitle_asset_uri
                    .clone()
                    .or_else(|| lose.subtitle_asset_uri.clone()),
            })
        }
    }
}

pub fn merge_reader_progress_json(
    base: Option<&str>,
    local: &str,
    remote: &str,
    lm: (i64, &str),
    rm: (i64, &str),
) -> String {
    if local == remote {
        return local.to_string();
    }
    if let Some(b) = base {
        if local == b {
            return remote.to_string();
        }
        if remote == b {
            return local.to_string();
        }
    }
    let l_empty = local.trim().is_empty() || local.trim() == "{}";
    let r_empty = remote.trim().is_empty() || remote.trim() == "{}";
    if l_empty && !r_empty {
        return remote.to_string();
    }
    if r_empty && !l_empty {
        return local.to_string();
    }

    let bp = base.map(parse_unit_progress);
    let lp = parse_unit_progress(local);
    let rp = parse_unit_progress(remote);

    let local_wins = progress_local_wins(&lp, &rp, lm, rm);
    let (win, lose) = if local_wins { (&lp, &rp) } else { (&rp, &lp) };

    let epub = merge_epub_progress(
        bp.as_ref().and_then(|b| b.epub.as_ref()),
        lp.epub.as_ref(),
        rp.epub.as_ref(),
        local_wins,
        lp.updated_at,
        rp.updated_at,
        lm,
        rm,
    );
    let manga = merge_manga_progress(lp.manga.as_ref(), rp.manga.as_ref(), local_wins);
    let playback = merge_playback_progress(lp.playback.as_ref(), rp.playback.as_ref(), local_wins);

    let mut extra_keys: BTreeSet<String> = BTreeSet::new();
    if let Some(ref b) = bp {
        extra_keys.extend(b.extra.keys().cloned());
    }
    extra_keys.extend(lp.extra.keys().cloned());
    extra_keys.extend(rp.extra.keys().cloned());
    let mut extra = BTreeMap::new();
    for k in extra_keys {
        let bv = bp.as_ref().and_then(|b| b.extra.get(&k)).cloned();
        let lv = lp.extra.get(&k).cloned();
        let rv = rp.extra.get(&k).cloned();
        let chosen = if lv == rv {
            lv
        } else if bv.is_some() && lv == bv {
            rv
        } else if bv.is_some() && rv == bv {
            lv
        } else if bv.is_none() && lv.is_none() {
            rv
        } else if (bv.is_none() && rv.is_none()) || local_wins {
            lv
        } else {
            rv
        };
        if let Some(v) = chosen {
            extra.insert(k, v);
        }
    }

    let merged = UnitReaderProgress {
        schema_version: lp.schema_version.max(rp.schema_version),
        active_surface: win
            .active_surface
            .clone()
            .or_else(|| lose.active_surface.clone()),
        percent_complete: win.percent_complete,
        epub,
        manga,
        playback,
        updated_at: lp.updated_at.max(rp.updated_at),
        last_opened_at: match (lp.last_opened_at, rp.last_opened_at) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        },
        extra,
    };

    serde_json::to_string(&merged).unwrap_or_else(|_| {
        if local_wins {
            local.to_string()
        } else {
            remote.to_string()
        }
    })
}

fn tag_unchanged(a: &TagSnapshot, b: &TagSnapshot) -> bool {
    a.namespace == b.namespace && a.name == b.name && a.color == b.color
}

fn merge_tags(
    base: Option<&AggregateSnapshot>,
    local: &AggregateSnapshot,
    remote: &AggregateSnapshot,
    tombstones: &mut BTreeMap<String, TombstoneSnapshot>,
) -> (BTreeMap<String, TagSnapshot>, BTreeMap<String, String>) {
    let mut all_uids = BTreeSet::new();
    all_uids.extend(local.tags.keys().cloned());
    all_uids.extend(remote.tags.keys().cloned());

    let mut raw_tags = BTreeMap::new();
    for uid in all_uids {
        let b = base.and_then(|s| s.tags.get(&uid));
        let l = local.tags.get(&uid);
        let r = remote.tags.get(&uid);
        let t_key = tombstone_key("tag", &uid);
        let tomb = tombstones.get(&t_key).cloned();

        match (l, r) {
            (Some(lt), Some(rt)) => {
                if let Some(tb) = &tomb {
                    if tb.deleted_at >= lt.updated_at && tb.deleted_at >= rt.updated_at {
                        continue;
                    }
                    tombstones.remove(&t_key);
                }
                let lm = (lt.updated_at, lt.updated_by_device_id.as_str());
                let rm = (rt.updated_at, rt.updated_by_device_id.as_str());
                let ns = merge_field_lww(b.map(|x| &x.namespace), &lt.namespace, &rt.namespace, lm, rm);
                let name = merge_field_lww(b.map(|x| &x.name), &lt.name, &rt.name, lm, rm);
                let color = merge_field_lww(b.map(|x| &x.color), &lt.color, &rt.color, lm, rm);
                let l_tie = serde_json::to_string(lt).unwrap_or_default();
                let r_tie = serde_json::to_string(rt).unwrap_or_default();
                let (updated_at, updated_by_device_id) =
                    if lww_meta_wins(lm.0, lm.1, &l_tie, rm.0, rm.1, &r_tie) {
                        (lt.updated_at.max(rt.updated_at), lt.updated_by_device_id.clone())
                    } else {
                        (lt.updated_at.max(rt.updated_at), rt.updated_by_device_id.clone())
                    };
                raw_tags.insert(
                    uid.clone(),
                    TagSnapshot {
                        uid,
                        namespace: ns,
                        name,
                        color,
                        updated_at,
                        updated_by_device_id,
                    },
                );
            }
            (Some(st), None) | (None, Some(st)) => {
                if let Some(tb) = &tomb {
                    if tb.deleted_at >= st.updated_at {
                        continue;
                    }
                    tombstones.remove(&t_key);
                    raw_tags.insert(uid.clone(), st.clone());
                } else if let Some(bt) = b {
                    if tag_unchanged(st, bt) {
                        continue;
                    }
                    raw_tags.insert(uid.clone(), st.clone());
                } else {
                    raw_tags.insert(uid.clone(), st.clone());
                }
            }
            (None, None) => {}
        }
    }

    // Deduplicate surviving tags with identical (namespace, name.trim().to_lowercase())
    // so SQLite's UNIQUE(namespace, name) is never violated.
    let mut groups: BTreeMap<(String, String), Vec<TagSnapshot>> = BTreeMap::new();
    for tag in raw_tags.into_values() {
        let key = (
            tag.namespace.as_str().to_string(),
            tag.name.trim().to_lowercase(),
        );
        groups.entry(key).or_default().push(tag);
    }

    let mut deduped = BTreeMap::new();
    let mut tag_uid_remap = BTreeMap::new();
    for (_, mut list) in groups {
        list.sort_by(|a, b| {
            (
                Reverse(a.updated_at),
                Reverse(a.updated_by_device_id.as_str()),
                a.uid.as_str(),
            )
                .cmp(&(
                    Reverse(b.updated_at),
                    Reverse(b.updated_by_device_id.as_str()),
                    b.uid.as_str(),
                ))
        });
        let mut winner = list.remove(0);
        for loser in list {
            if winner.color.trim().is_empty() && !loser.color.trim().is_empty() {
                winner.color = loser.color.clone();
            }
            tag_uid_remap.insert(loser.uid.clone(), winner.uid.clone());
            tombstones.insert(
                tombstone_key("tag", &loser.uid),
                TombstoneSnapshot {
                    entity_kind: "tag".to_string(),
                    entity_uid: loser.uid,
                    deleted_at: winner.updated_at.max(loser.updated_at),
                    deleted_by_device_id: winner.updated_by_device_id.clone(),
                },
            );
        }
        deduped.insert(winner.uid.clone(), winner);
    }

    (deduped, tag_uid_remap)
}

fn goal_unchanged(a: &GoalSnapshot, b: &GoalSnapshot) -> bool {
    a.name == b.name
        && a.metric_type == b.metric_type
        && (a.target_value - b.target_value).abs() < 1e-9
        && a.start_date == b.start_date
        && a.end_date == b.end_date
        && a.easy_days_json == b.easy_days_json
}

fn merge_goals(
    base: Option<&AggregateSnapshot>,
    local: &AggregateSnapshot,
    remote: &AggregateSnapshot,
    tombstones: &mut BTreeMap<String, TombstoneSnapshot>,
) -> BTreeMap<String, GoalSnapshot> {
    let mut all_uids = BTreeSet::new();
    all_uids.extend(local.goals.keys().cloned());
    all_uids.extend(remote.goals.keys().cloned());

    let mut out = BTreeMap::new();
    for uid in all_uids {
        let b = base.and_then(|s| s.goals.get(&uid));
        let l = local.goals.get(&uid);
        let r = remote.goals.get(&uid);
        let t_key = tombstone_key("goal", &uid);
        let tomb = tombstones.get(&t_key).cloned();

        match (l, r) {
            (Some(lg), Some(rg)) => {
                if let Some(tb) = &tomb {
                    if tb.deleted_at >= lg.updated_at && tb.deleted_at >= rg.updated_at {
                        continue;
                    }
                    tombstones.remove(&t_key);
                }
                let lm = (lg.updated_at, lg.updated_by_device_id.as_str());
                let rm = (rg.updated_at, rg.updated_by_device_id.as_str());
                let name = merge_field_lww(b.map(|x| &x.name), &lg.name, &rg.name, lm, rm);
                let metric_type = merge_field_lww(
                    b.map(|x| &x.metric_type),
                    &lg.metric_type,
                    &rg.metric_type,
                    lm,
                    rm,
                );
                let target_value = merge_field_lww(
                    b.map(|x| &x.target_value),
                    &lg.target_value,
                    &rg.target_value,
                    lm,
                    rm,
                );
                let start_date =
                    merge_field_lww(b.map(|x| &x.start_date), &lg.start_date, &rg.start_date, lm, rm);
                let end_date =
                    merge_field_lww(b.map(|x| &x.end_date), &lg.end_date, &rg.end_date, lm, rm);
                let easy_days_json = merge_field_lww(
                    b.map(|x| &x.easy_days_json),
                    &lg.easy_days_json,
                    &rg.easy_days_json,
                    lm,
                    rm,
                );
                let l_tie = serde_json::to_string(lg).unwrap_or_default();
                let r_tie = serde_json::to_string(rg).unwrap_or_default();
                let (updated_at, updated_by_device_id) =
                    if lww_meta_wins(lm.0, lm.1, &l_tie, rm.0, rm.1, &r_tie) {
                        (lg.updated_at.max(rg.updated_at), lg.updated_by_device_id.clone())
                    } else {
                        (lg.updated_at.max(rg.updated_at), rg.updated_by_device_id.clone())
                    };
                out.insert(
                    uid.clone(),
                    GoalSnapshot {
                        uid,
                        name,
                        metric_type,
                        target_value,
                        start_date,
                        end_date,
                        easy_days_json,
                        updated_at,
                        updated_by_device_id,
                    },
                );
            }
            (Some(sg), None) | (None, Some(sg)) => {
                if let Some(tb) = &tomb {
                    if tb.deleted_at >= sg.updated_at {
                        continue;
                    }
                    tombstones.remove(&t_key);
                    out.insert(uid, sg.clone());
                } else if let Some(bg) = b {
                    if goal_unchanged(sg, bg) {
                        continue;
                    }
                    out.insert(uid, sg.clone());
                } else {
                    out.insert(uid, sg.clone());
                }
            }
            (None, None) => {}
        }
    }
    out
}

fn merge_settings(
    local: &AggregateSnapshot,
    remote: &AggregateSnapshot,
    settings_opts: SyncSettingsOptions,
) -> BTreeMap<String, SettingSnapshot> {
    let mut out = BTreeMap::new();
    for key in allowed_sync_setting_keys(settings_opts) {
        match (local.settings.get(key), remote.settings.get(key)) {
            (Some(ls), Some(rs)) => {
                let chosen = if lww_meta_wins(
                    ls.updated_at,
                    &ls.updated_by_device_id,
                    &ls.value,
                    rs.updated_at,
                    &rs.updated_by_device_id,
                    &rs.value,
                ) {
                    ls.clone()
                } else {
                    rs.clone()
                };
                out.insert(key.to_string(), chosen);
            }
            (Some(s), None) | (None, Some(s)) => {
                out.insert(key.to_string(), s.clone());
            }
            (None, None) => {}
        }
    }
    // Preserve remote settings verbatim for any opt-in group disabled on this device
    // so non-opted-in devices neither clobber local state nor wipe remote preferences/credentials.
    if !settings_opts.sync_preferences {
        for key in WHITELISTED_SYNC_SETTINGS {
            if let Some(rs) = remote.settings.get(key) {
                out.insert(key.to_string(), rs.clone());
            }
        }
    }
    if !settings_opts.sync_media_servers {
        if let Some(rs) = remote.settings.get(OPT_IN_MEDIA_SERVERS_SETTING_KEY) {
            out.insert(OPT_IN_MEDIA_SERVERS_SETTING_KEY.to_string(), rs.clone());
        }
    }
    if !settings_opts.sync_jimaku {
        if let Some(rs) = remote.settings.get(OPT_IN_JIMAKU_SETTING_KEY) {
            out.insert(OPT_IN_JIMAKU_SETTING_KEY.to_string(), rs.clone());
        }
    }
    out
}

fn work_unchanged(
    a: &WorkSnapshot,
    b: &WorkSnapshot,
    tag_uid_remap: &BTreeMap<String, String>,
) -> bool {
    let map_tags = |s: &BTreeSet<String>| -> BTreeSet<String> {
        s.iter()
            .map(|t| tag_uid_remap.get(t).cloned().unwrap_or_else(|| t.clone()))
            .collect()
    };
    a.title == b.title
        && a.variant == b.variant
        && a.category == b.category
        && a.subcategory == b.subcategory
        && a.status == b.status
        && a.tracking_status == b.tracking_status
        && a.language == b.language
        && a.description == b.description
        && a.cover_blob_sha256 == b.cover_blob_sha256
        && a.character_count_target == b.character_count_target
        && a.unit_count_target == b.unit_count_target
        && a.extra_data == b.extra_data
        && map_tags(&a.tag_uids) == map_tags(&b.tag_uids)
        && a.units == b.units
        && a.sessions == b.sessions
        && a.milestones == b.milestones
}

fn unit_unchanged(a: &UnitSnapshot, b: &UnitSnapshot) -> bool {
    a.unit_kind == b.unit_kind
        && a.sort_index == b.sort_index
        && a.number_label == b.number_label
        && a.title == b.title
        && a.character_count == b.character_count
        && a.page_count == b.page_count
        && a.duration_seconds == b.duration_seconds
        && a.cover_blob_sha256 == b.cover_blob_sha256
        && a.tracking_status == b.tracking_status
        && a.media_asset_uri == b.media_asset_uri
        && a.media_asset_sha256 == b.media_asset_sha256
        && a.media_asset_ext == b.media_asset_ext
        && a.media_asset_size_bytes == b.media_asset_size_bytes
        && a.mokuro_asset_sha256 == b.mokuro_asset_sha256
        && a.mokuro_asset_size_bytes == b.mokuro_asset_size_bytes
        && a.reader_progress_json == b.reader_progress_json
}

fn session_unchanged(a: &SessionSnapshot, b: &SessionSnapshot) -> bool {
    a.unit_uid == b.unit_uid
        && a.source == b.source
        && a.source_external_id == b.source_external_id
        && a.category == b.category
        && a.started_at_ms == b.started_at_ms
        && a.ended_at_ms == b.ended_at_ms
        && a.anchor_date == b.anchor_date
        && a.date_precision == b.date_precision
        && (a.active_reading_seconds - b.active_reading_seconds).abs() < 1e-6
        && (a.lookup_seconds - b.lookup_seconds).abs() < 1e-6
        && (a.raw_seconds - b.raw_seconds).abs() < 1e-6
        && (a.media_duration_seconds - b.media_duration_seconds).abs() < 1e-6
        && a.characters_read == b.characters_read
        && a.pages_read == b.pages_read
        && a.lines_count == b.lines_count
        && a.lookups_count == b.lookups_count
        && a.cards_mined == b.cards_mined
        && a.notes == b.notes
        && a.is_event_backed == b.is_event_backed
}

fn milestone_unchanged(a: &MilestoneSnapshot, b: &MilestoneSnapshot) -> bool {
    a.unit_uid == b.unit_uid
        && a.name == b.name
        && a.duration_minutes == b.duration_minutes
        && a.characters == b.characters
        && a.date == b.date
}

fn merge_unit_pair(
    base: Option<&UnitSnapshot>,
    l: &UnitSnapshot,
    r: &UnitSnapshot,
) -> UnitSnapshot {
    let lm = (l.updated_at, l.updated_by_device_id.as_str());
    let rm = (r.updated_at, r.updated_by_device_id.as_str());
    let l_tie = serde_json::to_string(l).unwrap_or_default();
    let r_tie = serde_json::to_string(r).unwrap_or_default();
    let (updated_at, updated_by_device_id) =
        if lww_meta_wins(lm.0, lm.1, &l_tie, rm.0, rm.1, &r_tie) {
            (l.updated_at.max(r.updated_at), l.updated_by_device_id.clone())
        } else {
            (l.updated_at.max(r.updated_at), r.updated_by_device_id.clone())
        };
    UnitSnapshot {
        uid: l.uid.clone(),
        work_uid: l.work_uid.clone(),
        unit_kind: merge_field_lww(base.map(|x| &x.unit_kind), &l.unit_kind, &r.unit_kind, lm, rm),
        sort_index: merge_field_lww(base.map(|x| &x.sort_index), &l.sort_index, &r.sort_index, lm, rm),
        number_label: merge_field_lww(
            base.map(|x| &x.number_label),
            &l.number_label,
            &r.number_label,
            lm,
            rm,
        ),
        title: merge_field_lww(base.map(|x| &x.title), &l.title, &r.title, lm, rm),
        character_count: merge_field_lww(
            base.map(|x| &x.character_count),
            &l.character_count,
            &r.character_count,
            lm,
            rm,
        ),
        page_count: merge_field_lww(
            base.map(|x| &x.page_count),
            &l.page_count,
            &r.page_count,
            lm,
            rm,
        ),
        duration_seconds: merge_field_lww(
            base.map(|x| &x.duration_seconds),
            &l.duration_seconds,
            &r.duration_seconds,
            lm,
            rm,
        ),
        cover_blob_sha256: merge_option_lww(
            base.map(|x| &x.cover_blob_sha256),
            &l.cover_blob_sha256,
            &r.cover_blob_sha256,
            lm,
            rm,
        ),
        tracking_status: merge_field_lww(
            base.map(|x| &x.tracking_status),
            &l.tracking_status,
            &r.tracking_status,
            lm,
            rm,
        ),
        media_asset_uri: merge_option_lww(
            base.map(|x| &x.media_asset_uri),
            &l.media_asset_uri,
            &r.media_asset_uri,
            lm,
            rm,
        ),
        media_asset_sha256: merge_option_lww(
            base.map(|x| &x.media_asset_sha256),
            &l.media_asset_sha256,
            &r.media_asset_sha256,
            lm,
            rm,
        ),
        media_asset_ext: merge_option_lww(
            base.map(|x| &x.media_asset_ext),
            &l.media_asset_ext,
            &r.media_asset_ext,
            lm,
            rm,
        ),
        media_asset_size_bytes: merge_option_lww(
            base.map(|x| &x.media_asset_size_bytes),
            &l.media_asset_size_bytes,
            &r.media_asset_size_bytes,
            lm,
            rm,
        ),
        mokuro_asset_sha256: merge_option_lww(
            base.map(|x| &x.mokuro_asset_sha256),
            &l.mokuro_asset_sha256,
            &r.mokuro_asset_sha256,
            lm,
            rm,
        ),
        mokuro_asset_size_bytes: merge_option_lww(
            base.map(|x| &x.mokuro_asset_size_bytes),
            &l.mokuro_asset_size_bytes,
            &r.mokuro_asset_size_bytes,
            lm,
            rm,
        ),
        reader_progress_json: merge_reader_progress_json(
            base.map(|x| x.reader_progress_json.as_str()),
            &l.reader_progress_json,
            &r.reader_progress_json,
            lm,
            rm,
        ),
        created_at: l.created_at.min(r.created_at),
        updated_at,
        updated_by_device_id,
    }
}

fn merge_duplicate_unit_into_target(target: &mut UnitSnapshot, loser: &UnitSnapshot) {
    let target_uid = target.uid.clone();
    let target_work_uid = target.work_uid.clone();
    let mut merged = merge_unit_pair(None, target, loser);
    merged.uid = target_uid;
    merged.work_uid = target_work_uid;
    merged.character_count = target.character_count.max(loser.character_count);
    merged.page_count = target.page_count.max(loser.page_count);
    merged.duration_seconds = target.duration_seconds.max(loser.duration_seconds);
    if merged.cover_blob_sha256.is_none() {
        merged.cover_blob_sha256 = target
            .cover_blob_sha256
            .clone()
            .or_else(|| loser.cover_blob_sha256.clone());
    }
    if merged.media_asset_uri.is_none() {
        merged.media_asset_uri = target
            .media_asset_uri
            .clone()
            .or_else(|| loser.media_asset_uri.clone());
    }
    if merged.media_asset_sha256.is_none() {
        merged.media_asset_sha256 = target
            .media_asset_sha256
            .clone()
            .or_else(|| loser.media_asset_sha256.clone());
    }
    if merged.media_asset_ext.is_none() {
        merged.media_asset_ext = target
            .media_asset_ext
            .clone()
            .or_else(|| loser.media_asset_ext.clone());
    }
    if merged.media_asset_size_bytes.is_none() {
        merged.media_asset_size_bytes = target.media_asset_size_bytes.or(loser.media_asset_size_bytes);
    }
    if merged.mokuro_asset_sha256.is_none() {
        merged.mokuro_asset_sha256 = target
            .mokuro_asset_sha256
            .clone()
            .or_else(|| loser.mokuro_asset_sha256.clone());
    }
    if merged.mokuro_asset_size_bytes.is_none() {
        merged.mokuro_asset_size_bytes =
            target.mokuro_asset_size_bytes.or(loser.mokuro_asset_size_bytes);
    }
    *target = merged;
}

fn deduplicate_work_units(
    units: BTreeMap<String, UnitSnapshot>,
    tombstones: &mut BTreeMap<String, TombstoneSnapshot>,
    uid_remap: &mut EntityUidRemap,
) -> BTreeMap<String, UnitSnapshot> {
    let mut groups: BTreeMap<(String, String, String), Vec<UnitSnapshot>> = BTreeMap::new();
    for u in units.into_values() {
        let key = (
            u.unit_kind.as_str().to_string(),
            u.number_label.clone(),
            u.title.clone(),
        );
        groups.entry(key).or_default().push(u);
    }

    let mut out = BTreeMap::new();
    for (_, mut list) in groups {
        list.sort_by(|a, b| (a.created_at, a.uid.as_str()).cmp(&(b.created_at, b.uid.as_str())));
        let mut winner = list.remove(0);
        for loser in list {
            merge_duplicate_unit_into_target(&mut winner, &loser);
            uid_remap
                .unit_uid_map
                .insert(loser.uid.clone(), winner.uid.clone());
            tombstones.insert(
                tombstone_key("unit", &loser.uid),
                TombstoneSnapshot {
                    entity_kind: "unit".to_string(),
                    entity_uid: loser.uid,
                    deleted_at: winner.updated_at.max(loser.updated_at),
                    deleted_by_device_id: winner.updated_by_device_id.clone(),
                },
            );
        }
        out.insert(winner.uid.clone(), winner);
    }
    out
}

fn merge_session_pair(l: &SessionSnapshot, r: &SessionSnapshot) -> SessionSnapshot {
    let l_tie = serde_json::to_string(l).unwrap_or_default();
    let r_tie = serde_json::to_string(r).unwrap_or_default();
    if lww_meta_wins(
        l.updated_at,
        &l.updated_by_device_id,
        &l_tie,
        r.updated_at,
        &r.updated_by_device_id,
        &r_tie,
    ) {
        l.clone()
    } else {
        r.clone()
    }
}

fn merge_milestone_pair(l: &MilestoneSnapshot, r: &MilestoneSnapshot) -> MilestoneSnapshot {
    let l_tie = serde_json::to_string(l).unwrap_or_default();
    let r_tie = serde_json::to_string(r).unwrap_or_default();
    if lww_meta_wins(
        l.updated_at,
        &l.updated_by_device_id,
        &l_tie,
        r.updated_at,
        &r.updated_by_device_id,
        &r_tie,
    ) {
        l.clone()
    } else {
        r.clone()
    }
}

struct WorkPairMergeCtx<'a> {
    surviving_tags: &'a BTreeMap<String, TagSnapshot>,
    tag_uid_remap: &'a BTreeMap<String, String>,
    tombstones: &'a mut BTreeMap<String, TombstoneSnapshot>,
    uid_remap: &'a mut EntityUidRemap,
}

fn merge_work_pair(
    base: Option<&WorkSnapshot>,
    lw: &WorkSnapshot,
    rw: &WorkSnapshot,
    ctx: &mut WorkPairMergeCtx<'_>,
) -> WorkSnapshot {
    let surviving_tags = ctx.surviving_tags;
    let tag_uid_remap = ctx.tag_uid_remap;
    let tombstones = &mut *ctx.tombstones;
    let uid_remap = &mut *ctx.uid_remap;

    let lm = (lw.updated_at, lw.updated_by_device_id.as_str());
    let rm = (rw.updated_at, rw.updated_by_device_id.as_str());

    let title = merge_field_lww(base.map(|x| &x.title), &lw.title, &rw.title, lm, rm);
    let variant = merge_field_lww(base.map(|x| &x.variant), &lw.variant, &rw.variant, lm, rm);
    let category = merge_field_lww(base.map(|x| &x.category), &lw.category, &rw.category, lm, rm);
    let subcategory = merge_field_lww(
        base.map(|x| &x.subcategory),
        &lw.subcategory,
        &rw.subcategory,
        lm,
        rm,
    );
    let status = merge_field_lww(base.map(|x| &x.status), &lw.status, &rw.status, lm, rm);
    let tracking_status = merge_field_lww(
        base.map(|x| &x.tracking_status),
        &lw.tracking_status,
        &rw.tracking_status,
        lm,
        rm,
    );
    let language = merge_field_lww(base.map(|x| &x.language), &lw.language, &rw.language, lm, rm);
    let description = merge_field_lww(
        base.map(|x| &x.description),
        &lw.description,
        &rw.description,
        lm,
        rm,
    );
    let cover_blob_sha256 = merge_option_lww(
        base.map(|x| &x.cover_blob_sha256),
        &lw.cover_blob_sha256,
        &rw.cover_blob_sha256,
        lm,
        rm,
    );
    let character_count_target = merge_field_lww(
        base.map(|x| &x.character_count_target),
        &lw.character_count_target,
        &rw.character_count_target,
        lm,
        rm,
    );
    let unit_count_target = merge_field_lww(
        base.map(|x| &x.unit_count_target),
        &lw.unit_count_target,
        &rw.unit_count_target,
        lm,
        rm,
    );

    // Extra data key-by-key 3-way deterministic LWW merge
    let mut extra_keys = BTreeSet::new();
    if let Some(b) = base {
        extra_keys.extend(b.extra_data.keys().cloned());
    }
    extra_keys.extend(lw.extra_data.keys().cloned());
    extra_keys.extend(rw.extra_data.keys().cloned());

    let mut extra_data = BTreeMap::new();
    for k in extra_keys {
        let bv = base.and_then(|b| b.extra_data.get(&k)).cloned();
        let lv = lw.extra_data.get(&k).cloned();
        let rv = rw.extra_data.get(&k).cloned();
        let chosen = if lv == rv {
            lv
        } else if bv.is_some() && lv == bv {
            rv
        } else if bv.is_some() && rv == bv {
            lv
        } else if bv.is_none() && lv.is_none() {
            rv
        } else if bv.is_none() && rv.is_none() {
            lv
        } else {
            let l_tie = lv
                .as_ref()
                .map(|s| format!("1:{s}"))
                .unwrap_or_else(|| "0:".to_string());
            let r_tie = rv
                .as_ref()
                .map(|s| format!("1:{s}"))
                .unwrap_or_else(|| "0:".to_string());
            if lww_meta_wins(lm.0, lm.1, &l_tie, rm.0, rm.1, &r_tie) {
                lv
            } else {
                rv
            }
        };
        if let Some(v) = chosen {
            extra_data.insert(k, v);
        }
    }

    // Tags 3-way set merge normalized to surviving deduplicated tag UIDs
    let map_tag_set = |tags: &BTreeSet<String>| -> BTreeSet<String> {
        tags.iter()
            .map(|t| tag_uid_remap.get(t).cloned().unwrap_or_else(|| t.clone()))
            .filter(|t| surviving_tags.contains_key(t))
            .collect()
    };
    let b_tags = base.map(|b| map_tag_set(&b.tag_uids)).unwrap_or_default();
    let l_tags = map_tag_set(&lw.tag_uids);
    let r_tags = map_tag_set(&rw.tag_uids);
    let mut all_t = BTreeSet::new();
    all_t.extend(b_tags.iter().cloned());
    all_t.extend(l_tags.iter().cloned());
    all_t.extend(r_tags.iter().cloned());
    let mut tag_uids = BTreeSet::new();
    for t in all_t {
        let in_b = b_tags.contains(&t);
        let in_l = l_tags.contains(&t);
        let in_r = r_tags.contains(&t);
        let keep = if in_b { in_l && in_r } else { in_l || in_r };
        if keep && surviving_tags.contains_key(&t) {
            tag_uids.insert(t);
        }
    }

    // Merge child units
    let mut all_unit_uids = BTreeSet::new();
    all_unit_uids.extend(lw.units.keys().cloned());
    all_unit_uids.extend(rw.units.keys().cloned());
    let mut raw_units = BTreeMap::new();
    for u_uid in all_unit_uids {
        let bu = base.and_then(|b| b.units.get(&u_uid));
        let lu = lw.units.get(&u_uid);
        let ru = rw.units.get(&u_uid);
        let t_key = tombstone_key("unit", &u_uid);
        let tomb = tombstones.get(&t_key).cloned();

        match (lu, ru) {
            (Some(l_unit), Some(r_unit)) => {
                if let Some(tb) = &tomb {
                    if tb.deleted_at >= l_unit.updated_at && tb.deleted_at >= r_unit.updated_at {
                        continue;
                    }
                    tombstones.remove(&t_key);
                }
                raw_units.insert(u_uid.clone(), merge_unit_pair(bu, l_unit, r_unit));
            }
            (Some(su), None) | (None, Some(su)) => {
                if let Some(tb) = &tomb {
                    if tb.deleted_at >= su.updated_at {
                        continue;
                    }
                    tombstones.remove(&t_key);
                    raw_units.insert(u_uid.clone(), su.clone());
                } else if let Some(b_u) = bu {
                    if unit_unchanged(su, b_u) {
                        continue;
                    }
                    raw_units.insert(u_uid.clone(), su.clone());
                } else {
                    raw_units.insert(u_uid.clone(), su.clone());
                }
            }
            (None, None) => {}
        }
    }
    let units = deduplicate_work_units(raw_units, tombstones, uid_remap);

    // Merge child sessions
    let mut all_sess_uids = BTreeSet::new();
    all_sess_uids.extend(lw.sessions.keys().cloned());
    all_sess_uids.extend(rw.sessions.keys().cloned());
    let mut sessions = BTreeMap::new();
    for s_uid in all_sess_uids {
        let bs = base.and_then(|b| b.sessions.get(&s_uid));
        let ls = lw.sessions.get(&s_uid);
        let rs = rw.sessions.get(&s_uid);
        let t_key = tombstone_key("session", &s_uid);
        let tomb = tombstones.get(&t_key).cloned();

        let chosen = match (ls, rs) {
            (Some(l_s), Some(r_s)) => {
                if let Some(tb) = &tomb {
                    if tb.deleted_at >= l_s.updated_at && tb.deleted_at >= r_s.updated_at {
                        None
                    } else {
                        tombstones.remove(&t_key);
                        Some(merge_session_pair(l_s, r_s))
                    }
                } else {
                    Some(merge_session_pair(l_s, r_s))
                }
            }
            (Some(ss), None) | (None, Some(ss)) => {
                if let Some(tb) = &tomb {
                    if tb.deleted_at >= ss.updated_at {
                        None
                    } else {
                        tombstones.remove(&t_key);
                        Some(ss.clone())
                    }
                } else if let Some(b_s) = bs {
                    if session_unchanged(ss, b_s) {
                        None
                    } else {
                        Some(ss.clone())
                    }
                } else {
                    Some(ss.clone())
                }
            }
            (None, None) => None,
        };
        if let Some(mut s) = chosen {
            if let Some(ref u_uid) = s.unit_uid {
                let mapped = uid_remap.resolve_unit(u_uid).to_string();
                s.unit_uid = if units.contains_key(&mapped) {
                    Some(mapped)
                } else {
                    None
                };
            }
            sessions.insert(s.uid.clone(), s);
        }
    }

    // Merge child milestones
    let mut all_ms_uids = BTreeSet::new();
    all_ms_uids.extend(lw.milestones.keys().cloned());
    all_ms_uids.extend(rw.milestones.keys().cloned());
    let mut milestones = BTreeMap::new();
    for m_uid in all_ms_uids {
        let bm = base.and_then(|b| b.milestones.get(&m_uid));
        let lms = lw.milestones.get(&m_uid);
        let rms = rw.milestones.get(&m_uid);
        let t_key = tombstone_key("milestone", &m_uid);
        let tomb = tombstones.get(&t_key).cloned();

        let chosen = match (lms, rms) {
            (Some(l_m), Some(r_m)) => {
                if let Some(tb) = &tomb {
                    if tb.deleted_at >= l_m.updated_at && tb.deleted_at >= r_m.updated_at {
                        None
                    } else {
                        tombstones.remove(&t_key);
                        Some(merge_milestone_pair(l_m, r_m))
                    }
                } else {
                    Some(merge_milestone_pair(l_m, r_m))
                }
            }
            (Some(sm), None) | (None, Some(sm)) => {
                if let Some(tb) = &tomb {
                    if tb.deleted_at >= sm.updated_at {
                        None
                    } else {
                        tombstones.remove(&t_key);
                        Some(sm.clone())
                    }
                } else if let Some(b_m) = bm {
                    if milestone_unchanged(sm, b_m) {
                        None
                    } else {
                        Some(sm.clone())
                    }
                } else {
                    Some(sm.clone())
                }
            }
            (None, None) => None,
        };
        if let Some(mut m) = chosen {
            if let Some(ref u_uid) = m.unit_uid {
                let mapped = uid_remap.resolve_unit(u_uid).to_string();
                m.unit_uid = if units.contains_key(&mapped) {
                    Some(mapped)
                } else {
                    None
                };
            }
            milestones.insert(m.uid.clone(), m);
        }
    }

    let l_tie = serde_json::to_string(lw).unwrap_or_default();
    let r_tie = serde_json::to_string(rw).unwrap_or_default();
    let (updated_at, updated_by_device_id) =
        if lww_meta_wins(lm.0, lm.1, &l_tie, rm.0, rm.1, &r_tie) {
            (lw.updated_at.max(rw.updated_at), lw.updated_by_device_id.clone())
        } else {
            (lw.updated_at.max(rw.updated_at), rw.updated_by_device_id.clone())
        };

    WorkSnapshot {
        uid: lw.uid.clone(),
        title,
        variant,
        category,
        subcategory,
        status,
        tracking_status,
        language,
        description,
        cover_blob_sha256,
        character_count_target,
        unit_count_target,
        extra_data,
        tag_uids,
        units,
        sessions,
        milestones,
        created_at: lw.created_at.min(rw.created_at),
        updated_at,
        updated_by_device_id,
    }
}

pub fn recompute_cover_blobs(snapshot: &mut AggregateSnapshot) {
    let mut covers = BTreeSet::new();
    for work in snapshot.works.values() {
        if let Some(ref hash) = work.cover_blob_sha256 {
            if !hash.is_empty() {
                covers.insert(hash.clone());
            }
        }
        for unit in work.units.values() {
            if let Some(ref hash) = unit.cover_blob_sha256 {
                if !hash.is_empty() {
                    covers.insert(hash.clone());
                }
            }
        }
    }
    snapshot.cover_blobs = covers;
}

pub fn recompute_media_blobs(snapshot: &mut AggregateSnapshot) {
    let mut referenced = BTreeSet::new();
    for work in snapshot.works.values() {
        for unit in work.units.values() {
            if let Some(ref sha) = unit.media_asset_sha256 {
                if !sha.is_empty() {
                    referenced.insert(sha.clone());
                }
            }
            if let Some(ref msha) = unit.mokuro_asset_sha256 {
                if !msha.is_empty() {
                    referenced.insert(msha.clone());
                }
            }
        }
    }
    snapshot
        .media_blobs
        .retain(|sha, _| referenced.contains(sha));
}

fn merge_two_works_into_canonical(
    canonical: &mut WorkSnapshot,
    retired: WorkSnapshot,
    tombstones: &mut BTreeMap<String, TombstoneSnapshot>,
    uid_remap: &mut EntityUidRemap,
) {
    let retired_uid = retired.uid.clone();
    let cm = (canonical.updated_at, canonical.updated_by_device_id.as_str());
    let rm = (retired.updated_at, retired.updated_by_device_id.as_str());

    if canonical.description.trim().is_empty() && !retired.description.trim().is_empty() {
        canonical.description = retired.description;
    }
    if canonical.cover_blob_sha256.is_none() {
        canonical.cover_blob_sha256 = retired.cover_blob_sha256;
    }
    if canonical.character_count_target == 0 {
        canonical.character_count_target = retired.character_count_target;
    }
    if canonical.unit_count_target == 0 {
        canonical.unit_count_target = retired.unit_count_target;
    }
    if canonical.subcategory == "Unknown" && retired.subcategory != "Unknown" {
        canonical.subcategory = retired.subcategory;
    }
    for t in retired.tag_uids {
        canonical.tag_uids.insert(t);
    }
    for (k, v) in retired.extra_data {
        match canonical.extra_data.get(&k) {
            None => {
                canonical.extra_data.insert(k, v);
            }
            Some(cur) if cur.is_empty() && !v.is_empty() => {
                canonical.extra_data.insert(k, v);
            }
            Some(cur)
                if !cur.is_empty()
                    && !v.is_empty()
                    && cur != &v
                    && !lww_meta_wins(cm.0, cm.1, cur, rm.0, rm.1, &v) =>
            {
                canonical.extra_data.insert(k, v);
            }
            _ => {}
        }
    }

    // Move units, deduplicating (unit_kind, number_label, title) deterministically.
    let mut existing_by_identity: HashMap<(String, String, String), String> = canonical
        .units
        .values()
        .map(|u| {
            (
                (
                    u.unit_kind.as_str().to_string(),
                    u.number_label.clone(),
                    u.title.clone(),
                ),
                u.uid.clone(),
            )
        })
        .collect();

    for (u_uid, mut u) in retired.units {
        let key = (
            u.unit_kind.as_str().to_string(),
            u.number_label.clone(),
            u.title.clone(),
        );
        if let Some(target_u_uid) = existing_by_identity.get(&key).cloned() {
            if let Some(target) = canonical.units.get_mut(&target_u_uid) {
                merge_duplicate_unit_into_target(target, &u);
            }
            uid_remap.unit_uid_map.insert(u_uid.clone(), target_u_uid);
            tombstones.insert(
                tombstone_key("unit", &u_uid),
                TombstoneSnapshot {
                    entity_kind: "unit".to_string(),
                    entity_uid: u_uid,
                    deleted_at: canonical.updated_at.max(u.updated_at),
                    deleted_by_device_id: canonical.updated_by_device_id.clone(),
                },
            );
        } else {
            u.work_uid = canonical.uid.clone();
            existing_by_identity.insert(key, u.uid.clone());
            canonical.units.insert(u.uid.clone(), u);
        }
    }

    for (s_uid, mut s) in retired.sessions {
        s.work_uid = canonical.uid.clone();
        if let Some(ref u_uid) = s.unit_uid {
            let mapped = uid_remap.resolve_unit(u_uid).to_string();
            s.unit_uid = if canonical.units.contains_key(&mapped) {
                Some(mapped)
            } else {
                None
            };
        }
        canonical
            .sessions
            .entry(s_uid)
            .and_modify(|existing| *existing = merge_session_pair(existing, &s))
            .or_insert(s);
    }

    for (m_uid, mut m) in retired.milestones {
        m.work_uid = canonical.uid.clone();
        if let Some(ref u_uid) = m.unit_uid {
            let mapped = uid_remap.resolve_unit(u_uid).to_string();
            m.unit_uid = if canonical.units.contains_key(&mapped) {
                Some(mapped)
            } else {
                None
            };
        }
        canonical
            .milestones
            .entry(m_uid)
            .and_modify(|existing| *existing = merge_milestone_pair(existing, &m))
            .or_insert(m);
    }

    canonical.created_at = canonical.created_at.min(retired.created_at);
    let c_tie = canonical.uid.as_str();
    let r_tie = retired_uid.as_str();
    if !lww_meta_wins(
        canonical.updated_at,
        &canonical.updated_by_device_id,
        c_tie,
        retired.updated_at,
        &retired.updated_by_device_id,
        r_tie,
    ) {
        canonical.updated_by_device_id = retired.updated_by_device_id;
    }
    canonical.updated_at = canonical.updated_at.max(retired.updated_at);

    uid_remap
        .work_uid_map
        .insert(retired_uid.clone(), canonical.uid.clone());
    tombstones.insert(
        tombstone_key("work", &retired_uid),
        TombstoneSnapshot {
            entity_kind: "work".to_string(),
            entity_uid: retired_uid,
            deleted_at: canonical.updated_at,
            deleted_by_device_id: canonical.updated_by_device_id.clone(),
        },
    );
}

fn auto_unify_duplicate_works(
    works: BTreeMap<String, WorkSnapshot>,
    tombstones: &mut BTreeMap<String, TombstoneSnapshot>,
    uid_remap: &mut EntityUidRemap,
) -> (BTreeMap<String, WorkSnapshot>, usize) {
    let mut by_identity: BTreeMap<(String, String), Vec<WorkSnapshot>> = BTreeMap::new();
    for w in works.into_values() {
        let key = (
            w.title.trim().to_lowercase(),
            w.variant.trim().to_lowercase(),
        );
        by_identity.entry(key).or_default().push(w);
    }

    let mut out = BTreeMap::new();
    let mut merged_dupes = 0usize;
    for (_, mut list) in by_identity {
        if list.len() == 1 {
            let w = list.remove(0);
            out.insert(w.uid.clone(), w);
            continue;
        }
        // Deterministically pick earliest `(created_at, uid)` as canonical.
        list.sort_by(|a, b| (a.created_at, a.uid.as_str()).cmp(&(b.created_at, b.uid.as_str())));
        let mut canonical = list.remove(0);
        for retired in list {
            merge_two_works_into_canonical(&mut canonical, retired, tombstones, uid_remap);
            merged_dupes += 1;
        }
        out.insert(canonical.uid.clone(), canonical);
    }

    (out, merged_dupes)
}

pub fn three_way_merge(
    base: Option<&AggregateSnapshot>,
    local: &AggregateSnapshot,
    remote: &AggregateSnapshot,
) -> MergeOutcome {
    three_way_merge_with_options(base, local, remote, SyncSettingsOptions::default())
}

pub fn three_way_merge_with_options(
    base: Option<&AggregateSnapshot>,
    local: &AggregateSnapshot,
    remote: &AggregateSnapshot,
    settings_opts: SyncSettingsOptions,
) -> MergeOutcome {
    let mut tombstones: BTreeMap<String, TombstoneSnapshot> = BTreeMap::new();
    for (k, t) in local
        .sync_tombstones
        .iter()
        .chain(remote.sync_tombstones.iter())
    {
        match tombstones.get(k) {
            Some(existing)
                if (existing.deleted_at, existing.deleted_by_device_id.as_str())
                    >= (t.deleted_at, t.deleted_by_device_id.as_str()) => {}
            _ => {
                tombstones.insert(k.clone(), t.clone());
            }
        }
    }

    let (tags, tag_uid_remap) = merge_tags(base, local, remote, &mut tombstones);
    let goals = merge_goals(base, local, remote, &mut tombstones);
    let settings = merge_settings(local, remote, settings_opts);

    let mut uid_remap = EntityUidRemap::default();

    let mut all_work_uids = BTreeSet::new();
    all_work_uids.extend(local.works.keys().cloned());
    all_work_uids.extend(remote.works.keys().cloned());

    let mut raw_works = BTreeMap::new();
    for w_uid in all_work_uids {
        let bw = base.and_then(|s| s.works.get(&w_uid));
        let lw = local.works.get(&w_uid);
        let rw = remote.works.get(&w_uid);
        let t_key = tombstone_key("work", &w_uid);
        let tomb = tombstones.get(&t_key).cloned();

        match (lw, rw) {
            (Some(l_work), Some(r_work)) => {
                if let Some(tb) = &tomb {
                    if tb.deleted_at >= l_work.updated_at && tb.deleted_at >= r_work.updated_at {
                        continue;
                    }
                    tombstones.remove(&t_key);
                }
                let merged_w = merge_work_pair(
                    bw,
                    l_work,
                    r_work,
                    &mut WorkPairMergeCtx {
                        surviving_tags: &tags,
                        tag_uid_remap: &tag_uid_remap,
                        tombstones: &mut tombstones,
                        uid_remap: &mut uid_remap,
                    },
                );
                raw_works.insert(w_uid, merged_w);
            }
            (Some(sw), None) | (None, Some(sw)) => {
                let keep = if let Some(tb) = &tomb {
                    if tb.deleted_at >= sw.updated_at {
                        false
                    } else {
                        tombstones.remove(&t_key);
                        true
                    }
                } else if let Some(b_w) = bw {
                    !work_unchanged(sw, b_w, &tag_uid_remap)
                } else {
                    true
                };
                if keep {
                    let mut clean = sw.clone();
                    clean.tag_uids = clean
                        .tag_uids
                        .iter()
                        .map(|t| tag_uid_remap.get(t).cloned().unwrap_or_else(|| t.clone()))
                        .filter(|t| tags.contains_key(t))
                        .collect();
                    clean.units.retain(|u_uid, u| {
                        tombstones
                            .get(&tombstone_key("unit", u_uid))
                            .is_none_or(|tb| u.updated_at > tb.deleted_at)
                    });
                    clean.sessions.retain(|s_uid, s| {
                        tombstones
                            .get(&tombstone_key("session", s_uid))
                            .is_none_or(|tb| s.updated_at > tb.deleted_at)
                    });
                    for s in clean.sessions.values_mut() {
                        if s.unit_uid
                            .as_deref()
                            .is_some_and(|u_uid| !clean.units.contains_key(u_uid))
                        {
                            s.unit_uid = None;
                        }
                    }
                    clean.milestones.retain(|m_uid, m| {
                        tombstones
                            .get(&tombstone_key("milestone", m_uid))
                            .is_none_or(|tb| m.updated_at > tb.deleted_at)
                    });
                    for m in clean.milestones.values_mut() {
                        if m.unit_uid
                            .as_deref()
                            .is_some_and(|u_uid| !clean.units.contains_key(u_uid))
                        {
                            m.unit_uid = None;
                        }
                    }
                    raw_works.insert(w_uid, clean);
                }
            }
            (None, None) => {}
        }
    }

    let (works, auto_merged_duplicates) =
        auto_unify_duplicate_works(raw_works, &mut tombstones, &mut uid_remap);

    let mut event_chunk_index = BTreeMap::new();
    for (k, v) in local
        .event_chunk_index
        .iter()
        .chain(remote.event_chunk_index.iter())
    {
        event_chunk_index.insert(k.clone(), v.clone());
    }

    let mut media_blobs: BTreeMap<String, MediaBlobMeta> = BTreeMap::new();
    for (sha, meta) in local.media_blobs.iter().chain(remote.media_blobs.iter()) {
        media_blobs
            .entry(sha.clone())
            .and_modify(|existing| {
                if (meta.size_bytes, meta.ext.as_str()) > (existing.size_bytes, existing.ext.as_str())
                {
                    *existing = meta.clone();
                }
            })
            .or_insert_with(|| meta.clone());
    }

    let mut merged = AggregateSnapshot {
        protocol_version: super::snapshot::SYNC_PROTOCOL_VERSION,
        db_schema_version: crate::db::schema::CURRENT_SCHEMA_VERSION,
        works,
        tags,
        goals,
        settings,
        sync_tombstones: tombstones,
        cover_blobs: BTreeSet::new(),
        media_blobs,
        event_chunk_index,
    };
    recompute_cover_blobs(&mut merged);
    recompute_media_blobs(&mut merged);

    MergeOutcome {
        merged,
        uid_remap,
        auto_merged_duplicates,
    }
}

pub fn remap_event_payload(payload: &mut EventChunkPayload, remap: &EntityUidRemap) -> bool {
    if remap.is_empty() {
        return false;
    }
    let mut changed = false;
    for ev in &mut payload.reading_events {
        let mut ev_changed = false;
        let next_w = remap.resolve_work(&ev.work_uid);
        if next_w != ev.work_uid {
            ev.work_uid = next_w.to_string();
            ev_changed = true;
        }
        if let Some(ref u_uid) = ev.unit_uid {
            let next_u = remap.resolve_unit(u_uid);
            if next_u != u_uid {
                ev.unit_uid = Some(next_u.to_string());
                ev_changed = true;
            }
        }
        if ev_changed {
            ev.revision += 1;
            changed = true;
        }
    }
    for lk in &mut payload.lookup_events {
        let next_w = remap.resolve_work(&lk.work_uid);
        if next_w != lk.work_uid {
            lk.work_uid = next_w.to_string();
            changed = true;
        }
        if let Some(ref u_uid) = lk.unit_uid {
            let next_u = remap.resolve_unit(u_uid);
            if next_u != u_uid {
                lk.unit_uid = Some(next_u.to_string());
                changed = true;
            }
        }
    }
    for mn in &mut payload.mining_events {
        let next_w = remap.resolve_work(&mn.work_uid);
        if next_w != mn.work_uid {
            mn.work_uid = next_w.to_string();
            changed = true;
        }
        if let Some(ref u_uid) = mn.unit_uid {
            let next_u = remap.resolve_unit(u_uid);
            if next_u != u_uid {
                mn.unit_uid = Some(next_u.to_string());
                changed = true;
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::db::models::{MediaCategory, TrackingStatus, UnitKind, WorkStatus};
    use crate::db::schema::CURRENT_SCHEMA_VERSION;
    use crate::media_assets::{HoshiEpubBookmark, HoshiHighlightColor};
    use crate::sync::snapshot::{
        ReadingEventSnapshot, SyncMediaBlobKind, SYNC_PROTOCOL_VERSION,
    };
    use crate::telemetry::time::DatePrecision;

    fn sample_work(
        uid: &str,
        title: &str,
        variant: &str,
        created_at: i64,
        updated_at: i64,
        device_id: &str,
    ) -> WorkSnapshot {
        WorkSnapshot {
            uid: uid.to_string(),
            title: title.to_string(),
            variant: variant.to_string(),
            category: MediaCategory::Reading,
            subcategory: "Light Novel".to_string(),
            status: WorkStatus::Active,
            tracking_status: TrackingStatus::Ongoing,
            language: "Japanese".to_string(),
            description: "Base desc".to_string(),
            cover_blob_sha256: None,
            character_count_target: 100_000,
            unit_count_target: 1,
            extra_data: BTreeMap::new(),
            tag_uids: BTreeSet::new(),
            units: BTreeMap::new(),
            sessions: BTreeMap::new(),
            milestones: BTreeMap::new(),
            created_at,
            updated_at,
            updated_by_device_id: device_id.to_string(),
        }
    }

    fn sample_unit(
        uid: &str,
        work_uid: &str,
        progress_json: String,
        updated_at: i64,
        device_id: &str,
    ) -> UnitSnapshot {
        UnitSnapshot {
            uid: uid.to_string(),
            work_uid: work_uid.to_string(),
            unit_kind: UnitKind::Volume,
            sort_index: 1,
            number_label: "Vol 1".to_string(),
            title: "Volume 1".to_string(),
            character_count: 50_000,
            page_count: 0,
            duration_seconds: 0,
            cover_blob_sha256: None,
            tracking_status: TrackingStatus::Ongoing,
            media_asset_uri: None,
            media_asset_sha256: None,
            media_asset_ext: None,
            media_asset_size_bytes: None,
            mokuro_asset_sha256: None,
            mokuro_asset_size_bytes: None,
            reader_progress_json: progress_json,
            created_at: 100,
            updated_at,
            updated_by_device_id: device_id.to_string(),
        }
    }

    fn empty_snap() -> AggregateSnapshot {
        AggregateSnapshot {
            protocol_version: SYNC_PROTOCOL_VERSION,
            db_schema_version: CURRENT_SCHEMA_VERSION,
            ..Default::default()
        }
    }

    fn make_highlight(id: &str, text: &str, note: Option<&str>, created_at: i64) -> HoshiHighlight {
        HoshiHighlight {
            id: id.to_string(),
            character: 100,
            offset: 0,
            text: text.to_string(),
            text_furigana: None,
            note: note.map(ToString::to_string),
            color: HoshiHighlightColor::Yellow,
            created_at,
        }
    }

    #[test]
    fn simultaneous_offline_epub_highlights_union_and_progress_latest_or_furthest_tiebreak() {
        let hl_keep = make_highlight("h1", "kept", None, 100);
        let hl_del = make_highlight("h2", "to-delete", None, 110);
        let hl_edit_vs_del = make_highlight("h3", "orig", Some("v1"), 120);

        let base_prog = UnitReaderProgress {
            active_surface: Some("epub".into()),
            percent_complete: 10.0,
            epub: Some(HoshiEpubProgress {
                bookmark: Some(HoshiEpubBookmark {
                    chapter_index: 1,
                    progress: 0.10,
                    character_count: 5000,
                }),
                highlights: vec![hl_keep.clone(), hl_del.clone(), hl_edit_vs_del.clone()],
                ..Default::default()
            }),
            updated_at: 1000,
            last_opened_at: Some(1000),
            ..Default::default()
        };

        let mut base = empty_snap();
        let mut bw = sample_work("w1", "Honzuki", "", 100, 1000, "devA");
        bw.units.insert(
            "u1".into(),
            sample_unit("u1", "w1", serde_json::to_string(&base_prog).unwrap(), 1000, "devA"),
        );
        base.works.insert("w1".into(), bw);

        // Device A (offline): deletes h2, edits h3 note, adds h_local, advances to 45% at ts=2000.
        let mut local_prog = base_prog.clone();
        local_prog.percent_complete = 45.0;
        local_prog.updated_at = 2000;
        local_prog.last_opened_at = Some(2000);
        let le = local_prog.epub.as_mut().unwrap();
        le.bookmark = Some(HoshiEpubBookmark {
            chapter_index: 4,
            progress: 0.45,
            character_count: 22_500,
        });
        le.highlights = vec![
            hl_keep.clone(),
            make_highlight("h3", "orig", Some("edited-newer"), 120),
            make_highlight("h_local", "local-note", None, 1500),
        ];

        // Device B (offline): deletes h3, adds h_remote, advances to 60% at SAME ts=2000 (furthest tie-break!).
        let mut remote_prog = base_prog.clone();
        remote_prog.percent_complete = 60.0;
        remote_prog.updated_at = 2000;
        remote_prog.last_opened_at = Some(1950);
        let re = remote_prog.epub.as_mut().unwrap();
        re.bookmark = Some(HoshiEpubBookmark {
            chapter_index: 6,
            progress: 0.60,
            character_count: 30_000,
        });
        re.highlights = vec![
            hl_keep.clone(),
            hl_del.clone(),
            make_highlight("h_remote", "remote-note", None, 1600),
        ];

        let mut local = base.clone();
        local.works.get_mut("w1").unwrap().units.get_mut("u1").unwrap().reader_progress_json =
            serde_json::to_string(&local_prog).unwrap();
        local.works.get_mut("w1").unwrap().units.get_mut("u1").unwrap().updated_at = 2000;

        let mut remote = base.clone();
        remote.works.get_mut("w1").unwrap().units.get_mut("u1").unwrap().reader_progress_json =
            serde_json::to_string(&remote_prog).unwrap();
        remote.works.get_mut("w1").unwrap().units.get_mut("u1").unwrap().updated_at = 2000;
        remote.works.get_mut("w1").unwrap().units.get_mut("u1").unwrap().updated_by_device_id =
            "devB".into();

        let out_ab = three_way_merge(Some(&base), &local, &remote);
        let out_ba = three_way_merge(Some(&base), &remote, &local);
        assert_eq!(out_ab.merged, out_ba.merged);

        let merged_prog = parse_unit_progress(
            &out_ab.merged.works["w1"].units["u1"].reader_progress_json,
        );
        // Same updated_at (2000): furthest percent_complete (60% > 45%) wins!
        assert!((merged_prog.percent_complete - 60.0).abs() < 1e-6);
        assert_eq!(
            merged_prog.epub.as_ref().unwrap().bookmark.as_ref().unwrap().chapter_index,
            6
        );
        let ids: Vec<&str> = merged_prog
            .epub
            .as_ref()
            .unwrap()
            .highlights
            .iter()
            .map(|h| h.id.as_str())
            .collect();
        // h1 kept, h2 deleted by A (unchanged on B), h3 deleted by B at same ts (not strictly newer on A),
        // BOTH h_local and h_remote unioned!
        assert_eq!(ids, vec!["h1", "h_local", "h_remote"]);

        // Now test h3 edited STRICTLY MORE RECENTLY than delete (local ts=2500 > remote ts=2000)
        local_prog.updated_at = 2500;
        local.works.get_mut("w1").unwrap().units.get_mut("u1").unwrap().reader_progress_json =
            serde_json::to_string(&local_prog).unwrap();
        let out2_ab = three_way_merge(Some(&base), &local, &remote);
        let out2_ba = three_way_merge(Some(&base), &remote, &local);
        assert_eq!(out2_ab.merged, out2_ba.merged);
        let mp2 = parse_unit_progress(
            &out2_ab.merged.works["w1"].units["u1"].reader_progress_json,
        );
        // Newer updated_at (2500 > 2000) wins bookmark AND rescues edited h3!
        assert!((mp2.percent_complete - 45.0).abs() < 1e-6);
        let ids2: Vec<&str> = mp2
            .epub
            .as_ref()
            .unwrap()
            .highlights
            .iter()
            .map(|h| h.id.as_str())
            .collect();
        assert_eq!(ids2, vec!["h1", "h3", "h_local", "h_remote"]);
    }

    #[test]
    fn duplicate_work_identity_auto_merges_into_earliest_created_canonical_work() {
        let mut local = empty_snap();
        let mut lw = sample_work("w_local", "Yotsuba", "", 150, 200, "devA");
        lw.sessions.insert(
            "s_local".into(),
            SessionSnapshot {
                uid: "s_local".into(),
                work_uid: "w_local".into(),
                unit_uid: None,
                source: "manual".into(),
                source_external_id: String::new(),
                category: MediaCategory::Reading,
                started_at_ms: Some(1000),
                ended_at_ms: Some(2000),
                anchor_date: "2026-01-01".into(),
                date_precision: DatePrecision::Day,
                active_reading_seconds: 60.0,
                lookup_seconds: 5.0,
                raw_seconds: 65.0,
                media_duration_seconds: 0.0,
                characters_read: 500,
                pages_read: 5,
                lines_count: 10,
                lookups_count: 1,
                cards_mined: 0,
                notes: String::new(),
                is_event_backed: true,
                updated_at: 200,
                updated_by_device_id: "devA".into(),
            },
        );
        local.works.insert("w_local".into(), lw);

        let mut remote = empty_snap();
        // Remote created earlier (created_at = 100 < 150) => w_remote becomes canonical!
        let mut rw = sample_work("w_remote", "Yotsuba", "", 100, 210, "devB");
        rw.sessions.insert(
            "s_remote".into(),
            SessionSnapshot {
                uid: "s_remote".into(),
                work_uid: "w_remote".into(),
                unit_uid: None,
                source: "manual".into(),
                source_external_id: String::new(),
                category: MediaCategory::Reading,
                started_at_ms: Some(3000),
                ended_at_ms: Some(4000),
                anchor_date: "2026-01-02".into(),
                date_precision: DatePrecision::Day,
                active_reading_seconds: 90.0,
                lookup_seconds: 0.0,
                raw_seconds: 90.0,
                media_duration_seconds: 0.0,
                characters_read: 900,
                pages_read: 9,
                lines_count: 15,
                lookups_count: 0,
                cards_mined: 1,
                notes: String::new(),
                is_event_backed: true,
                updated_at: 210,
                updated_by_device_id: "devB".into(),
            },
        );
        remote.works.insert("w_remote".into(), rw);

        let out_ab = three_way_merge(None, &local, &remote);
        let out_ba = three_way_merge(None, &remote, &local);
        assert_eq!(out_ab.merged, out_ba.merged);
        assert_eq!(out_ab.auto_merged_duplicates, 1);
        assert_eq!(out_ab.merged.works.len(), 1);
        let canonical = out_ab.merged.works.get("w_remote").unwrap();
        assert_eq!(canonical.sessions.len(), 2);
        assert_eq!(
            out_ab.uid_remap.work_uid_map.get("w_local").map(String::as_str),
            Some("w_remote")
        );
        assert!(out_ab.merged.sync_tombstones.contains_key("work:w_local"));

        let mut events = EventChunkPayload {
            reading_events: vec![ReadingEventSnapshot {
                uid: "re1".into(),
                session_uid: "s_local".into(),
                work_uid: "w_local".into(),
                unit_uid: None,
                timestamp_ms: 1500,
                logical_date: "2026-01-01".into(),
                raw_text: "よつば！".into(),
                cleaned_char_count: 3,
                pages_delta: 0,
                media_position_ms: None,
                revision: 1,
                source: "manual".into(),
                external_line_id: None,
                normalized_hash: "abc".into(),
                anki_note_id: None,
            }],
            ..Default::default()
        };
        assert!(remap_event_payload(&mut events, &out_ab.uid_remap));
        assert_eq!(events.reading_events[0].work_uid, "w_remote");
    }

    #[test]
    fn delete_vs_update_resolves_deterministically_via_lww_timestamps() {
        let mut base = empty_snap();
        base.works
            .insert("w1".into(), sample_work("w1", "Test", "", 100, 100, "devA"));

        // Case 1: deleted_at (300) >= updated_at (250) -> delete wins.
        let mut local_upd = base.clone();
        local_upd.works.get_mut("w1").unwrap().description = "Edited".into();
        local_upd.works.get_mut("w1").unwrap().updated_at = 250;

        let mut remote_del = empty_snap();
        remote_del.sync_tombstones.insert(
            "work:w1".into(),
            TombstoneSnapshot {
                entity_kind: "work".into(),
                entity_uid: "w1".into(),
                deleted_at: 300,
                deleted_by_device_id: "devB".into(),
            },
        );

        let res1_ab = three_way_merge(Some(&base), &local_upd, &remote_del);
        let res1_ba = three_way_merge(Some(&base), &remote_del, &local_upd);
        assert_eq!(res1_ab.merged, res1_ba.merged);
        assert!(!res1_ab.merged.works.contains_key("w1"));
        assert!(res1_ab.merged.sync_tombstones.contains_key("work:w1"));

        // Case 2: updated_at (350) > deleted_at (300) -> update wins & tombstone cleared.
        local_upd.works.get_mut("w1").unwrap().updated_at = 350;
        let res2_ab = three_way_merge(Some(&base), &local_upd, &remote_del);
        let res2_ba = three_way_merge(Some(&base), &remote_del, &local_upd);
        assert_eq!(res2_ab.merged, res2_ba.merged);
        assert_eq!(res2_ab.merged.works["w1"].description, "Edited");
        assert!(!res2_ab.merged.sync_tombstones.contains_key("work:w1"));
    }

    #[test]
    fn media_blobs_union_and_prune_unreferenced_and_sync_preferences_isolation() {
        let mut local = empty_snap();
        let mut lw = sample_work("w1", "Novel", "", 100, 200, "devA");
        let mut lu = sample_unit("u1", "w1", "{}".into(), 200, "devA");
        lu.media_asset_sha256 = Some("a".repeat(64));
        lu.media_asset_ext = Some("epub".into());
        lw.units.insert("u1".into(), lu);
        local.works.insert("w1".into(), lw);
        local.media_blobs.insert(
            "a".repeat(64),
            MediaBlobMeta {
                sha256: "a".repeat(64),
                ext: "epub".into(),
                size_bytes: 1024,
                kind: SyncMediaBlobKind::Epub,
            },
        );
        // Orphaned blob should be pruned.
        local.media_blobs.insert(
            "f".repeat(64),
            MediaBlobMeta {
                sha256: "f".repeat(64),
                ext: "cbz".into(),
                size_bytes: 2048,
                kind: SyncMediaBlobKind::MangaArchive,
            },
        );

        let mut remote = empty_snap();
        remote.settings.insert(
            "day_rollover_hour".into(),
            SettingSnapshot {
                key: "day_rollover_hour".into(),
                value: "5".into(),
                updated_at: 300,
                updated_by_device_id: "devB".into(),
            },
        );

        let out = three_way_merge_with_options(
            None,
            &local,
            &remote,
            SyncSettingsOptions {
                sync_preferences: false,
                sync_media_servers: false,
                sync_jimaku: false,
            },
        );
        assert!(out.merged.media_blobs.contains_key(&"a".repeat(64)));
        assert!(!out.merged.media_blobs.contains_key(&"f".repeat(64)));
        // Remote preference preserved verbatim when sync_preferences = false.
        assert_eq!(
            out.merged.settings.get("day_rollover_hour").map(|s| s.value.as_str()),
            Some("5")
        );
    }

    proptest! {
        #[test]
        fn three_way_merge_is_always_commutative_and_idempotent(
            desc_a in "[a-z]{0,12}",
            desc_b in "[a-z]{0,12}",
            ts_a in 100i64..500,
            ts_b in 100i64..500,
            del_a in any::<bool>(),
            del_ts in 100i64..500,
            pct_a in 0u32..=100,
            pct_b in 0u32..=100,
            hl_a in any::<bool>(),
            hl_b in any::<bool>(),
        ) {
            let mut base = empty_snap();
            let mut bw = sample_work("w1", "PropWork", "", 50, 100, "base");
            bw.units.insert("u1".into(), sample_unit("u1", "w1", "{}".into(), 100, "base"));
            base.works.insert("w1".into(), bw);

            let mut a = base.clone();
            if del_a {
                a.works.remove("w1");
                a.sync_tombstones.insert("work:w1".into(), TombstoneSnapshot {
                    entity_kind: "work".into(),
                    entity_uid: "w1".into(),
                    deleted_at: del_ts,
                    deleted_by_device_id: "devA".into(),
                });
            } else {
                let aw = a.works.get_mut("w1").unwrap();
                aw.description = desc_a;
                aw.updated_at = ts_a;
                aw.updated_by_device_id = "devA".into();
                let prog_a = UnitReaderProgress {
                    active_surface: Some("epub".into()),
                    percent_complete: pct_a as f64,
                    epub: Some(HoshiEpubProgress {
                        highlights: if hl_a { vec![make_highlight("ha", "a", None, 200)] } else { vec![] },
                        ..Default::default()
                    }),
                    updated_at: ts_a,
                    ..Default::default()
                };
                aw.units.get_mut("u1").unwrap().reader_progress_json = serde_json::to_string(&prog_a).unwrap();
                aw.units.get_mut("u1").unwrap().updated_at = ts_a;
                aw.units.get_mut("u1").unwrap().updated_by_device_id = "devA".into();
            }

            let mut b = base.clone();
            let bw_mut = b.works.get_mut("w1").unwrap();
            bw_mut.description = desc_b;
            bw_mut.updated_at = ts_b;
            bw_mut.updated_by_device_id = "devB".into();
            let prog_b = UnitReaderProgress {
                active_surface: Some("epub".into()),
                percent_complete: pct_b as f64,
                epub: Some(HoshiEpubProgress {
                    highlights: if hl_b { vec![make_highlight("hb", "b", None, 210)] } else { vec![] },
                    ..Default::default()
                }),
                updated_at: ts_b,
                ..Default::default()
            };
            bw_mut.units.get_mut("u1").unwrap().reader_progress_json = serde_json::to_string(&prog_b).unwrap();
            bw_mut.units.get_mut("u1").unwrap().updated_at = ts_b;
            bw_mut.units.get_mut("u1").unwrap().updated_by_device_id = "devB".into();

            let ab = three_way_merge(Some(&base), &a, &b);
            let ba = three_way_merge(Some(&base), &b, &a);
            prop_assert_eq!(&ab.merged, &ba.merged);

            let idem = three_way_merge(Some(&base), &ab.merged, &ab.merged);
            prop_assert_eq!(&idem.merged, &ab.merged);
        }
    }
}
