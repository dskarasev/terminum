// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! Which sessions Dispatcher is about to close, and when, for their rows in the session list (AC-299): what
//! AC-125's wait has left, by the clocks the walk keeps.

use std::collections::BTreeMap;

use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use rusqlite::Transaction;
use serde::Serialize;
use serde_json::Value;

use super::{plan, runs};
use crate::app::Shared;

/// The closing sessions as last read, by pane key: what the list's rows say.
#[derive(Default)]
pub struct Held {
    rows: Mutex<BTreeMap<String, Closing>>,
    /// a read is asked for and has not begun: a burst of changes costs one
    asked: AtomicBool,
    /// one read at a time: an older one never stands over a newer
    turn: tokio::sync::Mutex<()>,
}

/// A session whose run's tasks are over, kept until its wait ends.
#[derive(Serialize, PartialEq, Debug)]
pub struct Closing {
    /// its run's tasks
    pub tasks: Vec<String>,
    /// when the wait ends, or ended, in seconds since the epoch, by the last walk: it stands still from walk to
    /// walk while the wait runs and once it is over; none while someone reads the session: the wait starts when
    /// they leave
    pub at: Option<i64>,
    /// the whole wait, in seconds
    pub wait: i64,
}

/// The sessions a walk would close once their wait ends, by pane key: a run with tasks, each DONE or FAILED,
/// its session holding no other open task; `watched` says whether a page in sight and in front shows a pane.
pub fn read(tx: &Transaction, watched: &dyn Fn(&str) -> bool) -> Result<BTreeMap<String, Closing>, String> {
    let (wait, scale, mut all) = (super::close_after(), super::scale(), BTreeMap::new());
    for r in runs::live(tx)? {
        let Some(key) = r.pane_key.clone() else { continue };
        if r.is_starting() || !plan::finished(&r.status) || runs::others_open(tx, &key, &r.task)? {
            continue;
        }
        let at = (!watched(&key)).then(|| r.last_walk + plan::close_left(&r) / scale);
        all.insert(key, Closing { tasks: r.ids, at, wait: wait / scale });
    }
    Ok(all)
}

/// Reads them again, off the async workers and with no writer's turn; the list is read again when they changed.
/// A read that fails leaves the last ones: the next walk reads anew.
pub async fn refresh(app: &Shared) {
    let closing = &app.dispatcher.closing;
    let _turn = closing.turn.lock().await;
    closing.asked.store(false, Ordering::Release);
    let a = app.clone();
    let Ok(read) = crate::tasks::api::snapshot(app, move |tx| read(tx, &|key| a.pages.watched(key))).await else { return };
    let mut held = closing.rows.lock();
    if *held != read {
        *held = read;
        app.dirty.notify_one();
    }
}

/// A task changed: its session may be closing from now on, or no more (a run again), before the next walk.
pub fn read_later(app: &Shared) {
    if app.dispatcher.closing.asked.swap(true, Ordering::AcqRel) {
        return;                                        // a read yet to begin sees this change too
    }
    let a = app.clone();
    tokio::spawn(async move { refresh(&a).await });
}

/// The list's rows of closing sessions say so (AC-299): `closing`, its tasks and its wait's end.
pub fn mark(app: &Shared, groups: &mut [Value]) {
    let held = app.dispatcher.closing.rows.lock();
    for it in groups.iter_mut().flat_map(|g| g["items"].as_array_mut().into_iter().flatten()) {
        let closing = it["id"].as_str().and_then(|key| held.get(key)).map(|c| serde_json::json!(c));
        let Some(o) = it.as_object_mut() else { continue };
        match closing {
            Some(c) => { o.insert("closing".into(), c); }
            None => { o.remove("closing"); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::ops::{self, NewTask};
    use crate::tasks::store::{Store, HUMAN};

    const PANE: &str = "tmux:local:t:%7";

    /// A run of a task in `PANE`, working; its task and its run's ID.
    fn working(tx: &Transaction) -> (ops::Task, String) {
        let (r, mut tasks) = runs::tests::working(tx, "7", &["one"]);
        (tasks.remove(0), r.id)
    }

    #[test]
    fn ac299_a_session_is_closing_once_its_run_s_tasks_are_over_until_the_wait_s_end() {
        Store::open(crate::testutil::fresh_dir("closing").join("kanban.sqlite")).with(|tx| {
            let (t, id) = working(tx);
            let nobody = |_: &str| false;
            assert!(read(tx, &nobody)?.is_empty(), "IN PROGRESS: nothing closes");
            ops::move_to(tx, HUMAN, &t.id, "DONE", 3)?;
            runs::change(tx, &id, |r| { r.last_walk = 1000; r.closing_for = 60; })?;
            let wait = crate::dispatcher::plan::CLOSE;
            assert_eq!(read(tx, &nobody)?, BTreeMap::from([(PANE.to_string(), Closing { tasks: vec![t.id.clone()], at: Some(1000 + wait - 60), wait })]));
            // the next walk adds what passed: the end stands where it was
            runs::change(tx, &id, |r| { r.last_walk = 1030; r.closing_for = 90; })?;
            assert_eq!(read(tx, &nobody)?[PANE].at, Some(1000 + wait - 60));
            // activity starts the wait again
            runs::change(tx, &id, |r| { r.last_walk = 1060; r.closing_for = 0; })?;
            assert_eq!(read(tx, &nobody)?[PANE].at, Some(1060 + wait));
            // past its end and still open (its agent not idle, a draft in its box): the end is behind, and stands
            runs::change(tx, &id, |r| { r.last_walk = 2000; r.closing_for = wait + 45; })?;
            assert_eq!(read(tx, &nobody)?[PANE].at, Some(1955));
            runs::change(tx, &id, |r| { r.last_walk = 2030; r.closing_for = wait + 75; })?;
            assert_eq!(read(tx, &nobody)?[PANE].at, Some(1955), "no walk moves it: the list is not told again");
            assert_eq!(read(tx, &|key| key == PANE)?[PANE].at, None, "someone reads it: the wait has not begun");
            // FAILED closes as DONE does
            ops::move_to(tx, HUMAN, &t.id, "FAILED", 4)?;
            assert_eq!(read(tx, &nobody)?[PANE].tasks, std::slice::from_ref(&t.id));
            // another open task taken in the session keeps it
            let other = ops::create(tx, HUMAN, NewTask { title: "two".into(), session: Some(PANE.into()), ..Default::default() }, 5)?;
            assert!(read(tx, &nobody)?.is_empty());
            ops::move_to(tx, HUMAN, &other.id, "DONE", 6)?;
            assert!(read(tx, &nobody)?.contains_key(PANE));
            // closed, or left to a human's program: Dispatcher's no more
            runs::change(tx, &id, |r| r.state = runs::Phase::Left)?;
            assert!(read(tx, &nobody)?.is_empty());
            Ok(())
        }).unwrap();
    }

    #[tokio::test]
    async fn ac299_the_list_s_rows_say_which_sessions_close_and_the_list_is_read_again_when_that_changes() {
        let (root, mut app) = crate::testutil::app("closing-rows");
        std::sync::Arc::get_mut(&mut app).unwrap().tasks = std::sync::Arc::new(Store::open(root.join("kanban.sqlite")));
        let (t, id) = app.tasks.with(|tx| Ok(working(tx))).unwrap();
        let rows = |app: &Shared| {
            let mut groups = vec![serde_json::json!({"items": [{"id": PANE, "closing": {"tasks": []}}, {"id": "tmux:local:t:%8"}]})];
            mark(app, &mut groups);
            groups[0]["items"].clone()
        };
        let asked = |app: &Shared| futures_util::FutureExt::now_or_never(app.dirty.notified()).is_some();
        refresh(&app).await;
        assert_eq!(rows(&app), serde_json::json!([{"id": PANE}, {"id": "tmux:local:t:%8"}]), "at work: a row that said so says it no more");
        assert!(!asked(&app), "nothing changed: the list stands");
        app.tasks.with(|tx| { ops::move_to(tx, HUMAN, &t.id, "DONE", 3)?; runs::change(tx, &id, |r| r.last_walk = 1000).map(drop) }).unwrap();
        refresh(&app).await;
        let wait = crate::dispatcher::plan::CLOSE;
        assert_eq!(rows(&app), serde_json::json!([{"id": PANE, "closing": {"tasks": [t.id], "at": 1000 + wait, "wait": wait}}, {"id": "tmux:local:t:%8"}]));
        assert!(asked(&app), "the list is read again");
        refresh(&app).await;
        assert!(!asked(&app), "the same again asks for nothing");
    }

    #[test]
    fn ac299_a_session_with_no_task_is_never_closing() {
        Store::open(crate::testutil::fresh_dir("closing-adhoc").join("kanban.sqlite")).with(|tx| {
            let like = runs::Run { agent_id: "a".into(), kind: "claude".into(), command: "claude".into(), folder: "/w".into(), ..Default::default() };
            let id = runs::add(tx, &like, &[], Default::default(), 2)?;
            runs::change(tx, &id, |r| { r.state = runs::Phase::Working; r.pane_key = Some(PANE.into()); })?;
            assert!(read(tx, &|_| false)?.is_empty(), "+ Session's stays until its human closes it");
            Ok(())
        }).unwrap();
    }
}
