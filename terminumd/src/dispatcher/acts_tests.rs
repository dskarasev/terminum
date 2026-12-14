// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! An End and a Close against a private tmux server (`-L tm-test-*`, never the user's), its "agent" a
//! `sleep` under the pane's shell: what a human does after the walk decided calls the act off or puts it
//! off (terminum-dispatcher.md AC-126, AC-125, AC-131).

use super::*;
use super::super::screen::Screen;
use crate::tasks::store::{Store, HUMAN};

/// A run marked in a pane of its own whose shell runs `sleep`, as its agent.
struct Stage {
    tm: crate::testutil::Tmux,
    server: Arc<Server>,
    pane: String,
    app: Shared,
    root: std::path::PathBuf,
    run: Run,
}

impl Stage {
    async fn new(name: &str, phase: Phase, status: &str) -> Option<Stage> {
        let tm = crate::testutil::Tmux::start(name, (60, 12), "/bin/sh")?;
        let pane = tm.read(&["new-window", "-d", "-P", "-F", "#{pane_id}", "/bin/sh -c 'sleep 600; exec /bin/sh'"]).trim().to_string();
        let tmux = crate::config::find_program("tmux", "TM_TMUX").expect("tmux on PATH");
        let server = Server::new("local", &tm.socket, crate::tmux::server::Link::Local { tmux, socket: tm.socket.clone(), conf: "/dev/null".into() },
                                 Arc::new(tokio::sync::Notify::new()));
        server.sync_clients(&["main".to_string()]).unwrap();
        let until = tokio::time::Instant::now() + Duration::from_secs(3);
        while !server.attached() && tokio::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let (root, mut app) = crate::testutil::app(&format!("acts-{name}"));
        Arc::get_mut(&mut app).unwrap().tasks = Arc::new(Store::open(root.join("kanban.sqlite")));
        let key = server.key(&pane);
        let (st, mut s) = (status.to_string(), Stage { tm, server, pane, app, root, run: Run::default() });
        s.run = s.app.tasks.with(|tx| {
            let t = ops::create(tx, HUMAN, ops::NewTask { title: "one".into(), ..Default::default() }, 1)?;
            let like = Run { agent_id: "a".into(), kind: "claude".into(), command: "claude".into(), folder: "/srv".into(), project: "default".into(), ..Default::default() };
            let id = runs::add(tx, &like, std::slice::from_ref(&t.key), Default::default(), 1)?;
            super::super::move_one(tx, &t.key, &st, "set up")?;
            runs::change(tx, &id, |r| { r.state = phase; r.pane_key = Some(key); r.closing_for = plan::CLOSE; r.turn_ended = true; })
        }).unwrap();
        s.tm.read(&["set-option", "-p", "-t", &s.pane, "@terminum-run", &s.run.id]);
        Some(s)
    }

    /// Whether the pane's shell still has its `sleep`.
    fn agent_runs(&self) -> bool {
        let pid = self.tm.read(&["display", "-p", "-t", &self.pane, "#{pane_pid}"]);
        std::process::Command::new("pgrep").args(["-P", pid.trim()]).output().is_ok_and(|o| !o.stdout.is_empty())
    }

    fn pane_stands(&self) -> bool {
        self.tm.read(&["list-panes", "-a", "-F", "#{pane_id}"]).lines().any(|p| p == self.pane)
    }

    fn now(&self) -> Run {
        self.app.tasks.with(|tx| runs::by_id(tx, &self.run.id)).unwrap()
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.server.disconnect();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// TERM-32: an End a human's keys came after waits for the next walk; new work calls it off; else it ends the agent.
#[tokio::test]
async fn ac126_an_end_decided_before_a_humans_input_does_not_end_the_agent() {
    let Some(s) = Stage::new("end", Phase::Ending, "FAILED").await else { return };
    let key = s.server.key(&s.pane);
    let decided = Instant::now();
    s.app.inputs.human(&key);
    end_agent(&s.app, &s.run, &s.server, &s.pane, decided).await;
    assert!(s.agent_runs(), "a human typed after the decision: put off");
    assert_eq!(s.now().state, Phase::Ending, "the next walk decides again");

    let decided = Instant::now();
    s.app.tasks.with(|tx| runs::change(tx, &s.run.id, Run::new_work).map(drop)).unwrap();   // a human's prompt, as its hook does
    end_agent(&s.app, &s.run, &s.server, &s.pane, decided).await;
    assert!(s.agent_runs(), "new work after the decision: called off");
    assert_eq!(s.now().state, Phase::Working);

    s.app.tasks.with(|tx| runs::change(tx, &s.run.id, |r| r.state = Phase::Left).map(drop)).unwrap();   // Give up
    end_agent(&s.app, &s.run, &s.server, &s.pane, Instant::now()).await;
    assert!(s.agent_runs(), "given up after the decision: the window and its agent are the human's");
    assert_eq!(s.now().state, Phase::Left);

    s.app.tasks.with(|tx| runs::change(tx, &s.run.id, |r| r.state = Phase::Ending).map(drop)).unwrap();
    end_agent(&s.app, &s.run, &s.server, &s.pane, Instant::now()).await;
    assert!(!s.agent_runs(), "nothing came after it: the agent is ended");
    assert_eq!(s.now().state, Phase::Gone);
}

/// TERM-32: a Close a human's keys or prompt came after leaves the pane; else it closes it.
#[tokio::test]
async fn ac125_a_close_decided_before_a_humans_input_leaves_the_pane() {
    let Some(s) = Stage::new("close", Phase::Gone, "DONE").await else { return };
    let still = |_: &rusqlite::Transaction, r: &Run| Ok(plan::still_closes(r));
    let decided = Instant::now();
    s.app.inputs.human(&s.server.key(&s.pane));
    assert_eq!(close(&s.app, &s.run, (&s.server, &s.pane), "closed", false, decided, still).await, Ok(Some("a human typed in it".into())));
    assert!(s.pane_stands(), "a human typed after the decision");

    let decided = Instant::now();
    s.app.tasks.with(|tx| runs::change(tx, &s.run.id, Run::new_work).map(drop)).unwrap();
    assert_eq!(close(&s.app, &s.run, (&s.server, &s.pane), "closed", false, decided, still).await, Ok(Some("it is no longer idle".into())));
    assert!(s.pane_stands(), "new work after the decision: its 5 minutes start again");

    s.app.tasks.with(|tx| runs::change(tx, &s.run.id, |r| r.closing_for = plan::CLOSE).map(drop)).unwrap();
    assert_eq!(close(&s.app, &s.run, (&s.server, &s.pane), "closed", false, Instant::now(), still).await, Ok(None));
    assert!(!s.pane_stands());
    assert_eq!(s.now().state, Phase::Closed);
}

/// AC-122, AC-157: RUN reserves the live turn before typing, so a previously decided close must recheck it.
#[tokio::test]
async fn ac157_run_cancels_a_waiting_close_already_decided() {
    let s = Stage::new("answer", Phase::Working, "WAIT FOR HUMAN").await.expect("private tmux starts");
    s.app.tasks.with(|tx| runs::change(tx, &s.run.id, |r| {
        r.asked = true;
        r.agent_session = Some("fake-1".into());
    }).map(drop)).unwrap();
    let waiting = s.now();
    assert!(plan::asked_closes(&waiting), "a close has been decided");
    let decided = Instant::now();
    s.app.tasks.with(|tx| runs::change(tx, &s.run.id, |r| r.turn_ended = false).map(drop)).unwrap();
    let still = |_: &rusqlite::Transaction, r: &Run| Ok(plan::asked_closes(r));
    assert_eq!(close(&s.app, &waiting, (&s.server, &s.pane), "closed", false, decided, still).await, Ok(Some("it is no longer idle".into())));
    assert!(s.pane_stands(), "RUN's answer still has its pane");
}

/// AC-125, AC-185: a task taken separately after the walk decided still keeps the pane open.
#[tokio::test]
async fn ac185_a_separate_task_keeps_a_waiting_pane_open() {
    let s = Stage::new("separate-task", Phase::Working, "WAIT FOR HUMAN").await.expect("private tmux starts");
    s.app.tasks.with(|tx| runs::change(tx, &s.run.id, |r| {
        r.asked = true;
        r.agent_session = Some("fake-1".into());
    }).map(drop)).unwrap();
    let waiting = s.now();
    assert!(plan::asked_closes(&waiting));
    let decided = Instant::now();
    let key = s.server.key(&s.pane);
    let extra = s.app.tasks.with(|tx| {
        let task = ops::create(tx, HUMAN, ops::NewTask { title: "Taken separately".into(), ..Default::default() }, 1)?;
        ops::link(tx, HUMAN, &task.id, Some(&key), 2)?;
        assert!(runs::others_open(tx, &waiting)?);
        Ok(task.id)
    }).unwrap();
    let still = |_: &rusqlite::Transaction, r: &Run| Ok(plan::asked_closes(r));
    assert!(close(&s.app, &waiting, (&s.server, &s.pane), "closed", false, decided, still).await.unwrap().is_some());
    assert!(s.pane_stands());

    s.app.tasks.with(|tx| ops::link(tx, HUMAN, &extra, None, 3)).unwrap();
    assert_eq!(close(&s.app, &waiting, (&s.server, &s.pane), "closed", false, Instant::now(), still).await, Ok(None));
    assert!(!s.pane_stands());
    assert_eq!(s.now().status, "WAIT FOR HUMAN");
}

/// What a pane drawn by `printf` shows once it has drawn: an empty screen reads as nothing known.
async fn settled(server: &Arc<Server>, pane: &str) -> Result<Screen, String> {
    let until = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let shown = gate::read(server, pane, "claude").await;
        if shown != Ok(Screen::Unknown) || tokio::time::Instant::now() > until {
            return shown;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// TERM-248: a draft in the box, typed where no activity is counted (a terminal attached to the server, `send-keys`),
/// keeps AC-125's close off; an empty box, or its agent gone to the shell, closes.
#[tokio::test]
async fn ac125_a_draft_in_the_box_keeps_a_finished_session_open() {
    let s = Stage::new("draft", Phase::Working, "DONE").await.expect("private tmux starts");
    let rule = "\u{2500}".repeat(20);
    let drawn = |inner: &str| s.tm.read(&["new-window", "-d", "-P", "-F", "#{pane_id}", &format!("printf '%s\\n' '{rule}' '\u{276f} {inner}' '{rule}'; sleep 600")]).trim().to_string();
    let (draft, empty) = (settled(&s.server, &drawn("half a sentence")).await, settled(&s.server, &drawn("")).await);
    assert_eq!(draft, Ok(Screen::Holds("half a sentence".into())), "the drawn box is read");
    let done = s.now();
    assert!(plan::box_keeps(&done, &draft), "a draft keeps it: the next walk decides again");
    assert!(!plan::box_keeps(&done, &empty), "an empty box closes");
    assert!(!plan::box_keeps(&done, &gate::read(&s.server, &s.pane, "claude").await), "its agent gone to the shell: no box, it closes");
    assert!(!plan::box_keeps(&done, &Err("tmux did not give its screen".into())), "an unread screen keeps no close off");
}

/// AC-157: a session waiting for a human's answers closes only at a box known empty.
#[test]
fn ac157_only_a_box_known_empty_closes_a_waiting_session() {
    let asked = Run { task: "k".into(), status: "WAIT FOR HUMAN".into(), state: Phase::Working, asked: true, agent_session: Some("fake-1".into()), ..Default::default() };
    assert!(plan::asked_human(&asked));
    for kept in [Ok(Screen::Holds("a".into())), Ok(Screen::Asks), Ok(Screen::Unknown), Err("no screen".into())] {
        assert!(plan::box_keeps(&asked, &kept), "{kept:?}");
    }
    assert!(!plan::box_keeps(&asked, &Ok(Screen::Empty)));
}
