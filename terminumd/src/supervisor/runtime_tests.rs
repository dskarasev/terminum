// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! AC-216, AC-217, AC-218, AC-219: project scope, committed cursor, retained inputs and watchdog.

use std::sync::{Arc, mpsc};
use std::thread;

use rusqlite::Params;
use serde_json::json;

use super::*;
use crate::supervisor::{self, WEEK, replay, engine_tests::{Fixture, NOW, OTHER, PROJECT}, signals::State};

fn write(store: &Store, sql: &str, args: impl Params) {
    store.with(|tx| tx.execute(sql, args).map(drop).map_err(crate::tasks::ops::sql)).unwrap();
}

pub(super) fn ready(store: &Store) -> Project {
    store.snapshot(SCHEMA, enabled).unwrap().remove(0)
}

fn value(store: &Store, sql: &str) -> i64 {
    store.snapshot(SCHEMA, |tx| tx.query_row(sql, [], |r| r.get(0)).map_err(crate::tasks::ops::sql)).unwrap()
}

fn failed(store: &Store, id: &str) {
    write(store, "INSERT INTO events (id, task, at, author, kind, data)
        VALUES (?1, 'work', ?2, 'human', 'move', '{\"to\":\"FAILED\"}')", (id, NOW));
}

#[tokio::test]
async fn ac216_project_off_is_inert_and_a_new_generation_rejects_old_work() {
    let (_, app) = crate::testutil::app_with_tasks("supervisor-off");
    let store = &app.tasks;
    assert_eq!(set_enabled(store, PROJECT, false, NOW).unwrap(), None);
    assert_eq!(value(store, "SELECT count(*) FROM project_supervisor"), 0);
    assert!(set_enabled(store, "missing", true, NOW).is_err());

    set_enabled(store, PROJECT, true, NOW).unwrap();
    let project = ready(store);
    let batch = store.snapshot(SCHEMA, |tx| read_batch(tx, &app, &project, NOW, &Default::default(), true)).unwrap();
    let pending = app.supervisor.sensors.take(PROJECT, project.generation);
    write(store, "INSERT INTO supervisor_changes (project, source, source_id)
        VALUES (?1, 'tasks', 'pending-incident-card')", [PROJECT]);
    set_enabled(store, PROJECT, false, NOW).unwrap();
    assert_eq!(value(store, "SELECT count(*) FROM supervisor_changes"), 0);
    assert!(!commit(store, &project, batch, &pending, || NOW).unwrap().0.0);
    set_enabled(store, PROJECT, true, NOW).unwrap();
    let stale = Batch { at: NOW, cursor: 100, evaluation: None, points: vec![], sampled: false, baseline: false,
        settings_revision: 0, attachment: None, first_attachment: false };
    assert!(!commit(store, &project, stale, &pending, || NOW).unwrap().0.0);
    assert_eq!(value(store, "SELECT cursor FROM project_supervisor"), 0);
    assert_eq!(value(store, "SELECT count(*) FROM supervisor_points"), 0);
    assert_eq!(value(store, "SELECT count(*) FROM supervisor_evaluations"), 0);
}

#[tokio::test]
async fn ac217_cursor_restart_and_rollback_with_same_time_nonmonotonic_ids() {
    let (root, app) = crate::testutil::app_with_tasks("supervisor-cursor");
    let store = &app.tasks;
    write(store, "INSERT INTO tasks (id, number, project, status, severity, rank, owner, created_at, updated_at, title, body)
        VALUES ('work', 1, 'default', 'FAILED', 'P2', 0, 'human', ?1, ?1, 'Work', '')", [NOW]);
    failed(store, "before-enable");
    assert_eq!(value(store, "SELECT count(*) FROM supervisor_changes"), 0);
    // Use a distinct timestamp for the historic event so it is outside the failure window.
    write(store, "UPDATE events SET at = at - 60 * 86400 WHERE id = 'before-enable'", []);
    set_enabled(store, PROJECT, true, NOW).unwrap();
    failed(store, "z-first");
    let first = ready(store);
    collect_project(&app, &first, || NOW + 1).unwrap();
    let advanced = ready(store).cursor;
    assert!(advanced > first.cursor);
    assert!(supervisor::signals(store, PROJECT).unwrap().is_empty());

    let reopened = Store::open(root.join("state/kanban.sqlite"));
    let second = ready(&reopened);
    assert_eq!(second.cursor, advanced);
    failed(store, "a-second");
    failed(store, "m-third");
    let sources = store.snapshot(SCHEMA, |tx| rows(tx, "SELECT source_id FROM supervisor_changes
        WHERE project = ?1 AND seq > ?2 ORDER BY seq", (PROJECT, second.cursor), |r| r.get::<_, String>(0))).unwrap();
    assert_eq!(sources, ["a-second", "m-third"]);
    write(store, "CREATE TRIGGER fail_signal BEFORE INSERT ON supervisor_signals
        BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END", []);
    let err = collect_project(&app, &second, || NOW + 2).unwrap_err();
    assert!(err.contains("fixture write failure"), "{err}");
    assert_eq!(ready(&reopened).cursor, advanced);
    assert!(supervisor::signals(&reopened, PROJECT).unwrap().is_empty());
    write(store, "DROP TRIGGER fail_signal", []);
    collect_project(&app, &second, || NOW + 3).unwrap();

    let committed = ready(&reopened);
    assert!(committed.cursor > advanced);
    assert_eq!(value(store, "SELECT count(*) FROM supervisor_changes"), 0);
    collect_project(&app, &committed, || NOW + 4).unwrap();
    let got = supervisor::signals(&reopened, PROJECT).unwrap();
    let signal = got.iter().find(|s| s.detector == "flow.failed_no_reason").unwrap();
    assert_eq!((signal.measure.value, signal.count), (3.0, 1));
    for id in ["z-first", "a-second", "m-third"] {
        assert!(signal.evidence.contains(&Evidence::Events(id.into())));
    }

    let at = std::cell::Cell::new(NOW + 5);
    let clock = || {
        let current = at.get();
        if current == NOW + 5 {
            failed(store, "after-snapshot");
            at.set(NOW + 6);
        }
        current
    };
    collect_project(&app, &ready(store), clock).unwrap();
    assert_eq!(ready(store).cursor, committed.cursor);
    assert_eq!(ready(store).last_ok, committed.last_ok, "a beat with nothing new stores no heartbeat");
    collect_project(&app, &ready(store), || NOW + 7).unwrap();
    assert!(ready(store).cursor > committed.cursor);
    let got = supervisor::signals(store, PROJECT).unwrap();
    let signal = got.iter().find(|s| s.detector == "flow.failed_no_reason").unwrap();
    assert!(signal.evidence.contains(&Evidence::Events("after-snapshot".into())));
}

#[test]
fn ac217_open_detector_snapshot_does_not_take_the_store_write_turn() {
    let f = Fixture::new("concurrent");
    let store = Arc::new(f.store);
    let (opened, hold) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let reader = store.clone();
    let handle = thread::spawn(move || reader.snapshot(SCHEMA, |tx| {
        assert!(tx.execute("DELETE FROM events", []).is_err());
        opened.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        let seen: i64 = tx.query_row("SELECT count(*) FROM meta WHERE key = 'fixture'", [], |r| r.get(0)).unwrap();
        assert_eq!(seen, 0);
        Ok(())
    }).unwrap());
    hold.recv_timeout(Duration::from_secs(5)).unwrap();
    write(&store, "INSERT INTO meta VALUES ('fixture', 'made while the reader waited')", []);
    release.send(()).unwrap();
    handle.join().unwrap();
}

#[tokio::test]
async fn ac218_points_and_hook_counter_retention() {
    let (_, app) = crate::testutil::app_with_tasks("supervisor-samples");
    let s = &app.tasks;
    write(s, "INSERT INTO tasks (id, number, project, status, severity, rank, owner, created_at, updated_at, title, body)
        VALUES ('work', 1, 'default', 'TODO', 'P2', 0, 'human', ?1, ?1, 'Work', '')", [NOW - 1000]);
    write(s, "INSERT INTO project_members VALUES ('default', 'test-pane', 0)", []);
    write(s, "INSERT INTO run_waits (task, agent_id, project, status, body, at)
        VALUES ('work', 'fixture', 'default', 'TODO', '', ?1)", [NOW - 300]);
    set_enabled(s, PROJECT, true, NOW).unwrap();
    let projects = app.supervisor.read_scopes(s, NOW).unwrap();
    collect_project(&app, &projects[0], || NOW).unwrap();
    assert_eq!(value(s, "SELECT cast(value AS INTEGER) FROM supervisor_points WHERE metric = 'queue_oldest_minutes'"), 5);
    assert_eq!(value(s, "SELECT at FROM supervisor_points WHERE metric = 'queue_waits'"), NOW);
    write(s, "DELETE FROM run_waits WHERE task = 'work'", []);
    collect_project(&app, &ready(s), || NOW + samples::CADENCE - 1).unwrap();
    assert_eq!(value(s, "SELECT count(*) FROM supervisor_points WHERE metric = 'queue_waits'"), 1);
    assert_eq!(value(s, "SELECT count(*) FROM supervisor_points WHERE metric = 'queue_waits_p90'"), 1);

    for event in ["PreToolUse", "PreToolUse", "PostToolUseFailure", "SubagentStart", "SubagentStop", "PreCompact"] {
        app.supervisor.sensors.heard(PROJECT, "test-pane", &json!({"agent":"claude", "session":"counted", "event":event,
            "tool_call_hash":"abcdef1234567890", "tool":"Read: private fixture input", "output":"fixture output"}), NOW);
    }
    app.supervisor.sensors.heard(OTHER, "other-pane", &json!({"agent":"claude", "session":"ignored", "event":"Stop"}), NOW);
    app.supervisor.sensors.heard(PROJECT, "moved-pane", &json!({"agent":"claude", "session":"moved", "event":"Stop"}), NOW);
    let later = NOW + samples::CADENCE;
    let failed_flush = app.supervisor.sensors.take(PROJECT, projects[0].generation);
    drop(failed_flush);
    collect_project(&app, &ready(s), || later).unwrap();
    assert_eq!(value(s, "SELECT sum(count) FROM supervisor_hook_counts WHERE session = 'counted'"), 7);
    assert_eq!(value(s, "SELECT count(*) FROM supervisor_hook_counts WHERE session != 'counted'"), 0);
    assert_eq!(value(s, "SELECT sum(count) FROM supervisor_hook_counts WHERE event IN ('same_call', 'failure', 'compaction')"), 3);
    assert_eq!(value(s, "SELECT count(*) FROM supervisor_points WHERE metric = 'queue_waits'"), 2);
    assert_eq!(value(s, "SELECT cast(value AS INTEGER) FROM supervisor_points WHERE metric = 'queue_waits' AND at > 1800000000"), 0);

    let path = app.cfg.dir.join("kanban.sqlite");
    let before = supervisor::replay(&path, PROJECT, Some(NOW - 1)).unwrap();
    assert!(before.contains("drift.loop: No retained hook counters for this period."));
    let after = supervisor::replay(&path, PROJECT, Some(later)).unwrap();
    assert!(!after.contains("drift.loop: No retained hook counters for this period."));
    let daily = NOW + DAY;
    collect_project(&app, &ready(s), || daily).unwrap();
    assert_eq!(value(s, "SELECT count(*) FROM supervisor_points WHERE metric = 'queue_waits_p90'"), 2);
    collect_project(&app, &ready(s), || NOW + 31 * DAY).unwrap();
    assert_eq!(value(s, "SELECT count(*) FROM supervisor_hook_counts"), 0);
}

// AC-212: a repeat is the same call again; a session running many different commands is busy, not looping.
#[tokio::test]
async fn ac212_drift_loop_counts_the_same_call_not_the_same_tool() {
    let (_, app) = crate::testutil::app_with_tasks("supervisor-same-call");
    let s = &app.tasks;
    write(s, "INSERT INTO project_members VALUES ('default', 'test-pane', 0)", []);
    set_enabled(s, PROJECT, true, NOW - DAY).unwrap();
    let projects = app.supervisor.read_scopes(s, NOW).unwrap();
    let call_in = |session: &str, sub: &str, input: serde_json::Value| {
        let hook = json!({"hook_event_name": "PreToolUse", "session_id": session, "agent_id": sub, "tool_name": "Bash", "tool_input": input});
        let event = crate::cli::hook::event("claude", &hook, "/tmp/tmux-501/terminum,1,0", "%1").unwrap();
        app.supervisor.sensors.heard(PROJECT, "test-pane", &event, NOW - 600);
    };
    let call = |session: &str, input| call_in(session, "", input);
    for n in 0..40 {
        call("busy", json!({"command": format!("cargo test case_{n}"), "description": "Run one case"}));
        call("looping", json!({"command": "cargo test", "description": "Run the tests"}));
    }
    // the same input with its keys in another order is the same call
    call("looping", json!({"description": "Run the tests", "command": "cargo test"}));
    // each thread is compared with itself: two subagents' one `git diff` each is no repeat, while one
    // subagent's same call again counts though the main agent's calls come between
    call_in("threads", "a1", json!({"command": "git diff"}));
    call_in("threads", "b2", json!({"command": "git diff"}));
    for n in 0..3 {
        call_in("threads", "c3", json!({"command": "cargo test"}));
        call("threads", json!({"command": format!("ls part_{n}")}));
    }
    collect_project(&app, &projects[0], || NOW).unwrap();
    assert_eq!(value(s, "SELECT sum(count) FROM supervisor_hook_counts WHERE event = 'tool'"), 89);
    assert_eq!(value(s, "SELECT count(*) FROM supervisor_hook_counts WHERE event = 'same_call' AND session = 'busy'"), 0);
    assert_eq!(value(s, "SELECT sum(count) FROM supervisor_hook_counts WHERE event = 'same_call' AND session = 'looping'"), 40);
    assert_eq!(value(s, "SELECT sum(count) FROM supervisor_hook_counts WHERE event = 'same_call' AND session = 'threads'"), 2);
    let found = supervisor::evaluate(s, PROJECT, NOW, &[Fixture::detector("drift.loop")]).unwrap();
    let fired = found.detectors[0].findings.iter().map(|f| (f.subject_id.as_str(), f.metric)).collect::<Vec<_>>();
    assert_eq!(fired, [("claude/looping", "repeated_tools")], "Bash after Bash with other commands is no repeat");
}

#[test]
fn ac218_queue_growth_uses_only_the_first_available_samples() {
    let f = Fixture::new("queue-trend");
    set_enabled(&f.store, PROJECT, true, NOW).unwrap();
    for (at, value) in [(NOW, 1.0), (NOW + samples::CADENCE, 2.0), (NOW + 2 * samples::CADENCE, 4.0)] {
        f.write("INSERT INTO supervisor_points (project, metric, subject, at, value) VALUES ('default', 'queue_waits', '', ?1, ?2)", (at, value));
    }
    let d = Fixture::detector("flow.queue_growth");
    let earlier = supervisor::evaluate(&f.store, PROJECT, NOW + samples::CADENCE, std::slice::from_ref(&d)).unwrap();
    assert!(earlier.detectors[0].findings.is_empty());
    let current = supervisor::evaluate(&f.store, PROJECT, NOW + 2 * samples::CADENCE, &[d]).unwrap();
    let finding = &current.detectors[0].findings[0];
    assert_eq!(finding.measure.value, 3.0);
    assert_eq!(finding.evidence.len(), 3);
}

#[test]
fn ac218_unobserved_subscription_does_not_clear_its_signal() {
    let f = Fixture::new("partial-limit");
    set_enabled(&f.store, PROJECT, true, NOW).unwrap();
    let reset = NOW + 24 * 3600;
    let insert = |subject, at, value| f.write(
        "INSERT INTO supervisor_points (project, metric, subject, at, value, resets_at)
        VALUES ('default', 'subscription_used', ?1, ?2, ?3, ?4)", (subject, at, value, reset));
    for subject in ["claude/300", "codex/300"] {
        insert(subject, NOW, 20.0);
        insert(subject, NOW + samples::CADENCE, 70.0);
    }
    let rule = Fixture::detector("flow.limit_near");
    let run = |at| supervisor::evaluate(&f.store, PROJECT, at, std::slice::from_ref(&rule))
        .unwrap().record(&f.store).unwrap();
    run(NOW + samples::CADENCE);
    assert_eq!(supervisor::signals(&f.store, PROJECT).unwrap().len(), 2);
    insert("claude/300", NOW + 6 * samples::CADENCE, 10.0);
    insert("claude/300", NOW + 7 * samples::CADENCE, 10.0);
    run(NOW + 7 * samples::CADENCE);
    let found = supervisor::signals(&f.store, PROJECT).unwrap();
    assert_eq!(found[0].state, State::Resolved);
    assert_eq!(found[1].state, State::New);
}

#[tokio::test]
async fn ac219_independent_watchdog_reports_three_misses_once_and_honors_recovery() {
    let (_, app) = crate::testutil::app_with_tasks("supervisor-watch");
    let s = &app.tasks;
    set_enabled(s, PROJECT, true, NOW).unwrap();
    let project = ready(s);
    collect_project(&app, &project, || NOW).unwrap();
    let live = ready(s);
    let mut watchdog = Watchdog::default();
    watchdog.check(s, &app.supervisor.beats, NOW + BEAT).unwrap();
    watchdog.check(s, &app.supervisor.beats, NOW + 2 * BEAT).unwrap();
    assert!(supervisor::signals(s, PROJECT).unwrap().is_empty(), "two missed beats open no incident");
    watchdog.check(s, &app.supervisor.beats, NOW + 3 * BEAT).unwrap();
    watchdog.check(s, &app.supervisor.beats, NOW + 4 * BEAT).unwrap();
    let fault = supervisor::signals(s, PROJECT).unwrap().pop().unwrap();
    assert_eq!((&*fault.detector, fault.level, fault.count), ("self.collector_dead", 3, 1));
    assert_eq!(fault.evidence, [Evidence::SupervisorHeartbeat { project: PROJECT.into(), last_ok: Some(NOW) }]);
    let raised: Option<i64> = s.with(|tx| tx.query_row("SELECT raised_at FROM supervisor_miss_checks
        WHERE project = ?1 AND source = 'watchdog'", [PROJECT], |r| r.get(0)).map_err(sql)).unwrap();
    assert_eq!(raised, Some(NOW + 3 * BEAT), "the delivering watchdog transaction counts as timely");

    assert!(supervisor::signals(s, OTHER).unwrap().is_empty());
    collect_project(&app, &ready(s), || NOW + 3 * BEAT).unwrap();
    report_dead(s, &app.supervisor.beats, &live, live.last_ok, NOW + 3 * BEAT).unwrap();
    assert_eq!(supervisor::signals(s, PROJECT).unwrap()[0].state, State::Resolved);
}

// AC-219: the watchdog's own tick late by about the collector's silence is a stall of the whole process, said
// as runtime.lag; the same collector still silent while the watchdog runs on time is dead.
#[tokio::test]
async fn ac219_a_whole_process_stall_opens_no_incident_a_stuck_collector_does() {
    let (_, app) = crate::testutil::app_with_tasks("supervisor-stall");
    let s = &app.tasks;
    set_enabled(s, PROJECT, true, NOW).unwrap();
    collect_project(&app, &ready(s), || NOW).unwrap();
    let mut watchdog = Watchdog::default();
    watchdog.check(s, &app.supervisor.beats, NOW + 5).unwrap();
    let (logs, guard) = crate::testutil::logs();
    watchdog.check(s, &app.supervisor.beats, NOW + 5 + BEAT + 25).unwrap();
    drop(guard);
    assert!(supervisor::signals(s, PROJECT).unwrap().is_empty(), "a 40 s silence while the watchdog was 25 s late");
    let said = logs.text();
    assert!(said.contains("event=\"runtime.lag\"") && said.contains("source=\"supervisor.watchdog\"")
        && said.contains("ms=25000") && said.contains("silent_s=40"), "{said}");
    watchdog.check(s, &app.supervisor.beats, NOW + 50).unwrap();
    let fault = supervisor::signals(s, PROJECT).unwrap().pop().expect("a collector stuck past three beats is dead");
    assert_eq!((&*fault.detector, fault.level, fault.count), ("self.collector_dead", 3, 1));
}

#[tokio::test]
async fn ac221_attach_replays_distinct_verdicts_seeds_problems_and_retires_disabled_rule() {
    let (root, app) = crate::testutil::app_with_tasks("supervisor-attach");
    let fixture = Fixture::in_path(root.join("state/kanban.sqlite"));
    let store = &app.tasks;
    fixture.write("UPDATE projects SET dir = '' WHERE id = ?1", [PROJECT]);
    fixture.task("history", None, "P2", "DONE", NOW - 7 * WEEK);
    fixture.task("work", None, "P2", "FAILED", NOW - 5 * WEEK);
    for week in 0..=4 {
        for offset in 0..3 {
            fixture.transition("work", NOW - week * WEEK - 60 + offset, "IN PROGRESS", "FAILED");
        }
    }
    let rule = Rule::FailedWithoutReason;
    let name = rule.id();
    let preferences = |mode| serde_json::from_value(json!({
        "detectors": { (name): { "mode": mode, "threshold": { "absolute": 1 } } }
    })).unwrap();
    store.with(|tx| settings::write(tx, PROJECT, 0, preferences("live"), false)).unwrap();
    let past = store.snapshot(SCHEMA, |tx| {
        let detector = settings::read(tx, PROJECT)?.settings.detector(rule);
        let mut past = std::collections::BTreeSet::new();
        replay::visit_history(tx, PROJECT, NOW - 7 * WEEK, NOW, &[detector], |rule, f| {
            past.insert(replay::firing_key(PROJECT, rule, f)?);
            Ok(())
        })?;
        Ok(past)
    }).unwrap();
    assert_eq!(past.len(), 3);
    for (i, firing) in past.iter().enumerate() {
        fixture.write("INSERT INTO supervisor_hold_verdicts VALUES (?1, ?2, ?3, ?4, ?5)",
            (PROJECT, name, firing, NOW - 2 * WEEK, i < 2));
    }
    fixture.write("INSERT INTO supervisor_hold_verdicts VALUES (?1, ?2, ?3, ?4, 0)",
        (OTHER, name, past.first().unwrap(), NOW - 2 * WEEK));
    fixture.write("INSERT INTO supervisor_hold_verdicts VALUES (?1, ?2, 'no-replay-match', ?3, 0)",
        (PROJECT, name, NOW - 2 * WEEK));

    set_enabled(store, PROJECT, true, NOW).unwrap();
    collect_project(&app, &ready(store), || NOW).unwrap();
    let report = || store.snapshot(SCHEMA, |tx| attach::read(tx, PROJECT)).unwrap().unwrap();
    let status = report().status(NOW, true).unwrap();
    let scan = &status["detectors"][name];
    assert_eq!(scan["replay_firings"], 3);
    assert_eq!(scan["holds"]["replay_judged"], 3);
    assert_eq!(scan["holds"]["replay_right"], 2);
    assert_eq!(scan["hold_state"], "eligible");
    assert_eq!(value(store, "SELECT count(*) FROM supervisor_attach_seeds
        JOIN supervisor_signals USING (fingerprint) WHERE detector = 'flow.failed_no_reason'"), 1);
    assert_eq!(report().status(NOW, false).unwrap()["detectors"][name]["hold_state"], "inactive");

    // No collector beat may see the off setting. Its authority is retired in the write transaction.
    store.with(|tx| settings::write(tx, PROJECT, 1, preferences("off"), false)).unwrap();
    store.with(|tx| settings::write(tx, PROJECT, 2, preferences("live"), false)).unwrap();
    store.with(|tx| settings::write(tx, PROJECT, 3, preferences("live"), false)).unwrap();
    collect_project(&app, &ready(store), || NOW + WEEK + 1).unwrap();
    let revised = report().status(NOW + WEEK + 1, true).unwrap();
    assert_eq!(revised["detectors"][name]["mode"], "shadow");
    assert_eq!(revised["detectors"][name]["hold_state"], "inactive");
    assert_eq!(value(store, "SELECT count(*) FROM supervisor_attach_seeds
        JOIN supervisor_signals USING (fingerprint) WHERE detector = 'flow.failed_no_reason'"), 1);
}

#[tokio::test]
async fn ac254_collector_resumes_at_mute_expiry_without_new_events() {
    let (root, app) = crate::testutil::app_with_tasks("supervisor-mute-clock");
    let f = Fixture::in_path(root.join("state/kanban.sqlite"));
    f.task("repeat", Some("Bug"), "P2", "IN PROGRESS", NOW - 2 * WEEK);
    for i in 0..3 {
        f.failed_run("repeat", &format!("failed-{i}"), NOW - 60 + 2 * i);   // a launch apart from the previous FAILED second
    }
    let store = &app.tasks;
    set_enabled(store, PROJECT, true, NOW).unwrap();
    collect_project(&app, &ready(store), || NOW).unwrap();
    let rule = Rule::FailedRepeat;
    let until = NOW + 40;
    let change = json!({"detector":rule.id(),"action":{
        "operation":"mute","mode":"shadow","reason":"Review repeated failures","until":until}});
    store.with(|tx| {
        use supervisor::config_changes as config;
        let replay = config::preview(tx, PROJECT, "test-round", serde_json::from_value(change.clone()).unwrap(), NOW + 1)?;
        let proposal = serde_json::from_value(json!({"change":change,"replay":replay["replay"]})).unwrap();
        let verified = config::verify(tx, PROJECT, "test-round", proposal, NOW + 1)?;
        config::submit(tx, PROJECT, "test-round", verified, NOW + 1)?;
        Ok(())
    }).unwrap();
    let state = || supervisor::signals(store, PROJECT).unwrap().into_iter()
        .find(|s| s.detector == rule.id()).unwrap().state;
    collect_project(&app, &ready(store), || until - 1).unwrap();
    assert_eq!(state(), State::Shadow);
    let before = ready(store);
    collect_project(&app, &before, || until).unwrap();
    assert_eq!(ready(store).cursor, before.cursor);
    assert_eq!(state(), State::New);
}

#[tokio::test]
async fn ac221_integration_switch_rescans_the_attachment_and_a_quiet_beat_keeps_it() {
    let (root, app) = crate::testutil::app_with_tasks("supervisor-rescan");
    let fixture = Fixture::in_path(root.join("state/kanban.sqlite"));
    let store = &app.tasks;
    set_enabled(store, PROJECT, true, NOW).unwrap();
    collect_project(&app, &ready(store), || NOW).unwrap();
    let scanned = || value(store, "SELECT json_extract(attachment, '$.scanned_at') FROM project_supervisor");
    assert_eq!(scanned(), NOW);
    write(store, "UPDATE project_supervisor SET attachment = json_set(attachment, '$.scanned_at', 0)", []);

    // A beat with no scan source writes no attachment: an edit made between scans stays (TERM-841).
    collect_project(&app, &ready(store), || NOW + 20).unwrap();
    assert_eq!(scanned(), 0);
    // Integration's switch is a scan source: the next beat recomputes the attachment from real inputs.
    fixture.integration(true);
    collect_project(&app, &ready(store), || NOW + 40).unwrap();
    assert_eq!(scanned(), NOW + 40);
}

#[tokio::test]
async fn ac218_the_collectors_first_overflowing_sweep_preserves_a_previous_signal() {
    let (_, app) = crate::testutil::app_with_tasks("supervisor-overflow-sweep");
    let store = &app.tasks;
    let preferences = serde_json::from_value(json!({
        "detectors": { (Rule::Subagents.id()): { "mode": "live" } }
    })).unwrap();
    store.with(|tx| settings::write(tx, PROJECT, 0, preferences, false)).unwrap();
    set_enabled(store, PROJECT, true, NOW - 100).unwrap();
    app.supervisor.read_scopes(store, NOW).unwrap();
    write(store, "INSERT INTO project_members VALUES ('default', 'owned', 0)", []);
    write(store, "INSERT INTO supervisor_hook_counts (project, agent, session, at, event, count)
        VALUES (?1, 'claude', 'busy', ?2, 'subagent_start', 20)", (PROJECT, NOW - 5));
    let detector = Fixture::detector(Rule::Subagents.id());
    supervisor::evaluate(store, PROJECT, NOW - 3, &[detector]).unwrap().record(store).unwrap();
    let previous = supervisor::signals(store, PROJECT).unwrap();
    let subject = previous.iter().find(|s| s.detector == Rule::Subagents.id()).unwrap();
    let state = || store.snapshot(SCHEMA, |tx| tx.query_row(
        "SELECT state FROM supervisor_signals WHERE fingerprint = ?1", [&subject.fingerprint],
        |r| r.get::<_, String>(0)).map_err(sql)).unwrap();
    let before = state();
    write(store, "DELETE FROM supervisor_hook_counts WHERE session = 'busy'", []);
    for index in 0..=super::super::sensors::MAX_SESSIONS {
        let event = json!({"agent":"claude","event":"SubagentStart","session":format!("s-{index}")});
        app.supervisor.sensors.heard(PROJECT, "owned", &event, NOW);
    }
    collect_project(&app, &ready(store), || NOW).unwrap();
    assert_eq!(state(), before, "the gap was still pending when the collector opened its snapshot");
    assert_eq!(value(store, "SELECT sum(count) FROM supervisor_hook_overflow"), 1);
    let stored = store.snapshot(SCHEMA, |tx| tx.query_row("SELECT attachment FROM project_supervisor WHERE project = ?1",
        [PROJECT], |r| r.get::<_,String>(0)).map_err(sql)).unwrap();
    assert!(stored.contains(super::super::sensors::INCOMPLETE));
}
