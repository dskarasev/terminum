// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! One run of several tasks (AC-138): what each reads, moves and frees.

use super::*;
use crate::tasks::ops::{self, NewTask};
use crate::tasks::store::{Store, DISPATCHER, HUMAN};

fn store(name: &str) -> Store {
    Store::open(crate::testutil::fresh_dir(name).join("kanban.sqlite"))
}

fn task(tx: &Transaction, title: &str) -> ops::Task {
    ops::create(tx, HUMAN, NewTask { title: title.into(), ..Default::default() }, 1).unwrap()
}

/// A run of `titles` on agent `a`, its prompt taken: its tasks IN PROGRESS, in pane %7.
pub(crate) fn working(tx: &Transaction, a: &str, titles: &[&str]) -> (Run, Vec<ops::Task>) {
    let tasks: Vec<ops::Task> = titles.iter().map(|t| task(tx, t)).collect();
    let keys: Vec<String> = tasks.iter().map(|t| t.key.clone()).collect();
    let id = add(tx, &Run { agent_id: a.into(), agent_name: a.to_uppercase(), kind: "claude".into(), command: "claude".into(), folder: "/w".into(), ..Default::default() }, &keys, Default::default(), 2).unwrap();
    for t in &tasks {
        ops::link(tx, HUMAN, &t.id, Some(&format!("tmux:local:t:%{a}")), 2).unwrap();
    }
    let r = change(tx, &id, |r| { r.state = Phase::Working; r.pane_key = Some(format!("tmux:local:t:%{a}")); }).unwrap();
    crate::dispatcher::move_all(tx, &r, "IN PROGRESS", "The agent took it.").unwrap();
    (by_id(tx, &id).unwrap(), tasks)
}

#[test]
fn ac138_a_run_reads_as_all_its_tasks() {
    store("runs-reads").with(|tx| {
        let (r, t) = working(tx, "a", &["one", "two", "three"]);
        assert_eq!(r.ids, [t[0].id.clone(), t[1].id.clone(), t[2].id.clone()]);
        assert_eq!(r.open, r.ids);
        assert_eq!(r.status, "IN PROGRESS");
        assert_eq!(r.names(), format!("{}, {}, {}", t[0].id, t[1].id, t[2].id));
        for one in &t {
            assert_eq!(last_of(tx, &one.key).unwrap().unwrap().id, r.id, "each task finds its run");
        }
        // one finishes: the others go on, none of the session's rules stands in the way
        ops::move_to(tx, HUMAN, &t[0].id, "DONE", 3)?;
        finished(tx, &t[0].key)?;
        let r = by_id(tx, &r.id)?;
        assert_eq!(r.status, "IN PROGRESS");
        assert_eq!(r.open, [t[1].id.clone(), t[2].id.clone()]);
        assert!(!r.result, "two are yet to give theirs");
        assert!(r.busy());
        // an automatic act leaves what is done
        crate::dispatcher::fail_task(tx, &r, crate::dispatcher::Cause::Interrupted, "It failed.")?;
        assert_eq!(ops::get(tx, &t[0].id)?.status, "DONE");
        assert_eq!(ops::get(tx, &t[1].id)?.status, "FAILED");
        assert_eq!(by_id(tx, &r.id)?.status, "FAILED", "how the last ended");
        // its next run ends before its agent takes it: what was FAILED fails anew by that cause, what is DONE stays (AC-296)
        let cause = |id: &str| Ok::<_, String>(crate::tasks::failure::of(tx, &ops::get(tx, id)?)?.unwrap()["cause"].clone());
        assert_eq!(cause(&t[1].id)?, "interrupted");
        crate::dispatcher::fail_start(tx, &by_id(tx, &r.id)?, crate::dispatcher::Cause::NotStarted, "Session did not start: the folder is gone")?;
        assert_eq!((cause(&t[1].id)?, cause(&t[2].id)?, ops::get(tx, &t[0].id)?.status), (serde_json::json!("not_started"), serde_json::json!("not_started"), "DONE".to_string()));
        Ok(())
    }).unwrap();
}

#[test]
fn ac138_its_result_is_all_of_theirs() {
    store("runs-result").with(|tx| {
        let (r, t) = working(tx, "a", &["one", "two"]);
        finished(tx, &t[0].key)?;
        assert!(!by_id(tx, &r.id)?.result);
        finished(tx, &t[1].key)?;
        assert!(by_id(tx, &r.id)?.result);
        reopened(tx, &t[1].key)?;
        assert!(!by_id(tx, &r.id)?.result, "run again, its result is yet to come");
        Ok(())
    }).unwrap();
}

#[test]
fn ac141_a_run_holds_its_slot_until_it_is_closed_let_go_or_its_agent_is_gone() {
    store("runs-busy").with(|tx| {
        assert!(holding_agent(tx, "a")?.is_none());
        let (r, t) = working(tx, "a", &["one", "two"]);
        assert_eq!(holding_agent(tx, "a")?.map(|b| b.id).as_deref(), Some(r.id.as_str()));
        assert!(holding_agent(tx, "b")?.is_none(), "another agent's slots are its own");
        ops::move_to(tx, HUMAN, &t[0].id, "DONE", 3)?;
        ops::move_to(tx, HUMAN, &t[1].id, "FAILED", 3)?;
        change(tx, &r.id, |r| r.turn_ended = true)?;
        assert!(holding_agent(tx, "a")?.is_some(), "its idle session stays open, and holds it");
        assert!(!by_id(tx, &r.id)?.busy(), "though nothing is left to hold its tasks");
        for state in ["gone", "left", "closed"] {
            change(tx, &r.id, |r| r.state = Phase::of(state).unwrap())?;
            assert!(holding_agent(tx, "a")?.is_none(), "{state}");
        }
        Ok(())
    }).unwrap();
}

#[test]
fn ac138_each_agent_lists_what_its_slots_hold() {
    store("runs-lists").with(|tx| {
        let (one, t) = working(tx, "a", &["one"]);
        let (_, u) = working(tx, "a", &["two"]);
        let lines = &crate::dispatcher::pool::board(tx)?["agents"];
        assert_eq!(lines["a"].as_array().map(Vec::len), Some(2), "a session each: none hides another");
        assert_eq!(lines["a"][0]["tasks"], t[0].id);
        assert_eq!(lines["a"][1]["tasks"], u[0].id);
        assert_eq!(lines["a"][0]["idle"], false);
        assert_eq!(lines["a"][0]["list"], serde_json::json!([{"id": t[0].id, "title": t[0].title, "status": "IN PROGRESS"}]), "its tasks, each a link in its window");
        ops::move_to(tx, HUMAN, &t[0].id, "DONE", 3)?;
        change(tx, &one.id, |r| r.turn_ended = true)?;
        let after = crate::dispatcher::pool::board(tx)?;
        assert_eq!(after["agents"]["a"][0]["idle"], true);
        assert_eq!(after["agents"]["a"][0]["list"][0]["status"], "DONE", "finished, its session still open");
        Ok(())
    }).unwrap();
}

#[test]
fn ac138_closing_its_session_frees_its_slot() {
    store("runs-closed").with(|tx| {
        let (r, _) = working(tx, "a", &["one"]);
        change(tx, &r.id, |r| r.state = Phase::Closed)?;
        assert!(holding_agent(tx, "a")?.is_none());
        assert!(holding(tx, &r.task)?.is_none());
        Ok(())
    }).unwrap();
}

#[test]
fn ac138_giving_up_fails_what_is_open_and_lets_the_window_be() {
    store("runs-give-up").with(|tx| {
        let (r, t) = working(tx, "a", &["one", "two"]);
        ops::move_to(tx, HUMAN, &t[0].id, "DONE", 3)?;
        let after = give_up(tx, &t[1].key)?;
        assert_eq!(after.state, Phase::Left);
        assert_eq!(after.pane_key, r.pane_key, "its window stays");
        assert_eq!(ops::get(tx, &t[0].id)?.status, "DONE", "what is done stays");
        assert_eq!(ops::get(tx, &t[1].id)?.status, "FAILED");
        assert!(holding_agent(tx, "a")?.is_none());
        assert_eq!(give_up(tx, &t[1].key).unwrap_err(), "It has no run to give up.");
        Ok(())
    }).unwrap();
}

#[test]
fn ac138_marks_and_agents_are_each_task_s() {
    store("runs-marks").with(|tx| {
        let (r, t) = working(tx, "a", &["one", "two"]);
        let keys: Vec<&str> = t.iter().map(|x| x.key.as_str()).collect();
        let agents = card_agents(tx, &keys)?;
        assert_eq!(agents[&t[1].key]["name"], "A", "the card stays on it, as the run knew it");
        change(tx, &r.id, |r| r.state = Phase::Starting)?;
        assert_eq!(card_marks(tx, &keys)?[&t[1].key], "starting");
        assert!(card_marks(tx, &[])?.is_empty(), "only the page's");
        change(tx, &r.id, |r| r.state = Phase::Working)?;
        ops::move_to(tx, HUMAN, &t[0].id, "DONE", 3)?;
        finished(tx, &t[0].key)?;
        ops::move_to(tx, HUMAN, &t[1].id, "DONE", 3)?;
        let marks = card_marks(tx, &keys)?;
        assert!(!marks.contains_key(&t[0].key), "it gave its result");
        assert_eq!(marks[&t[1].key], "no_result");
        Ok(())
    }).unwrap();
}

#[test]
fn ac138_its_budget_is_what_they_have_together() {
    store("runs-budget").with(|tx| {
        let (r, t) = working(tx, "a", &["one", "two"]);
        assert_eq!(by_id(tx, &r.id)?.budget, None, "none has one");
        ops::set_budget(tx, HUMAN, &t[0].id, Some(30), 3)?;
        assert_eq!(by_id(tx, &r.id)?.budget, Some(30 * 60), "one without lifts no limit");
        ops::set_budget(tx, HUMAN, &t[1].id, Some(10), 3)?;
        assert_eq!(by_id(tx, &r.id)?.budget, Some(40 * 60));
        ops::set_budget(tx, HUMAN, &t[0].id, None, 4)?;
        assert_eq!(by_id(tx, &r.id)?.budget, Some(10 * 60), "taken off one, the other's holds");
        ops::set_budget(tx, HUMAN, &t[1].id, None, 4)?;
        assert_eq!(by_id(tx, &r.id)?.budget, None);
        Ok(())
    }).unwrap();
}

#[test]
fn ac122_a_stop_heard_while_its_words_were_typed_stands() {
    let mut r = Run { turn_ended: true, budget_used: 60, idle_for: 9, ..Default::default() };
    r.new_work();
    assert!(r.turn_ended, "reserving took it before the typing: what is set now came after");
    assert_eq!((r.budget_used, r.idle_for), (0, 0), "every clock starts anew");
}

#[test]
fn ac113_a_session_s_other_task_is_refused_unless_one_run_gave_both() {
    store("runs-free").with(|tx| {
        let (_, t) = working(tx, "a", &["one", "two"]);
        let key = t[0].session.clone().unwrap_or_else(|| "tmux:local:t:%a".into());
        let other = task(tx, "another");
        ops::link(tx, HUMAN, &other.id, Some(&key), 3)?;
        assert!(ops::move_to(tx, HUMAN, &other.id, "IN PROGRESS", 3).unwrap_err().contains("already works on"));
        Ok(())
    }).unwrap();
}

#[test]
fn ac142_a_run_with_no_task_stands_in_its_project_and_can_be_let_go() {
    store("runs-ad-hoc").with(|tx| {
        tx.execute("INSERT INTO projects (id, name, color, dir, place) VALUES ('api', 'api', 0, '/srv/api', 0)", []).map_err(ops::sql)?;
        let id = add(tx, &Run { agent_id: "a".into(), kind: "claude".into(), command: "claude".into(), folder: "/srv/api".into(), project: "api".into(), ..Default::default() }, &[], Started::of(How::Run), 1)?;
        let r = by_id(tx, &id)?;
        assert!(r.ad_hoc() && r.ids.is_empty() && r.status.is_empty(), "{r:?}");
        assert_eq!(r.project, "api");
        assert_eq!(live(tx)?.len(), 1, "a run with no task never stops the walk's read");
        assert!(holding_agent(tx, "a")?.is_some(), "it holds its slot");
        assert_eq!(let_go(tx, &id)?.state, Phase::Left);
        assert!(holding_agent(tx, "a")?.is_none());
        assert_eq!(let_go(tx, &id).unwrap_err(), "Dispatcher holds that session no more.");
        assert_eq!(last_agent(tx, "api")?.as_deref(), Some("a"), "the last agent of a project, by the run's own");
        Ok(())
    }).unwrap();
}

#[tokio::test]
async fn ac121_a_walk_during_the_opening_of_its_window_does_not_fail_the_run() {
    let (root, mut app) = crate::testutil::app("runs-opening");
    std::sync::Arc::get_mut(&mut app).unwrap().tasks = std::sync::Arc::new(store("runs-opening-store"));
    let id = app.tasks.with(|tx| {
        let t = task(tx, "one");
        add(tx, &Run { agent_id: "a".into(), agent_name: "A".into(), kind: "claude".into(), command: "claude".into(), folder: "/w".into(), ..Default::default() }, &[t.key], Default::default(), 2)
    }).unwrap();
    crate::dispatcher::start::watch(&app, &id);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let r = app.tasks.with(|tx| by_id(tx, &id)).unwrap();
    assert!(r.is_starting() && r.status != "FAILED", "still waiting for its pane: {} {}", r.state.label(), r.status);
    app.tasks.with(|tx| change(tx, &id, |r| r.state = Phase::Closed)).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!app.dispatcher.starting.lock().contains(&id), "the watch ended with the run");
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

/// TERM-35: a run's phase is one of its labels; one the store holds that is none is an error, not a run in a state of its own.
#[test]
fn ac131_a_runs_phase_is_one_it_knows() {
    for (p, l) in PHASES {
        assert_eq!((Phase::of(l), p.label()), (Some(p), l));
    }
    let s = store("runs-phase");
    s.with(|tx| {
        let t = task(tx, "one");
        let id = add(tx, &Run { agent_id: "a".into(), kind: "claude".into(), command: "claude".into(), folder: "/w".into(), ..Default::default() }, &[t.key], Started::of(How::Run), 1)?;
        assert_eq!(by_id(tx, &id)?.state, Phase::Starting);
        tx.execute("UPDATE runs SET state = 'dancing' WHERE id = ?1", [&id]).map_err(ops::sql)?;
        assert!(by_id(tx, &id).is_err_and(|e| e.contains("not known")), "an unknown label");
        Ok(())
    }).unwrap();
}

#[test]
fn ac183_a_run_keeps_who_asked_for_it_and_how() {
    store("runs-started").with(|tx| {
        tx.execute("INSERT INTO users (id, kind, name, role) VALUES ('agent:m', 'agent', 'M', 'agent')", []).map_err(sql)?;
        let t = ops::create(tx, HUMAN, NewTask { title: "one".into(), ..Default::default() }, 1)?;
        let like = Run { agent_id: "a".into(), kind: "claude".into(), command: "claude".into(), folder: "/w".into(), ..Default::default() };
        let kept = |id: &str| tx.query_row("SELECT started_by, started_how FROM runs WHERE id = ?1", [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(sql);
        // a human's ways are the human's; a schedule's firing and Auto-Dispatcher's choice are Dispatcher's, whoever asks
        for (how, by, word) in [(How::Run, HUMAN, "run"), (How::Drop, HUMAN, "drop"), (How::New, HUMAN, "new"), (How::Session, HUMAN, "session"), (How::Schedule, DISPATCHER, "schedule"), (How::Auto, DISPATCHER, "auto")] {
            let id = add(tx, &like, std::slice::from_ref(&t.key), Started::of(how), 2)?;
            assert_eq!(kept(&id)?, (by.to_string(), word.to_string()));
            // a wait keeps its press's way in its words, and reads it back
            assert_eq!(serde_json::from_value::<How>(serde_json::json!(how)).unwrap(), how);
            assert_eq!(serde_json::json!(how), word);
            assert_eq!(how.of_page(), if matches!(how, How::Run | How::Drop | How::New) { how } else { How::Run }, "a page names only a human's way of a task's Run");
        }
        let id = add(tx, &like, std::slice::from_ref(&t.key), Started { by: "agent:m", how: How::Run }, 2)?;
        assert_eq!(kept(&id)?.0, "agent:m", "another user's start is its own");
        // a run older than the record says neither
        tx.execute("INSERT INTO runs (id, agent_id, kind, command, folder, state, project) VALUES ('old', 'a', 'claude', 'claude', '/w', 'closed', 'default')", []).map_err(sql)?;
        assert!(tx.query_row("SELECT started_by IS NULL AND started_how IS NULL FROM runs WHERE id = 'old'", [], |r| r.get::<_, bool>(0)).map_err(sql)?);
        Ok(())
    }).unwrap();
}

#[test]
fn ac187_dispatcher_fails_a_session_s_work_but_never_a_queued_commit() {
    store("runs-queued-stays").with(|tx| {
        let (_, t) = working(tx, "a", &["one", "two", "integration task"]);
        for k in [&t[1].key, &t[2].key] {
            tx.execute("UPDATE tasks SET status = ?1 WHERE id = ?2", (ops::INTEGRATION, k)).map_err(ops::sql)?;
        }
        // only the second's commit is queued; the third stands for a batch's integration task, in no queue
        tx.execute("INSERT INTO integration_entries (task, project, commit_sha, result, author, queued_at) VALUES (?1, ?2, 'abc', 'r', 'h', 3)",
            (&t[1].key, &t[1].project)).map_err(ops::sql)?;
        let r = by_id(tx, &holding_agent(tx, "a")?.expect("its run").id)?;
        crate::dispatcher::fail_task(tx, &r, crate::dispatcher::Cause::Interrupted, "Its window was closed.")?;
        assert_eq!(ops::get(tx, &t[0].id)?.status, "FAILED", "the work in its session is lost with it");
        assert_eq!(ops::get(tx, &t[1].id)?.status, ops::INTEGRATION, "a queued commit lands as any (terminum-integration.md AC-187)");
        assert_eq!(ops::get(tx, &t[2].id)?.status, "FAILED", "a task in no queue moves as any: an integration task's wait for a human is seen");
        crate::dispatcher::move_task(tx, &r, "IN PROGRESS", "Run again.")?;
        assert_eq!(ops::get(tx, &t[1].id)?.status, "IN PROGRESS", "a human's RUN again takes it out of the queue, as before");
        Ok(())
    }).unwrap();
}

// terminum-supervisor.md AC-212: a FAILED move names the run its task failed in, also one already let go
// or past its turn, so a launch later in its second is never taken for that run; a task no run had names none.
#[test]
fn ac212_a_failed_move_names_the_run_it_failed_in() {
    store("runs-failed-names-run").with(|tx| {
        let (r, t) = working(tx, "a", &["held"]);
        let (given_up, g) = working(tx, "b", &["given up"]);
        let alone = task(tx, "alone");
        change(tx, &r.id, |r| r.turn_ended = true)?;
        ops::move_to(tx, HUMAN, &t[0].id, "FAILED", 3)?;
        give_up(tx, &g[0].key)?;
        ops::move_to(tx, HUMAN, &alone.id, "FAILED", 3)?;
        let named = |key: &str| tx.query_row("SELECT json_extract(data, '$.run') FROM events WHERE task = ?1 AND kind = 'move'
            AND json_extract(data, '$.to') = 'FAILED'", [key], |x| x.get::<_, Option<String>>(0)).map_err(ops::sql);
        assert_eq!(named(&t[0].key)?, Some(r.id.clone()), "past its turn");
        assert_eq!(named(&g[0].key)?, Some(given_up.id.clone()), "let go before its task failed");
        assert_eq!(named(&alone.key)?, None);
        Ok(())
    }).unwrap();
}
