use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::snapshot::{
    allowed_sync_setting_keys, tombstone_key, AggregateSnapshot, EventChunkPayload, GoalSnapshot,
    MilestoneSnapshot, SessionSnapshot, SettingSnapshot, SyncSettingsOptions, TagSnapshot,
    TombstoneSnapshot, UnitSnapshot, WorkSnapshot, OPT_IN_JIMAKU_SETTING_KEY,
    OPT_IN_MEDIA_SERVERS_SETTING_KEY,
};
use super::transport::SyncError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncConflictKind {
    MediaField,
    ExtraDataEntry,
    DeleteVsUpdate,
    DuplicateWorkIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDuplicateWorkPair {
    pub local_work_uid: String,
    pub remote_work_uid: String,
    pub title: String,
    pub variant: String,
    pub local_units_count: usize,
    pub remote_units_count: usize,
    pub local_sessions_count: usize,
    pub remote_sessions_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConflict {
    pub id: String,
    pub kind: SyncConflictKind,
    pub entity_kind: String,
    pub entity_uid: String,
    pub work_uid: Option<String>,
    pub work_title: String,
    pub work_variant: String,
    pub field_or_key: Option<String>,
    pub base_value: Option<Value>,
    pub local_value: Option<Value>,
    pub remote_value: Option<Value>,
    pub deleted_on: Option<String>,
    pub duplicate_candidates: Option<SyncDuplicateWorkPair>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SyncConflictResolution {
    KeepLocal,
    KeepRemote,
    RespectDelete,
    Restore,
    #[serde(rename_all = "camelCase")]
    MergeHistories {
        canonical_work_uid: String,
    },
    #[serde(rename_all = "camelCase")]
    RenameVariant {
        target_work_uid: String,
        new_variant: String,
    },
}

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
    pub conflicts: Vec<SyncConflict>,
    pub uid_remap: EntityUidRemap,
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

fn merge_field_lww_no_conflict<T: Clone + PartialEq + Serialize>(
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

struct ScalarMergeCtx<'a> {
    work_uid: &'a str,
    work_title: &'a str,
    work_variant: &'a str,
    local_meta: (i64, &'a str),
    remote_meta: (i64, &'a str),
}

fn merge_work_scalar_field<T: Clone + PartialEq + Serialize>(
    ctx: &ScalarMergeCtx<'_>,
    field_name: &str,
    base: Option<&T>,
    local: &T,
    remote: &T,
    conflicts: &mut Vec<SyncConflict>,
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
    let local_val = serde_json::to_value(local).unwrap_or(Value::Null);
    let remote_val = serde_json::to_value(remote).unwrap_or(Value::Null);
    let base_val = base.and_then(|b| serde_json::to_value(b).ok());

    conflicts.push(SyncConflict {
        id: format!("work_field:{}:{field_name}", ctx.work_uid),
        kind: SyncConflictKind::MediaField,
        entity_kind: "work".to_string(),
        entity_uid: ctx.work_uid.to_string(),
        work_uid: Some(ctx.work_uid.to_string()),
        work_title: ctx.work_title.to_string(),
        work_variant: ctx.work_variant.to_string(),
        field_or_key: Some(field_name.to_string()),
        base_value: base_val,
        local_value: Some(local_val.clone()),
        remote_value: Some(remote_val.clone()),
        deleted_on: None,
        duplicate_candidates: None,
    });

    let l_tie = serde_json::to_string(&local_val).unwrap_or_default();
    let r_tie = serde_json::to_string(&remote_val).unwrap_or_default();
    if lww_meta_wins(
        ctx.local_meta.0,
        ctx.local_meta.1,
        &l_tie,
        ctx.remote_meta.0,
        ctx.remote_meta.1,
        &r_tie,
    ) {
        local.clone()
    } else {
        remote.clone()
    }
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
                // Both sides have it; check if an ancient tombstone predates updates.
                if let Some(tb) = &tomb {
                    if lt.updated_at <= tb.deleted_at && rt.updated_at <= tb.deleted_at {
                        continue;
                    }
                    tombstones.remove(&t_key);
                }
                let lm = (lt.updated_at, lt.updated_by_device_id.as_str());
                let rm = (rt.updated_at, rt.updated_by_device_id.as_str());
                let ns = merge_field_lww_no_conflict(
                    b.map(|x| &x.namespace),
                    &lt.namespace,
                    &rt.namespace,
                    lm,
                    rm,
                );
                let name = merge_field_lww_no_conflict(
                    b.map(|x| &x.name),
                    &lt.name,
                    &rt.name,
                    lm,
                    rm,
                );
                let color = merge_field_lww_no_conflict(
                    b.map(|x| &x.color),
                    &lt.color,
                    &rt.color,
                    lm,
                    rm,
                );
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
                    let unchanged = match b {
                        Some(bt) => tag_unchanged(st, bt),
                        None => st.updated_at <= tb.deleted_at,
                    };
                    if unchanged || st.updated_at <= tb.deleted_at {
                        continue;
                    }
                    // Edited after/over delete: LWW restores tag and drops stale tombstone.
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
    conflicts: &mut Vec<SyncConflict>,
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
        let tomb = tombstones.get(&t_key);

        match (l, r) {
            (Some(lg), Some(rg)) => {
                if let Some(tb) = tomb {
                    if lg.updated_at <= tb.deleted_at && rg.updated_at <= tb.deleted_at {
                        continue;
                    }
                    tombstones.remove(&t_key);
                }
                let lm = (lg.updated_at, lg.updated_by_device_id.as_str());
                let rm = (rg.updated_at, rg.updated_by_device_id.as_str());
                let name = merge_field_lww_no_conflict(
                    b.map(|x| &x.name),
                    &lg.name,
                    &rg.name,
                    lm,
                    rm,
                );
                let metric_type = merge_field_lww_no_conflict(
                    b.map(|x| &x.metric_type),
                    &lg.metric_type,
                    &rg.metric_type,
                    lm,
                    rm,
                );
                let target_value = merge_field_lww_no_conflict(
                    b.map(|x| &x.target_value),
                    &lg.target_value,
                    &rg.target_value,
                    lm,
                    rm,
                );
                let start_date = merge_field_lww_no_conflict(
                    b.map(|x| &x.start_date),
                    &lg.start_date,
                    &rg.start_date,
                    lm,
                    rm,
                );
                let end_date = merge_field_lww_no_conflict(
                    b.map(|x| &x.end_date),
                    &lg.end_date,
                    &rg.end_date,
                    lm,
                    rm,
                );
                let easy_days_json = merge_field_lww_no_conflict(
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
                let deleted_on = if l.is_some() { "remote" } else { "local" };
                let modified = match (b, tomb) {
                    (Some(bg), _) => !goal_unchanged(sg, bg),
                    (None, Some(tb)) => sg.updated_at > tb.deleted_at,
                    (None, None) => false,
                };
                if let Some(_tb) = tomb {
                    if !modified {
                        continue;
                    }
                    let sg_val = serde_json::to_value(sg).ok();
                    conflicts.push(SyncConflict {
                        id: format!("delete_vs_update:goal:{uid}"),
                        kind: SyncConflictKind::DeleteVsUpdate,
                        entity_kind: "goal".to_string(),
                        entity_uid: uid.clone(),
                        work_uid: None,
                        work_title: sg.name.clone(),
                        work_variant: String::new(),
                        field_or_key: None,
                        base_value: b.and_then(|bg| serde_json::to_value(bg).ok()),
                        local_value: if l.is_some() { sg_val.clone() } else { None },
                        remote_value: if r.is_some() { sg_val } else { None },
                        deleted_on: Some(deleted_on.to_string()),
                        duplicate_candidates: None,
                    });
                } else if modified {
                    let sg_val = serde_json::to_value(sg).ok();
                    conflicts.push(SyncConflict {
                        id: format!("delete_vs_update:goal:{uid}"),
                        kind: SyncConflictKind::DeleteVsUpdate,
                        entity_kind: "goal".to_string(),
                        entity_uid: uid.clone(),
                        work_uid: None,
                        work_title: sg.name.clone(),
                        work_variant: String::new(),
                        field_or_key: None,
                        base_value: b.and_then(|bg| serde_json::to_value(bg).ok()),
                        local_value: if l.is_some() { sg_val.clone() } else { None },
                        remote_value: if r.is_some() { sg_val } else { None },
                        deleted_on: Some(deleted_on.to_string()),
                        duplicate_candidates: None,
                    });
                } else if b.is_none() && tomb.is_none() {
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
    // Preserve remote opt-in credentials verbatim when this device has not opted in,
    // so non-opted-in devices neither clobber local state nor wipe remote credentials.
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

fn work_unchanged(a: &WorkSnapshot, b: &WorkSnapshot, tag_uid_remap: &BTreeMap<String, String>) -> bool {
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
        unit_kind: merge_field_lww_no_conflict(base.map(|x| &x.unit_kind), &l.unit_kind, &r.unit_kind, lm, rm),
        sort_index: merge_field_lww_no_conflict(base.map(|x| &x.sort_index), &l.sort_index, &r.sort_index, lm, rm),
        number_label: merge_field_lww_no_conflict(base.map(|x| &x.number_label), &l.number_label, &r.number_label, lm, rm),
        title: merge_field_lww_no_conflict(base.map(|x| &x.title), &l.title, &r.title, lm, rm),
        character_count: merge_field_lww_no_conflict(base.map(|x| &x.character_count), &l.character_count, &r.character_count, lm, rm),
        page_count: merge_field_lww_no_conflict(base.map(|x| &x.page_count), &l.page_count, &r.page_count, lm, rm),
        duration_seconds: merge_field_lww_no_conflict(base.map(|x| &x.duration_seconds), &l.duration_seconds, &r.duration_seconds, lm, rm),
        cover_blob_sha256: merge_field_lww_no_conflict(base.map(|x| &x.cover_blob_sha256), &l.cover_blob_sha256, &r.cover_blob_sha256, lm, rm),
        tracking_status: merge_field_lww_no_conflict(base.map(|x| &x.tracking_status), &l.tracking_status, &r.tracking_status, lm, rm),
        media_asset_uri: merge_field_lww_no_conflict(base.map(|x| &x.media_asset_uri), &l.media_asset_uri, &r.media_asset_uri, lm, rm),
        media_asset_sha256: merge_field_lww_no_conflict(base.map(|x| &x.media_asset_sha256), &l.media_asset_sha256, &r.media_asset_sha256, lm, rm),
        reader_progress_json: merge_field_lww_no_conflict(base.map(|x| &x.reader_progress_json), &l.reader_progress_json, &r.reader_progress_json, lm, rm),
        created_at: l.created_at.min(r.created_at),
        updated_at,
        updated_by_device_id,
    }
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
            winner.character_count = winner.character_count.max(loser.character_count);
            winner.page_count = winner.page_count.max(loser.page_count);
            winner.duration_seconds = winner.duration_seconds.max(loser.duration_seconds);
            if winner.cover_blob_sha256.is_none() {
                winner.cover_blob_sha256 = loser.cover_blob_sha256.clone();
            }
            if winner.media_asset_uri.is_none() {
                winner.media_asset_uri = loser.media_asset_uri.clone();
            }
            if winner.media_asset_sha256.is_none() {
                winner.media_asset_sha256 = loser.media_asset_sha256.clone();
            }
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
    conflicts: &'a mut Vec<SyncConflict>,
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
    let conflicts = &mut *ctx.conflicts;
    let uid_remap = &mut *ctx.uid_remap;

    let lm = (lw.updated_at, lw.updated_by_device_id.as_str());
    let rm = (rw.updated_at, rw.updated_by_device_id.as_str());
    let uid = lw.uid.as_str();

    let title = merge_work_scalar_field(
        &ScalarMergeCtx {
            work_uid: uid,
            work_title: &lw.title,
            work_variant: &lw.variant,
            local_meta: lm,
            remote_meta: rm,
        },
        "title",
        base.map(|x| &x.title),
        &lw.title,
        &rw.title,
        conflicts,
    );
    let variant = merge_work_scalar_field(
        &ScalarMergeCtx {
            work_uid: uid,
            work_title: &title,
            work_variant: &lw.variant,
            local_meta: lm,
            remote_meta: rm,
        },
        "variant",
        base.map(|x| &x.variant),
        &lw.variant,
        &rw.variant,
        conflicts,
    );
    let field_ctx = ScalarMergeCtx {
        work_uid: uid,
        work_title: &title,
        work_variant: &variant,
        local_meta: lm,
        remote_meta: rm,
    };
    let category = merge_work_scalar_field(
        &field_ctx,
        "category",
        base.map(|x| &x.category),
        &lw.category,
        &rw.category,
        conflicts,
    );
    let subcategory = merge_work_scalar_field(
        &field_ctx,
        "subcategory",
        base.map(|x| &x.subcategory),
        &lw.subcategory,
        &rw.subcategory,
        conflicts,
    );
    let status = merge_work_scalar_field(
        &field_ctx,
        "status",
        base.map(|x| &x.status),
        &lw.status,
        &rw.status,
        conflicts,
    );
    let tracking_status = merge_work_scalar_field(
        &field_ctx,
        "tracking_status",
        base.map(|x| &x.tracking_status),
        &lw.tracking_status,
        &rw.tracking_status,
        conflicts,
    );
    let language = merge_work_scalar_field(
        &field_ctx,
        "language",
        base.map(|x| &x.language),
        &lw.language,
        &rw.language,
        conflicts,
    );
    let description = merge_work_scalar_field(
        &field_ctx,
        "description",
        base.map(|x| &x.description),
        &lw.description,
        &rw.description,
        conflicts,
    );
    let cover_blob_sha256 = merge_work_scalar_field(
        &field_ctx,
        "cover_blob_sha256",
        base.map(|x| &x.cover_blob_sha256),
        &lw.cover_blob_sha256,
        &rw.cover_blob_sha256,
        conflicts,
    );
    let character_count_target = merge_work_scalar_field(
        &field_ctx,
        "character_count_target",
        base.map(|x| &x.character_count_target),
        &lw.character_count_target,
        &rw.character_count_target,
        conflicts,
    );
    let unit_count_target = merge_work_scalar_field(
        &field_ctx,
        "unit_count_target",
        base.map(|x| &x.unit_count_target),
        &lw.unit_count_target,
        &rw.unit_count_target,
        conflicts,
    );

    // Extra data key-by-key 3-way merge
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
            conflicts.push(SyncConflict {
                id: format!("extra_data:{uid}:{k}"),
                kind: SyncConflictKind::ExtraDataEntry,
                entity_kind: "work".to_string(),
                entity_uid: uid.to_string(),
                work_uid: Some(uid.to_string()),
                work_title: title.clone(),
                work_variant: variant.clone(),
                field_or_key: Some(k.clone()),
                base_value: bv.map(Value::String),
                local_value: lv.clone().map(Value::String),
                remote_value: rv.clone().map(Value::String),
                deleted_on: None,
                duplicate_candidates: None,
            });
            let l_tie = lv.as_deref().unwrap_or("");
            let r_tie = rv.as_deref().unwrap_or("");
            if lww_meta_wins(lm.0, lm.1, l_tie, rm.0, rm.1, r_tie) {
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
                    if l_unit.updated_at <= tb.deleted_at && r_unit.updated_at <= tb.deleted_at {
                        continue;
                    }
                    tombstones.remove(&t_key);
                }
                raw_units.insert(u_uid.clone(), merge_unit_pair(bu, l_unit, r_unit));
            }
            (Some(su), None) | (None, Some(su)) => {
                let deleted_on = if lu.is_some() { "remote" } else { "local" };
                let modified = match (bu, &tomb) {
                    (Some(b_u), _) => !unit_unchanged(su, b_u),
                    (None, Some(tb)) => su.updated_at > tb.deleted_at,
                    (None, None) => false,
                };
                if tomb.is_some() {
                    if !modified {
                        continue;
                    }
                    let su_val = serde_json::to_value(su).ok();
                    conflicts.push(SyncConflict {
                        id: format!("delete_vs_update:unit:{u_uid}"),
                        kind: SyncConflictKind::DeleteVsUpdate,
                        entity_kind: "unit".to_string(),
                        entity_uid: u_uid.clone(),
                        work_uid: Some(uid.to_string()),
                        work_title: format!("{title} — {}", su.number_label),
                        work_variant: variant.clone(),
                        field_or_key: None,
                        base_value: bu.and_then(|x| serde_json::to_value(x).ok()),
                        local_value: if lu.is_some() { su_val.clone() } else { None },
                        remote_value: if ru.is_some() { su_val } else { None },
                        deleted_on: Some(deleted_on.to_string()),
                        duplicate_candidates: None,
                    });
                } else if modified {
                    let su_val = serde_json::to_value(su).ok();
                    conflicts.push(SyncConflict {
                        id: format!("delete_vs_update:unit:{u_uid}"),
                        kind: SyncConflictKind::DeleteVsUpdate,
                        entity_kind: "unit".to_string(),
                        entity_uid: u_uid.clone(),
                        work_uid: Some(uid.to_string()),
                        work_title: format!("{title} — {}", su.number_label),
                        work_variant: variant.clone(),
                        field_or_key: None,
                        base_value: bu.and_then(|x| serde_json::to_value(x).ok()),
                        local_value: if lu.is_some() { su_val.clone() } else { None },
                        remote_value: if ru.is_some() { su_val } else { None },
                        deleted_on: Some(deleted_on.to_string()),
                        duplicate_candidates: None,
                    });
                } else if bu.is_none() {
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
                    if l_s.updated_at <= tb.deleted_at && r_s.updated_at <= tb.deleted_at {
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
                let deleted_on = if ls.is_some() { "remote" } else { "local" };
                let modified = match (bs, &tomb) {
                    (Some(b_s), _) => !session_unchanged(ss, b_s),
                    (None, Some(tb)) => ss.updated_at > tb.deleted_at,
                    (None, None) => false,
                };
                if tomb.is_some() || modified {
                    if modified {
                        let ss_val = serde_json::to_value(ss).ok();
                        conflicts.push(SyncConflict {
                            id: format!("delete_vs_update:session:{s_uid}"),
                            kind: SyncConflictKind::DeleteVsUpdate,
                            entity_kind: "session".to_string(),
                            entity_uid: s_uid.clone(),
                            work_uid: Some(uid.to_string()),
                            work_title: format!("{title} ({})", ss.anchor_date),
                            work_variant: variant.clone(),
                            field_or_key: None,
                            base_value: bs.and_then(|x| serde_json::to_value(x).ok()),
                            local_value: if ls.is_some() { ss_val.clone() } else { None },
                            remote_value: if rs.is_some() { ss_val } else { None },
                            deleted_on: Some(deleted_on.to_string()),
                            duplicate_candidates: None,
                        });
                    }
                    None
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
                    if l_m.updated_at <= tb.deleted_at && r_m.updated_at <= tb.deleted_at {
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
                let deleted_on = if lms.is_some() { "remote" } else { "local" };
                let modified = match (bm, &tomb) {
                    (Some(b_m), _) => !milestone_unchanged(sm, b_m),
                    (None, Some(tb)) => sm.updated_at > tb.deleted_at,
                    (None, None) => false,
                };
                if tomb.is_some() || modified {
                    if modified {
                        let sm_val = serde_json::to_value(sm).ok();
                        conflicts.push(SyncConflict {
                            id: format!("delete_vs_update:milestone:{m_uid}"),
                            kind: SyncConflictKind::DeleteVsUpdate,
                            entity_kind: "milestone".to_string(),
                            entity_uid: m_uid.clone(),
                            work_uid: Some(uid.to_string()),
                            work_title: format!("{title} — {}", sm.name),
                            work_variant: variant.clone(),
                            field_or_key: None,
                            base_value: bm.and_then(|x| serde_json::to_value(x).ok()),
                            local_value: if lms.is_some() { sm_val.clone() } else { None },
                            remote_value: if rms.is_some() { sm_val } else { None },
                            deleted_on: Some(deleted_on.to_string()),
                            duplicate_candidates: None,
                        });
                    }
                    None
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

pub fn detect_duplicate_work_conflicts(
    works: &BTreeMap<String, WorkSnapshot>,
    local: &AggregateSnapshot,
    remote: &AggregateSnapshot,
) -> Vec<SyncConflict> {
    let mut by_identity: BTreeMap<(String, String), Vec<&WorkSnapshot>> = BTreeMap::new();
    for w in works.values() {
        let key = (
            w.title.trim().to_lowercase(),
            w.variant.trim().to_lowercase(),
        );
        by_identity.entry(key).or_default().push(w);
    }

    let mut conflicts = Vec::new();
    for ((norm_title, norm_variant), mut list) in by_identity {
        if list.len() < 2 {
            continue;
        }
        list.sort_by(|a, b| a.uid.cmp(&b.uid));
        let first = list[0];
        for (pair_idx, other) in list.into_iter().skip(1).enumerate() {
            // Identify which entry originated on local vs remote when possible.
            let first_on_local = local.works.contains_key(&first.uid) && !remote.works.contains_key(&first.uid);
            let other_on_local = local.works.contains_key(&other.uid) && !remote.works.contains_key(&other.uid);
            let (local_w, remote_w) = if other_on_local && !first_on_local {
                (other, first)
            } else {
                (first, other)
            };

            let suffix = if pair_idx == 0 {
                String::new()
            } else {
                format!(":{pair_idx}")
            };
            conflicts.push(SyncConflict {
                id: format!("duplicate_work:{norm_title}:{norm_variant}{suffix}"),
                kind: SyncConflictKind::DuplicateWorkIdentity,
                entity_kind: "work".to_string(),
                entity_uid: local_w.uid.clone(),
                work_uid: Some(local_w.uid.clone()),
                work_title: local_w.title.clone(),
                work_variant: local_w.variant.clone(),
                field_or_key: None,
                base_value: None,
                local_value: Some(json!({
                    "workUid": local_w.uid,
                    "unitsCount": local_w.units.len(),
                    "sessionsCount": local_w.sessions.len(),
                })),
                remote_value: Some(json!({
                    "workUid": remote_w.uid,
                    "unitsCount": remote_w.units.len(),
                    "sessionsCount": remote_w.sessions.len(),
                })),
                deleted_on: None,
                duplicate_candidates: Some(SyncDuplicateWorkPair {
                    local_work_uid: local_w.uid.clone(),
                    remote_work_uid: remote_w.uid.clone(),
                    title: local_w.title.clone(),
                    variant: local_w.variant.clone(),
                    local_units_count: local_w.units.len(),
                    remote_units_count: remote_w.units.len(),
                    local_sessions_count: local_w.sessions.len(),
                    remote_sessions_count: remote_w.sessions.len(),
                }),
            });
        }
    }
    conflicts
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
    for (k, t) in local.sync_tombstones.iter().chain(remote.sync_tombstones.iter()) {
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
    let mut conflicts = Vec::new();
    let goals = merge_goals(base, local, remote, &mut tombstones, &mut conflicts);
    let settings = merge_settings(local, remote, settings_opts);

    let mut uid_remap = EntityUidRemap::default();

    // Normalize single-side works' tag_uids and filter out deleted child units/sessions/milestones.
    let mut all_work_uids = BTreeSet::new();
    all_work_uids.extend(local.works.keys().cloned());
    all_work_uids.extend(remote.works.keys().cloned());

    let mut works = BTreeMap::new();
    for w_uid in all_work_uids {
        let bw = base.and_then(|s| s.works.get(&w_uid));
        let lw = local.works.get(&w_uid);
        let rw = remote.works.get(&w_uid);
        let t_key = tombstone_key("work", &w_uid);
        let tomb = tombstones.get(&t_key).cloned();

        match (lw, rw) {
            (Some(l_work), Some(r_work)) => {
                if let Some(tb) = &tomb {
                    if l_work.updated_at <= tb.deleted_at && r_work.updated_at <= tb.deleted_at {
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
                        conflicts: &mut conflicts,
                        uid_remap: &mut uid_remap,
                    },
                );
                works.insert(w_uid, merged_w);
            }
            (Some(sw), None) | (None, Some(sw)) => {
                let deleted_on = if lw.is_some() { "remote" } else { "local" };
                let modified = match (bw, &tomb) {
                    (Some(b_w), _) => !work_unchanged(sw, b_w, &tag_uid_remap),
                    (None, Some(tb)) => sw.updated_at > tb.deleted_at,
                    (None, None) => false,
                };
                if tomb.is_some() || modified {
                    if modified {
                        conflicts.push(SyncConflict {
                            id: format!("delete_vs_update:work:{w_uid}"),
                            kind: SyncConflictKind::DeleteVsUpdate,
                            entity_kind: "work".to_string(),
                            entity_uid: w_uid.clone(),
                            work_uid: Some(w_uid.clone()),
                            work_title: sw.title.clone(),
                            work_variant: sw.variant.clone(),
                            field_or_key: None,
                            base_value: bw.map(|b| json!({
                                "title": b.title,
                                "variant": b.variant,
                                "status": b.status,
                                "trackingStatus": b.tracking_status,
                                "unitsCount": b.units.len(),
                                "sessionsCount": b.sessions.len(),
                            })),
                            local_value: if lw.is_some() {
                                Some(json!({
                                    "title": sw.title,
                                    "variant": sw.variant,
                                    "status": sw.status,
                                    "trackingStatus": sw.tracking_status,
                                    "unitsCount": sw.units.len(),
                                    "sessionsCount": sw.sessions.len(),
                                }))
                            } else {
                                None
                            },
                            remote_value: if rw.is_some() {
                                Some(json!({
                                    "title": sw.title,
                                    "variant": sw.variant,
                                    "status": sw.status,
                                    "trackingStatus": sw.tracking_status,
                                    "unitsCount": sw.units.len(),
                                    "sessionsCount": sw.sessions.len(),
                                }))
                            } else {
                                None
                            },
                            deleted_on: Some(deleted_on.to_string()),
                            duplicate_candidates: None,
                        });
                    }
                } else {
                    let mut clean = sw.clone();
                    clean.tag_uids = clean
                        .tag_uids
                        .iter()
                        .map(|t| tag_uid_remap.get(t).cloned().unwrap_or_else(|| t.clone()))
                        .filter(|t| tags.contains_key(t))
                        .collect();
                    // Prune children that already have active tombstones newer than the child.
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
                    clean.milestones.retain(|m_uid, m| {
                        tombstones
                            .get(&tombstone_key("milestone", m_uid))
                            .is_none_or(|tb| m.updated_at > tb.deleted_at)
                    });
                    works.insert(w_uid, clean);
                }
            }
            (None, None) => {}
        }
    }

    conflicts.extend(detect_duplicate_work_conflicts(&works, local, remote));

    let mut event_chunk_index = BTreeMap::new();
    for (k, v) in local
        .event_chunk_index
        .iter()
        .chain(remote.event_chunk_index.iter())
    {
        event_chunk_index.insert(k.clone(), v.clone());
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
        event_chunk_index,
    };
    recompute_cover_blobs(&mut merged);

    MergeOutcome {
        merged,
        conflicts,
        uid_remap,
    }
}

fn find_surviving_work<'a>(
    snapshot: &'a AggregateSnapshot,
    uid_remap: &EntityUidRemap,
    work_uid: &str,
) -> Option<&'a WorkSnapshot> {
    let resolved = uid_remap.resolve_work(work_uid);
    snapshot.works.get(resolved).or_else(|| snapshot.works.get(work_uid))
}

fn find_surviving_work_mut<'a>(
    snapshot: &'a mut AggregateSnapshot,
    uid_remap: &EntityUidRemap,
    work_uid: &str,
) -> Option<&'a mut WorkSnapshot> {
    let resolved = uid_remap.resolve_work(work_uid).to_string();
    if snapshot.works.contains_key(&resolved) {
        snapshot.works.get_mut(&resolved)
    } else {
        snapshot.works.get_mut(work_uid)
    }
}

fn apply_work_field_value(
    work: &mut WorkSnapshot,
    field: &str,
    src_work: &WorkSnapshot,
) -> Result<(), SyncError> {
    match field {
        "title" => work.title = src_work.title.clone(),
        "variant" => work.variant = src_work.variant.clone(),
        "category" => work.category = src_work.category,
        "subcategory" => work.subcategory = src_work.subcategory.clone(),
        "status" => work.status = src_work.status,
        "tracking_status" => work.tracking_status = src_work.tracking_status,
        "language" => work.language = src_work.language.clone(),
        "description" => work.description = src_work.description.clone(),
        "cover_blob_sha256" => work.cover_blob_sha256 = src_work.cover_blob_sha256.clone(),
        "character_count_target" => work.character_count_target = src_work.character_count_target,
        "unit_count_target" => work.unit_count_target = src_work.unit_count_target,
        other => {
            return Err(SyncError::Validation(format!(
                "Unknown conflicted work field '{other}'"
            )));
        }
    }
    work.updated_at = work.updated_at.max(src_work.updated_at).max(Utc::now().timestamp_millis());
    Ok(())
}

fn merge_two_works_into_canonical(
    canonical: &mut WorkSnapshot,
    retired: WorkSnapshot,
    tombstones: &mut BTreeMap<String, TombstoneSnapshot>,
    uid_remap: &mut EntityUidRemap,
) {
    let retired_uid = retired.uid.clone();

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
            _ => {}
        }
    }

    // Move units, deduplicating (unit_kind, number_label, title).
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
                target.character_count = target.character_count.max(u.character_count);
                target.page_count = target.page_count.max(u.page_count);
                target.duration_seconds = target.duration_seconds.max(u.duration_seconds);
                if target.cover_blob_sha256.is_none() {
                    target.cover_blob_sha256 = u.cover_blob_sha256.clone();
                }
                if target.media_asset_uri.is_none() {
                    target.media_asset_uri = u.media_asset_uri.clone();
                }
                if target.media_asset_sha256.is_none() {
                    target.media_asset_sha256 = u.media_asset_sha256.clone();
                }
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
        canonical.sessions.insert(s_uid, s);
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
        canonical.milestones.insert(m_uid, m);
    }

    let now = Utc::now().timestamp_millis();
    canonical.created_at = canonical.created_at.min(retired.created_at);
    canonical.updated_at = canonical.updated_at.max(retired.updated_at).max(now);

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

pub fn apply_conflict_resolutions(
    base_outcome: &MergeOutcome,
    local: &AggregateSnapshot,
    remote: &AggregateSnapshot,
    resolutions: &BTreeMap<String, SyncConflictResolution>,
) -> Result<(MergeOutcome, Vec<SyncConflict>), SyncError> {
    let mut merged = base_outcome.merged.clone();
    let mut uid_remap = base_outcome.uid_remap.clone();
    let mut remaining = Vec::new();
    let now = Utc::now().timestamp_millis();

    for conflict in &base_outcome.conflicts {
        let Some(res) = resolutions.get(&conflict.id) else {
            remaining.push(conflict.clone());
            continue;
        };

        match (conflict.kind, res) {
            (SyncConflictKind::MediaField, SyncConflictResolution::KeepLocal) => {
                let src = find_surviving_work(local, &EntityUidRemap::default(), &conflict.entity_uid)
                    .ok_or_else(|| SyncError::Validation("Local source work missing for KeepLocal".into()))?;
                if let Some(work) = find_surviving_work_mut(&mut merged, &uid_remap, &conflict.entity_uid) {
                    if let Some(field) = &conflict.field_or_key {
                        apply_work_field_value(work, field, src)?;
                    }
                }
            }
            (SyncConflictKind::MediaField, SyncConflictResolution::KeepRemote) => {
                let src = find_surviving_work(remote, &EntityUidRemap::default(), &conflict.entity_uid)
                    .ok_or_else(|| SyncError::Validation("Remote source work missing for KeepRemote".into()))?;
                if let Some(work) = find_surviving_work_mut(&mut merged, &uid_remap, &conflict.entity_uid) {
                    if let Some(field) = &conflict.field_or_key {
                        apply_work_field_value(work, field, src)?;
                    }
                }
            }
            (SyncConflictKind::ExtraDataEntry, SyncConflictResolution::KeepLocal) => {
                let src = find_surviving_work(local, &EntityUidRemap::default(), &conflict.entity_uid)
                    .ok_or_else(|| SyncError::Validation("Local work missing for KeepLocal".into()))?;
                if let Some(work) = find_surviving_work_mut(&mut merged, &uid_remap, &conflict.entity_uid) {
                    if let Some(key) = &conflict.field_or_key {
                        match src.extra_data.get(key) {
                            Some(v) => {
                                work.extra_data.insert(key.clone(), v.clone());
                            }
                            None => {
                                work.extra_data.remove(key);
                            }
                        }
                        work.updated_at = work.updated_at.max(src.updated_at).max(now);
                    }
                }
            }
            (SyncConflictKind::ExtraDataEntry, SyncConflictResolution::KeepRemote) => {
                let src = find_surviving_work(remote, &EntityUidRemap::default(), &conflict.entity_uid)
                    .ok_or_else(|| SyncError::Validation("Remote work missing for KeepRemote".into()))?;
                if let Some(work) = find_surviving_work_mut(&mut merged, &uid_remap, &conflict.entity_uid) {
                    if let Some(key) = &conflict.field_or_key {
                        match src.extra_data.get(key) {
                            Some(v) => {
                                work.extra_data.insert(key.clone(), v.clone());
                            }
                            None => {
                                work.extra_data.remove(key);
                            }
                        }
                        work.updated_at = work.updated_at.max(src.updated_at).max(now);
                    }
                }
            }
            (SyncConflictKind::DeleteVsUpdate, SyncConflictResolution::RespectDelete) => {
                match conflict.entity_kind.as_str() {
                    "goal" => {
                        merged.goals.remove(&conflict.entity_uid);
                        let key = tombstone_key("goal", &conflict.entity_uid);
                        merged.sync_tombstones.entry(key).or_insert_with(|| TombstoneSnapshot {
                            entity_kind: "goal".to_string(),
                            entity_uid: conflict.entity_uid.clone(),
                            deleted_at: now,
                            deleted_by_device_id: "sync".to_string(),
                        });
                    }
                    "work" => {
                        let resolved_w = uid_remap.resolve_work(&conflict.entity_uid).to_string();
                        merged.works.remove(&resolved_w);
                        let key = tombstone_key("work", &conflict.entity_uid);
                        merged.sync_tombstones.entry(key).or_insert_with(|| TombstoneSnapshot {
                            entity_kind: "work".to_string(),
                            entity_uid: conflict.entity_uid.clone(),
                            deleted_at: now,
                            deleted_by_device_id: "sync".to_string(),
                        });
                    }
                    "unit" => {
                        if let Some(w_uid) = &conflict.work_uid {
                            if let Some(w) = find_surviving_work_mut(&mut merged, &uid_remap, w_uid) {
                                w.units.remove(&conflict.entity_uid);
                                for s in w.sessions.values_mut() {
                                    if s.unit_uid.as_deref() == Some(conflict.entity_uid.as_str()) {
                                        s.unit_uid = None;
                                    }
                                }
                                for m in w.milestones.values_mut() {
                                    if m.unit_uid.as_deref() == Some(conflict.entity_uid.as_str()) {
                                        m.unit_uid = None;
                                    }
                                }
                            }
                        }
                        let key = tombstone_key("unit", &conflict.entity_uid);
                        merged.sync_tombstones.entry(key).or_insert_with(|| TombstoneSnapshot {
                            entity_kind: "unit".to_string(),
                            entity_uid: conflict.entity_uid.clone(),
                            deleted_at: now,
                            deleted_by_device_id: "sync".to_string(),
                        });
                    }
                    "session" => {
                        if let Some(w_uid) = &conflict.work_uid {
                            if let Some(w) = find_surviving_work_mut(&mut merged, &uid_remap, w_uid) {
                                w.sessions.remove(&conflict.entity_uid);
                            }
                        }
                        let key = tombstone_key("session", &conflict.entity_uid);
                        merged.sync_tombstones.entry(key).or_insert_with(|| TombstoneSnapshot {
                            entity_kind: "session".to_string(),
                            entity_uid: conflict.entity_uid.clone(),
                            deleted_at: now,
                            deleted_by_device_id: "sync".to_string(),
                        });
                    }
                    "milestone" => {
                        if let Some(w_uid) = &conflict.work_uid {
                            if let Some(w) = find_surviving_work_mut(&mut merged, &uid_remap, w_uid) {
                                w.milestones.remove(&conflict.entity_uid);
                            }
                        }
                        let key = tombstone_key("milestone", &conflict.entity_uid);
                        merged.sync_tombstones.entry(key).or_insert_with(|| TombstoneSnapshot {
                            entity_kind: "milestone".to_string(),
                            entity_uid: conflict.entity_uid.clone(),
                            deleted_at: now,
                            deleted_by_device_id: "sync".to_string(),
                        });
                    }
                    other => {
                        return Err(SyncError::Validation(format!(
                            "Unsupported DeleteVsUpdate entity kind '{other}'"
                        )));
                    }
                }
            }
            (SyncConflictKind::DeleteVsUpdate, SyncConflictResolution::Restore) => {
                match conflict.entity_kind.as_str() {
                    "goal" => {
                        let key = tombstone_key("goal", &conflict.entity_uid);
                        let min_ts = merged
                            .sync_tombstones
                            .remove(&key)
                            .map(|t| t.deleted_at + 1)
                            .unwrap_or(0);
                        if let Some(mut goal) = local
                            .goals
                            .get(&conflict.entity_uid)
                            .or_else(|| remote.goals.get(&conflict.entity_uid))
                            .cloned()
                        {
                            goal.updated_at = goal.updated_at.max(min_ts).max(now);
                            merged.goals.insert(goal.uid.clone(), goal);
                        }
                    }
                    "work" => {
                        let key = tombstone_key("work", &conflict.entity_uid);
                        let min_ts = merged
                            .sync_tombstones
                            .remove(&key)
                            .map(|t| t.deleted_at + 1)
                            .unwrap_or(0);
                        if let Some(mut work) = local
                            .works
                            .get(&conflict.entity_uid)
                            .or_else(|| remote.works.get(&conflict.entity_uid))
                            .cloned()
                        {
                            let mut remapped_tags = BTreeSet::new();
                            for t in &work.tag_uids {
                                if merged.tags.contains_key(t) {
                                    remapped_tags.insert(t.clone());
                                } else if let Some(orig) =
                                    local.tags.get(t).or_else(|| remote.tags.get(t))
                                {
                                    let target_key =
                                        (orig.namespace, orig.name.trim().to_lowercase());
                                    if let Some(surviving) = merged.tags.values().find(|cand| {
                                        (cand.namespace, cand.name.trim().to_lowercase())
                                            == target_key
                                    }) {
                                        remapped_tags.insert(surviving.uid.clone());
                                    }
                                }
                            }
                            work.tag_uids = remapped_tags;
                            work.units.retain(|u_uid, u| {
                                merged
                                    .sync_tombstones
                                    .get(&tombstone_key("unit", u_uid))
                                    .is_none_or(|tb| u.updated_at > tb.deleted_at)
                            });
                            work.sessions.retain(|s_uid, s| {
                                merged
                                    .sync_tombstones
                                    .get(&tombstone_key("session", s_uid))
                                    .is_none_or(|tb| s.updated_at > tb.deleted_at)
                            });
                            for s in work.sessions.values_mut() {
                                if s.unit_uid
                                    .as_deref()
                                    .is_some_and(|u_uid| !work.units.contains_key(u_uid))
                                {
                                    s.unit_uid = None;
                                }
                            }
                            work.milestones.retain(|m_uid, m| {
                                merged
                                    .sync_tombstones
                                    .get(&tombstone_key("milestone", m_uid))
                                    .is_none_or(|tb| m.updated_at > tb.deleted_at)
                            });
                            for m in work.milestones.values_mut() {
                                if m.unit_uid
                                    .as_deref()
                                    .is_some_and(|u_uid| !work.units.contains_key(u_uid))
                                {
                                    m.unit_uid = None;
                                }
                            }
                            work.updated_at = work.updated_at.max(min_ts).max(now);
                            merged.works.insert(work.uid.clone(), work);
                        }
                    }
                    "unit" => {
                        let key = tombstone_key("unit", &conflict.entity_uid);
                        let min_ts = merged
                            .sync_tombstones
                            .remove(&key)
                            .map(|t| t.deleted_at + 1)
                            .unwrap_or(0);
                        if let Some(w_uid) = &conflict.work_uid {
                            let src_unit = local
                                .works
                                .get(w_uid)
                                .and_then(|w| w.units.get(&conflict.entity_uid))
                                .or_else(|| {
                                    remote
                                        .works
                                        .get(w_uid)
                                        .and_then(|w| w.units.get(&conflict.entity_uid))
                                })
                                .cloned();
                            if let (Some(mut u), Some(w)) =
                                (src_unit, find_surviving_work_mut(&mut merged, &uid_remap, w_uid))
                            {
                                u.work_uid = w.uid.clone();
                                u.updated_at = u.updated_at.max(min_ts).max(now);
                                w.units.insert(u.uid.clone(), u);
                            }
                        }
                    }
                    "session" => {
                        let key = tombstone_key("session", &conflict.entity_uid);
                        let min_ts = merged
                            .sync_tombstones
                            .remove(&key)
                            .map(|t| t.deleted_at + 1)
                            .unwrap_or(0);
                        if let Some(w_uid) = &conflict.work_uid {
                            let src_sess = local
                                .works
                                .get(w_uid)
                                .and_then(|w| w.sessions.get(&conflict.entity_uid))
                                .or_else(|| {
                                    remote
                                        .works
                                        .get(w_uid)
                                        .and_then(|w| w.sessions.get(&conflict.entity_uid))
                                })
                                .cloned();
                            if let (Some(mut s), Some(w)) =
                                (src_sess, find_surviving_work_mut(&mut merged, &uid_remap, w_uid))
                            {
                                s.work_uid = w.uid.clone();
                                s.unit_uid = s.unit_uid.filter(|u| w.units.contains_key(u));
                                s.updated_at = s.updated_at.max(min_ts).max(now);
                                w.sessions.insert(s.uid.clone(), s);
                            }
                        }
                    }
                    "milestone" => {
                        let key = tombstone_key("milestone", &conflict.entity_uid);
                        let min_ts = merged
                            .sync_tombstones
                            .remove(&key)
                            .map(|t| t.deleted_at + 1)
                            .unwrap_or(0);
                        if let Some(w_uid) = &conflict.work_uid {
                            let src_ms = local
                                .works
                                .get(w_uid)
                                .and_then(|w| w.milestones.get(&conflict.entity_uid))
                                .or_else(|| {
                                    remote
                                        .works
                                        .get(w_uid)
                                        .and_then(|w| w.milestones.get(&conflict.entity_uid))
                                })
                                .cloned();
                            if let (Some(mut m), Some(w)) =
                                (src_ms, find_surviving_work_mut(&mut merged, &uid_remap, w_uid))
                            {
                                m.work_uid = w.uid.clone();
                                m.unit_uid = m.unit_uid.filter(|u| w.units.contains_key(u));
                                m.updated_at = m.updated_at.max(min_ts).max(now);
                                w.milestones.insert(m.uid.clone(), m);
                            }
                        }
                    }
                    other => {
                        return Err(SyncError::Validation(format!(
                            "Unsupported DeleteVsUpdate entity kind '{other}'"
                        )));
                    }
                }
            }
            (
                SyncConflictKind::DuplicateWorkIdentity,
                SyncConflictResolution::MergeHistories { canonical_work_uid },
            ) => {
                let pair = conflict.duplicate_candidates.as_ref().ok_or_else(|| {
                    SyncError::Validation("Missing duplicate work candidate metadata".into())
                })?;
                let canonical_uid = canonical_work_uid.trim();
                let retired_uid = if canonical_uid == pair.local_work_uid {
                    pair.remote_work_uid.clone()
                } else if canonical_uid == pair.remote_work_uid {
                    pair.local_work_uid.clone()
                } else {
                    return Err(SyncError::Validation(format!(
                        "Canonical work UID '{canonical_uid}' does not match duplicate candidates"
                    )));
                };

                if let Some(retired) = merged.works.remove(&retired_uid) {
                    let mut canonical = merged.works.remove(canonical_uid).ok_or_else(|| {
                        SyncError::Validation(format!(
                            "Canonical work '{canonical_uid}' missing during MergeHistories"
                        ))
                    })?;
                    merge_two_works_into_canonical(
                        &mut canonical,
                        retired,
                        &mut merged.sync_tombstones,
                        &mut uid_remap,
                    );
                    merged.works.insert(canonical.uid.clone(), canonical);
                }
            }
            (
                SyncConflictKind::DuplicateWorkIdentity,
                SyncConflictResolution::RenameVariant {
                    target_work_uid,
                    new_variant,
                },
            ) => {
                let pair = conflict.duplicate_candidates.as_ref().ok_or_else(|| {
                    SyncError::Validation("Missing duplicate work candidate metadata".into())
                })?;
                let target_uid = target_work_uid.trim();
                if target_uid != pair.local_work_uid && target_uid != pair.remote_work_uid {
                    return Err(SyncError::Validation(format!(
                        "Target work UID '{target_uid}' does not match duplicate candidates"
                    )));
                }
                let trimmed_var = new_variant.trim().to_string();
                let target_title = merged
                    .works
                    .get(target_uid)
                    .map(|w| w.title.trim().to_lowercase())
                    .ok_or_else(|| SyncError::Validation("Target work missing".into()))?;
                let new_identity = (target_title, trimmed_var.to_lowercase());
                let collides = merged.works.values().any(|other| {
                    other.uid != target_uid
                        && (
                            other.title.trim().to_lowercase(),
                            other.variant.trim().to_lowercase(),
                        ) == new_identity
                });
                if collides {
                    return Err(SyncError::Validation(format!(
                        "Variant '{trimmed_var}' is already in use for this title"
                    )));
                }
                if let Some(work) = merged.works.get_mut(target_uid) {
                    work.variant = trimmed_var;
                    work.updated_at = work.updated_at.max(now);
                }
            }
            (kind, action) => {
                return Err(SyncError::Validation(format!(
                    "Resolution {action:?} is not valid for conflict kind {kind:?}"
                )));
            }
        }
    }

    // Re-check for any surviving DuplicateWorkIdentity collisions (e.g. if Restore resurrected one)
    if remaining.is_empty() {
        let new_dupes = detect_duplicate_work_conflicts(&merged.works, local, remote);
        for d in new_dupes {
            if !resolutions.contains_key(&d.id) {
                remaining.push(d);
            }
        }
    }

    recompute_cover_blobs(&mut merged);

    let outcome = MergeOutcome {
        merged,
        conflicts: remaining.clone(),
        uid_remap,
    };
    Ok((outcome, remaining))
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
    use crate::db::models::{MediaCategory, TagNamespace, TrackingStatus, UnitKind, WorkStatus};
    use crate::sync::snapshot::{ReadingEventSnapshot, SYNC_PROTOCOL_VERSION};
    use crate::db::schema::CURRENT_SCHEMA_VERSION;
    use crate::telemetry::time::DatePrecision;

    fn sample_work(
        uid: &str,
        title: &str,
        variant: &str,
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

    #[test]
    fn non_conflicting_fields_extra_data_and_tags_merge_cleanly() {
        let mut base = empty_snap();
        let mut w = sample_work("w1", "Honzuki", "", 100, "devA");
        w.extra_data.insert("Author".into(), "Kazuki".into());
        w.extra_data.insert("OldFlag".into(), "".into());
        base.works.insert("w1".into(), w.clone());
        base.tags.insert(
            "t1".into(),
            TagSnapshot {
                uid: "t1".into(),
                namespace: TagNamespace::Genre,
                name: "Fantasy".into(),
                color: "#aaa".into(),
                updated_at: 100,
                updated_by_device_id: "devA".into(),
            },
        );
        base.works.get_mut("w1").unwrap().tag_uids.insert("t1".into());

        // Local edits description + removes OldFlag + adds tag t2
        let mut local = base.clone();
        let lw = local.works.get_mut("w1").unwrap();
        lw.description = "Updated locally".into();
        lw.extra_data.remove("OldFlag");
        lw.updated_at = 200;
        local.tags.insert(
            "t2".into(),
            TagSnapshot {
                uid: "t2".into(),
                namespace: TagNamespace::Custom,
                name: "Isekai".into(),
                color: "#bbb".into(),
                updated_at: 200,
                updated_by_device_id: "devA".into(),
            },
        );
        local.works.get_mut("w1").unwrap().tag_uids.insert("t2".into());

        // Remote edits character_count_target + adds extra_data Publisher
        let mut remote = base.clone();
        let rw = remote.works.get_mut("w1").unwrap();
        rw.character_count_target = 125_000;
        rw.extra_data.insert("Publisher".into(), "TO Books".into());
        rw.updated_at = 250;
        rw.updated_by_device_id = "devB".into();

        let out_ab = three_way_merge(Some(&base), &local, &remote);
        let out_ba = three_way_merge(Some(&base), &remote, &local);
        assert!(out_ab.conflicts.is_empty());
        assert_eq!(out_ab.merged, out_ba.merged);

        let mw = out_ab.merged.works.get("w1").unwrap();
        assert_eq!(mw.description, "Updated locally");
        assert_eq!(mw.character_count_target, 125_000);
        assert!(!mw.extra_data.contains_key("OldFlag"));
        assert_eq!(mw.extra_data.get("Publisher").map(String::as_str), Some("TO Books"));
        assert!(mw.tag_uids.contains("t1"));
        assert!(mw.tag_uids.contains("t2"));
    }

    #[test]
    fn duplicate_work_identity_merge_histories_and_rename_variant() {
        let mut local = empty_snap();
        let mut lw = sample_work("w_local", "Yotsuba", "", 200, "devA");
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
        let mut rw = sample_work("w_remote", "Yotsuba", "", 210, "devB");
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

        let outcome = three_way_merge(None, &local, &remote);
        assert_eq!(outcome.conflicts.len(), 1);
        assert_eq!(outcome.conflicts[0].kind, SyncConflictKind::DuplicateWorkIdentity);
        let conflict_id = outcome.conflicts[0].id.clone();

        // Option A: MergeHistories under w_local
        let mut res_merge = BTreeMap::new();
        res_merge.insert(
            conflict_id.clone(),
            SyncConflictResolution::MergeHistories {
                canonical_work_uid: "w_local".into(),
            },
        );
        let (merged_out, rem) = apply_conflict_resolutions(&outcome, &local, &remote, &res_merge).unwrap();
        assert!(rem.is_empty());
        assert_eq!(merged_out.merged.works.len(), 1);
        let canonical = merged_out.merged.works.get("w_local").unwrap();
        assert_eq!(canonical.sessions.len(), 2);
        assert_eq!(
            merged_out.uid_remap.work_uid_map.get("w_remote").map(String::as_str),
            Some("w_local")
        );
        assert!(merged_out
            .merged
            .sync_tombstones
            .contains_key("work:w_remote"));

        let mut events = EventChunkPayload {
            reading_events: vec![ReadingEventSnapshot {
                uid: "re1".into(),
                session_uid: "s_remote".into(),
                work_uid: "w_remote".into(),
                unit_uid: None,
                timestamp_ms: 3100,
                logical_date: "2026-01-02".into(),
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
        assert!(remap_event_payload(&mut events, &merged_out.uid_remap));
        assert_eq!(events.reading_events[0].work_uid, "w_local");

        // Option B: RenameVariant on w_remote
        let mut res_rename = BTreeMap::new();
        res_rename.insert(
            conflict_id,
            SyncConflictResolution::RenameVariant {
                target_work_uid: "w_remote".into(),
                new_variant: "Omnibus".into(),
            },
        );
        let (renamed_out, rem2) = apply_conflict_resolutions(&outcome, &local, &remote, &res_rename).unwrap();
        assert!(rem2.is_empty());
        assert_eq!(renamed_out.merged.works.len(), 2);
        assert_eq!(renamed_out.merged.works.get("w_remote").unwrap().variant, "Omnibus");
    }

    #[test]
    fn delete_vs_update_and_field_conflicts_resolve_cleanly() {
        let mut base = empty_snap();
        let mut bw = sample_work("w1", "Kino", "", 100, "devA");
        bw.units.insert(
            "u1".into(),
            UnitSnapshot {
                uid: "u1".into(),
                work_uid: "w1".into(),
                unit_kind: UnitKind::Volume,
                sort_index: 1,
                number_label: "Vol. 1".into(),
                title: "Vol 1".into(),
                character_count: 1000,
                page_count: 0,
                duration_seconds: 0,
                cover_blob_sha256: None,
                tracking_status: TrackingStatus::Ongoing,
                media_asset_uri: None,
                media_asset_sha256: None,
                reader_progress_json: "{}".into(),
                created_at: 100,
                updated_at: 100,
                updated_by_device_id: "devA".into(),
            },
        );
        base.works.insert("w1".into(), bw);

        // Local edits title + edits extra_data + deletes unit u1
        let mut local = base.clone();
        local.works.get_mut("w1").unwrap().title = "Kino Local".into();
        local.works.get_mut("w1").unwrap().extra_data.insert("Mood".into(), "Quiet".into());
        local.works.get_mut("w1").unwrap().units.remove("u1");
        local.sync_tombstones.insert(
            tombstone_key("unit", "u1"),
            TombstoneSnapshot {
                entity_kind: "unit".into(),
                entity_uid: "u1".into(),
                deleted_at: 200,
                deleted_by_device_id: "devA".into(),
            },
        );

        // Remote edits title + edits Mood + edits u1 page_count
        let mut remote = base.clone();
        remote.works.get_mut("w1").unwrap().title = "Kino Remote".into();
        remote.works.get_mut("w1").unwrap().extra_data.insert("Mood".into(), "Surreal".into());
        remote.works.get_mut("w1").unwrap().units.get_mut("u1").unwrap().page_count = 240;

        let out = three_way_merge(Some(&base), &local, &remote);
        assert_eq!(out.conflicts.len(), 3);

        let mut res = BTreeMap::new();
        for c in &out.conflicts {
            match c.kind {
                SyncConflictKind::MediaField => {
                    res.insert(c.id.clone(), SyncConflictResolution::KeepLocal);
                }
                SyncConflictKind::ExtraDataEntry => {
                    res.insert(c.id.clone(), SyncConflictResolution::KeepRemote);
                }
                SyncConflictKind::DeleteVsUpdate => {
                    res.insert(c.id.clone(), SyncConflictResolution::Restore);
                }
                _ => {}
            }
        }
        let (final_out, rem) = apply_conflict_resolutions(&out, &local, &remote, &res).unwrap();
        assert!(rem.is_empty());
        let fw = final_out.merged.works.get("w1").unwrap();
        assert_eq!(fw.title, "Kino Local");
        assert_eq!(fw.extra_data.get("Mood").map(String::as_str), Some("Surreal"));
        assert_eq!(fw.units.get("u1").unwrap().page_count, 240);
    }

    #[test]
    fn duplicate_tag_names_across_distinct_uids_deduplicate_safely() {
        let mut local = empty_snap();
        local.tags.insert(
            "t_a".into(),
            TagSnapshot {
                uid: "t_a".into(),
                namespace: TagNamespace::Genre,
                name: "Mystery".into(),
                color: String::new(),
                updated_at: 200,
                updated_by_device_id: "devA".into(),
            },
        );
        let mut lw = sample_work("w1", "Umineko", "", 200, "devA");
        lw.tag_uids.insert("t_a".into());
        local.works.insert("w1".into(), lw);

        let mut remote = empty_snap();
        remote.tags.insert(
            "t_b".into(),
            TagSnapshot {
                uid: "t_b".into(),
                namespace: TagNamespace::Genre,
                name: "mystery".into(),
                color: "#123456".into(),
                updated_at: 300,
                updated_by_device_id: "devB".into(),
            },
        );
        let mut rw = sample_work("w2", "Higurashi", "", 300, "devB");
        rw.tag_uids.insert("t_b".into());
        remote.works.insert("w2".into(), rw);

        let out = three_way_merge(None, &local, &remote);
        assert!(out.conflicts.is_empty());
        assert_eq!(out.merged.tags.len(), 1);
        assert!(out.merged.tags.contains_key("t_b"));
        assert!(out.merged.works.get("w1").unwrap().tag_uids.contains("t_b"));
        assert!(out.merged.works.get("w2").unwrap().tag_uids.contains("t_b"));
    }

    proptest! {
        #[test]
        fn proptest_three_way_merge_commutativity_and_idempotence(
            local_desc in "[a-z ]{1,12}",
            remote_target in 1000i64..200_000i64,
            local_flag in "[a-z]{1,6}",
            remote_flag in "[a-z]{1,6}",
            local_add_tag in any::<bool>(),
            remote_add_work in any::<bool>(),
            conflict_desc_local in "[A-Z]{2,8}",
            conflict_desc_remote in "[A-Z]{2,8}",
        ) {
            let mut base = empty_snap();
            base.works.insert("w1".into(), sample_work("w1", "SharedWork", "", 100, "base"));
            base.tags.insert(
                "t1".into(),
                TagSnapshot {
                    uid: "t1".into(),
                    namespace: TagNamespace::Tag,
                    name: "Tagged".into(),
                    color: "".into(),
                    updated_at: 100,
                    updated_by_device_id: "base".into(),
                },
            );

            // Non-conflicting scenario: local touches description + tag + extra_data key L;
            // remote touches character_count_target + extra_data key R + optional extra work.
            let mut local = base.clone();
            {
                let lw = local.works.get_mut("w1").unwrap();
                lw.description = local_desc.clone();
                lw.extra_data.insert(format!("L_{local_flag}"), "1".into());
                if local_add_tag {
                    lw.tag_uids.insert("t1".into());
                }
                lw.updated_at = 200;
                lw.updated_by_device_id = "devA".into();
            }

            let mut remote = base.clone();
            {
                let rw = remote.works.get_mut("w1").unwrap();
                rw.character_count_target = remote_target;
                rw.extra_data.insert(format!("R_{remote_flag}"), "2".into());
                rw.updated_at = 220;
                rw.updated_by_device_id = "devB".into();
            }
            if remote_add_work {
                remote.works.insert("w2".into(), sample_work("w2", "RemoteOnly", "", 220, "devB"));
            }

            let m_lr = three_way_merge(Some(&base), &local, &remote);
            let m_rl = three_way_merge(Some(&base), &remote, &local);
            prop_assert!(m_lr.conflicts.is_empty());
            prop_assert!(m_rl.conflicts.is_empty());
            prop_assert_eq!(&m_lr.merged, &m_rl.merged);
            prop_assert_eq!(&m_lr.uid_remap, &m_rl.uid_remap);

            // Idempotence: merging identical replicas produces no conflicts and returns identical snapshot.
            let idem = three_way_merge(Some(&m_lr.merged), &m_lr.merged, &m_lr.merged);
            prop_assert!(idem.conflicts.is_empty());
            prop_assert_eq!(&idem.merged, &m_lr.merged);

            // Conflicting scenario: concurrent conflicting edits emit symmetric conflict IDs and converge cleanly.
            prop_assume!(conflict_desc_local != conflict_desc_remote);
            local.works.get_mut("w1").unwrap().status = WorkStatus::Archived;
            remote.works.get_mut("w1").unwrap().status = WorkStatus::Active;
            local.works.get_mut("w1").unwrap().language = conflict_desc_local.clone();
            remote.works.get_mut("w1").unwrap().language = conflict_desc_remote.clone();

            let c_lr = three_way_merge(Some(&base), &local, &remote);
            let c_rl = three_way_merge(Some(&base), &remote, &local);
            let ids_lr: BTreeSet<String> = c_lr.conflicts.iter().map(|c| c.id.clone()).collect();
            let ids_rl: BTreeSet<String> = c_rl.conflicts.iter().map(|c| c.id.clone()).collect();
            prop_assert_eq!(ids_lr, ids_rl);

            // Resolving all conflicts symmetrically ("pick A's side": KeepLocal for lr, KeepRemote for rl)
            // converges to the exact same AggregateSnapshot!
            let mut res_lr = BTreeMap::new();
            let mut res_rl = BTreeMap::new();
            for id in c_lr.conflicts.iter().map(|c| c.id.clone()) {
                res_lr.insert(id.clone(), SyncConflictResolution::KeepLocal);
                res_rl.insert(id, SyncConflictResolution::KeepRemote);
            }
            let (conv_lr, rem_lr) = apply_conflict_resolutions(&c_lr, &local, &remote, &res_lr).unwrap();
            let (conv_rl, rem_rl) = apply_conflict_resolutions(&c_rl, &remote, &local, &res_rl).unwrap();
            prop_assert!(rem_lr.is_empty());
            prop_assert!(rem_rl.is_empty());
            prop_assert_eq!(
                conv_lr.merged.works.get("w1").unwrap().language.as_str(),
                conv_rl.merged.works.get("w1").unwrap().language.as_str()
            );
            prop_assert_eq!(
                conv_lr.merged.works.get("w1").unwrap().status,
                conv_rl.merged.works.get("w1").unwrap().status
            );
        }
    }
}
