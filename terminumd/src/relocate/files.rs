// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! The state folder's files in a relocation (terminum-lifecycle.md AC-297): plans.json, unread.json,
//! workspaces.json, scheduled-prompts.json, web-bookmarks.json and layout.json rewritten by the map, `lastlines/<server>/` renamed.

use std::path::Path;

use serde_json::{json, Map as Object, Value};

use super::map::{name, Fate, Map, LOCAL};
use super::Report;

/// What the old server's layout gave the servers it moved: (new server id, the session names it showed).
pub type Shown = Vec<(String, Vec<String>)>;

/// Rewrites the state files in `dir` (a copy) by `map`; `private` is the old server's own tmux's id. The sessions
/// each moved server showed, for the settings' attach lists.
pub fn relocate(dir: &Path, map: &Map, private: &str, report: &mut Report) -> Result<Shown, String> {
    // members a file lacks stay absent (never a `null` added)
    edit(dir, "plans.json", report, |v, n| {
        if let Some(c) = v.get_mut("current") {
            object_keys(c, |k| map.key(k), n);
        }
        if let Some(a) = v.get_mut("archived") {
            array(a, first, |k| map.key(k), n);
        }
        if let Some(s) = v.get_mut("servers") {
            object_keys(s, |k| map.prefix(k), n);
        }
    })?;
    edit(dir, "unread.json", report, |v, n| {
        if let Some(u) = v.get_mut("unread") {
            array(u, itself, |k| map.key(k), n);
        }
        if let Some(s) = v.get_mut("servers") {
            object_keys(s, |k| map.prefix(k), n);
        }
    })?;
    edit(dir, "workspaces.json", report, |v, n| {
        if let Some(p) = v.get_mut("panes") {
            object_keys(p, |k| map.state_key(k), n);
        }
    })?;
    edit(dir, "scheduled-prompts.json", report, |v, n| array(v, |e| e.get_mut("pane"), |k| map.key(k), n))?;
    // a bookmark's host follows its pane; one of a dropped server goes, with the text it holds
    edit(dir, "web-bookmarks.json", report, |v, n| {
        let Some(items) = v.get_mut("items").and_then(Value::as_array_mut) else { return };
        items.retain_mut(|e| {
            let f = e["key"].as_str().map_or(Fate::Same, |k| map.key(k));
            n.fate(&f);
            match f {
                Fate::Same => true,
                Fate::Drop => false,
                Fate::To(new) => {
                    e["host"] = crate::tmux::parse_key(&new).map_or(Value::Null, |(h, _, _)| if h == LOCAL { Value::Null } else { Value::from(h) });
                    e["key"] = Value::from(new);
                    true
                }
            }
        });
    })?;
    let mut shown = Vec::new();
    edit(dir, "layout.json", report, |v, n| shown = layout(v, map, private, n))?;
    Ok(shown)
}

fn first(e: &mut Value) -> Option<&mut Value> {
    e.get_mut(0)
}

fn itself(e: &mut Value) -> Option<&mut Value> {
    Some(e)
}

/// Counts of one file.
#[derive(Default)]
pub struct Counts {
    pub rewritten: usize,
    pub dropped: usize,
}

impl Counts {
    pub fn fate(&mut self, fate: &Fate) {
        match fate {
            Fate::To(_) => self.rewritten += 1,
            Fate::Drop => self.dropped += 1,
            Fate::Same => {}
        }
    }
}

/// Reads `dir/file` (none: nothing to do), lets `f` change it, writes it back (0600) if it changed, and counts.
pub fn edit(dir: &Path, file: &str, report: &mut Report, f: impl FnOnce(&mut Value, &mut Counts)) -> Result<(), String> {
    let path = dir.join(file);
    let Ok(text) = std::fs::read_to_string(&path) else { return Ok(()) };
    let mut v: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let (before, mut n) = (v.clone(), Counts::default());
    f(&mut v, &mut n);
    // unchanged: the copied bytes stay as they were
    if v != before {
        crate::config::write_private(&path, v.to_string().as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    report.add(file, "rewritten", n.rewritten);
    report.add(file, "dropped", n.dropped);
    Ok(())
}

/// An object's keys by `fate`: renamed, or the entry dropped.
pub fn object_keys(v: &mut Value, fate: impl Fn(&str) -> Fate, n: &mut Counts) {
    let Some(o) = v.as_object_mut() else { return };
    *o = std::mem::take(o).into_iter().filter_map(|(k, val)| {
        let f = fate(&k);
        n.fate(&f);
        match f {
            Fate::Same => Some((k, val)),
            Fate::To(new) => Some((new, val)),
            Fate::Drop => None,
        }
    }).collect();
}

/// An array's elements by the string `at(element)` holds: rewritten there, or the element dropped.
pub fn array(v: &mut Value, at: impl for<'a> Fn(&'a mut Value) -> Option<&'a mut Value>, fate: impl Fn(&str) -> Fate, n: &mut Counts) {
    let Some(a) = v.as_array_mut() else { return };
    a.retain_mut(|e| {
        let Some(s) = at(e) else { return true };
        let f = s.as_str().map_or(Fate::Same, &fate);
        n.fate(&f);
        match f {
            Fate::To(new) => {
                *s = Value::from(new);
                true
            }
            Fate::Drop => false,
            Fate::Same => true,
        }
    });
}

/// A server entry's `host`: null for the server's own machine.
fn host_of(id: &str) -> Value {
    if name(id) == LOCAL { Value::Null } else { Value::from(name(id)) }
}

/// layout.json: the old server's own sessions (top level) never stay there, so the new server's first start
/// restores none of them (restore.rs `at_start`): they move under their server's new id, with the checkpoint's
/// time (a host restores a layout only when its tmux started after it), or go with it.
fn layout(v: &mut Value, map: &Map, private: &str, n: &mut Counts) -> Shown {
    let mut shown = Vec::new();
    let names = |sessions: &Value| sessions.as_array().into_iter().flatten().filter_map(|s| s["name"].as_str().map(str::to_string)).collect::<Vec<_>>();
    if !v["servers"].is_object() {
        v["servers"] = json!({});
    }
    // members a file lacks stay absent
    for (id, entry) in v["servers"].as_object_mut().expect("an object").iter_mut() {
        n.dropped += entry.get_mut("sessions").map_or(0, |s| scoped_sessions(s, id, map));
    }
    n.dropped += v.get_mut("sessions").map_or(0, |s| scoped_sessions(s, private, map));
    let mut servers = Object::new();
    for (id, mut entry) in std::mem::take(v["servers"].as_object_mut().expect("an object")) {
        let f = map.server(&id);
        n.fate(&f);
        match f {
            Fate::Same => _ = servers.insert(id, entry),
            Fate::To(new) => {
                entry["host"] = host_of(&new);
                shown.push((new.clone(), names(&entry["sessions"])));
                servers.insert(new, entry);
            }
            Fate::Drop => {}
        }
    }
    // a pruned copy for the same machine (--same-machine) keeps its own tmux's sessions where they are
    let own = map.server(private);
    if own != Fate::Same {
        let top = v.as_object_mut().map(|o| (o.remove("sessions"), o.remove("identity"))).unwrap_or_default();
        if let (Some(sessions), identity) = top
            && sessions.as_array().is_some_and(|a| !a.is_empty()) {
            n.fate(&own);
            if let Fate::To(new) = own {
                shown.push((new.clone(), names(&sessions)));
                servers.insert(new.clone(), json!({"host": host_of(&new), "at": v["at"].clone(), "identity": identity.unwrap_or_default(), "sessions": sessions}));
            }
        }
        v["sessions"] = json!([]);
    }
    v["servers"] = Value::Object(servers);
    let mut hosts: Vec<Value> = Vec::new();
    for h in v["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let f = map.host(h);
        n.fate(&f);
        let h = match f { Fate::Same => h.to_string(), Fate::To(new) => new, Fate::Drop => continue };
        if h != LOCAL && !hosts.contains(&Value::from(h.as_str())) {
            hosts.push(h.into());
        }
    }
    v["hosts"] = Value::Array(hosts);
    shown
}

/// Leaves out of a server's restore list each tmux session whose panes all go with removed projects; one that
/// lists no pane goes in a keep scope (it is no kept project's) and stays in a drop scope. How many went.
fn scoped_sessions(sessions: &mut Value, server: &str, map: &Map) -> usize {
    let Some(list) = sessions.as_array_mut() else { return 0 };
    let before = list.len();
    list.retain(|s| {
        let keys: Vec<String> = s["windows"].as_array().into_iter().flatten().flat_map(|w| w["panes"].as_array().into_iter().flatten())
            .filter_map(|p| p["id"].as_str().map(|id| format!("tmux:{server}:{id}"))).collect();
        if keys.is_empty() { !map.unowned_goes() } else { !keys.iter().all(|k| map.pane_gone(k)) }
    });
    before - list.len()
}

/// The server id a `lastlines/` folder is named after (`lastlines::folder`: `:` written `@`, which no name holds).
pub fn lastlines_id(folder: &str) -> Option<String> {
    let id = folder.replacen('@', ":", 1);
    (super::map::split_id(&id).is_some() && crate::lastlines::folder(&id) == folder).then_some(id)
}

/// `lastlines/<folder(server id)>/` of the source copied into the copy `to` under its server's new id, or left out
/// with a dropped one; each from its old name, so servers that swap names never meet.
pub fn lastlines(from: &Path, to: &Path, map: &Map, report: &mut Report) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(from) else { return Ok(()) };
    for e in entries.flatten() {
        let old = e.file_name().to_string_lossy().to_string();
        let fate = lastlines_id(&old).map_or(Fate::Same, |id| map.server(&id));
        let new = match &fate {
            Fate::Drop => {
                report.add("lastlines/", "dropped", 1);
                continue;
            }
            Fate::To(id) => crate::lastlines::folder(id),
            Fate::Same => old.clone(),
        };
        report.add("lastlines/", "rewritten", usize::from(matches!(fate, Fate::To(_))));
        let dir = to.join(&new);
        super::copy_tree(&e.path(), &dir)?;
        // each pane's file names its key; a removed pane's goes
        for file in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().to_string();
            let mut gone = false;
            edit(&dir, &name, &mut Report::default(), |v, n| {
                if let Some(k) = v.get_mut("key") {
                    let f = k.as_str().map_or(Fate::Same, |k| map.key(k));
                    n.fate(&f);
                    match f {
                        Fate::To(new) => *k = Value::from(new),
                        Fate::Drop => gone = true,
                        Fate::Same => {}
                    }
                }
            })?;
            if gone {
                std::fs::remove_file(file.path()).map_err(|e| format!("{}: {e}", file.path().display()))?;
                report.add("lastlines/", "files dropped", 1);
            }
        }
    }
    Ok(())
}
