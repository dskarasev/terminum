// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! AC-223: signed-in reads of one project's scoreboard and retained signal evidence.

use axum::{Router, extract::{Path, Query, State}, response::Response, routing::{get, post}, Json};
use rusqlite::Transaction;
use serde::{Deserialize, Serialize};

use crate::app::Shared;
use crate::http::off;
use crate::tasks::{api::{answer, store}, ops::{check_project, now, project_place}};

use super::{SCHEMA, Signal, flow, round_spending, outside_indicators, register, scoreboard, rounds, settings, signals};

const PAGE: usize = 50;

pub(super) fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/task-projects/{id}/supervisor/screen", get(screen))
        .route("/api/task-projects/{id}/supervisor/signals", get(more))
        .route("/api/task-projects/{id}/supervisor/problems/{problem}/ruling", post(ruling))
        .route("/api/task-projects/{id}/supervisor/breakers/{breaker}/review", post(review_breaker))
        .route("/api/task-projects/{id}/supervisor/breakers/{breaker}/restore", post(restore_breaker))
}

#[derive(Serialize)]
struct Metric {
    name: &'static str,
    verdict: Option<&'static str>,
    before: Option<f64>,
    current: Option<f64>,
    noise: f64,
    missing: Option<&'static str>,
}

#[derive(Serialize)]
struct Indicator {
    name: &'static str,
    verdict: &'static str,
    guard: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    metrics: Vec<Metric>,
}

#[derive(Serialize)]
struct ShownSignal {
    #[serde(flatten)]
    signal: Signal,
    investigation: Option<String>,
}

#[derive(Serialize)]
struct SignalPage {
    signals: Vec<ShownSignal>,
    investigations_enabled: bool,
    next: Option<String>,
}

#[derive(Serialize)]
struct Screen {
    project_name: String,
    attention: Vec<serde_json::Value>,
    experiments: Vec<serde_json::Value>,
    holds: Vec<super::holds::Hold>,
    breakers: Vec<super::breakers::Open>,
    outcomes: Vec<super::outcomes::Score>,
    scorecard: serde_json::Value,
    agent_rates: Vec<serde_json::Value>,
    indicators: Vec<Indicator>,
    outside_indicators: Vec<outside_indicators::Indicator>,
    probes: Vec<super::probes::Status>,
    problems: Vec<register::Problem>,
    spending: round_spending::Spending,
    marked_tasks_eligible: bool,
    decisions: Vec<super::decisions::Decision>,
    config_changes: Vec<super::config_changes::Entry>,
    sunset: Vec<super::config_lifecycle::Status>,
    shadowed: Vec<super::config_live::Shadowed>,
    digest: Option<super::digest::Digest>,
    #[serde(flatten)]
    signals: SignalPage,
}

fn signal_page(tx: &Transaction, id: &str, after: Option<&str>) -> Result<SignalPage, String> {
    let mut signals = signals::page(tx, id, after, PAGE + 1)?;
    let more = signals.len() > PAGE;
    signals.truncate(PAGE);
    let next = signals.last().filter(|_| more).map(|s| s.fingerprint.clone());
    let signals = signals.into_iter().map(|signal| {
        Ok::<_, String>(ShownSignal { investigation: rounds::status(tx, &signal.fingerprint)?, signal })
    }).collect::<Result<_, _>>()?;
    Ok(SignalPage { signals, next, investigations_enabled: rounds::enabled(tx, id)?.is_some() })
}

fn indicators(tx: &Transaction, id: &str, at: i64, saved: &settings::Settings) -> Result<Vec<Indicator>, String> {
    if !scoreboard::Key::ALL.into_iter().any(|key| saved.indicator_enabled(key)) {
        return Ok(Vec::new());
    }
    let (first, _) = flow::history_bounds(tx, id, at)?;
    let weeks = scoreboard::read(tx, id, at, first)?;
    Ok(scoreboard::indicators(&weeks).into_iter()
        .filter(|i| saved.indicator_enabled(i.key))
        .map(|i| Indicator {
            name: i.name, verdict: i.verdict.label(), guard: i.guard,
            target: saved.charter.indicator_targets.get(&i.key).cloned(),
            metrics: i.lines.into_iter().map(|m| Metric {
                name: m.name,
                verdict: (!m.context).then(|| m.verdict.label()),
                before: m.before, current: m.current, noise: m.noise,
                missing: m.before.zip(m.current).is_none().then_some(m.missing),
            }).collect(),
        }).collect())
}

#[derive(Deserialize)]
struct ScreenQuery { signal: Option<String> }

async fn screen(State(app): State<Shared>, Path(id): Path<String>, Query(query): Query<ScreenQuery>) -> Response {
    answer(off(move || app.tasks.snapshot(SCHEMA, |tx| {
        check_project(tx, &id)?;
        let (project_name, _, _) = project_place(tx, &id)?;
        let at = now();
        let mut page = signal_page(tx, &id, None)?;
        if let Some(key) = query.signal.filter(|key| page.signals.iter().all(|entry| entry.signal.fingerprint != *key)) {
            let signal = signals::get(tx, &id, &key)?;
            page.signals.insert(0, ShownSignal { signal, investigation: rounds::status(tx, &key)? });
        }
        let spending = round_spending::spending(tx, &id, at)?;
        let saved = settings::read(tx, &id)?.settings;
        let probes = if page.investigations_enabled { super::probes::statuses(tx, &id, at)? } else { Vec::new() };
        Ok(Screen { project_name, attention: attention(tx,&id,at)?, experiments: super::experiments::report(tx, &id)?, scorecard: super::measures::read(tx, &id, at, &spending)?,
            holds: super::holds::list(tx, &id)?,
            indicators: indicators(tx, &id, at, &saved)?,
            outside_indicators: outside_indicators::read(tx, &id, at, &saved.charter.outside_indicators)?,
            signals: page,
            probes,
            breakers: super::breakers::list(tx, &id)?, outcomes: super::outcomes::scores(tx, &id)?,
            agent_rates: super::spend::agent_rates(tx, &id, super::Window::week(at))?,
            problems: register::ranked(tx, &id, at, true)?, spending,
            marked_tasks_eligible: crate::tasks::auto::setting(tx, &id)?.supervisor_tasks,
            decisions: super::decisions::cards(tx, &id)?, digest: super::digest::latest(tx, &id)?,
            config_changes: super::config_changes::list(tx, &id, 0)?,
            sunset: super::config_lifecycle::status(tx, &id)?,
            shadowed: super::config_live::shadowed(tx, &id, &saved, at)?,
        })

    })).await)
}

#[derive(Deserialize)]
struct Cursor {
    after: String,
}

async fn more(State(app): State<Shared>, Path(id): Path<String>, Query(cursor): Query<Cursor>) -> Response {
    answer(off(move || app.tasks.snapshot(SCHEMA, |tx| {
        check_project(tx, &id)?;
        signal_page(tx, &id, Some(&cursor.after))
    })).await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ruling { reason: String }

async fn ruling(State(app): State<Shared>, Path((project, problem)): Path<(String, i64)>, Json(input): Json<Ruling>) -> Response {
    let result = store(&app, move |tx| {
        register::rule(tx, &project, problem, &input.reason, now())?;
        Ok(serde_json::json!({"ok": true}))
    }).await;
    if result.is_ok() { app.supervisor.wake(); }
    answer(result)
}

async fn review_breaker(State(app): State<Shared>, Path((project, id)): Path<(String, i64)>) -> Response {
    let (reader, scope) = (app.clone(), project.clone());
    let review = off(move || reader.tasks.snapshot(SCHEMA,
        |tx| super::breakers::review(tx, &scope, id, now()))).await;
    answer(match review {
        Ok(review) => store(&app, move |tx| {
            let proof = super::breakers::save_review(tx, &project, id, &review)?;
            Ok(serde_json::json!({"review": review, "proof": proof}))
        }).await,
        Err(why) => Err(why),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Restore { proof: String }

async fn restore_breaker(State(app): State<Shared>, Path((project, id)): Path<(String, i64)>,
    Json(input): Json<Restore>) -> Response
{
    let result = store(&app, move |tx| {
        super::breakers::restore(tx, &project, id, &input.proof, now())?;
        Ok(serde_json::json!({"ok": true}))
    }).await;
    if result.is_ok() { app.supervisor.wake(); }
    answer(result)
}

/// AC-298. Group active symptoms across detectors before pagination.
/// Retain the full evidence and stable deep links in the history.
pub(super) fn attention(tx: &Transaction, id: &str, at: i64) -> Result<Vec<serde_json::Value>, String> {
    crate::tasks::ops::rows(tx, &format!("WITH live AS (
      SELECT s.subject_kind kind, coalesce(t.slug,s.subject_id) subject, s.detector, s.fingerprint,
        s.last_seen, json_extract(s.scores,'$.impact') impact
      FROM supervisor_signals s LEFT JOIN tasks t ON s.subject_kind='task' AND t.project=s.project
        AND (t.id=s.subject_id OR t.slug=s.subject_id)
      WHERE s.project=?1 AND s.state IN ('new','raised','recurred','held') AND {}
        AND (s.subject_kind!='task' OR (t.id IS NOT NULL AND t.archived_at IS NULL AND t.status!='DONE'))
        AND {}
    ) SELECT kind,subject,json_group_array(json_object('rule',detector,'signal',fingerprint)),count(*) OVER ()
      FROM live GROUP BY kind,subject ORDER BY max(impact) DESC,max(last_seen) DESC,kind,subject LIMIT 50",
        super::config_lifecycle::delivering_sql("s","?2"), super::digest::OPERATIONAL), (id,at), |r| Ok(serde_json::json!({
            "kind":r.get::<_,String>(0)?, "subject":r.get::<_,String>(1)?,
            "evidence": signals::decode::<serde_json::Value>(r,2)?, "total":r.get::<_,i64>(3)?
        })))
}
