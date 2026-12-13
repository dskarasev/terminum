// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! Keeps the tmux side going (AC-01, AC-14): starts the private local server when none runs
//! (or restores the layout after a reboot, AC-15), keeps a control client per session,
//! asks each server's list (lists.rs) on its notices (coalesced 100 ms) and every 2 s while a
//! page looks, tells the pages what changed, says when tmux stops answering, and expires
//! workspaces of panes gone for good (AC-71).

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::app::Shared;
use crate::lists::{self, Got, Told};
use crate::tmux::control::STALL;
use crate::tmux::layout;
use crate::tmux::server::{Server, Status};

/// The list is read this often while a page looks (AC-01).
const EVERY: Duration = Duration::from_secs(2);
/// tmux missing: looked for again this often (AC-01 failure).
const TMUX_AGAIN: Duration = Duration::from_secs(10);
/// Workspaces of panes gone this long are removed at an inventory this often (AC-71).
const INVENTORY: Duration = Duration::from_secs(300);

/// Starts the local server when none runs, and keeps a control client per session; what went
/// wrong is the tmux problem, and any path back clears it (L26).
async fn ensure_local(app: &Shared) {
    let problem = local_problem(app).await;
    set_problem(app, problem);
}

/// `ensure_local`'s work: the problem, None when the server runs with its clients.
async fn local_problem(app: &Shared) -> Option<String> {
    let server = &app.tmux.local;
    // through the bulk client while it lives; a process of its own only when none does
    if server.connected()
        && let Ok(list) = server.run("list-sessions -F '#{session_name}'").await
            && !list.is_empty() {
                return server.sync_clients(&list).err();
            }
    let sessions = match server.local_sessions().await {
        Ok(s) => s,
        Err(e) => return Some(e),
    };
    let sessions = match sessions {
        Some(s) if !s.is_empty() => s,
        _ => {
            // the user closed the last pane and tmux ended with it: a fresh "main", nothing restored
            if !server.took_closed_by_user() && crate::restore::at_start(app).await {
                tracing::info!(event = "tmux.restored");
            } else if let Err(e) = server.start_local("main", &crate::config::home().display().to_string()).await {
                return Some(format!("tmux could not start: {e}"));
            } else {
                tracing::info!(event = "tmux.started", socket = %server.socket);
            }
            // settings.json's history lines over tmux.conf's (written once): panes made from now on
            let history = app.looks.settings.read().tmux_history;
            if let Err(e) = server.local(&["set-option", "-g", "history-limit", &history.to_string()]).await {
                tracing::warn!(event = "tmux.option", option = "history-limit", error = %e);
            }
            // macOS judges every program in its terminals by the program that started it (AC-08)
            if let Some(exe) = std::env::current_exe().ok().and_then(|e| std::fs::canonicalize(e).ok())
                && let Err(e) = server.local(&["set-option", "-g", "@terminum-started-by", &exe.display().to_string()]).await {
                tracing::warn!(event = "tmux.option", option = "@terminum-started-by", error = %e);
            }
            match server.local_sessions().await {
                Ok(Some(s)) => s,
                Ok(None) => return Some("tmux ended as it started".into()),
                Err(e) => return Some(e),
            }
        }
    };
    let synced = server.sync_clients(&sessions);
    if synced.is_ok() {
        *server.status.lock() = Status::Attached;
    }
    synced.err()
}

fn set_problem(app: &Shared, problem: Option<String>) {
    let mut p = app.tmux_problem.lock();
    if *p != problem {
        *p = problem.clone();
        if let Some(m) = problem {
            tracing::warn!(event = "tmux.problem", msg = %m);
            app.pages.tell(&json!({"t": "error", "msg": m}).to_string());
        }
    }
}

/// One read of a server, on its own task (lists.rs): nothing here waits for another server.
pub async fn read_one(app: &Shared, server: &Arc<Server>) -> Got {
    if server.backed_up() {
        return Got::Unread;                      // what was asked is still on its way: no more on top (AC-132)
    }
    let mut absent = Vec::new();
    let mut sure = true;
    if server.is_users() {
        (absent, sure) = crate::attach::ensure(app, server).await;
    } else if server.is_local() {
        ensure_local(app).await;
    }
    match read_server(app, server.clone()).await {
        Got::Read(told) => Got::Read(Told { absent, ok: told.ok && sure, ..told }),
        other => other,
    }
}

/// A host with no link: its state, the user's sessions there waiting with it; its rows as last
/// read stay, unless it was turned off.
fn linkless(app: &Shared, server: &Arc<Server>) -> Got {
    let mut g = layout::host_group(server, crate::hosts::files_state(app, &server.name).as_deref());
    g["agents"] = json!(crate::hosts::link::agents_state(app, &server.name));   // AC-99
    let why = format!("{}: {}", server.name, g["why"].as_str().unwrap_or_default());
    let mut gs = vec![g];
    gs.extend(crate::attach::host_waiting(server, &why));
    if matches!(*server.status.lock(), Status::Off) { Got::Gone(gs) } else { Got::Down(gs) }
}

/// One server's groups and pane keys.
async fn read_server(app: &Shared, server: Arc<Server>) -> Got {
    let local = server.is_local();
    if server.is_users() && !server.connected() {
        return Got::Read(Told { ok: true, ..Default::default() });
    }
    if !local && !server.attached() {
        // judged by its `terminum` client
        return linkless(app, &server);
    }
    let host = (!local).then(|| server.name.clone());
    let home = server.home_folder().await.unwrap_or_default();
    let looks = &app.looks;
    let out = match layout::read(&server, &app.agent_states, &app.hooks, &app.turns.hooked(Instant::now()), &home, |s| looks.theme_name(host.as_deref(), s)).await {
        Ok(read) => {
            let mut gs = read.groups;
            if !local {
                let files = crate::hosts::files_state(app, &server.name);
                if !gs.iter().any(|g| g["attached"].is_null()) {
                    gs.insert(0, layout::host_group(&server, files.as_deref()));
                }
                crate::restore_srv::host(app, &server, &read.sessions).await;   // its tmux started anew: its layout again (AC-15)
                let (absent, others) = crate::attach::ensure_host(&server, &read.sessions);
                let held = server.held.lock().clone();
                for g in gs.iter_mut().filter(|g| g["state"].is_null()) {
                    g["state"] = json!("attached");
                    g["files"] = json!(files);
                    if let Some(why) = held.as_ref().filter(|_| g["attached"].is_null()) {
                        g["why"] = json!(why);   // its record changed and is not used yet (AC-87)
                    }
                }
                // the host's own group offers the other sessions running there (AC-89)
                if let Some(g) = gs.iter_mut().find(|g| g["attached"].is_null()) {
                    g["others"] = json!(others);
                    g["agents"] = json!(crate::hosts::link::agents_state(app, &server.name));
                    g["place"] = crate::hosts::place::shown(app, &server.name);   // its folder and project (AC-290)
                }
                gs.extend(absent);
            }
            crate::page::projects::seen(app, &server, &read.keys, &read.every).await;   // closed panes leave their projects (AC-92)
            crate::page::unread::seen(app, &server).await;                 // a tmux started anew takes its marks (AC-93)
            crate::plans::seen(app, &server).await;                        // and its plans (AC-97)
            // a gone pane's plan, or one whose program changed, is archived (AC-97)
            let changed: Vec<String> = app.hooks.take_changed().into_iter().filter(|k| app.plans.session(k, None)).collect();
            if app.plans.retain(&server.key(""), &read.keys) | !changed.is_empty() {
                crate::plans::save(app);
                crate::page::plans::tell(&app.pages, &changed);
            }
            server.set_panes(read.panes);
            Got::Read(Told { groups: Arc::new(gs), keys: read.keys, every: Some(read.every), ok: true, ..Default::default() })
        }
        Err(e) => {
            tracing::warn!(event = "tmux.error", server = %server.name, cmd = "list-panes", msg = e);
            if server.connected() {
                Got::Unread                          // a timeout on a link up: its rows stay as last read
            } else if local {
                Got::Gone(Vec::new())
            } else {
                linkless(app, &server)
            }
        }
    };
    server.prune_wakes();
    out
}

/// What a server not read yet shows: it says it is on its way, so a page showing its pane stays
/// there (AC-14, AC-132).
fn unread_groups(app: &Shared, server: &Arc<Server>) -> Vec<Value> {
    let reading = |mut g: Value| {
        if g["state"] == "attached" || g["state"] == "absent" {
            g["state"] = json!("reconnecting");
            g["why"] = json!("reading its list");
        }
        g
    };
    let mut gs = Vec::new();
    if !server.is_users() {
        gs.push(reading(layout::host_group(server, crate::hosts::files_state(app, &server.name).as_deref())));
    }
    gs.extend(crate::attach::host_waiting(server, "reading its list").into_iter().map(reading));
    gs
}

/// Tells the pages the list when it changed, each server's part as last read. `server` was just
/// read; `fresh`: its own list came, so its turns settle by it, and only by it (AC-132).
/// `replaced`: a different tmux answered, so any reused pane IDs name different panes.
pub async fn publish(app: &Shared, server: &Arc<Server>, fresh: bool, replaced: bool) {
    if !app.tmux.local.list.tried() {
        return;                                  // a page reconnecting keeps its list until its own Mac's was asked
    }
    let home_due = app.inventory_at.lock().is_none_or(|t| t.elapsed() > INVENTORY);
    let (mut groups, mut absent, mut live, mut complete) = (Vec::new(), Vec::new(), HashSet::new(), true);
    let all = app.tmux.all();
    for s in &all {
        let read = s.list.with_told(|told| told.map(|t| {
            groups.extend(t.groups.iter().cloned());
            absent.extend(t.absent.iter().cloned());
            if home_due {                            // what is kept for panes goes by them, once in a while
                let host = if s.is_local() { "" } else { s.name.as_str() };
                live.extend(t.keys.iter().map(|k| format!("web:{}", json!([host, k]))));
            }
            complete &= t.ok;
        }));
        if read.is_none() {
            groups.extend(unread_groups(app, s));
            complete = false;
        }
    }
    crate::page::sizing::reclaim_once(app, server);
    crate::tmux::orphans::sweep_once(server);
    groups.extend(absent);
    // a tmux reached twice lists each pane once (AC-89)
    // (each server's identity was read with its list: projects::seen)
    let ids = all.iter().filter_map(|s| s.identity_known().map(|i| (s.id(), i))).collect();
    layout::once_each(&mut groups, &ids);
    crate::page::unread::mark(app, &mut groups, complete);
    crate::page::plans::mark(app, &mut groups);                      // plans on the rows (AC-97)
    crate::roles::mark(app, &mut groups);                            // which sessions are managers (AC-174)
    crate::dispatcher::closing::mark(app, &mut groups);              // which Dispatcher closes soon (AC-299)
    let ended = {
        let mut last = app.layout.write();
        if fresh {
            server.list.with_told(|told| {
                if let Some(every) = told.and_then(|t| t.every.as_deref()) {
                    crate::tasks::notify::panes_seen(app, &server.key(""), if replaced { &[] } else { every });
                }
            });
        }
        if last.as_array() != Some(&groups) {
            let told = json!({"t": "layout", "groups": groups}).to_string();
            let old = std::mem::replace(&mut *last, Value::Array(groups));
            drop(last);
            app.pages.tell(&told);
            // a pane whose hooks speak ends its turns by their Stop (sock.rs): exact, also between two layouts
            let mut ended = ended_turns(&old, app.layout.read().as_array().map_or(&[][..], Vec::as_slice));
            ended.retain(|k| !app.hooks.end_counted(k));   // no Stop counted for it: its screen's end stands (AC-39)
            ended
        } else {
            vec![]
        }
    };
    crate::page::projects::tell_read(app);                           // after the list without the closed panes (AC-92)
    for k in app.hooks.take_all_ended() {                            // subagents the screen no longer shows (AC-39)
        hook_turn_ended(app, &k, "screen");
    }
    // a turn ends when its pane stayed done a while, its subagents too (turns.rs)
    // whichever server's telling saw an end, its own list settles it, read once SETTLE has passed
    for k in app.turns.ended(ended, Instant::now()) {
        let app = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(crate::page::turns::SETTLE + Duration::from_millis(50)).await;
            if let Some((server, _)) = app.tmux.resolve(&k) {
                lists::request(&app, &server);
            }
        });
    }
    let ended = if fresh {
        let layout = app.layout.read();
        let busy = |k: &str| crate::page::marks::find_item(&layout, k).map(crate::page::turns::busy);
        app.turns.settle(&server.key(""), busy, Instant::now())
    } else {
        Vec::new()
    };
    if !ended.is_empty() {
        remind(app, ended).await;
    }
    if complete && home_due {
        *app.inventory_at.lock() = Some(Instant::now());
        app.store.maintain(&live, false);
    }
    announce_offers(app);
}

/// A turn its hooks ended (`by` an event, or the screen that shows no subagent): the next list read
/// settles it, and where its answer ended is kept: the screen is final (AC-39, AC-90).
pub fn hook_turn_ended(app: &Shared, key: &str, by: &str) {
    tracing::info!(event = "hook.turn_end", key, by);
    app.turns.hook_ended(key, Instant::now());
    match app.tmux.resolve(key) {
        Some((server, _)) => { lists::request(app, &server); }   // its server's list alone
        None => app.dirty.notify_one(),
    }
    app.changed.notify_one();                    // its subagents' wait, worked out anew
    tokio::spawn(crate::page::answers::keep(app.clone(), key.to_string()));
}

/// The panes whose coding agent ended a turn between layouts `old` and `new`: it worked,
/// waited or had subagents running, and now is done, failed or shows no agent (AC-91).
pub fn ended_turns(old: &Value, new: &[Value]) -> Vec<String> {
    let busy = |it: &&Value| crate::page::turns::busy(it);
    let old = old.as_array().map_or(&[][..], Vec::as_slice);
    use crate::page::marks::layout_items as items;
    let was: HashSet<&str> = items(old).filter(busy).filter_map(|it| it["id"].as_str()).collect();
    // a row that cannot be read says nothing of its turn (AC-81)
    items(new).filter(|it| !busy(it) && it["offline"] != true).filter_map(|it| it["id"].as_str()).filter(|id| was.contains(id)).map(str::to_string).collect()
}

/// The reminders of the panes whose agent ended a turn (in panes `ended`) come up, on every
/// page (AC-91).
pub async fn remind(app: &Shared, ended: Vec<String>) {
    for k in &ended {
        let background = crate::page::marks::find_item(&app.layout.read(), k).map(|it| it["background"] == true);
        crate::tasks::tell::turn_ended(app, k, background);
    }
    crate::page::unread::ended(app, &ended);           // a turn nobody saw end is unread (AC-93)
    // where the answer ended (AC-90): a hooked pane's was kept at its Stop (sock.rs)
    for k in ended.iter().filter(|k| !app.hooks.has(k)) {
        tokio::spawn(crate::page::answers::keep(app.clone(), k.clone()));
    }
    let a = app.clone();
    match tokio::task::spawn_blocking(move || a.bookmarks.lock().due(&ended).map_err(|e| e.to_string())).await.map_err(|e| e.to_string()).and_then(|r| r) {
        Ok(items) => {
            for item in items {
                crate::page::marks::tell_mark(app, &item);
            }
        }
        Err(e) => tracing::warn!(event = "reminder.unsaved", error = %e),
    }
}

/// A host's files offer changed (its helper's state, its record, its link): its panels are
/// told, so they need not ask again and again (AC-83).
fn announce_offers(app: &Shared) {
    let mut last = app.offers.lock();
    last.retain(|h, _| app.tmux.host(h).is_some());
    for server in app.tmux.hosts() {
        let offer = crate::hosts::offer(app, &server.name);
        if last.get(&server.name) != Some(&offer) {
            last.insert(server.name.clone(), offer);
            app.bus.send(crate::events::Event::Host { host: server.name.clone() });
        }
    }
}

/// The loop: every server's list every 2 s while a page looks, and on whatever may concern them
/// all (`dirty`); a server's own notices (`changed`) ask its list alone (AC-132). The wait is worked
/// out anew after each: a Stop's subagents may have come meanwhile.
pub async fn run(app: Shared) {
    tokio::spawn(stalls(app.clone()));
    loop {
        lists::request_all(&app);
        let asked = tokio::time::Instant::now();
        loop {
            let wait = if app.tmux_problem.lock().is_some() { TMUX_AGAIN } else if app.pages.any_in_sight() { EVERY } else { Duration::from_secs(30) };
            // a Stop's subagents, a lease's end: also out of sight (AC-39)
            let now = Instant::now();
            let due = app.hooks.subs_due_in(now).into_iter().chain(app.hooks.lease_ends_in(now)).min();
            let wait = due.map_or(wait, |d| wait.min(asked.elapsed() + d));
            tokio::select! {
                _ = app.dirty.notified() => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    break;
                }
                _ = app.changed.notified() => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    lists::request_changed(&app);
                }
                _ = tokio::time::sleep_until(asked + wait) => break,
            }
        }
    }
}

/// Says when a server's control client has not answered for 3 s, and when it answers again
/// (the page's stall line, AC-03); the control client itself is restarted after 10 s.
async fn stalls(app: Shared) {
    let mut stalled: HashSet<String> = HashSet::new();
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        for server in app.tmux.all() {
            let waited = server.bulk().map_or(Duration::ZERO, |c| c.waiting());
            let label = server.label();
            // the page keys its line by the server's id; `what` names it (your tmux has no "on")
            let what = if server.is_users() { label.clone() } else { format!("tmux on {label}") };
            if waited >= STALL && stalled.insert(server.id()) {
                tracing::warn!(event = "tmux.stall", server = %server.id(), ms = waited.as_millis() as u64);
                app.pages.tell(&json!({"t": "stall", "server": label, "key": server.id(), "what": what, "ok": false, "ms": waited.as_millis() as u64}).to_string());
            } else if waited < STALL && stalled.remove(&server.id()) {
                app.pages.tell(&json!({"t": "stall", "server": label, "key": server.id(), "what": what, "ok": true}).to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ac132_a_link_lost_keeps_its_rows_and_only_turning_off_drops_them() {
        let (root, app) = crate::testutil::app("linkless");
        let link = crate::tmux::server::Link::Ssh { ssh: "unused".into(), args: Vec::new() };
        let host = Server::new("devbox", "default", link, app.changed.clone());
        *host.status.lock() = Status::Reconnecting { why: String::new(), retry_s: 1 };
        assert!(matches!(linkless(&app, &host), Got::Down(gs) if gs[0]["state"] == "reconnecting" && gs[0]["agents"].is_string()));
        *host.status.lock() = Status::Off;
        assert!(matches!(linkless(&app, &host), Got::Gone(gs) if gs[0]["state"] == "off"));
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// L26 (TERM-50): tmux answering again through the bulk client (the fast path) takes an
    /// earlier "tmux problem" away, as a fresh start does.
    #[tokio::test]
    async fn a_fast_reconnect_clears_an_earlier_tmux_problem() {
        let Some(tm) = crate::testutil::Tmux::start("problem-clears", (80, 24), "/bin/sh") else { panic!("tmux required") };
        let tmux = crate::config::find_program("tmux", "TM_TMUX").expect("tmux on PATH");
        let link = crate::tmux::server::Link::Local { tmux, socket: tm.socket.clone(), conf: "/dev/null".into() };
        let (root, app) = crate::testutil::app_linked("problem-clears", link);
        app.tmux.local.sync_clients(&["main".to_string()]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !app.tmux.local.connected() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(app.tmux.local.connected(), "{:?}", app.tmux.local.last_words());
        *app.tmux_problem.lock() = Some("tmux stopped answering".into());
        ensure_local(&app).await;
        assert_eq!(*app.tmux_problem.lock(), None);
        app.tmux.local.disconnect();
        tm.tmux(&["kill-server"]);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_turn_ends_when_a_working_or_waiting_pane_is_done_failed_or_no_agent() {
        let layout = |states: &[(&str, Value)]| -> Vec<Value> {
            vec![json!({"items": states.iter().map(|(id, st)| json!({"id": id, "state": st})).collect::<Vec<_>>()})]
        };
        let old = Value::Array(layout(&[("a", json!("working")), ("b", json!("waiting")), ("c", json!("working")), ("d", json!(null)), ("e", json!("working"))]));
        let new = layout(&[("a", json!("done")), ("b", json!("working")), ("c", json!("failed")), ("d", json!("done")), ("e", json!(null))]);
        assert_eq!(ended_turns(&old, &new), ["a", "c", "e"]);
        assert!(ended_turns(&json!([]), &new).is_empty(), "a first layout ends nothing");
    }
}
