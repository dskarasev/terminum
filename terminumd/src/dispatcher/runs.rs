// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! Dispatcher's runs in the store (`terminum-dispatcher.md` §9): every fact a restart needs.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, Row, Transaction};

use crate::tasks::ops::{self, rows, sql};

/// Where a run stands (terminum-dispatcher.md §9), kept as its label: a label the store holds that is none of these is an
/// error, not a run in some state of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// its window opens, its agent starts
    #[default]
    Starting,
    /// its agent asks something before its box shows (a trust dialog)
    Asking,
    /// its first prompt was typed, its hook not heard yet
    Typed,
    Working,
    /// a limit's End was decided and not yet done: done again after a restart, called off by new work or Give up (AC-126)
    Ending,
    /// its agent ended; the window stays its until it is closed
    Gone,
    Closed,
    /// Dispatcher let go of it: given up, or a window it could not close
    Left,
}

const PHASES: [(Phase, &str); 8] = [(Phase::Starting, "starting"), (Phase::Asking, "asking"), (Phase::Typed, "typed"), (Phase::Working, "working"),
    (Phase::Ending, "ending"), (Phase::Gone, "gone"), (Phase::Closed, "closed"), (Phase::Left, "left")];

impl Phase {
    pub fn label(self) -> &'static str {
        PHASES.iter().find(|(p, _)| *p == self).map_or("", |(_, l)| l)
    }

    pub fn of(label: &str) -> Option<Phase> {
        PHASES.iter().find(|(_, l)| *l == label).map(|(p, _)| *p)
    }
}

impl rusqlite::types::FromSql for Phase {
    fn column_result(v: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Phase> {
        let label = v.as_str()?;
        Phase::of(label).ok_or_else(|| rusqlite::types::FromSqlError::Other(format!("a run's phase is not known: {label:?}").into()))
    }
}

impl rusqlite::ToSql for Phase {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        Ok(self.label().into())
    }
}

impl serde::Serialize for Phase {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.label())
    }
}

/// How a run was asked for (AC-183): the words the store keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum How {
    /// the Run key of RUN's window
    #[default]
    Run,
    /// a card dropped on an agent, then RUN's window
    Drop,
    /// Run in the new-task window
    New,
    /// + Session
    Session,
    /// a schedule's firing
    Schedule,
    /// Auto-Dispatcher's round, or the task a round chose
    Auto,
    /// a red batch's integration task, on its project's integration agent (terminum-integration.md AC-194)
    Integration,
    /// An investigation of a Supervisor signal (terminum-supervisor.md AC-233).
    Supervisor,
}

const HOWS: [(How, &str); 8] = [(How::Run, "run"), (How::Drop, "drop"), (How::New, "new"), (How::Session, "session"), (How::Schedule, "schedule"), (How::Auto, "auto"), (How::Integration, "integration"), (How::Supervisor, "supervisor")];

impl How {
    pub fn word(self) -> &'static str {
        HOWS.iter().find(|(h, _)| *h == self).map_or("", |(_, w)| w)
    }

    /// The way the store keeps as `word`.
    pub fn of_word(word: &str) -> Option<How> {
        HOWS.iter().find(|(_, w)| *w == word).map(|(h, _)| *h)
    }

    /// Dispatcher's own start, no user's.
    pub fn automatic(self) -> bool {
        matches!(self, How::Schedule | How::Auto | How::Integration)
    }

    /// The way a page's press may name, else the Run key's: only terminumd says another.
    pub fn of_page(self) -> How {
        if matches!(self, How::Run | How::Drop | How::New) { self } else { How::Run }
    }
}

impl rusqlite::ToSql for How {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        Ok(self.word().into())
    }
}

impl serde::Serialize for How {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.word())
    }
}

impl<'de> serde::Deserialize<'de> for How {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<How, D::Error> {
        let word = String::deserialize(d)?;
        How::of_word(&word).ok_or_else(|| serde::de::Error::custom(format!("a run's way is not known: {word:?}")))
    }
}

/// Who asked for a run, a user's ID, and how (AC-183).
#[derive(Clone, Copy)]
pub struct Started<'a> {
    pub by: &'a str,
    pub how: How,
}

impl Default for Started<'static> {
    /// The human's Run key.
    fn default() -> Self {
        Started::of(How::Run)
    }
}

impl Started<'static> {
    /// By `how` alone: the human's way is the human's, an automatic one Dispatcher's.
    pub fn of(how: How) -> Self {
        Started { by: if how.automatic() { crate::tasks::store::DISPATCHER } else { crate::tasks::store::HUMAN }, how }
    }
}

/// One RUN: its tasks, what they stand at together, and their project (AC-138).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub id: String,
    /// the task it started from, where what concerns none in particular is said; empty: + Session's, for all its life (AC-142)
    pub task: String,
    /// its tasks' IDs
    pub ids: Vec<String>,
    /// those not DONE or FAILED
    pub open: Vec<String>,
    /// IN PROGRESS, WAIT FOR HUMAN, TODO or INTEGRATION while any is, in that order; else how the last ended
    pub status: String,
    pub project: String,
    /// the time budgets its tasks have, together: one without adds nothing and lifts no limit
    pub budget: Option<i64>,
    pub agent_id: String,
    pub agent_name: String,
    pub agent_color: i64,
    pub kind: String,
    pub command: String,
    pub host: Option<String>,
    pub folder: String,
    pub pane_key: Option<String>,
    pub agent_session: Option<String>,
    pub state: Phase,
    /// The first prompt awaiting its hook's acknowledgment, also while a task tool has accepted the work.
    pub prompt: Option<String>,
    pub turn_ended: bool,
    pub open_tools: i64,
    pub idle_for: i64,
    pub waited_for: i64,
    pub closing_for: i64,
    pub budget_used: i64,
    /// requests for a result that went this run (AC-123)
    pub nudged: i64,
    pub nudge_turn: bool,
    pub warned: bool,
    pub wait_moved: bool,
    pub result: bool,
    pub again_said: bool,
    pub close_tried: bool,
    pub memory_warned: bool,
    /// its agent asked a human itself (ask_human, move_task): RUN resumes it (AC-157)
    pub asked: bool,
    pub last_walk: i64,
    /// the identity of the tmux server a walk last saw its pane in, marked (AC-205)
    pub server_id: Option<String>,
}

impl Run {
    /// Its pane's server and pane, while its key resolves.
    pub(super) fn place(&self, app: &crate::app::Shared) -> Option<(std::sync::Arc<crate::tmux::Server>, String)> {
        self.pane_key.as_deref().and_then(|k| app.tmux.resolve(k))
    }

    /// Before its prompt is taken: its start is being watched.
    pub fn is_starting(&self) -> bool {
        matches!(self.state, Phase::Starting | Phase::Asking | Phase::Typed)
    }

    /// Dispatcher no longer touches it.
    pub fn is_over(&self) -> bool {
        matches!(self.state, Phase::Closed | Phase::Left)
    }

    /// Its run still holds its tasks (AC-138): starting, a task open, or still in a turn after its last.
    pub fn busy(&self) -> bool {
        !self.ad_hoc() && !self.is_over() && (self.is_starting() || !self.open.is_empty() || (self.state == Phase::Working && !self.turn_ended))
    }

    /// A run about to start `agent` in a project's place, nothing of it yet (AC-140, AC-141).
    pub fn of(agent: &crate::tasks::agents::Agent, host: Option<String>, folder: String, project: String, prompt: Option<String>) -> Run {
        Run { agent_id: agent.id.clone(), agent_name: agent.name.clone(), agent_color: agent.color, kind: agent.kind.clone(), command: agent.line.clone(), host, folder, project, prompt, ..Default::default() }
    }

    /// + Session's: no task, no prompt; Dispatcher only watches it (AC-142).
    pub fn ad_hoc(&self) -> bool {
        self.task.is_empty()
    }

    /// Its pane's session is its project's manager: + Session's, while Dispatcher holds it (terminum-agents.md AC-174).
    pub fn manages(&self) -> bool {
        self.ad_hoc() && self.holds_slot()
    }

    /// Its agent's session is retained (AC-141): until closed, let go or gone; pool excludes INTEGRATION waits (AC-169).
    pub fn holds_slot(&self) -> bool {
        !self.is_over() && self.state != Phase::Gone
    }

    /// What it is about now: its tasks still open, else all.
    pub fn targets(&self) -> &[String] {
        if self.open.is_empty() { &self.ids } else { &self.open }
    }

    /// Those, in words to its agent or a person.
    pub fn names(&self) -> String {
        self.targets().join(", ")
    }

    /// A turn of its agent starts: no tool of the turn before is open.
    pub fn turn_starts(&mut self) {
        self.turn_ended = false;
        self.open_tools = 0;
    }

    /// Its agent's turn is over: no tool of it is open, also one an interrupt cut off with no end.
    pub fn turn_over(&mut self) {
        self.turn_ended = true;
        self.open_tools = 0;
    }

    /// Its agent ended: only its shell remains.
    pub fn gone(&mut self) {
        self.state = Phase::Gone;
        self.open_tools = 0;
    }

    /// RUN or a human's own prompt: every clock starts anew (AC-122). The turn is the agent's: a hook says when one starts.
    pub fn new_work(&mut self) {
        if self.state == Phase::Ending {
            self.state = Phase::Working;              // an End decided before it is called off (AC-126)
        }
        self.nudged = 0;
        self.nudge_turn = false;
        self.wait_moved = false;
        self.again_said = false;
        self.idle_for = 0;
        self.closing_for = 0;
        self.budget_used = 0;                          // AC-122: the budget starts anew
        self.warned = false;
        self.memory_warned = false;
        self.asked = false;
    }
}

const SELECT: &str = "SELECT r.id, COALESCE(r.task, ''),
    (SELECT group_concat(x.slug, ',' ORDER BY x.number) FROM run_tasks m JOIN tasks x ON x.id = m.task WHERE m.run = r.id),
    (SELECT group_concat(x.slug, ',' ORDER BY x.number) FROM run_tasks m JOIN tasks x ON x.id = m.task WHERE m.run = r.id AND x.status NOT IN ('DONE', 'FAILED')),
    COALESCE((SELECT s FROM (SELECT x.status AS s FROM run_tasks m JOIN tasks x ON x.id = m.task WHERE m.run = r.id) ORDER BY CASE s WHEN 'IN PROGRESS' THEN 0 WHEN 'WAIT FOR HUMAN' THEN 1 WHEN 'TODO' THEN 2 WHEN 'INTEGRATION' THEN 3 WHEN 'FAILED' THEN 4 ELSE 5 END LIMIT 1), ''),
    r.project,
    (SELECT sum(x.budget_seconds) FROM run_tasks m JOIN tasks x ON x.id = m.task WHERE m.run = r.id),
    r.agent_id, r.agent_name, r.agent_color, r.kind, r.command, r.host, r.folder, r.pane_key, r.agent_session, r.state, r.prompt,
    r.turn_ended, r.open_tools, r.idle_for, r.waited_for, r.closing_for, r.budget_used, r.nudged, r.nudge_turn, r.warned, r.wait_moved,
    NOT EXISTS (SELECT 1 FROM run_tasks m WHERE m.run = r.id AND m.result = 0), r.again_said, r.close_tried, r.last_walk, r.memory_warned, r.asked, r.server_id
    FROM runs r";
/// A run Dispatcher still holds, over `runs r`.
pub(crate) const STILL: &str = "r.state NOT IN ('closed', 'left')";
const STARTING: &str = "r.state IN ('starting', 'asking', 'typed')";

/// `group_concat`'s list, in the order the tasks were made.
fn listed(text: Option<String>) -> Vec<String> {
    text.unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn of_row(r: &Row) -> rusqlite::Result<Run> {
    Ok(Run {
        id: r.get(0)?, task: r.get(1)?, ids: listed(r.get(2)?), open: listed(r.get(3)?), status: r.get(4)?, project: r.get(5)?, budget: r.get(6)?, agent_id: r.get(7)?, agent_name: r.get(8)?, agent_color: r.get(9)?, kind: r.get(10)?, command: r.get(11)?, host: r.get(12)?, folder: r.get(13)?,
        pane_key: r.get(14)?, agent_session: r.get(15)?, state: r.get(16)?, prompt: r.get(17)?, turn_ended: r.get(18)?, open_tools: r.get(19)?, idle_for: r.get(20)?, waited_for: r.get(21)?,
        closing_for: r.get(22)?, budget_used: r.get(23)?, nudged: r.get(24)?, nudge_turn: r.get(25)?, warned: r.get(26)?, wait_moved: r.get(27)?, result: r.get(28)?, again_said: r.get(29)?, close_tried: r.get(30)?, last_walk: r.get(31)?, memory_warned: r.get(32)?, asked: r.get(33)?, server_id: r.get(34)?,
    })
}

/// The one run `tail` finds, by a statement kept for the next call.
fn one(tx: &Transaction, tail: &str, key: &str) -> rusqlite::Result<Run> {
    tx.prepare_cached(&format!("{SELECT} WHERE {tail}"))?.query_row([key], of_row)
}

/// Every run whose session may still need Dispatcher.
pub fn live(tx: &Transaction) -> Result<Vec<Run>, String> {
    rows(tx, &format!("{SELECT} WHERE {STILL} ORDER BY r.rowid"), [], of_row)
}

/// Members of a mixed run that can be moved by the silent-subagent watchdog (AC-127).
pub(super) fn in_progress(tx: &Transaction, run: &str) -> Result<Vec<String>, String> {
    rows(tx, "SELECT t.slug FROM run_tasks m JOIN tasks t ON t.id = m.task WHERE m.run = ?1 AND t.status = 'IN PROGRESS' ORDER BY t.number", [run], |r| r.get(0))
}

/// The run in pane `key`, if any.
pub fn in_pane(tx: &Transaction, key: &str) -> Result<Option<Run>, String> {
    one(tx, &format!("r.pane_key = ?1 AND {STILL} ORDER BY r.rowid DESC LIMIT 1"), key).optional().map_err(sql)
}

/// Task `task`'s newest run.
pub fn last_of(tx: &Transaction, task: &str) -> Result<Option<Run>, String> {
    one(tx, "r.id = (SELECT m.run FROM run_tasks m WHERE m.task = ?1 ORDER BY m.rowid DESC LIMIT 1)", task).optional().map_err(sql)
}

/// A run holding one of agent `agent`'s slots, if any.
pub fn holding_agent(tx: &Transaction, agent: &str) -> Result<Option<Run>, String> {
    Ok(live(tx)?.into_iter().find(|r| r.agent_id == agent && r.holds_slot()))
}

/// Whether the pane holds an open task taken separately from this run.
pub fn others_open(tx: &Transaction, run: &Run) -> Result<bool, String> {
    let Some(key) = &run.pane_key else { return Ok(false) };
    tx.query_row("SELECT EXISTS (SELECT 1 FROM tasks t
        WHERE t.session_key = ?1 AND t.status NOT IN ('DONE', 'FAILED') AND t.archived_at IS NULL
          AND NOT EXISTS (SELECT 1 FROM run_tasks m WHERE m.run = ?2 AND m.task = t.id))",
        (key, &run.id), |x| x.get(0)).map_err(sql)
}


pub(crate) fn by_id(tx: &Transaction, id: &str) -> Result<Run, String> {
    one(tx, "r.id = ?1", id).map_err(sql)
}

/// The run as it stands, changed by `f` and written.
/// Who started run `id` and how (AC-183): a going on that is no one's new press keeps them.
pub(super) fn started(tx: &Transaction, id: &str) -> Result<(How, String), String> {
    let (by, how): (Option<String>, Option<String>) = tx.query_row("SELECT started_by, started_how FROM runs WHERE id = ?1", [id], |x| Ok((x.get(0)?, x.get(1)?))).map_err(crate::tasks::ops::sql)?;
    Ok((how.as_deref().and_then(How::of_word).unwrap_or_default(), by.unwrap_or_else(|| crate::tasks::store::HUMAN.to_string())))
}

pub fn change(tx: &Transaction, id: &str, f: impl FnOnce(&mut Run)) -> Result<Run, String> {
    let mut r = by_id(tx, id)?;
    f(&mut r);
    save(tx, &r)?;
    Ok(r)
}

/// A new run of `tasks` (keys, the first the one it starts from; none: + Session's), starting, as `like` says: its fields
/// but its id and clocks; `started`: who asked for it and how, kept with it (AC-183). Its id.
pub fn add(tx: &Transaction, like: &Run, tasks: &[String], started: Started, at: i64) -> Result<String, String> {
    let id = crate::auth::crypto::random_hex::<8>();
    tx.execute("INSERT INTO runs (id, task, project, agent_id, agent_name, agent_color, kind, command, host, folder, agent_session, state, prompt, last_walk, started_by, started_how, asked)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'starting', ?12, ?13, ?14, ?15, ?16)",
               rusqlite::params![id, tasks.first(), like.project, like.agent_id, like.agent_name, like.agent_color, like.kind, like.command, like.host, like.folder, like.agent_session, like.prompt, at, started.by, started.how, like.asked]).map_err(sql)?;
    for task in tasks {
        tx.execute("INSERT INTO run_tasks (run, task) VALUES (?1, ?2)", (&id, task)).map_err(sql)?;
    }
    Ok(id)
}

/// Writes what changes as a run goes on.
pub fn save(tx: &Transaction, r: &Run) -> Result<(), String> {
    tx.execute("UPDATE runs SET pane_key = ?2, agent_session = ?3, state = ?4, prompt = ?5, turn_ended = ?6, open_tools = ?7, idle_for = ?8, waited_for = ?9, closing_for = ?10, budget_used = ?11,
                nudged = ?12, nudge_turn = ?13, warned = ?14, wait_moved = ?15, again_said = ?16, close_tried = ?17, last_walk = ?18, memory_warned = ?19, asked = ?20, server_id = ?21 WHERE id = ?1",
               rusqlite::params![r.id, r.pane_key, r.agent_session, r.state, r.prompt, r.turn_ended, r.open_tools, r.idle_for, r.waited_for, r.closing_for, r.budget_used,
                                 r.nudged, r.nudge_turn, r.warned, r.wait_moved, r.again_said, r.close_tried, r.last_walk, r.memory_warned, r.asked, r.server_id]).map(|_| ()).map_err(sql)
}

/// The agent gave `task`'s result (`finish_task`): no screen is kept for it (AC-125).
pub fn finished(tx: &Transaction, task: &str) -> Result<(), String> {
    set_result(tx, task, true)
}

/// Run again: its result is yet to come.
pub fn reopened(tx: &Transaction, task: &str) -> Result<(), String> {
    set_result(tx, task, false)
}

fn set_result(tx: &Transaction, task: &str, given: bool) -> Result<(), String> {
    tx.execute(&format!("UPDATE run_tasks SET result = ?2 WHERE task = ?1 AND run IN (SELECT r.id FROM runs r WHERE {STILL})"), (task, given)).map(|_| ()).map_err(sql)
}

/// The subtasks of task `main` not DONE that its newest run took with it: an agent finishes them first, or fails it
/// (AC-185). Its run over, they still hold it: a subtask's own RUN going on in that conversation ends no main task.
pub fn subtasks_open(tx: &Transaction, main: &str) -> Result<Vec<String>, String> {
    rows(tx, "SELECT s.slug FROM tasks s JOIN run_tasks m ON m.task = s.id
              WHERE s.parent = ?1 AND s.status <> 'DONE' AND s.archived_at IS NULL
                AND m.run = (SELECT o.run FROM run_tasks o WHERE o.task = ?1 ORDER BY o.rowid DESC LIMIT 1) ORDER BY s.number", [main], |r| r.get(0))
}

/// The agent last chosen for a project's run, if any.
pub fn last_agent(tx: &Transaction, project: &str) -> Result<Option<String>, String> {
    tx.query_row("SELECT agent_id FROM runs WHERE project = ?1 ORDER BY rowid DESC LIMIT 1", [project], |r| r.get(0)).optional().map_err(sql)
}

/// That of every project: a task made now starts on it.
pub fn last_agents(tx: &Transaction) -> Result<HashMap<String, String>, String> {
    Ok(rows(tx, "SELECT project, agent_id FROM runs ORDER BY rowid", [], |r| Ok((r.get(0)?, r.get(1)?)))?.into_iter().collect())
}

/// `keys` as one SQL argument: a page's tasks, however many.
pub(crate) fn listed_keys(keys: &[&str]) -> String {
    serde_json::to_string(keys).unwrap_or_else(|_| "[]".to_string())
}

/// What a card says of its task's run: starting, asking, or `no_result`: DONE by a move, with no result from the agent (AC-123).
pub fn card_marks(tx: &Transaction, keys: &[&str]) -> Result<HashMap<String, String>, String> {
    Ok(rows(tx, &format!("SELECT m.task, CASE WHEN {STARTING} THEN r.state ELSE 'no_result' END FROM run_tasks m JOIN runs r ON r.id = m.run JOIN tasks t ON t.id = m.task
              WHERE m.task IN (SELECT value FROM json_each(?1)) AND m.rowid = (SELECT MAX(rowid) FROM run_tasks WHERE task = m.task)
                AND ({STARTING} OR (t.status = 'DONE' AND m.result = 0 AND t.archived_at IS NULL))"), [listed_keys(keys)], |r| Ok((r.get(0)?, r.get(1)?)))?.into_iter().collect())
}

/// The agent each of `keys` stays on, and its conversation: its newest run's, as that run knew it (AC-138, AC-157).
pub fn card_agents(tx: &Transaction, keys: &[&str]) -> Result<HashMap<String, serde_json::Value>, String> {
    Ok(rows(tx, "SELECT m.task, r.agent_id, r.agent_name, r.agent_color, r.agent_session FROM run_tasks m JOIN runs r ON r.id = m.run
              WHERE m.task IN (SELECT value FROM json_each(?1)) AND m.rowid = (SELECT MAX(rowid) FROM run_tasks WHERE task = m.task)", [listed_keys(keys)],
            |r| Ok((r.get(0)?, serde_json::json!({"id": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?, "color": r.get::<_, i64>(3)?, "conversation": r.get::<_, Option<String>>(4)?}))))?.into_iter().collect())
}

/// What a task says when the human gave up on its run: no failure of its agent (tasks/auto.rs).
pub const GAVE_UP: &str = "The human gave up on it.";
/// The human's task history entry, including older Give ups without a run reference.
pub const HUMAN_GAVE_UP: &str = "The human gave up on its run.";

/// The human gives up on `task`'s run (AC-138): its open tasks fail, Dispatcher lets go of the window, which stays.
pub fn give_up(tx: &Transaction, task: &str) -> Result<Run, String> {
    let run = still_open(tx, task)?.ok_or("It has no run to give up.")?;
    let_go(tx, &run.id)
}

/// The last run of store key `task` while Dispatcher still holds it.
pub(crate) fn still_open(tx: &Transaction, task: &str) -> Result<Option<Run>, String> {
    Ok(last_of(tx, task)?.filter(|r| !r.is_over()))
}

/// The same by the run: a + Session's too, its host out of reach (AC-142).
pub fn let_go(tx: &Transaction, id: &str) -> Result<Run, String> {
    let run = by_id(tx, id).map_err(|_| "That session is gone.".to_string())?;
    if run.is_over() {
        return Err("Dispatcher holds that session no more.".into());
    }
    if run.ad_hoc() && started(tx, id)?.0 == How::Supervisor {
        return Err("Dispatcher keeps this investigation until its case ends. Turn off the project's Supervisor to stop its rounds.".into());
    }
    super::fail_task(tx, &run, super::Cause::GaveUp, GAVE_UP)?;
    release(tx, run)
}

/// What a task stopped by its project's manager says: postponed, never failed (`terminum-agents.md` AC-179).
pub const STOPPED: &str = "The project's manager stopped its run: it waits in TODO to run again.";

/// The project's manager stops task `task`'s run (`terminum-agents.md` AC-179): its open tasks go back to TODO, a
/// postponement and no failure, and Dispatcher lets go of the window, which stays.
pub fn stop(tx: &Transaction, task: &str) -> Result<Run, String> {
    let run = still_open(tx, task)?.ok_or("It has no run to stop.")?;
    super::move_task(tx, &run, "TODO", STOPPED)?;
    release(tx, run)
}

fn release(tx: &Transaction, mut run: Run) -> Result<Run, String> {
    run.state = Phase::Left;
    save(tx, &run)?;
    Ok(run)
}

/// The wait of store key `task` for other tasks was called off (AC-210, AC-158): the run that held it while it waited
/// holds it no more, so neither its window's end nor its quiet close says anything of a wait that is gone; the task
/// stays where it stood, and the window stays.
pub fn let_go_waiting(tx: &Transaction, task: &str) -> Result<(), String> {
    let Some(mut run) = still_open(tx, task)? else { return Ok(()) };
    run.state = Phase::Left;
    save(tx, &run)?;
    ops::log(tx, task, crate::tasks::store::DISPATCHER, "told", "Dispatcher let go of its session: the wait it was kept for is gone. The window stays.", None, ops::now()).map(drop)
}

/// A run that still holds `task` open: its session stays until it ends, or the human gives up (AC-138).
pub fn holding(tx: &Transaction, task: &str) -> Result<Option<Run>, String> {
    Ok(last_of(tx, task)?.filter(Run::busy))
}

#[cfg(test)]
#[path = "runs_tests.rs"]
pub(super) mod tests;
