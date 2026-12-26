use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::anki::AnkiSyncConfig;
use crate::db::DbError;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinguisticsQueryRequest {
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub min_lookups: Option<i64>,
    #[serde(default)]
    pub kanji_sort: Option<String>,
    #[serde(default)]
    pub novelty_bucket_chars: Option<i64>,
    #[serde(default)]
    pub include_kanji: Option<bool>,
    #[serde(default)]
    pub include_novelty: Option<bool>,
    #[serde(default)]
    pub include_mining: Option<bool>,
    #[serde(default)]
    pub include_anki: Option<bool>,
    #[serde(default)]
    pub include_lookup_density: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MiningCandidateRow {
    pub headword: String,
    pub reading: String,
    pub pos: String,
    pub lookup_count: i64,
    pub occurrence_count: i64,
    pub active_global_rank: Option<i64>,
    pub composite_score: f64,
    pub context_sentence: String,
    pub latest_work_title: String,
    pub latest_lookup_ms: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnkiRelookupLeech {
    pub headword: String,
    pub reading: String,
    pub relookup_count: i64,
    pub total_lookups: i64,
    pub max_interval_days: i64,
    pub total_lapses: i64,
    pub context_sentence: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KanjiGridCell {
    pub character: String,
    pub frequency: i64,
    pub zipf_intensity: f64,
    pub anki_maturity: String,
    pub linked_words_count: i64,
    pub jlpt_level: Option<u8>,
    pub joyo_grade: Option<u8>,
    pub global_rank: Option<u16>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoveltyBucketPoint {
    pub bucket_index: usize,
    pub char_start: i64,
    pub char_end: i64,
    pub label: String,
    pub new_words_count: i64,
    pub new_words_per_10k_chars: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyLookupDensityPoint {
    pub date: String,
    pub lookups_count: i64,
    pub text_lookups_count: i64,
    pub av_lookups_count: i64,
    pub chars_read: i64,
    pub av_active_seconds: f64,
    pub lookups_per_1k_chars: f64,
    pub lookups_per_active_hour: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnkiWorkRetention {
    pub work_uid: String,
    pub work_title: String,
    pub cards_count: i64,
    pub mature_cards_count: i64,
    pub reviews_count: i64,
    pub passed_reviews_count: i64,
    pub retention_pct: f64,
    pub avg_interval_days: f64,
    pub post_mining_relookups: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnkiTagRetention {
    pub tag_uid: String,
    pub tag_label: String,
    pub cards_count: i64,
    pub mature_cards_count: i64,
    pub reviews_count: i64,
    pub passed_reviews_count: i64,
    pub retention_pct: f64,
    pub avg_interval_days: f64,
    pub post_mining_relookups: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnkiTotalRetention {
    pub cards_count: i64,
    pub mature_cards_count: i64,
    pub young_cards_count: i64,
    pub reviews_count: i64,
    pub passed_reviews_count: i64,
    pub retention_pct: f64,
    pub mature_reviews_count: i64,
    pub mature_passed_reviews_count: i64,
    pub mature_retention_pct: f64,
    pub young_reviews_count: i64,
    pub young_passed_reviews_count: i64,
    pub young_retention_pct: f64,
    pub avg_interval_days: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinguisticsSnapshot {
    pub total_unique_words: i64,
    pub total_unique_kanji: i64,
    pub words_in_anki: i64,
    pub total_lookups: i64,
    pub total_mined: i64,
    pub lookup_to_mined_conversion_pct: f64,
    pub post_mining_relookup_rate_pct: f64,
    pub untokenized_events_count: i64,
    pub anki_synced_notes_count: i64,
    pub anki_last_synced_at_ms: Option<i64>,
    pub mining_candidates: Vec<MiningCandidateRow>,
    pub relookup_leeches: Vec<AnkiRelookupLeech>,
    pub kanji_grid: Vec<KanjiGridCell>,
    pub novelty_curve: Vec<NoveltyBucketPoint>,
    pub lookup_density: Vec<DailyLookupDensityPoint>,
    pub anki_total_retention: AnkiTotalRetention,
    pub anki_retention_by_work: Vec<AnkiWorkRetention>,
    pub anki_retention_by_tag: Vec<AnkiTagRetention>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KanjiWordMatch {
    pub headword: String,
    pub reading: String,
    pub pos: String,
    pub occurrence_count: i64,
    pub lookup_count: i64,
    pub in_anki: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSentenceSample {
    pub work_uid: String,
    pub work_title: String,
    pub logical_date: String,
    pub sentence: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KanjiDetailResponse {
    pub character: String,
    pub total_frequency: i64,
    pub jlpt_level: Option<u8>,
    pub joyo_grade: Option<u8>,
    pub global_rank: Option<u16>,
    pub words: Vec<KanjiWordMatch>,
    pub samples: Vec<SourceSentenceSample>,
}

pub fn get_linguistics_snapshot(
    conn: &Connection,
    req: &LinguisticsQueryRequest,
) -> Result<LinguisticsSnapshot, DbError> {
    let work_filter_id: Option<i64> = if let Some(ref wuid) = req.work_uid {
        let trimmed = wuid.trim();
        if trimmed.is_empty() {
            None
        } else {
            conn.prepare_cached("SELECT id FROM works WHERE uid = ?1")?
                .query_row(params![trimmed], |r| r.get(0))
                .ok()
        }
    } else {
        None
    };

    let min_lookups = req.min_lookups.unwrap_or(1).max(1);
    let kanji_sort = req.kanji_sort.as_deref().unwrap_or("frequency");
    let bucket_size = match req.novelty_bucket_chars.unwrap_or(10_000) {
        25_000 => 25_000,
        50_000 => 50_000,
        100_000 => 100_000,
        _ => 10_000,
    };
    let include_kanji = req.include_kanji.unwrap_or(true);
    let include_novelty = req.include_novelty.unwrap_or(true);
    let include_mining = req.include_mining.unwrap_or(true);
    let include_anki = req.include_anki.unwrap_or(true);
    let include_lookup_density = req.include_lookup_density.unwrap_or(true);

    let (
        total_unique_words,
        total_unique_kanji,
        words_in_anki,
        total_lookups,
        total_mined,
        untokenized_events_count,
    ) = if let Some(wid) = work_filter_id {
        let (uw, wia): (i64, i64) = conn
            .prepare_cached(
                "SELECT COUNT(DISTINCT wo.word_id),
                        COUNT(DISTINCT CASE WHEN w.in_anki = 1 THEN wo.word_id END)
                 FROM word_occurrences wo
                 JOIN reading_events re ON re.uid = wo.reading_event_uid
                 JOIN words w ON w.id = wo.word_id
                 WHERE re.work_id = ?1",
            )?
            .query_row(params![wid], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let uk: i64 = conn
            .prepare_cached(
                "SELECT COUNT(DISTINCT ko.kanji_id)
                 FROM kanji_occurrences ko
                 JOIN reading_events re ON re.uid = ko.reading_event_uid
                 WHERE re.work_id = ?1",
            )?
            .query_row(params![wid], |r| r.get(0))?;
        let tl: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM lookup_events WHERE work_id = ?1")?
            .query_row(params![wid], |r| r.get(0))?;
        let tm: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM mining_events WHERE work_id = ?1")?
            .query_row(params![wid], |r| r.get(0))?;
        let ue: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM reading_events WHERE work_id = ?1 AND tokenized = 0")?
            .query_row(params![wid], |r| r.get(0))?;
        (uw, uk, wia, tl, tm, ue)
    } else {
        let uw: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM words")?
            .query_row([], |r| r.get(0))?;
        let uk: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM kanji")?
            .query_row([], |r| r.get(0))?;
        let wia: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM words WHERE in_anki = 1")?
            .query_row([], |r| r.get(0))?;
        let tl: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM lookup_events")?
            .query_row([], |r| r.get(0))?;
        let tm: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM mining_events")?
            .query_row([], |r| r.get(0))?;
        let ue: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM reading_events WHERE tokenized = 0")?
            .query_row([], |r| r.get(0))?;
        (uw, uk, wia, tl, tm, ue)
    };
    let anki_synced_notes_count: i64 = conn
        .prepare_cached("SELECT COUNT(*) FROM anki_notes")?
        .query_row([], |r| r.get(0))?;
    let anki_cfg = AnkiSyncConfig::load(conn)?;

    let lookup_to_mined_conversion_pct = if total_lookups > 0 {
        ((total_mined as f64 / total_lookups as f64) * 100.0).min(100.0)
    } else {
        0.0
    };

    // Post-mining relookups: lookups for a word occurring after its earliest mining event or Anki note creation.
    let (post_mining_relookups, mined_words_with_lookups): (i64, i64) =
        if total_lookups == 0 || (total_mined == 0 && anki_synced_notes_count == 0) {
            (0, 0)
        } else if let Some(wid) = work_filter_id {
            conn.prepare_cached(
                "WITH first_mine AS (
                    SELECT word_id, MIN(mined_at) AS mined_at FROM (
                        SELECT word_id, MIN(timestamp_ms) AS mined_at
                        FROM mining_events
                        WHERE word_id IS NOT NULL
                        GROUP BY word_id
                        UNION ALL
                        SELECT wal.word_id, MIN(an.note_id) AS mined_at
                        FROM word_anki_links wal
                        JOIN anki_notes an ON an.note_id = wal.note_id
                        WHERE an.note_id >= 946684800000
                        GROUP BY wal.word_id
                    )
                    GROUP BY word_id
                 )
                 SELECT
                   COALESCE(SUM(CASE WHEN le.timestamp_ms > fm.mined_at THEN 1 ELSE 0 END), 0),
                   COUNT(*)
                 FROM lookup_events le
                 JOIN first_mine fm ON fm.word_id = le.word_id
                 WHERE le.work_id = ?1",
            )?
            .query_row(params![wid], |r| Ok((r.get(0)?, r.get(1)?)))?
        } else {
            conn.prepare_cached(
                "WITH first_mine AS (
                    SELECT word_id, MIN(mined_at) AS mined_at FROM (
                        SELECT word_id, MIN(timestamp_ms) AS mined_at
                        FROM mining_events
                        WHERE word_id IS NOT NULL
                        GROUP BY word_id
                        UNION ALL
                        SELECT wal.word_id, MIN(an.note_id) AS mined_at
                        FROM word_anki_links wal
                        JOIN anki_notes an ON an.note_id = wal.note_id
                        WHERE an.note_id >= 946684800000
                        GROUP BY wal.word_id
                    )
                    GROUP BY word_id
                 )
                 SELECT
                   COALESCE(SUM(CASE WHEN le.timestamp_ms > fm.mined_at THEN 1 ELSE 0 END), 0),
                   COUNT(*)
                 FROM lookup_events le
                 JOIN first_mine fm ON fm.word_id = le.word_id",
            )?
            .query_row([], |r| Ok((r.get(0)?, r.get(1)?)))?
        };
    let post_mining_relookup_rate_pct = if mined_words_with_lookups > 0 {
        (post_mining_relookups as f64 / mined_words_with_lookups as f64) * 100.0
    } else {
        0.0
    };

    let mining_candidates = if include_mining {
        query_mining_candidates(conn, work_filter_id, min_lookups)?
    } else {
        Vec::new()
    };
    let relookup_leeches = if include_anki {
        query_relookup_leeches(conn, work_filter_id)?
    } else {
        Vec::new()
    };
    let kanji_grid = if include_kanji {
        query_kanji_grid(conn, work_filter_id, kanji_sort)?
    } else {
        Vec::new()
    };
    let novelty_curve = if include_novelty {
        query_novelty_curve(conn, work_filter_id, bucket_size)?
    } else {
        Vec::new()
    };
    let lookup_density = if include_lookup_density {
        query_daily_lookup_density(conn, work_filter_id)?
    } else {
        Vec::new()
    };
    let (anki_total_retention, anki_retention_by_work, anki_retention_by_tag) = if include_anki {
        (
            query_anki_total_retention(conn)?,
            query_anki_retention_by_work(conn)?,
            query_anki_retention_by_tag(conn)?,
        )
    } else {
        (AnkiTotalRetention::default(), Vec::new(), Vec::new())
    };

    Ok(LinguisticsSnapshot {
        total_unique_words,
        total_unique_kanji,
        words_in_anki,
        total_lookups,
        total_mined,
        lookup_to_mined_conversion_pct,
        post_mining_relookup_rate_pct,
        untokenized_events_count,
        anki_synced_notes_count,
        anki_last_synced_at_ms: anki_cfg.last_synced_at_ms,
        mining_candidates,
        relookup_leeches,
        kanji_grid,
        novelty_curve,
        lookup_density,
        anki_total_retention,
        anki_retention_by_work,
        anki_retention_by_tag,
    })
}

fn query_mining_candidates(
    conn: &Connection,
    work_filter_id: Option<i64>,
    min_lookups: i64,
) -> Result<Vec<MiningCandidateRow>, DbError> {
    struct CandidateSeed {
        word_id: i64,
        headword: String,
        reading: String,
        pos: String,
        lookup_count: i64,
        occurrence_count: i64,
        active_global_rank: Option<i64>,
        composite_score: f64,
        latest_lookup_ms: i64,
    }

    let sql = if work_filter_id.is_some() {
        "WITH work_lookups AS (
            SELECT word_id, COUNT(*) AS w_lookups, MAX(timestamp_ms) AS max_ts
            FROM lookup_events
            WHERE word_id IS NOT NULL AND work_id = ?1
            GROUP BY word_id
         )
         SELECT w.id, w.headword, w.reading, w.pos,
                wl.w_lookups,
                COALESCE(wsc.occurrence_count, 0),
                wsc.active_global_rank,
                wl.max_ts
         FROM work_lookups wl
         JOIN words w ON w.id = wl.word_id
         LEFT JOIN word_stats_cache wsc ON wsc.word_id = w.id
         WHERE w.in_anki = 0 AND wl.w_lookups >= ?2
         ORDER BY (wl.w_lookups * 10.0 + CASE WHEN COALESCE(wsc.active_global_rank, 0) > 0 THEN 10000.0 / (wsc.active_global_rank + 100.0) ELSE 0.0 END) DESC,
                  COALESCE(wsc.occurrence_count, 0) DESC
         LIMIT 500"
    } else {
        "SELECT w.id, w.headword, w.reading, w.pos,
                wsc.lookup_count,
                wsc.occurrence_count,
                wsc.active_global_rank,
                0
         FROM word_stats_cache wsc
         JOIN words w ON w.id = wsc.word_id
         WHERE w.in_anki = 0 AND wsc.lookup_count >= ?1
         ORDER BY (wsc.lookup_count * 10.0 + CASE WHEN COALESCE(wsc.active_global_rank, 0) > 0 THEN 10000.0 / (wsc.active_global_rank + 100.0) ELSE 0.0 END) DESC,
                  wsc.occurrence_count DESC
         LIMIT 500"
    };

    let mut seeds = Vec::new();
    let mut stmt = conn.prepare_cached(sql)?;
    let mut map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<CandidateSeed> {
        let lookup_count: i64 = r.get(4)?;
        let occurrence_count: i64 = r.get(5)?;
        let active_global_rank: Option<i64> = r.get(6)?;
        let rank_bonus = active_global_rank
            .filter(|&rk| rk > 0)
            .map(|rk| 10_000.0 / (rk as f64 + 100.0))
            .unwrap_or(0.0);
        let composite_score =
            (lookup_count as f64 * 10.0) + (occurrence_count.max(0) as f64).ln_1p() * 2.5 + rank_bonus;
        Ok(CandidateSeed {
            word_id: r.get(0)?,
            headword: r.get(1)?,
            reading: r.get(2)?,
            pos: r.get(3)?,
            lookup_count,
            occurrence_count,
            active_global_rank,
            composite_score,
            latest_lookup_ms: r.get(7)?,
        })
    };

    if let Some(wid) = work_filter_id {
        let rows = stmt.query_map(params![wid, min_lookups], &mut map_row)?;
        for r in rows {
            seeds.push(r?);
        }
    } else {
        let rows = stmt.query_map(params![min_lookups], &mut map_row)?;
        for r in rows {
            seeds.push(r?);
        }
    }

    seeds.sort_by(|a, b| {
        b.composite_score
            .partial_cmp(&a.composite_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    seeds.truncate(100);

    let mut out = Vec::with_capacity(seeds.len());
    if let Some(wid) = work_filter_id {
        let work_title: String = conn
            .prepare_cached("SELECT title FROM works WHERE id = ?1")?
            .query_row(params![wid], |r| r.get(0))
            .optional()?
            .unwrap_or_default();
        let mut ctx_stmt = conn.prepare_cached(
            "SELECT le.context_sentence
             FROM lookup_events le
             WHERE le.work_id = ?1 AND le.word_id = ?2
             ORDER BY le.timestamp_ms DESC
             LIMIT 1",
        )?;
        for s in seeds {
            let context_sentence: String = ctx_stmt
                .query_row(params![wid, s.word_id], |r| r.get(0))
                .optional()?
                .unwrap_or_default();
            out.push(MiningCandidateRow {
                headword: s.headword,
                reading: s.reading,
                pos: s.pos,
                lookup_count: s.lookup_count,
                occurrence_count: s.occurrence_count,
                active_global_rank: s.active_global_rank,
                composite_score: s.composite_score,
                context_sentence,
                latest_work_title: work_title.clone(),
                latest_lookup_ms: s.latest_lookup_ms,
            });
        }
    } else {
        let mut latest_stmt = conn.prepare_cached(
            "SELECT le.context_sentence, COALESCE(wk.title, ''), le.timestamp_ms
             FROM lookup_events le
             LEFT JOIN works wk ON wk.id = le.work_id
             WHERE le.word_id = ?1
             ORDER BY le.timestamp_ms DESC
             LIMIT 1",
        )?;
        for s in seeds {
            let (context_sentence, latest_work_title, latest_lookup_ms) = latest_stmt
                .query_row(params![s.word_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })
                .optional()?
                .unwrap_or_else(|| (String::new(), String::new(), 0));
            out.push(MiningCandidateRow {
                headword: s.headword,
                reading: s.reading,
                pos: s.pos,
                lookup_count: s.lookup_count,
                occurrence_count: s.occurrence_count,
                active_global_rank: s.active_global_rank,
                composite_score: s.composite_score,
                context_sentence,
                latest_work_title,
                latest_lookup_ms,
            });
        }
    }

    Ok(out)
}

fn query_relookup_leeches(
    conn: &Connection,
    work_filter_id: Option<i64>,
) -> Result<Vec<AnkiRelookupLeech>, DbError> {
    let sql = if work_filter_id.is_some() {
        "WITH first_mine AS (
            SELECT word_id, MIN(mined_at) AS mined_at FROM (
                SELECT word_id, MIN(timestamp_ms) AS mined_at
                FROM mining_events
                WHERE word_id IS NOT NULL
                GROUP BY word_id
                UNION ALL
                SELECT wal.word_id, MIN(an.note_id) AS mined_at
                FROM word_anki_links wal
                JOIN anki_notes an ON an.note_id = wal.note_id
                WHERE an.note_id >= 946684800000
                GROUP BY wal.word_id
            )
            GROUP BY word_id
         )
         SELECT w.headword, w.reading,
                SUM(CASE WHEN le.timestamp_ms > fm.mined_at THEN 1 ELSE 0 END) AS relookups,
                COUNT(*) AS total_lookups,
                COALESCE((SELECT MAX(ac.interval_days) FROM word_anki_links wal
                          JOIN anki_cards ac ON ac.note_id = wal.note_id
                          WHERE wal.word_id = w.id), 0),
                COALESCE((SELECT SUM(ac.lapses) FROM word_anki_links wal
                          JOIN anki_cards ac ON ac.note_id = wal.note_id
                          WHERE wal.word_id = w.id), 0),
                COALESCE((SELECT le2.context_sentence FROM lookup_events le2
                          WHERE le2.word_id = w.id ORDER BY le2.timestamp_ms DESC LIMIT 1), '')
         FROM lookup_events le
         JOIN first_mine fm ON fm.word_id = le.word_id
         JOIN words w ON w.id = le.word_id
         WHERE w.in_anki = 1 AND le.work_id = ?1
         GROUP BY w.id
         HAVING relookups > 0
         ORDER BY relookups DESC, total_lookups DESC
         LIMIT 50"
    } else {
        "WITH first_mine AS (
            SELECT word_id, MIN(mined_at) AS mined_at FROM (
                SELECT word_id, MIN(timestamp_ms) AS mined_at
                FROM mining_events
                WHERE word_id IS NOT NULL
                GROUP BY word_id
                UNION ALL
                SELECT wal.word_id, MIN(an.note_id) AS mined_at
                FROM word_anki_links wal
                JOIN anki_notes an ON an.note_id = wal.note_id
                WHERE an.note_id >= 946684800000
                GROUP BY wal.word_id
            )
            GROUP BY word_id
         )
         SELECT w.headword, w.reading,
                SUM(CASE WHEN le.timestamp_ms > fm.mined_at THEN 1 ELSE 0 END) AS relookups,
                COUNT(*) AS total_lookups,
                COALESCE((SELECT MAX(ac.interval_days) FROM word_anki_links wal
                          JOIN anki_cards ac ON ac.note_id = wal.note_id
                          WHERE wal.word_id = w.id), 0),
                COALESCE((SELECT SUM(ac.lapses) FROM word_anki_links wal
                          JOIN anki_cards ac ON ac.note_id = wal.note_id
                          WHERE wal.word_id = w.id), 0),
                COALESCE((SELECT le2.context_sentence FROM lookup_events le2
                          WHERE le2.word_id = w.id ORDER BY le2.timestamp_ms DESC LIMIT 1), '')
         FROM lookup_events le
         JOIN first_mine fm ON fm.word_id = le.word_id
         JOIN words w ON w.id = le.word_id
         WHERE w.in_anki = 1
         GROUP BY w.id
         HAVING relookups > 0
         ORDER BY relookups DESC, total_lookups DESC
         LIMIT 50"
    };

    let mut stmt = conn.prepare_cached(sql)?;
    let mut map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<AnkiRelookupLeech> {
        Ok(AnkiRelookupLeech {
            headword: r.get(0)?,
            reading: r.get(1)?,
            relookup_count: r.get(2)?,
            total_lookups: r.get(3)?,
            max_interval_days: r.get(4)?,
            total_lapses: r.get(5)?,
            context_sentence: r.get(6)?,
        })
    };

    let mut out = Vec::new();
    if let Some(wid) = work_filter_id {
        let rows = stmt.query_map(params![wid], &mut map_row)?;
        for r in rows {
            out.push(r?);
        }
    } else {
        let rows = stmt.query_map([], &mut map_row)?;
        for r in rows {
            out.push(r?);
        }
    }
    Ok(out)
}

fn query_kanji_grid(
    conn: &Connection,
    work_filter_id: Option<i64>,
    sort_preset: &str,
) -> Result<Vec<KanjiGridCell>, DbError> {
    // Precompute kanji maturity from linked words in Anki.
    let mut kanji_maturity_map: HashMap<char, (i64, i64)> = HashMap::new(); // (max_interval, linked_count)
    {
        let mut w_stmt = conn.prepare_cached(
            "SELECT w.headword,
                    COALESCE(MAX(ac.interval_days), 0) AS max_iv
             FROM words w
             JOIN word_anki_links wal ON wal.word_id = w.id
             LEFT JOIN anki_cards ac ON ac.note_id = wal.note_id
             WHERE w.in_anki = 1
             GROUP BY w.id",
        )?;
        let rows = w_stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for r in rows {
            let (headword, max_iv) = r?;
            for ch in headword.chars() {
                if super::tokenizer::is_cjk_kanji(ch) {
                    let entry = kanji_maturity_map.entry(ch).or_insert((0, 0));
                    entry.0 = entry.0.max(max_iv);
                    entry.1 += 1;
                }
            }
        }
    }

    let sql = if work_filter_id.is_some() {
        "SELECT k.character, COALESCE(SUM(ko.occurrence_count), 0) AS freq
         FROM kanji k
         JOIN kanji_occurrences ko ON ko.kanji_id = k.id
         JOIN reading_events re ON re.uid = ko.reading_event_uid
         WHERE re.work_id = ?1
         GROUP BY k.id"
    } else {
        "SELECT k.character, COALESCE(SUM(ko.occurrence_count), 0) AS freq
         FROM kanji k
         JOIN kanji_occurrences ko ON ko.kanji_id = k.id
         GROUP BY k.id"
    };

    let mut stmt = conn.prepare_cached(sql)?;
    let mut raw_cells: Vec<(String, i64)> = Vec::new();
    let mut max_freq = 0i64;
    let mut push_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<()> {
        let ch: String = r.get(0)?;
        let freq: i64 = r.get(1)?;
        if freq > 0 {
            max_freq = max_freq.max(freq);
            raw_cells.push((ch, freq));
        }
        Ok(())
    };

    if let Some(wid) = work_filter_id {
        let rows = stmt.query_map(params![wid], &mut push_row)?;
        for r in rows {
            r?;
        }
    } else {
        let rows = stmt.query_map([], &mut push_row)?;
        for r in rows {
            r?;
        }
    }

    let mut cells: Vec<KanjiGridCell> = raw_cells
        .into_iter()
        .map(|(character, frequency)| {
            let ch = character.chars().next().unwrap_or(' ');
            let (max_iv, linked_words_count) = kanji_maturity_map.get(&ch).copied().unwrap_or((0, 0));
            let anki_maturity = if linked_words_count == 0 {
                "none"
            } else if max_iv >= 21 {
                "mature"
            } else {
                "learning"
            };
            let zipf_intensity = if max_freq > 0 {
                ((frequency as f64) / (max_freq as f64)).sqrt().clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (joyo_grade, jlpt_level) = super::kanji_meta::kanji_meta(ch);
            let global_rank = super::kanji_meta::kanji_global_rank(ch);
            KanjiGridCell {
                character,
                frequency,
                zipf_intensity,
                anki_maturity: anki_maturity.to_string(),
                linked_words_count,
                jlpt_level,
                joyo_grade,
                global_rank,
            }
        })
        .collect();

    match sort_preset {
        "global_frequency" => cells.sort_by(|a, b| {
            let ga = a.global_rank.unwrap_or(u16::MAX);
            let gb = b.global_rank.unwrap_or(u16::MAX);
            ga.cmp(&gb)
                .then_with(|| b.frequency.cmp(&a.frequency))
                .then_with(|| a.character.cmp(&b.character))
        }),
        "codepoint" => cells.sort_by(|a, b| a.character.cmp(&b.character)),
        "jlpt" => cells.sort_by(|a, b| {
            // N5 -> N4 -> N3 -> N2 -> N1 -> unranked
            let ra = a.jlpt_level.map(|n| 6 - n).unwrap_or(99);
            let rb = b.jlpt_level.map(|n| 6 - n).unwrap_or(99);
            ra.cmp(&rb)
                .then_with(|| {
                    a.global_rank
                        .unwrap_or(u16::MAX)
                        .cmp(&b.global_rank.unwrap_or(u16::MAX))
                })
                .then_with(|| b.frequency.cmp(&a.frequency))
                .then_with(|| a.character.cmp(&b.character))
        }),
        "joyo" => cells.sort_by(|a, b| {
            let ga = a.joyo_grade.unwrap_or(99);
            let gb = b.joyo_grade.unwrap_or(99);
            ga.cmp(&gb)
                .then_with(|| b.frequency.cmp(&a.frequency))
                .then_with(|| a.character.cmp(&b.character))
        }),
        "anki_maturity" => {
            let rank = |m: &str| match m {
                "mature" => 0,
                "learning" => 1,
                _ => 2,
            };
            cells.sort_by(|a, b| {
                rank(&a.anki_maturity)
                    .cmp(&rank(&b.anki_maturity))
                    .then_with(|| b.frequency.cmp(&a.frequency))
            });
        }
        _ => cells.sort_by(|a, b| b.frequency.cmp(&a.frequency).then_with(|| a.character.cmp(&b.character))),
    }

    Ok(cells)
}

fn query_novelty_curve(
    conn: &Connection,
    work_filter_id: Option<i64>,
    bucket_size: i64,
) -> Result<Vec<NoveltyBucketPoint>, DbError> {
    // Compute each unique word's earliest (timestamp_ms, reading_events.id) directly in SQL
    // so only ~1 row per unique word crosses FFI instead of millions of word_occurrences rows.
    let first_occ_sql = if work_filter_id.is_some() {
        "SELECT re.timestamp_ms AS first_ts,
                re.id AS first_re_id,
                MIN(
                    CASE WHEN re.timestamp_ms < 0
                         THEN '0' || printf('%019d', re.timestamp_ms + 9223372036854775807)
                         ELSE '1' || printf('%019d', re.timestamp_ms)
                    END || ':' || printf('%019d', re.id)
                ) AS _min_key
         FROM reading_events re
         JOIN word_occurrences wo ON wo.reading_event_uid = re.uid
         WHERE re.work_id = ?1 AND re.tokenized = 1 AND re.cleaned_char_count > 0
         GROUP BY wo.word_id"
    } else {
        "SELECT re.timestamp_ms AS first_ts,
                re.id AS first_re_id,
                MIN(
                    CASE WHEN re.timestamp_ms < 0
                         THEN '0' || printf('%019d', re.timestamp_ms + 9223372036854775807)
                         ELSE '1' || printf('%019d', re.timestamp_ms)
                    END || ':' || printf('%019d', re.id)
                ) AS _min_key
         FROM word_occurrences wo
         JOIN reading_events re ON re.uid = wo.reading_event_uid
         WHERE re.tokenized = 1 AND re.cleaned_char_count > 0
         GROUP BY wo.word_id"
    };

    let mut first_occurrences: Vec<(i64, i64)> = Vec::new();
    {
        let mut fo_stmt = conn.prepare_cached(first_occ_sql)?;
        if let Some(wid) = work_filter_id {
            let rows = fo_stmt.query_map(params![wid], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })?;
            for r in rows {
                first_occurrences.push(r?);
            }
        } else {
            let rows = fo_stmt.query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })?;
            for r in rows {
                first_occurrences.push(r?);
            }
        }
    }
    first_occurrences.sort_unstable();

    let ev_sql = if work_filter_id.is_some() {
        "SELECT re.timestamp_ms, re.id, re.cleaned_char_count
         FROM reading_events re
         WHERE re.work_id = ?1 AND re.tokenized = 1 AND re.cleaned_char_count > 0
         ORDER BY re.timestamp_ms ASC, re.id ASC"
    } else {
        "SELECT re.timestamp_ms, re.id, re.cleaned_char_count
         FROM reading_events re
         WHERE re.tokenized = 1 AND re.cleaned_char_count > 0
         ORDER BY re.timestamp_ms ASC, re.id ASC"
    };

    let mut bucket_new_words: Vec<i64> = Vec::new();
    let mut bucket_chars: Vec<i64> = Vec::new();
    let mut cumulative_chars = 0i64;
    let mut has_events = false;
    let mut fo_idx = 0usize;
    let fo_len = first_occurrences.len();

    {
        let mut ev_stmt = conn.prepare_cached(ev_sql)?;
        let mut process_event = |r: &rusqlite::Row<'_>| -> rusqlite::Result<()> {
            let ev_ts: i64 = r.get(0)?;
            let ev_id: i64 = r.get(1)?;
            let chars: i64 = r.get(2)?;
            has_events = true;

            let bucket_idx = (cumulative_chars / bucket_size) as usize;
            cumulative_chars += chars;
            if bucket_chars.len() <= bucket_idx {
                bucket_chars.resize(bucket_idx + 1, 0);
                bucket_new_words.resize(bucket_idx + 1, 0);
            }
            bucket_chars[bucket_idx] += chars;

            while fo_idx < fo_len && first_occurrences[fo_idx] < (ev_ts, ev_id) {
                fo_idx += 1;
            }
            while fo_idx < fo_len && first_occurrences[fo_idx] == (ev_ts, ev_id) {
                bucket_new_words[bucket_idx] += 1;
                fo_idx += 1;
            }
            Ok(())
        };

        if let Some(wid) = work_filter_id {
            let rows = ev_stmt.query_map(params![wid], &mut process_event)?;
            for r in rows {
                r?;
            }
        } else {
            let rows = ev_stmt.query_map([], &mut process_event)?;
            for r in rows {
                r?;
            }
        }
    }

    if !has_events {
        return Ok(Vec::new());
    }

    let mut out = Vec::with_capacity(bucket_chars.len());
    for idx in 0..bucket_chars.len() {
        let chars_in_bucket = bucket_chars[idx];
        let new_words_count = bucket_new_words[idx];
        let char_start = idx as i64 * bucket_size;
        let char_end = char_start + bucket_size;
        let label = format!("{}k–{}k", char_start / 1000, char_end / 1000);
        let new_words_per_10k_chars = if chars_in_bucket > 0 {
            (new_words_count as f64 * 10_000.0) / chars_in_bucket as f64
        } else {
            0.0
        };
        out.push(NoveltyBucketPoint {
            bucket_index: idx,
            char_start,
            char_end,
            label,
            new_words_count,
            new_words_per_10k_chars,
        });
    }

    // Merge tiny trailing stub (< 20% of bucket_size) into the previous bucket to avoid artificial rate spikes.
    if out.len() > 1 {
        let last_idx = out.len() - 1;
        let last_chars = bucket_chars[last_idx];
        if last_chars < bucket_size / 5 {
            let tail = out.pop().expect("len > 1");
            let prev = out.last_mut().expect("len >= 1");
            let prev_chars = bucket_chars[last_idx - 1];
            let merged_chars = prev_chars + last_chars;
            prev.new_words_count += tail.new_words_count;
            prev.char_end = cumulative_chars;
            prev.label = format!("{}k–{}k", prev.char_start / 1000, prev.char_end / 1000);
            prev.new_words_per_10k_chars = if merged_chars > 0 {
                (prev.new_words_count as f64 * 10_000.0) / merged_chars as f64
            } else {
                0.0
            };
        }
    }

    Ok(out)
}

fn query_daily_lookup_density(
    conn: &Connection,
    work_filter_id: Option<i64>,
) -> Result<Vec<DailyLookupDensityPoint>, DbError> {
    // Cap to the 60 most recent active dates directly in SQL instead of scanning all-time history.
    let cutoff_date: Option<String> = if let Some(wid) = work_filter_id {
        let mut d_stmt = conn.prepare_cached(
            "SELECT MIN(d) FROM (
                SELECT d FROM (
                    SELECT d FROM (
                        SELECT DISTINCT logical_date AS d
                        FROM lookup_events
                        WHERE work_id = ?1
                        ORDER BY logical_date DESC
                        LIMIT 60
                    )
                    UNION
                    SELECT d FROM (
                        SELECT DISTINCT anchor_date AS d
                        FROM sessions
                        WHERE date_precision = 'day' AND work_id = ?1
                        ORDER BY anchor_date DESC
                        LIMIT 60
                    )
                )
                ORDER BY d DESC
                LIMIT 60
             )",
        )?;
        d_stmt.query_row(params![wid], |r| r.get(0))?
    } else {
        let mut d_stmt = conn.prepare_cached(
            "SELECT MIN(d) FROM (
                SELECT d FROM (
                    SELECT d FROM (
                        SELECT DISTINCT logical_date AS d
                        FROM lookup_events
                        ORDER BY logical_date DESC
                        LIMIT 60
                    )
                    UNION
                    SELECT d FROM (
                        SELECT DISTINCT anchor_date AS d
                        FROM sessions
                        WHERE date_precision = 'day'
                        ORDER BY anchor_date DESC
                        LIMIT 60
                    )
                )
                ORDER BY d DESC
                LIMIT 60
             )",
        )?;
        d_stmt.query_row([], |r| r.get(0))?
    };

    let Some(cutoff_date) = cutoff_date else {
        return Ok(Vec::new());
    };

    // (text_lookups, av_lookups, chars_prose_manga, av_seconds)
    let mut by_date: HashMap<String, (i64, i64, i64, f64)> = HashMap::new();

    if let Some(wid) = work_filter_id {
        let mut l_stmt = conn.prepare_cached(
            "SELECT le.logical_date, COALESCE(s.category, wk.category), COUNT(*)
             FROM lookup_events le
             JOIN works wk ON wk.id = le.work_id
             LEFT JOIN sessions s ON s.uid = le.session_uid
             WHERE le.work_id = ?1 AND le.logical_date >= ?2
             GROUP BY le.logical_date, COALESCE(s.category, wk.category)",
        )?;
        let l_rows = l_stmt.query_map(params![wid, cutoff_date], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
        })?;
        for r in l_rows {
            let (d, cat_str, cnt) = r?;
            let entry = by_date.entry(d).or_insert((0, 0, 0, 0.0));
            if crate::db::models::MediaCategory::from_db(&cat_str)
                .is_ok_and(|c| c.is_clock_paced())
            {
                entry.1 += cnt;
            } else {
                entry.0 += cnt;
            }
        }

        let mut s_stmt = conn.prepare_cached(
            "SELECT anchor_date, category, COALESCE(SUM(characters_read), 0), COALESCE(SUM(active_reading_seconds), 0.0)
             FROM sessions
             WHERE date_precision = 'day' AND work_id = ?1 AND anchor_date >= ?2
             GROUP BY anchor_date, category",
        )?;
        let s_rows = s_stmt.query_map(params![wid, cutoff_date], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, f64>(3)?,
            ))
        })?;
        for r in s_rows {
            let (d, cat_str, chars, act) = r?;
            let entry = by_date.entry(d).or_insert((0, 0, 0, 0.0));
            if crate::db::models::MediaCategory::from_db(&cat_str)
                .is_ok_and(|c| c.is_clock_paced())
            {
                entry.3 += act;
            } else {
                entry.2 += chars;
            }
        }
    } else {
        let mut l_stmt = conn.prepare_cached(
            "SELECT le.logical_date, COALESCE(s.category, wk.category), COUNT(*)
             FROM lookup_events le
             JOIN works wk ON wk.id = le.work_id
             LEFT JOIN sessions s ON s.uid = le.session_uid
             WHERE le.logical_date >= ?1
             GROUP BY le.logical_date, COALESCE(s.category, wk.category)",
        )?;
        let l_rows = l_stmt.query_map(params![cutoff_date], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
        })?;
        for r in l_rows {
            let (d, cat_str, cnt) = r?;
            let entry = by_date.entry(d).or_insert((0, 0, 0, 0.0));
            if crate::db::models::MediaCategory::from_db(&cat_str)
                .is_ok_and(|c| c.is_clock_paced())
            {
                entry.1 += cnt;
            } else {
                entry.0 += cnt;
            }
        }

        let mut s_stmt = conn.prepare_cached(
            "SELECT anchor_date, category, COALESCE(SUM(characters_read), 0), COALESCE(SUM(active_reading_seconds), 0.0)
             FROM sessions
             WHERE date_precision = 'day' AND anchor_date >= ?1
             GROUP BY anchor_date, category",
        )?;
        let s_rows = s_stmt.query_map(params![cutoff_date], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, f64>(3)?,
            ))
        })?;
        for r in s_rows {
            let (d, cat_str, chars, act) = r?;
            let entry = by_date.entry(d).or_insert((0, 0, 0, 0.0));
            if crate::db::models::MediaCategory::from_db(&cat_str)
                .is_ok_and(|c| c.is_clock_paced())
            {
                entry.3 += act;
            } else {
                entry.2 += chars;
            }
        }
    }

    let mut points: Vec<DailyLookupDensityPoint> = by_date
        .into_iter()
        .map(
            |(date, (text_lookups_count, av_lookups_count, chars_read, av_active_seconds))| {
                let lookups_count = text_lookups_count + av_lookups_count;
                let lookups_per_1k_chars = if chars_read > 0 {
                    (text_lookups_count as f64 * 1000.0) / chars_read as f64
                } else {
                    0.0
                };
                let lookups_per_active_hour = if av_active_seconds > 60.0 {
                    (av_lookups_count as f64 * 3600.0) / av_active_seconds
                } else {
                    0.0
                };
                DailyLookupDensityPoint {
                    date,
                    lookups_count,
                    text_lookups_count,
                    av_lookups_count,
                    chars_read,
                    av_active_seconds,
                    lookups_per_1k_chars,
                    lookups_per_active_hour,
                }
            },
        )
        .collect();

    points.sort_by(|a, b| a.date.cmp(&b.date));
    if points.len() > 60 {
        points = points.split_off(points.len() - 60);
    }
    Ok(points)
}

fn query_anki_total_retention(conn: &Connection) -> Result<AnkiTotalRetention, DbError> {
    let (cards_count, mature_cards_count, young_cards_count, avg_interval_days): (
        i64,
        i64,
        i64,
        f64,
    ) = conn.query_row(
        "SELECT
             COUNT(*),
             COALESCE(SUM(CASE WHEN interval_days >= 21 THEN 1 ELSE 0 END), 0),
             COALESCE(SUM(CASE WHEN interval_days > 0 AND interval_days < 21 THEN 1 ELSE 0 END), 0),
             COALESCE(AVG(interval_days), 0.0)
         FROM anki_cards",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;

    let (
        reviews_count,
        passed_reviews_count,
        mature_reviews_count,
        mature_passed_reviews_count,
        young_reviews_count,
        young_passed_reviews_count,
    ): (i64, i64, i64, i64, i64, i64) = conn.query_row(
        "SELECT
             COUNT(*),
             COALESCE(SUM(CASE WHEN ease >= 2 THEN 1 ELSE 0 END), 0),
             COALESCE(SUM(CASE WHEN last_interval_days >= 21 THEN 1 ELSE 0 END), 0),
             COALESCE(SUM(CASE WHEN last_interval_days >= 21 AND ease >= 2 THEN 1 ELSE 0 END), 0),
             COALESCE(SUM(CASE WHEN last_interval_days < 21 THEN 1 ELSE 0 END), 0),
             COALESCE(SUM(CASE WHEN last_interval_days < 21 AND ease >= 2 THEN 1 ELSE 0 END), 0)
         FROM anki_reviews",
        [],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        },
    )?;

    let pct = |passed: i64, total: i64| {
        if total > 0 {
            (passed as f64 / total as f64) * 100.0
        } else {
            0.0
        }
    };

    Ok(AnkiTotalRetention {
        cards_count,
        mature_cards_count,
        young_cards_count,
        reviews_count,
        passed_reviews_count,
        retention_pct: pct(passed_reviews_count, reviews_count),
        mature_reviews_count,
        mature_passed_reviews_count,
        mature_retention_pct: pct(mature_passed_reviews_count, mature_reviews_count),
        young_reviews_count,
        young_passed_reviews_count,
        young_retention_pct: pct(young_passed_reviews_count, young_reviews_count),
        avg_interval_days,
    })
}

fn query_anki_retention_by_work(conn: &Connection) -> Result<Vec<AnkiWorkRetention>, DbError> {
    let mut stmt = conn.prepare_cached(
        "WITH work_notes AS (
            SELECT DISTINCT me.work_id, me.anki_note_id AS note_id
            FROM mining_events me
            WHERE me.anki_note_id IS NOT NULL
            UNION
            SELECT DISTINCT me.work_id, wal.note_id
            FROM mining_events me
            JOIN word_anki_links wal ON wal.word_id = me.word_id
            UNION
            SELECT DISTINCT w.first_seen_work_id AS work_id, wal.note_id
            FROM words w
            JOIN word_anki_links wal ON wal.word_id = w.id
            WHERE w.first_seen_work_id IS NOT NULL
         ),
         first_mine AS (
            SELECT work_id, word_id, MIN(mined_at) AS mined_at FROM (
                SELECT work_id, word_id, MIN(timestamp_ms) AS mined_at
                FROM mining_events
                WHERE word_id IS NOT NULL
                GROUP BY work_id, word_id
                UNION ALL
                SELECT w.first_seen_work_id AS work_id, wal.word_id, MIN(an.note_id) AS mined_at
                FROM word_anki_links wal
                JOIN words w ON w.id = wal.word_id
                JOIN anki_notes an ON an.note_id = wal.note_id
                WHERE w.first_seen_work_id IS NOT NULL AND an.note_id >= 946684800000
                GROUP BY w.first_seen_work_id, wal.word_id
            )
            GROUP BY work_id, word_id
         ),
         work_relookups AS (
            SELECT fm.work_id, COUNT(*) AS cnt
            FROM lookup_events le
            JOIN first_mine fm ON fm.work_id = le.work_id AND fm.word_id = le.word_id
            WHERE le.timestamp_ms > fm.mined_at
            GROUP BY fm.work_id
         )
         SELECT wk.uid, wk.title,
                COUNT(DISTINCT ac.card_id) AS cards_cnt,
                COALESCE(SUM(CASE WHEN ac.interval_days >= 21 THEN 1 ELSE 0 END), 0) AS mature_cnt,
                COALESCE(AVG(ac.interval_days), 0.0) AS avg_iv,
                COALESCE((SELECT COUNT(*) FROM anki_reviews ar
                          JOIN work_notes wn2 ON wn2.note_id = ar.note_id
                          WHERE wn2.work_id = wk.id), 0) AS reviews_cnt,
                COALESCE((SELECT COUNT(*) FROM anki_reviews ar
                          JOIN work_notes wn2 ON wn2.note_id = ar.note_id
                          WHERE wn2.work_id = wk.id AND ar.ease >= 2), 0) AS passed_cnt,
                COALESCE(wr.cnt, 0) AS relookups
         FROM works wk
         JOIN work_notes wn ON wn.work_id = wk.id
         LEFT JOIN anki_cards ac ON ac.note_id = wn.note_id
         LEFT JOIN work_relookups wr ON wr.work_id = wk.id
         GROUP BY wk.id
         ORDER BY cards_cnt DESC, wk.title ASC",
    )?;

    let rows = stmt.query_map([], |r| {
        let reviews_count: i64 = r.get(5)?;
        let passed_reviews_count: i64 = r.get(6)?;
        let retention_pct = if reviews_count > 0 {
            (passed_reviews_count as f64 / reviews_count as f64) * 100.0
        } else {
            0.0
        };
        Ok(AnkiWorkRetention {
            work_uid: r.get(0)?,
            work_title: r.get(1)?,
            cards_count: r.get(2)?,
            mature_cards_count: r.get(3)?,
            avg_interval_days: r.get(4)?,
            reviews_count,
            passed_reviews_count,
            retention_pct,
            post_mining_relookups: r.get(7)?,
        })
    })?;

    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

fn query_anki_retention_by_tag(conn: &Connection) -> Result<Vec<AnkiTagRetention>, DbError> {
    let mut stmt = conn.prepare_cached(
        "WITH work_notes AS (
            SELECT DISTINCT me.work_id, me.anki_note_id AS note_id
            FROM mining_events me
            WHERE me.anki_note_id IS NOT NULL
            UNION
            SELECT DISTINCT me.work_id, wal.note_id
            FROM mining_events me
            JOIN word_anki_links wal ON wal.word_id = me.word_id
            UNION
            SELECT DISTINCT w.first_seen_work_id AS work_id, wal.note_id
            FROM words w
            JOIN word_anki_links wal ON wal.word_id = w.id
            WHERE w.first_seen_work_id IS NOT NULL
         ),
         tag_notes AS (
            SELECT DISTINCT wt.tag_id, wn.note_id
            FROM work_tags wt
            JOIN work_notes wn ON wn.work_id = wt.work_id
         ),
         first_mine AS (
            SELECT work_id, word_id, MIN(mined_at) AS mined_at FROM (
                SELECT work_id, word_id, MIN(timestamp_ms) AS mined_at
                FROM mining_events
                WHERE word_id IS NOT NULL
                GROUP BY work_id, word_id
                UNION ALL
                SELECT w.first_seen_work_id AS work_id, wal.word_id, MIN(an.note_id) AS mined_at
                FROM word_anki_links wal
                JOIN words w ON w.id = wal.word_id
                JOIN anki_notes an ON an.note_id = wal.note_id
                WHERE w.first_seen_work_id IS NOT NULL AND an.note_id >= 946684800000
                GROUP BY w.first_seen_work_id, wal.word_id
            )
            GROUP BY work_id, word_id
         ),
         tag_relookups AS (
            SELECT wt.tag_id, COUNT(*) AS cnt
            FROM lookup_events le
            JOIN first_mine fm ON fm.work_id = le.work_id AND fm.word_id = le.word_id
            JOIN work_tags wt ON wt.work_id = le.work_id
            WHERE le.timestamp_ms > fm.mined_at
            GROUP BY wt.tag_id
         )
         SELECT t.uid, t.namespace || ':' || t.name,
                COUNT(DISTINCT ac.card_id) AS cards_cnt,
                COALESCE(SUM(CASE WHEN ac.interval_days >= 21 THEN 1 ELSE 0 END), 0) AS mature_cnt,
                COALESCE(AVG(ac.interval_days), 0.0) AS avg_iv,
                COALESCE((SELECT COUNT(*) FROM anki_reviews ar
                          JOIN tag_notes tn2 ON tn2.note_id = ar.note_id
                          WHERE tn2.tag_id = t.id), 0) AS reviews_cnt,
                COALESCE((SELECT COUNT(*) FROM anki_reviews ar
                          JOIN tag_notes tn2 ON tn2.note_id = ar.note_id
                          WHERE tn2.tag_id = t.id AND ar.ease >= 2), 0) AS passed_cnt,
                COALESCE(tr.cnt, 0) AS relookups
         FROM tags t
         JOIN tag_notes tn ON tn.tag_id = t.id
         LEFT JOIN anki_cards ac ON ac.note_id = tn.note_id
         LEFT JOIN tag_relookups tr ON tr.tag_id = t.id
         GROUP BY t.id
         ORDER BY cards_cnt DESC, t.name ASC",
    )?;

    let rows = stmt.query_map([], |r| {
        let reviews_count: i64 = r.get(5)?;
        let passed_reviews_count: i64 = r.get(6)?;
        let retention_pct = if reviews_count > 0 {
            (passed_reviews_count as f64 / reviews_count as f64) * 100.0
        } else {
            0.0
        };
        Ok(AnkiTagRetention {
            tag_uid: r.get(0)?,
            tag_label: r.get(1)?,
            cards_count: r.get(2)?,
            mature_cards_count: r.get(3)?,
            avg_interval_days: r.get(4)?,
            reviews_count,
            passed_reviews_count,
            retention_pct,
            post_mining_relookups: r.get(7)?,
        })
    })?;

    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn get_kanji_detail(
    conn: &Connection,
    character: &str,
    work_uid: Option<&str>,
    limit: usize,
) -> Result<KanjiDetailResponse, DbError> {
    let ch = character.trim();
    let mut chars = ch.chars();
    let (Some(ch_char), None) = (chars.next(), chars.next()) else {
        return Err(DbError::Validation(
            "Kanji detail requires a single character".into(),
        ));
    };
    if !super::tokenizer::is_cjk_kanji(ch_char) {
        return Err(DbError::Validation(
            "Kanji detail requires a CJK kanji character".into(),
        ));
    }
    let (joyo_grade, jlpt_level) = super::kanji_meta::kanji_meta(ch_char);

    let work_filter_id: Option<i64> = work_uid
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|uid| {
            conn.query_row("SELECT id FROM works WHERE uid = ?1", params![uid], |r| r.get(0))
                .ok()
        });

    let total_frequency: i64 = if let Some(wid) = work_filter_id {
        conn.query_row(
            "SELECT COALESCE(SUM(ko.occurrence_count), 0)
             FROM kanji k
             JOIN kanji_occurrences ko ON ko.kanji_id = k.id
             JOIN reading_events re ON re.uid = ko.reading_event_uid
             WHERE k.character = ?1 AND re.work_id = ?2",
            params![ch, wid],
            |r| r.get(0),
        )
        .unwrap_or(0)
    } else {
        conn.query_row(
            "SELECT COALESCE(SUM(ko.occurrence_count), 0)
             FROM kanji k
             JOIN kanji_occurrences ko ON ko.kanji_id = k.id
             WHERE k.character = ?1",
            params![ch],
            |r| r.get(0),
        )
        .unwrap_or(0)
    };

    let mut words = Vec::new();
    if let Some(wid) = work_filter_id {
        let mut w_stmt = conn.prepare_cached(
            "SELECT w.headword, w.reading, w.pos,
                    COALESCE(SUM(wo.occurrence_count), 0) AS occ,
                    COALESCE((SELECT COUNT(*) FROM lookup_events le WHERE le.word_id = w.id AND le.work_id = ?2), 0) AS lk,
                    w.in_anki
             FROM words w
             JOIN word_occurrences wo ON wo.word_id = w.id
             JOIN reading_events re ON re.uid = wo.reading_event_uid
             WHERE re.work_id = ?2 AND INSTR(w.headword, ?1) > 0
             GROUP BY w.id
             ORDER BY occ DESC, lk DESC
             LIMIT ?3",
        )?;
        let w_rows = w_stmt.query_map(params![ch, wid, limit as i64], |r| {
            Ok(KanjiWordMatch {
                headword: r.get(0)?,
                reading: r.get(1)?,
                pos: r.get(2)?,
                occurrence_count: r.get(3)?,
                lookup_count: r.get(4)?,
                in_anki: r.get::<_, i64>(5)? == 1,
            })
        })?;
        for r in w_rows {
            words.push(r?);
        }
    } else {
        let mut w_stmt = conn.prepare_cached(
            "SELECT w.headword, w.reading, w.pos,
                    COALESCE(wsc.occurrence_count, 0),
                    COALESCE(wsc.lookup_count, 0),
                    w.in_anki
             FROM words w
             LEFT JOIN word_stats_cache wsc ON wsc.word_id = w.id
             WHERE INSTR(w.headword, ?1) > 0
             ORDER BY COALESCE(wsc.occurrence_count, 0) DESC, COALESCE(wsc.lookup_count, 0) DESC
             LIMIT ?2",
        )?;
        let w_rows = w_stmt.query_map(params![ch, limit as i64], |r| {
            Ok(KanjiWordMatch {
                headword: r.get(0)?,
                reading: r.get(1)?,
                pos: r.get(2)?,
                occurrence_count: r.get(3)?,
                lookup_count: r.get(4)?,
                in_anki: r.get::<_, i64>(5)? == 1,
            })
        })?;
        for r in w_rows {
            words.push(r?);
        }
    }

    let mut samples = Vec::new();
    if let Some(wid) = work_filter_id {
        let mut s_stmt = conn.prepare_cached(
            "SELECT wk.uid, wk.title, re.logical_date, re.raw_text
             FROM kanji k
             JOIN kanji_occurrences ko ON ko.kanji_id = k.id
             JOIN reading_events re ON re.uid = ko.reading_event_uid
             JOIN works wk ON wk.id = re.work_id
             WHERE k.character = ?1 AND re.work_id = ?2
             ORDER BY re.timestamp_ms DESC
             LIMIT ?3",
        )?;
        let s_rows = s_stmt.query_map(params![ch, wid, limit as i64], |r| {
            Ok(SourceSentenceSample {
                work_uid: r.get(0)?,
                work_title: r.get(1)?,
                logical_date: r.get(2)?,
                sentence: r.get(3)?,
            })
        })?;
        for r in s_rows {
            samples.push(r?);
        }
    } else {
        let mut s_stmt = conn.prepare_cached(
            "SELECT wk.uid, wk.title, re.logical_date, re.raw_text
             FROM kanji k
             JOIN kanji_occurrences ko ON ko.kanji_id = k.id
             JOIN reading_events re ON re.uid = ko.reading_event_uid
             JOIN works wk ON wk.id = re.work_id
             WHERE k.character = ?1
             ORDER BY re.timestamp_ms DESC
             LIMIT ?2",
        )?;
        let s_rows = s_stmt.query_map(params![ch, limit as i64], |r| {
            Ok(SourceSentenceSample {
                work_uid: r.get(0)?,
                work_title: r.get(1)?,
                logical_date: r.get(2)?,
                sentence: r.get(3)?,
            })
        })?;
        for r in s_rows {
            samples.push(r?);
        }
    }

    Ok(KanjiDetailResponse {
        character: ch.to_string(),
        total_frequency,
        jlpt_level,
        joyo_grade,
        global_rank: super::kanji_meta::kanji_global_rank(ch_char),
        words,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::library::create_work;
    use crate::db::models::{CreateWorkInput, MediaCategory, TrackingStatus, WorkStatus};
    use crate::db::{DbHandle, DbPriority};
    use crate::nlp::tokenizer::tokenize_reading_event_conn;
    use std::collections::BTreeMap;
    use tempfile::tempdir;

    #[tokio::test]
    async fn linguistics_queries_compute_leeches_relookups_kanji_zipf_and_novelty() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        let work = db
            .write(DbPriority::High, |conn| {
                create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Corpus Work".into(),
                        variant: "".into(),
                        category: MediaCategory::Reading,
                        subcategory: "Novel".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        character_count_target: 0,
                        unit_count_target: 0,
                        cover_blob_sha256: None,
                        extra_data: BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )
            })
            .await
            .unwrap();

        db.write_internal(DbPriority::Low, move |conn| {
            conn.execute(
                "INSERT INTO sessions (uid, work_id, work_uid, source, category, anchor_date, date_precision, is_event_backed, characters_read, active_reading_seconds, updated_at, updated_by_device_id)
                 VALUES ('s1', ?1, ?2, 'test', 'Reading', '2026-12-12', 'day', 1, 500, 120.0, 1000, 'dev')",
                params![work.work.id, work.work.uid],
            )?;
            conn.execute(
                "INSERT INTO reading_events (uid, session_uid, work_id, timestamp_ms, logical_date, raw_text, cleaned_char_count, tokenized)
                 VALUES ('e1', 's1', ?1, 1000, '2026-12-12', '猫と犬が走った。猫。', 100, 0)",
                params![work.work.id],
            )?;
            tokenize_reading_event_conn(conn, "e1")?;

            let dog_id: i64 = conn.query_row(
                "SELECT id FROM words WHERE headword = '犬' LIMIT 1",
                [],
                |r| r.get(0),
            )?;
            let cat_id: i64 = conn.query_row(
                "SELECT id FROM words WHERE headword = '猫' LIMIT 1",
                [],
                |r| r.get(0),
            )?;

            // Dog is unmined and looked up twice -> Mining Candidate
            for (idx, ts) in [(1, 2000), (2, 3000)] {
                conn.execute(
                    "INSERT INTO lookup_events (uid, session_uid, work_id, word_id, headword, reading, context_sentence, timestamp_ms, logical_date, dwell_ms)
                     VALUES (?1, 's1', ?2, ?3, '犬', 'いぬ', '猫と犬が走った。', ?4, '2026-12-12', 2000)",
                    params![format!("lk-dog-{idx}"), work.work.id, dog_id, ts],
                )?;
            }

            // Cat is mined at ts=2500 and looked up again at ts=4000 -> Post-Mining Relookup Leech
            conn.execute(
                "UPDATE words SET in_anki = 1 WHERE id = ?1",
                params![cat_id],
            )?;
            conn.execute(
                "INSERT INTO mining_events (uid, session_uid, work_id, word_id, headword, timestamp_ms, logical_date)
                 VALUES ('mine-cat', 's1', ?1, ?2, '猫', 2500, '2026-12-12')",
                params![work.work.id, cat_id],
            )?;
            conn.execute(
                "INSERT INTO lookup_events (uid, session_uid, work_id, word_id, headword, reading, context_sentence, timestamp_ms, logical_date, dwell_ms)
                 VALUES ('lk-cat-post', 's1', ?1, ?2, '猫', 'ねこ', '猫。', 4000, '2026-12-12', 1500)",
                params![work.work.id, cat_id],
            )?;

            let snap = get_linguistics_snapshot(conn, &LinguisticsQueryRequest::default())?;
            assert_eq!(snap.mining_candidates[0].headword, "犬");
            assert_eq!(snap.mining_candidates[0].lookup_count, 2);
            assert_eq!(snap.relookup_leeches.len(), 1);
            assert_eq!(snap.relookup_leeches[0].headword, "猫");
            assert_eq!(snap.kanji_grid[0].character, "猫");
            assert!((snap.kanji_grid[0].zipf_intensity - 1.0).abs() < 1e-6);
            assert!(!snap.novelty_curve.is_empty());
            assert!(snap.novelty_curve[0].new_words_count >= 3);

            // Kanji detail rejects '%' wildcard and returns JLPT/Joyo metadata for real kanji
            assert!(get_kanji_detail(conn, "%", None, 10).is_err());
            let k_detail = get_kanji_detail(conn, "犬", None, 10)?;
            assert_eq!(k_detail.jlpt_level, Some(5));
            assert_eq!(k_detail.joyo_grade, Some(1));

            // JLPT sort orders N5 -> N4 -> N3 -> N2 -> N1 -> unranked
            let jlpt_snap = get_linguistics_snapshot(
                conn,
                &LinguisticsQueryRequest {
                    kanji_sort: Some("jlpt".into()),
                    ..LinguisticsQueryRequest::default()
                },
            )?;
            assert_eq!(jlpt_snap.kanji_grid[0].jlpt_level, Some(5));
            assert!(jlpt_snap.kanji_grid.windows(2).all(|w| {
                let ra = w[0].jlpt_level.map(|n| 6 - n).unwrap_or(99);
                let rb = w[1].jlpt_level.map(|n| 6 - n).unwrap_or(99);
                ra <= rb
            }));
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn daily_lookup_density_isolates_text_and_audiovisual_modalities() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        let (novel, anime) = db
            .write(DbPriority::High, |conn| {
                let n = create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Text Book".into(),
                        variant: "".into(),
                        category: MediaCategory::Reading,
                        subcategory: "Novel".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        character_count_target: 0,
                        unit_count_target: 0,
                        cover_blob_sha256: None,
                        extra_data: BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )?;
                let a = create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Anime Show".into(),
                        variant: "".into(),
                        category: MediaCategory::Watching,
                        subcategory: "Anime".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        character_count_target: 0,
                        unit_count_target: 0,
                        cover_blob_sha256: None,
                        extra_data: BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )?;
                Ok((n, a))
            })
            .await
            .unwrap();

        db.write_internal(DbPriority::Low, move |conn| {
            conn.execute(
                "INSERT INTO sessions (uid, work_id, work_uid, source, category, anchor_date, date_precision, characters_read, active_reading_seconds, updated_at, updated_by_device_id)
                 VALUES ('st', ?1, ?2, 'test', 'Reading', '2026-12-12', 'day', 1000, 300.0, 1000, 'dev'),
                        ('sa', ?3, ?4, 'test', 'Watching', '2026-12-12', 'day', 0, 1800.0, 1000, 'dev')",
                params![novel.work.id, novel.work.uid, anime.work.id, anime.work.uid],
            )?;
            conn.execute(
                "INSERT INTO lookup_events (uid, session_uid, work_id, headword, timestamp_ms, logical_date, dwell_ms)
                 VALUES ('l1', 'st', ?1, '本', 1000, '2026-12-12', 500),
                        ('l2', 'sa', ?2, '声', 1100, '2026-12-12', 500),
                        ('l3', 'sa', ?2, '音', 1200, '2026-12-12', 500)",
                params![novel.work.id, anime.work.id],
            )?;
            let pts = query_daily_lookup_density(conn, None)?;
            assert_eq!(pts.len(), 1);
            assert_eq!(pts[0].text_lookups_count, 1);
            assert_eq!(pts[0].av_lookups_count, 2);
            // Only the 1 text lookup counts toward lookups_per_1k_chars (1.0, not 3.0)
            assert!((pts[0].lookups_per_1k_chars - 1.0).abs() < 1e-6);
            // Only the 2 AV lookups count toward lookups_per_active_hour (2 / 0.5h = 4.0)
            assert!((pts[0].lookups_per_active_hour - 4.0).abs() < 1e-6);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn anki_total_retention_aggregates_mature_and_young_reviews() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        db.write_internal(DbPriority::Low, |conn| {
            let empty = query_anki_total_retention(conn)?;
            assert_eq!(empty.cards_count, 0);
            assert_eq!(empty.reviews_count, 0);
            assert!((empty.retention_pct - 0.0).abs() < 1e-6);
            assert!((empty.avg_interval_days - 0.0).abs() < 1e-6);

            conn.execute(
                "INSERT INTO anki_notes (note_id, model_name, fields_json, tags_json, mod_time, synced_at)
                 VALUES (100, 'Basic', '{}', '[]', 1000, 1000)",
                [],
            )?;
            conn.execute(
                "INSERT INTO anki_cards (card_id, note_id, deck_name, queue, card_type, interval_days, factor, reps, lapses, synced_at)
                 VALUES (1, 100, 'Mining', 2, 2, 30, 2500, 5, 1, 1000),
                        (2, 100, 'Mining', 2, 2, 10, 2500, 2, 1, 1000),
                        (3, 100, 'Mining', 0, 0, 0, 2500, 0, 0, 1000)",
                [],
            )?;
            conn.execute(
                "INSERT INTO anki_reviews (review_id, card_id, note_id, review_time_ms, ease, interval_days, last_interval_days, time_taken_ms)
                 VALUES ('r1', 1, 100, 1001, 3, 30, 25, 4000),
                        ('r2', 1, 100, 1002, 1, 1, 21, 5000),
                        ('r3', 1, 100, 1003, 2, 25, 22, 4500),
                        ('r4', 2, 100, 1004, 4, 10, 20, 3000),
                        ('r5', 2, 100, 1005, 1, 1, 5, 6000)",
                [],
            )?;

            let total = query_anki_total_retention(conn)?;
            assert_eq!(total.cards_count, 3);
            assert_eq!(total.mature_cards_count, 1);
            assert_eq!(total.young_cards_count, 1);
            assert!((total.avg_interval_days - (40.0 / 3.0)).abs() < 1e-6);

            assert_eq!(total.reviews_count, 5);
            assert_eq!(total.passed_reviews_count, 3);
            assert!((total.retention_pct - 60.0).abs() < 1e-6);

            assert_eq!(total.mature_reviews_count, 3);
            assert_eq!(total.mature_passed_reviews_count, 2);
            assert!((total.mature_retention_pct - (200.0 / 3.0)).abs() < 1e-6);

            assert_eq!(total.young_reviews_count, 2);
            assert_eq!(total.young_passed_reviews_count, 1);
            assert!((total.young_retention_pct - 50.0).abs() < 1e-6);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn linguistics_section_flags_skip_disabled_sections_and_preserve_enabled_data() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        let work = db
            .write(DbPriority::High, |conn| {
                create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Section Test Work".into(),
                        variant: "".into(),
                        category: MediaCategory::Reading,
                        subcategory: "Novel".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        character_count_target: 0,
                        unit_count_target: 0,
                        cover_blob_sha256: None,
                        extra_data: BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )
            })
            .await
            .unwrap();

        db.write_internal(DbPriority::Low, move |conn| {
            conn.execute(
                "INSERT INTO sessions (uid, work_id, work_uid, source, category, anchor_date, date_precision, is_event_backed, characters_read, active_reading_seconds, updated_at, updated_by_device_id)
                 VALUES ('s1', ?1, ?2, 'test', 'Reading', '2026-12-12', 'day', 1, 1000, 120.0, 1000, 'dev')",
                params![work.work.id, work.work.uid],
            )?;
            conn.execute(
                "INSERT INTO reading_events (uid, session_uid, work_id, timestamp_ms, logical_date, raw_text, cleaned_char_count, tokenized)
                 VALUES ('e1', 's1', ?1, 1000, '2026-12-12', '猫と犬が走る。', 100, 0)",
                params![work.work.id],
            )?;
            tokenize_reading_event_conn(conn, "e1")?;

            let dog_id: i64 =
                conn.query_row("SELECT id FROM words WHERE headword = '犬' LIMIT 1", [], |r| r.get(0))?;
            conn.execute(
                "INSERT INTO lookup_events (uid, session_uid, work_id, word_id, headword, reading, context_sentence, timestamp_ms, logical_date, dwell_ms)
                 VALUES ('lk1', 's1', ?1, ?2, '犬', 'いぬ', '猫と犬が走る。', 2000, '2026-12-12', 1000)",
                params![work.work.id, dog_id],
            )?;
            conn.execute(
                "INSERT INTO anki_notes (note_id, model_name, fields_json, tags_json, mod_time, synced_at)
                 VALUES (1700000000000, 'Basic', '{}', '[]', 1000, 1000)",
                [],
            )?;
            conn.execute(
                "INSERT INTO anki_cards (card_id, note_id, deck_name, queue, card_type, interval_days, factor, reps, lapses, synced_at)
                 VALUES (1, 1700000000000, 'Mining', 2, 2, 30, 2500, 3, 0, 1000)",
                [],
            )?;

            let full = get_linguistics_snapshot(conn, &LinguisticsQueryRequest::default())?;
            assert!(!full.kanji_grid.is_empty());
            assert!(!full.novelty_curve.is_empty());
            assert!(!full.mining_candidates.is_empty());
            assert!(!full.lookup_density.is_empty());
            assert_eq!(full.anki_total_retention.cards_count, 1);

            let stripped = get_linguistics_snapshot(
                conn,
                &LinguisticsQueryRequest {
                    include_kanji: Some(false),
                    include_novelty: Some(false),
                    include_mining: Some(false),
                    include_anki: Some(false),
                    include_lookup_density: Some(false),
                    ..Default::default()
                },
            )?;
            assert!(stripped.kanji_grid.is_empty());
            assert!(stripped.novelty_curve.is_empty());
            assert!(stripped.mining_candidates.is_empty());
            assert!(stripped.lookup_density.is_empty());
            assert!(stripped.relookup_leeches.is_empty());
            assert!(stripped.anki_retention_by_work.is_empty());
            assert!(stripped.anki_retention_by_tag.is_empty());
            assert_eq!(stripped.anki_total_retention.cards_count, 0);
            // Core KPIs remain accurate even when heavy sections are disabled
            assert_eq!(stripped.total_unique_words, full.total_unique_words);
            assert_eq!(stripped.total_unique_kanji, full.total_unique_kanji);
            assert_eq!(stripped.total_lookups, full.total_lookups);

            // Work-filtered merged unique_words + words_in_anki matches global for single work
            let work_filtered = get_linguistics_snapshot(
                conn,
                &LinguisticsQueryRequest {
                    work_uid: Some(work.work.uid.clone()),
                    include_anki: Some(false),
                    ..Default::default()
                },
            )?;
            assert_eq!(work_filtered.total_unique_words, full.total_unique_words);
            assert_eq!(work_filtered.words_in_anki, full.words_in_anki);
            assert_eq!(work_filtered.mining_candidates.len(), 1);
            assert_eq!(work_filtered.mining_candidates[0].latest_work_title, "Section Test Work");
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn novelty_curve_sql_first_occurrence_bins_accurately_across_buckets_and_ties() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        let work = db
            .write(DbPriority::High, |conn| {
                create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Novelty Book".into(),
                        variant: "".into(),
                        category: MediaCategory::Reading,
                        subcategory: "Novel".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        character_count_target: 0,
                        unit_count_target: 0,
                        cover_blob_sha256: None,
                        extra_data: BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )
            })
            .await
            .unwrap();

        db.write_internal(DbPriority::Low, move |conn| {
            conn.execute(
                "INSERT INTO sessions (uid, work_id, work_uid, source, category, anchor_date, date_precision, is_event_backed, characters_read, active_reading_seconds, updated_at, updated_by_device_id)
                 VALUES ('s1', ?1, ?2, 'test', 'Reading', '2026-12-12', 'day', 1, 22000, 300.0, 1000, 'dev')",
                params![work.work.id, work.work.uid],
            )?;
            // Bucket 0: cum=0 -> ev1 (6000 chars, w1 & w2), cum=6000 -> ev2 (4000 chars, tied ts=1000, higher id, w2 & w3)
            // Bucket 1: cum=10000 -> ev3 (10000 chars, ts=2000, w1 repeated + w4 new)
            // Bucket 2 (stub < 2000 chars -> merged into Bucket 1): cum=20000 -> ev4 (1000 chars, ts=3000, w5 new)
            conn.execute(
                "INSERT INTO reading_events (uid, session_uid, work_id, timestamp_ms, logical_date, raw_text, cleaned_char_count, tokenized)
                 VALUES ('ev1', 's1', ?1, 1000, '2026-12-12', 'a', 6000, 1),
                        ('ev2', 's1', ?1, 1000, '2026-12-12', 'b', 4000, 1),
                        ('ev3', 's1', ?1, 2000, '2026-12-12', 'c', 10000, 1),
                        ('ev4', 's1', ?1, 3000, '2026-12-12', 'd', 1000, 1)",
                params![work.work.id],
            )?;
            for idx in 1..=5 {
                conn.execute(
                    "INSERT INTO words (id, headword, reading) VALUES (?1, ?2, ?2)",
                    params![idx, format!("w{idx}")],
                )?;
            }
            conn.execute(
                "INSERT INTO word_occurrences (word_id, reading_event_uid, occurrence_count)
                 VALUES (1, 'ev1', 1), (2, 'ev1', 1),
                        (2, 'ev2', 1), (3, 'ev2', 1),
                        (1, 'ev3', 1), (4, 'ev3', 1),
                        (5, 'ev4', 1)",
                [],
            )?;

            let curve = query_novelty_curve(conn, None, 10_000)?;
            // Trailing stub (1000 < 2000) merges into bucket 1 -> 2 buckets total
            assert_eq!(curve.len(), 2);
            // Bucket 0 has w1, w2, w3 = 3 new words across 10,000 chars
            assert_eq!(curve[0].new_words_count, 3);
            assert!((curve[0].new_words_per_10k_chars - 3.0).abs() < 1e-6);
            // Bucket 1 merged with stub has w4 + w5 = 2 new words across 11,000 chars
            assert_eq!(curve[1].new_words_count, 2);
            assert_eq!(curve[1].char_end, 21_000);
            assert!((curve[1].new_words_per_10k_chars - (2.0 * 10_000.0 / 11_000.0)).abs() < 1e-6);

            let work_curve = query_novelty_curve(conn, Some(work.work.id), 10_000)?;
            assert_eq!(work_curve.len(), 2);
            assert_eq!(work_curve[0].new_words_count, 3);
            assert_eq!(work_curve[1].new_words_count, 2);
            Ok(())
        })
        .await
        .unwrap();
    }
}
