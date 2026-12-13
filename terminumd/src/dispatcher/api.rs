// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! RUN's routes (`terminum-dispatcher.md` AC-121, AC-122): what its dialog offers, and the press.

use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::gate::{self, Miss};
use super::runs::{self, How, Phase, Run, Started};
use super::press::{again_words, answers_of, bring_back, facts, way, ways, with_open, Facts, Way};
use super::pool;
use super::recent::{self, Again};
use super::goes_on::{from_shell, resume, went_on};
use super::places::{ad_hoc, launch, linked_panes, local, pane_of, place};
use super::{start, store};
use crate::app::Shared;
use crate::supervisor::experiments;
use crate::tasks::api::{answer, told};
use crate::tasks::ops::{self, Task};
use crate::tasks::store::HUMAN;

#[path = "api_offer.rs"]
mod offer;
pub(super) use offer::{close_idle, no_room, wait_if_full};
#[path = "api_supervisor.rs"]
mod supervisor;
#[path = "api_manager.rs"]
mod manager;
#[path = "api_hold.rs"]
pub(super) mod hold;
pub(crate) use hold::resume as resume_hold;
pub(crate) use supervisor::press_by_supervisor;

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/tasks/{id}/run", get(offer::offer).post(press))
        .route("/api/tasks/{id}/give-up", post(super::letgo::give_up))
        .merge(super::answer::routes())
        .route("/api/task-projects/{id}/session", post(ad_hoc))
        .route("/api/runs/{id}/let-go", post(super::letgo::let_go))
        .merge(super::queue::routes())
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub(super) struct Press {
    agent: Option<String>,
    comment: Option<String>,
    prompt_rev: Option<String>,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    fresh: bool,
    /// the idle run whose window this press closes to make room (AC-141)
    close: Option<String>,
    /// the other tasks of this press (AC-138)
    #[serde(default)]
    also: Vec<String>,
    /// the human agreed to its place in the queue, should there be no room (AC-169)
    #[serde(default)]
    queue: bool,
    /// Auto-Dispatcher's press, no human's (AC-170): never read from a request
    #[serde(skip)]
    auto: bool,
    #[serde(skip)]
    supervisor: Option<crate::roles::Boss>,
    #[serde(skip)]
    pub(super) hold_release: Option<hold::Release>,
    /// the project that picked this task by order, checked again when the press takes a slot
    #[serde(skip)]
    order_project: Option<String>,
    #[serde(skip)]
    prerequisite: Option<super::prerequisite::Pick>,
    /// the project's manager pressed, by its tool (terminum-agents.md AC-179): the user it writes as. Kept with a
    /// wait so its start says the same; never taken from a page's request
    #[serde(default)]
    manager: Option<String>,
    /// A manager deliberately reopens DONE (AC-179), kept with a queued press.
    #[serde(default)]
    manager_reopen: bool,
    /// how it was pressed, kept with its run and with a wait (AC-183); a page's request says only a human's way
    #[serde(default)]
    how: How,
    /// pressed again from its wait (AC-158): it goes only while that wait stands; never read from a request or a kept wait
    #[serde(skip)]
    waited: bool,
    /// a human's reply to a report (terminum-reports.md AC-270): never read from a request
    #[serde(skip)]
    reply: bool,
    /// The draft events the queue already kept. A page cannot supply them.
    #[serde(default)]
    kept_comments: Vec<String>,
    /// the IDs of the tasks its run waited for (AC-210), Dispatcher's own: kept with its wait, never taken from a page's request
    #[serde(default)]
    after: Vec<String>,
    /// the question a human's Answer or Continue with Recommended goes on with as this RUN (AC-285)
    #[serde(default)]
    answer: Option<super::answer::Answered>,
}

impl Press {
    /// The words a first run's agent hears, from the tasks as they stand: refused when they are not what the human
    /// saw, as an agent may have changed a task meanwhile (AC-121).
    pub(super) fn first_words(&self, tx: &rusqlite::Transaction, tasks: &[Task]) -> Result<Facts, String> {
        let mut goes = facts(tx, tasks, self.comment.as_deref().map(str::trim).filter(|c| !c.is_empty()))?;
        // a batch's integration task speaks the project's Prompt with the batch's facts (terminum-integration.md AC-194)
        if self.how == How::Integration {
            goes.integration = crate::integrate::agent::prompt_of(tx, &tasks[0].key)?;
        }
        if self.how == How::Schedule && self.manager.is_none() {
            use super::fire::{run_now_by, Initiator};
            goes.schedule_initiator = Initiator::of(run_now_by(tx, &tasks[0].key)?.as_deref());
        }
        goes.auto = self.auto;
        goes.supervisor = self.supervisor.is_some();
        goes.manager = self.manager.is_some();
        if self.prompt_rev.as_ref().is_some_and(|rev| *rev != goes.rev()) {
            return Err("The task's text changed: look at it again.".to_string());
        }
        Ok(goes)
    }

    /// The resume of a run its tmux server's end cut off (AC-205): no one's new press; who started the run and how stay
    /// its own (AC-183), a manager's start its manager's.
    pub(super) fn resumed(how: How, by: &str) -> Press {
        let manager = (by != HUMAN && by != crate::tasks::store::DISPATCHER).then(|| by.to_string());
        Press { how, manager, auto: how == How::Auto, ..Default::default() }
    }

    /// The press a run that waits for the tasks `ids` goes on with once they are DONE (AC-210): who started the run
    /// and how stay its own (AC-183), and it waits for room in its agent's queue.
    pub(super) fn after(how: How, by: &str, ids: &[String]) -> Press {
        Press { after: ids.to_vec(), queue: true, ..Press::resumed(how, by) }
    }

    /// A press from a wait goes only while the wait stands, read in the transaction that takes the slot: a newer run of
    /// its schedule may have called it off meanwhile (terminum-schedules.md AC-162).
    pub(super) fn still_waits(&self, tx: &rusqlite::Transaction, key: &str) -> Result<(), String> {
        if self.waited && super::waits::of_task(tx, key)?.is_none() {
            return Err(WAIT_GONE.to_string());
        }
        Ok(())
    }

    /// A pick by order only takes a slot while its project still owns the task and allows order starts (AC-170).
    fn order_allows(&self, tx: &rusqlite::Transaction, project: &str) -> Result<bool, String> {
        let Some(selected) = &self.order_project else { return Ok(true) };
        Ok(selected == project && crate::tasks::auto::order_on(tx, selected)?)
    }

    /// Who pressed: the manager's user, else the human.
    fn by(&self) -> &str {
        self.manager.as_deref().unwrap_or(HUMAN)
    }

    /// Who asked for the run it starts, and how (AC-183): a manager's press is its own user's.
    pub(super) fn started(&self) -> Started<'_> {
        match self.supervisor.as_ref().map(|caller| &caller.user).or(self.manager.as_ref()) {
            Some(user) => Started { by: user, how: self.how },
            None => Started::of(self.how),
        }
    }

    /// Keeps the presser's message on each of `tasks`, the first with its files (AC-138, AC-185); a wait kept it when it
    /// began (AC-158), and nothing is kept twice.
    fn keep_on(&self, tx: &rusqlite::Transaction, tasks: &[Task], text: &str, files: &[String]) -> Result<Vec<String>, String> {
        let (event, added) = self.keep(tx, &tasks[0].id, text, files)?;
        let mut events = vec![event];
        for t in &tasks[1..] {
            if self.manager.is_some() {
                events.push(ops::comment_as(tx, self.by(), true, &t.id, text, ops::now())?);
            } else if added {
                events.push(crate::tasks::comments::copy_run_draft(tx, &t.id, text, &events[0], ops::now())?);
            } else if let Some(copy) = crate::tasks::comments::run_draft_copy(tx, &t.key, &events[0])? {
                events.push(copy);
            }
        }
        Ok(events)
    }

    /// Keeps the presser's message on `task`: a human's as theirs, with its files; a manager's as its comment.
    fn keep(&self, tx: &rusqlite::Transaction, task: &str, text: &str, files: &[String]) -> Result<(String, bool), String> {
        match &self.manager {
            None => ops::keep_human_comment(tx, task, text, files, ops::now()),
            Some(user) => ops::comment_as(tx, user, true, task, text, ops::now()).map(|event| (event, true)),
        }
    }
}

/// What a press that would start a process comes to: its run, a wait for a slot (AC-158), or the queue offered,
/// nothing kept (AC-169).
pub(super) enum Next {
    Run(String),
    Kept(Kept),
}

/// A press that started nothing.
pub(super) enum Kept {
    Waits(String),
    Offered(pool::Full),
    DecisionCards(Vec<String>),
}

/// What a press from a wait is refused with when its wait went meanwhile.
pub(super) const WAIT_GONE: &str = "its wait was called off meanwhile.";

/// A kept press, as its route took it, pressed now: a schedule's standing press, or a wait's (AC-158), `waited`, which
/// goes only while the wait stands.
pub(super) async fn press_again(app: &Shared, id: &str, body: Value, waited: bool) -> Result<Value, String> {
    let mut body: Press = serde_json::from_value(body).map_err(|e| format!("its kept press is not readable: {e}"))?;
    body.close = None;
    body.queue = true;                             // a wait, or a schedule's standing press: it waits again
    body.waited = waited;
    pressed(app, id, body).await
}

/// Auto-Dispatcher's press (AC-170). With no room it answers `full` and nothing waits.
pub(super) async fn press_auto(app: &Shared, id: &str, agent: &str, order_project: Option<&str>) -> Result<Value, String> {
    // always a session of its own: a conversation a human's RUN left is never gone on in by its words
    pressed(app, id, Press { agent: Some(agent.to_string()), auto: true, fresh: true, how: How::Auto,
        order_project: order_project.map(str::to_string), ..Default::default() }).await
}

pub(super) async fn press_prerequisite(app: &Shared, pick: super::prerequisite::Pick) -> Result<Value, String> {
    let id = pick.task.id.clone();
    pressed(app, &id, Press { agent: Some(pick.task.agent.clone()), prerequisite: Some(pick), auto: true, fresh: true, how: How::Auto, ..Default::default() }).await
}

/// A red batch's integration task pressed on its project's integration agent (terminum-integration.md AC-194):
/// Dispatcher's own start; with no room it waits in the agent's queue.
pub(crate) async fn press_integration(app: &Shared, id: &str, agent: &str) -> Result<Value, String> {
    pressed(app, id, Press { agent: Some(agent.to_string()), queue: true, how: How::Integration, ..Default::default() }).await
}

/// The press on RUN: a comment is kept whatever follows (AC-122).
async fn press(State(app): State<Shared>, Path(id): Path<String>, Json(mut body): Json<Press>) -> Response {
    body.manager = None;
    body.kept_comments.clear();
    body.after.clear();
    // a page presses for the human alone: it never starts a run as Dispatcher's own (AC-183)
    body.how = body.how.of_page();
    let answered = body.answer.take();
    answer(super::answer::going(&app, &id, answered, pressed(&app, &id, body)).await)
}

/// A human's reply to a report, by its route (terminum-reports.md AC-270): as a human's RUN of the report's task with
/// the reply's fixed words as its message, every check of RUN and its gate holding; with no room it waits for one.
pub(crate) async fn press_reply(app: &Shared, id: &str, words: String) -> Result<Value, String> {
    let (task, said) = (id.to_string(), words.clone());
    let before: i64 = store(app, move |tx| tx.query_row("SELECT coalesce(max(rowid), 0) FROM events", [], |r| r.get(0)).map_err(ops::sql)).await?;
    let done = pressed(app, id, Press { comment: Some(words), queue: true, reply: true, ..Default::default() }).await;
    if done.is_err() {
        // a reply refused after RUN kept its words leaves nothing on its task: no later RUN types it (AC-270)
        store(app, move |tx| tx.execute("DELETE FROM events WHERE task = ?1 AND kind = 'comment' AND author = ?2 AND text = ?3 AND rowid > ?4",
            (ops::key_of(tx, &task)?, crate::tasks::store::HUMAN, said, before)).map(drop).map_err(ops::sql)).await?;
        told(app, id);
    }
    done
}

/// Why a reply does not go on: its conversation is gone, or its task would take others with it.
const REPLY_ALONE: &str = "This reply would start a new session or take other tasks with it: answer in the task's window, with RUN.";

/// The manager's press, by its run_task (terminum-agents.md AC-179): as a human's, its words said to be the manager's.
pub(crate) async fn press_by_manager(app: &Shared, id: &str, user: &str, agent: Option<String>, comment: Option<String>, (fresh, queue, reopen): (bool, bool, bool)) -> Result<Value, String> {
    pressed(app, id, Press { agent, comment, fresh, queue, manager: Some(user.to_string()), manager_reopen: reopen, ..Default::default() }).await
}

async fn pressed(app: &Shared, id: &str, body: Press) -> Result<Value, String> {
    let comment = body.comment.as_deref().map(str::trim).filter(|c| !c.is_empty()).map(str::to_string);
    if comment.as_deref().is_some_and(gate::has_stray) {
        return Err("The message has control or invisible characters.".to_string());
    }
    let (wanted, said, attached, fresh, also, agent) = (id.to_string(), comment.clone(), body.files.clone(), body.fresh, body.also.clone(), body.agent.clone());
    let pane = linked_panes(app, &wanted, &also).await;
    let (a, mut kept) = (app.clone(), body);
    let (tasks, prepared, kept, show_comment) = store(app, move |tx| {
        kept.manager_allows(tx, &wanted)?;
        let (tasks, w, _) = ways(tx, &wanted, &also, agent.as_deref(), fresh, &pane)?;
        supervisor::check(tx, &kept, &tasks)?;
        // a reply goes on in its report's conversation alone, never a fresh or grouped start, and a refused one keeps
        // nothing (terminum-reports.md AC-270)
        let w = if kept.reply && (tasks.len() > 1 || matches!(w, Ok(Way::First | Way::Anew(_)))) { Err(REPLY_ALONE.to_string()) } else { w };
        // A start from scratch keeps its draft where it starts. A continuation or a refusal keeps it here.
        if !matches!(w, Ok(Way::First)) && !(kept.reply && w.is_err()) && let Some(c) = &said && kept.kept_comments.is_empty() {
            kept.kept_comments = if kept.waited {
                let wait = super::waits::of_task(tx, &tasks[0].key)?.ok_or(WAIT_GONE)?;
                if kept.manager.is_none() { recent::legacy_drafts(tx, &tasks, c, wait.at)? } else { Vec::new() }
            } else {
                kept.keep_on(tx, &tasks, c, &attached)?
            };
        }
        let show_comment = said.is_some() && !matches!(w, Ok(Way::First));
        let prepared = w.and_then(|way| {
            // A grouped Run and a Run on any of its tasks must not prepare overlapping prompts.
            let keys = tasks.iter().map(|t| format!("task:{}", t.key)).chain(way.run_id().map(|id| format!("run:{id}")));
            let held = keys.map(|key| super::Held::take(&a, |d| &d.pressing, &key).ok_or(super::prerequisite::PREPARING)).collect::<Result<Vec<_>, _>>()?;
            let again = continuation(tx, &way, &tasks, &kept, said.as_deref())?;
            Ok((way, again, held))
        });
        Ok((tasks, prepared, kept, show_comment))
    }).await?;
    if show_comment {
        told(app, id);
    }
    let (way, again, _held) = prepared?;
    match way {
        Way::First => first_run(app, &tasks, kept, comment).await,
        Way::Live(r) => {
            let (server, pane) = pane_of(app, &r)?;
            // the walk may not have read yet that its agent ended
            if start::exit_of(&server, &pane).await.is_some() {
                // with no conversation its next press is a first run's, the words shown (AC-122)
                if start::resume_command(&r).is_err() {
                    return Err("Its agent has just ended: run it again.".to_string());
                }
                return from_shell(app, &r, &server, &pane, again, &tasks, kept).await;
            }
            // its turn is taken for the words about to be typed, so nothing reads it idle meanwhile; no limit stops it:
            // it starts no process (AC-141)
            let (id, asked, phase) = (r.id.clone(), std::time::Instant::now(), r.state);
            let task = tasks[0].id.clone();
            let kept = store(app, move |tx| {
                kept.manager_allows(tx, &task)?;
                let mut now = runs::by_id(tx, &id)?;
                if now.state != phase || !now.turn_ended {
                    return Err("The session is working or changed while Run was being prepared.".to_string());
                }
                now.turn_ended = false;
                runs::save(tx, &now)?;
                Ok(kept)
            }).await?;
            let r = Run { turn_ended: true, ..r };
            if let Err(miss) = gate::deliver(app, &r, &server, &pane, &again.words, false).await {
                // what it was, unless a human's prompt came meanwhile: its turn is theirs (a Stop says it ended)
                if !app.inputs.human_since(&server.key(&pane), asked) {
                    let (id, was) = (r.id.clone(), r.turn_ended);
                    let _ = store(app, move |tx| runs::change(tx, &id, |now| now.turn_ended = was).map(drop)).await;
                }
                return Err(match miss {
                    Miss::NotEmpty(_) => "The session is not at an empty input box: answer there first".to_string(),
                    Miss::Other(why) => format!("Not delivered: {why}"),
                });
            }
            went_on(app, &r, &tasks, kept.manager.is_some(), again.through).await
        }
        Way::Shell(r) | Way::Anew(r) => {
            let (server, pane) = pane_of(app, &r)?;
            from_shell(app, &r, &server, &pane, again, &tasks, kept).await
        }
        Way::Resume(r) => resume(app, r, &tasks, again, kept).await,
    }
}

/// Prepare a continuation and its exact cutoff in the transaction that keeps the draft.
fn continuation(tx: &rusqlite::Transaction, way: &Way, tasks: &[Task], press: &Press, draft: Option<&str>) -> Result<Again, String> {
    if matches!(way, Way::First) {
        return Ok(String::new().into());
    }
    if matches!(way, Way::Anew(_)) {
        return Ok(Again { words: press.first_words(tx, tasks)?.prompt(draft), through: recent::through(tx, tasks)? });
    }
    let asked = matches!(way, Way::Live(r) | Way::Shell(r) | Way::Resume(r) if r.asked);
    let id = &tasks[0].id;
    // Dispatcher goes on after a prerequisite wait in fixed words with the task IDs alone (AC-210).
    if !press.after.is_empty() {
        return Ok(with_open(super::after::go_on(id, &press.after), tasks).into());
    }
    if !press.how.automatic() && press.manager.is_none() {
        let saved = recent::saved(tx, tasks, &press.kept_comments, asked)?;
        let words = saved.words(id, &ops::user_name(tx, press.by())?, draft)?;
        return Ok(Again { words: with_open(words, tasks), through: recent::through(tx, tasks)? });
    }
    let mut answers = if asked { answers_of(tx, tasks)? } else { None };
    if let (Some(a), Some(c), true) = (&mut answers, draft, press.manager.is_some()) {
        a.push(c.to_string());
    }
    // A later red round goes on in the integration task's own words (terminum-integration.md AC-194).
    if press.how == How::Integration && let Some(words) = crate::integrate::agent::red_again(tx, &tasks[0].key, &crate::config::tm_home(), answers.as_deref())? {
        return Ok(words.into());
    }
    let words = with_open(again_words(id, &ops::user_name(tx, press.by())?, draft, answers.as_deref(), press.manager.is_some()), tasks);
    Ok(words.into())
}

async fn first_run(app: &Shared, tasks: &[Task], kept: Press, comment: Option<String>) -> Result<Value, String> {
    let t = &tasks[0];
    let (all, said, attached, closing) = (tasks.to_vec(), comment, kept.files.clone(), kept.close.is_some());
    let (a, host, dir, server) = place(app, &t.project, kept.agent.clone()).await?;
    if kept.how == How::Integration {   // its worktree is this Mac's (terminum-dispatcher.md AC-291)
        local(host.as_deref(), || format!("{}: {}", a.name, crate::tasks::integration::AGENT_ON_THIS_MAC))?;
    }
    // a batch's integration task runs in a worktree of its own at the candidate, never the project's folder (AC-194)
    let dir = if kept.how == How::Integration {
        let key = t.key.clone();
        store(app, move |tx| crate::integrate::agent::tree_of_task(tx, &key)).await?.unwrap_or(dir)
    } else {
        dir
    };
    if let Some(holder) = &kept.close {
        close_idle(app, holder, &tasks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>().join(", ")).await?;
    }
    let (ag, f, project, at) = (a.clone(), dir.clone(), t.project.clone(), app.clone());
    let next = store(app, move |tx| {
        let now: Vec<Task> = all.iter().map(|t| ops::get(tx, &t.id)).collect::<Result<_, _>>()?;
        kept.manager_allows(tx, &now[0].id)?;
        if let Some(pick) = &kept.prerequisite && !pick.admits(tx, &now, ops::now())? { return Ok(None); }
        supervisor::check_family(tx, &kept, &now)?;
        if let Some(card) = supervisor::divert(tx, &kept, &now)? { return Ok(Some(Next::Kept(card))); }
        let release_actor = kept.hold_release.as_ref().map(|r| r.check(tx, &now)).transpose()?;
        supervisor::check(tx, &kept, &now)?;
        if !kept.order_allows(tx, &now[0].project)? {
            return Ok(None);
        }
        kept.still_waits(tx, &now[0].key)?;
        for t in &now {
            way(t, runs::last_of(tx, &t.key)?, true, &|k| at.tmux.pane_state(k))?;
        }
        if kept.auto && kept.supervisor.is_none() && kept.how == How::Auto {
            let setting = crate::tasks::auto::setting(tx, &now[0].project)?;
            for task in &now {
                if experiments::measured(tx, &task.key)? &&
                    (now.len() != 1 || !experiments::allowed(tx, &task.project, &task.key, ops::now())?) {
                    return Ok(None);
                }
                if crate::supervisor::task_policy::fix_task(tx, &task.key)? {
                    return Err(crate::supervisor::task_policy::fix_task_words(&task.id));
                }
                if !crate::supervisor::task_policy::check_marked(tx, task, setting.supervisor_tasks)? {
                    return Err(format!("{} is excluded by Auto-Dispatcher's Supervisor task setting.", task.id));
                }
            }
        }
        let goes = kept.first_words(tx, &now)?;
        // the one check that counts: in the transaction that takes the slots; a press that closed a holder
        // for its room does not wait (AC-141)
        if closing && let Some(full) = pool::check_for(tx, &ag, &project, (now.len() == 1).then_some(now[0].key.as_str()), None)? {
            return Err(full.words);
        }
        if let Some(kept) = wait_if_full(tx, &ag, &project, (&now[0], now.len() == 1), None, (&kept, said.as_deref(), &attached))? {
            return Ok(Some(Next::Kept(kept)));
        }
        let prompt = goes.prompt(said.as_deref());
        if let Some(c) = &said && !kept.waited {
            kept.keep_on(tx, &now, c, &attached)?;
        }
        for t in &now {
            bring_back(tx, &t.id)?;
        }
        // one live run a task: an older one's window stays the human's, untouched (Run from scratch)
        let keys: Vec<String> = now.iter().map(|t| t.key.clone()).collect();
        for t in &now {
            if let Some(old) = runs::last_of(tx, &t.key)?.filter(|r| !r.is_over() && r.pane_key == t.session) {
                runs::change(tx, &old.id, |r| r.state = Phase::Left)?;
            }
        }
        super::waits::remove(tx, &keys[0])?;
        let at = ops::now();
        let run = runs::add(tx, &Run::of(&ag, host, f, project, Some(prompt)), &keys, kept.started_as(release_actor.as_deref()), at)?;
        if kept.auto && kept.how == How::Auto { experiments::started(tx, &keys[0], at)?; }
        recent::stage(tx, &run, &recent::through(tx, &now)?)?;
        if let Some(pick) = &kept.prerequisite { pick.record(tx, at)?; }
        supervisor::record(tx, &kept, &now, &run)?;
        hold::admitted(tx, &kept, &now, release_actor.as_deref(), &run)?;
        if !kept.auto && kept.how != How::Integration {
            for task in &now {
                ops::log(tx, &task.key, kept.by(), "why", "Requested a run.", None, ops::now())?;
            }
        }
        Ok(Some(Next::Run(run)))
    }).await?;
    let run = match next {
        Some(Next::Run(run)) => run,
        Some(Next::Kept(kept)) => return Ok(kept.answer(app, t)),
        None => return Ok(json!({})),
    };
    let ids: Vec<String> = tasks.iter().map(|t| t.id.clone()).collect();
    launch(app, &run, &server, &t.project, &dir, &a, &ids).await?;
    for id in &ids {
        told(app, id);
    }
    Ok(json!({"run": run}))
}

#[cfg(test)]
#[path = "api_wait_tests.rs"]
mod wait_tests;
#[cfg(test)]
#[path = "api_manager_tests.rs"]
mod manager_tests;
