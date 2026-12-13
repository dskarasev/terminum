// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! AC-243: an exception digest from retained signals, with no judgment round.

use rusqlite::{OptionalExtension, Transaction};
use serde::Serialize;

use crate::tasks::ops::{rows, sql};
use super::{DAY, Measure, signals};

#[derive(Serialize)]
pub(super) struct Entry {
    fingerprint: String,
    detector: String,
    metric: String,
    measure: Measure,
    action: &'static str,
}

/// Subjects a digest names, each one line with all its signals (AC-243).
const SUBJECTS_MOST: usize = 5;

/// AC-298. The operational queue and exception digest share one signal policy.
pub(super) const OPERATIONAL: &str = "(s.state!='new' OR coalesce(json_extract(s.scores,'$.charter_breach'),0)
          OR (s.detector NOT LIKE 'self.%' AND s.detector NOT LIKE 'owner.%'
          AND s.detector NOT IN ('arch.hotspot','drift.subagents','drift.stale_plan','flow.cost_outlier')))
        AND s.detector NOT IN ('self.unjudged','self.fights','self.round_failed','self.budget')";

#[derive(Serialize)]
pub(super) struct Digest {
    at: i64,
    entries: Vec<serde_json::Value>,
    last_ok: Option<i64>,
}

pub(super) fn latest(tx: &Transaction, project: &str) -> Result<Option<Digest>, String> {
    tx.query_row("SELECT d.at, d.document, d.last_ok FROM supervisor_digests d
        WHERE d.project = ?1", [project], |r| Ok(Digest { at: r.get(0)?, entries: signals::decode(r, 1)?, last_ok: r.get(2)? }))
        .optional().map_err(sql)
}

pub(super) fn publish(tx: &Transaction, project: &str, at: i64) -> Result<bool, String> {
    let (enabled, previous, last_ok): (i64, Option<i64>, Option<i64>) = tx.query_row(
        "SELECT p.enabled_at, d.at, p.last_ok FROM project_supervisor p LEFT JOIN supervisor_digests d USING (project)
        WHERE p.project = ?1 AND p.enabled", [project], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql)?;
    let day = at.div_euclid(DAY);
    if previous.is_some_and(|p| p.div_euclid(DAY) >= day) { return Ok(false); }
    let after = previous.unwrap_or(enabled).max(enabled);
    // a signal resolved by the time of the digest asks nothing of the owner, so only open ones are news
    let found = rows(tx, &format!("SELECT fingerprint, detector, metric, measure, state, subject_kind, subject_id FROM (
        SELECT *, max(json_extract(scores, '$.impact'), json_extract(scores, '$.blast'),
          json_extract(scores, '$.reversibility')) AS level FROM supervisor_signals WHERE project = ?1 AND first_seen >= ?2 AND first_seen < ?3
        ) s WHERE level >= 1 AND state NOT IN ('shadow', 'muted', 'rejected', 'resolved') AND {} AND {}
          AND NOT EXISTS (SELECT 1 FROM tasks t WHERE s.subject_kind='task' AND t.project=s.project
            AND (t.id=s.subject_id OR t.slug=s.subject_id) AND (t.archived_at IS NOT NULL OR t.status='DONE'))
        ORDER BY level DESC, first_seen DESC, fingerprint", super::config_lifecycle::delivering_sql("s", "?3"), OPERATIONAL), (project, after, at), |r| {
            let action = match r.get::<_, String>(4)?.as_str() {
                "held" => "Held",
                "raised" | "recurred" => "Raised for review",
                _ => "Recorded for review",
            };
            let entry = Entry { fingerprint: r.get(0)?, detector: r.get(1)?, metric: r.get(2)?, measure: signals::decode(r, 3)?, action };
            Ok(((r.get::<_, String>(5)?, r.get::<_, String>(6)?), entry))
        })?;
    if found.is_empty() { return Ok(false); }
    // one line per subject: two detectors on one task (starved and an old Bug) are one thing to act on
    let open_signals = found.len();
    let mut groups: Vec<((String, String), Vec<Entry>)> = Vec::new();
    for (subject, entry) in found {
        match groups.iter_mut().find(|(s, _)| *s == subject) {
            Some((_, entries)) => entries.push(entry),
            None => groups.push((subject, vec![entry])),
        }
    }
    let open_subjects = groups.len();
    groups.truncate(SUBJECTS_MOST);
    // the digest is also a report in the owner's Inbox (terminum-reports.md AC-272)
    let mut body = String::new();
    for ((kind, id), entries) in &groups {
        let said: Vec<String> = entries.iter().map(|e| super::problem_text::digest_item(project, &e.fingerprint, &e.detector,
            &e.metric, &e.measure, e.action)).collect();
        body += &format!("- {}: {}\n", super::problem_text::subject_name(tx, project, kind, id)?, said.join("; "));
    }
    let entries: Vec<Entry> = groups.into_iter().flat_map(|(_, entries)| entries).collect();
    let plural = |n: usize, word| crate::cli::commands::plural(n as u64, word);
    if open_subjects > SUBJECTS_MOST {
        body += &format!("- {} ({}) more on the Supervisor screen\n", plural(open_subjects - SUBJECTS_MOST, "subject"),
            plural(open_signals - entries.len(), "signal"));
    }
    body += &format!("\nThe collector's last run: {}", last_ok.map_or_else(|| "none yet".to_string(), crate::tasks::cron::stamp));
    let summary = format!("{} on {}", plural(open_signals, "open signal"), plural(open_subjects, "subject"));
    crate::reports::sources::digest(tx, project, &summary, &body, at)?;
    let document = serde_json::to_string(&entries).map_err(|e| e.to_string())?;
    tx.execute("INSERT INTO supervisor_digests (project, at, document, last_ok) VALUES (?1, ?2, ?3, ?4)
        ON CONFLICT (project) DO UPDATE SET at = excluded.at, document = excluded.document, last_ok = excluded.last_ok",
        (project, at, document, last_ok)).map_err(sql)?;
    Ok(true)
}
