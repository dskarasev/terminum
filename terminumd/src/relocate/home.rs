// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! The home folder's part of a relocation (terminum-lifecycle.md AC-297): settings.json's hosts, attach lists and
//! theme rules, and `sessions/<id(host, path)>/` renamed by the new host, the pane keys inside rewritten.

use std::path::Path;

use serde_json::{json, Value};

use super::files::{array, edit, object_keys, Counts, Shown};
use super::map::{split_id, Fate, Map, LOCAL};
use super::Report;

/// A host's tmux socket as its record says: `default` until a record can name another.
pub fn host_socket(settings: &Value, host: &str) -> String {
    settings["hosts"][host]["socket"].as_str().unwrap_or("default").to_string()
}

/// Adds `names` to the list at `v` (an array of session names), each once.
fn add(v: &mut Value, names: impl IntoIterator<Item = String>) {
    let mut list: Vec<Value> = v.as_array().cloned().unwrap_or_default();
    for n in names {
        if !list.contains(&Value::from(n.as_str())) {
            list.push(n.into());
        }
    }
    *v = Value::Array(list);
}

/// settings.json in `home`: hosts renamed or dropped, a host's server that became one of this machine's attached by
/// its sessions, a server of the old machine that became a host's shown there by its sessions (`shown`), the theme
/// rules of hosts following them.
pub fn settings(home: &Path, map: &Map, shown: &Shown, report: &mut Report) -> Result<(), String> {
    let (mut failed, mut notes) = (None, Vec::new());
    edit(home, "settings.json", report, |v, n| {
        if let Err(e) = settings_value(v, map, shown, n, &mut notes) {
            failed = Some(e);
        }
    })?;
    notes.into_iter().for_each(|t| report.note(t));
    failed.map_or(Ok(()), Err)
}

fn settings_value(v: &mut Value, map: &Map, shown: &Shown, n: &mut Counts, notes: &mut Vec<String>) -> Result<(), String> {
    if !v.is_object() {
        return Err("settings.json is not an object".into());
    }
    let mut to_local: Vec<(String, Vec<String>)> = Vec::new();
    let mut to_host: Vec<(String, Vec<String>)> = shown.clone();
    let mut hosts = v["hosts"].as_object().cloned().unwrap_or_default();
    for (host, rec) in std::mem::take(&mut hosts) {
        let f = map.host(&host);
        n.fate(&f);
        match f {
            Fate::Same => _ = hosts.insert(host, rec),
            Fate::Drop => {}
            Fate::To(new) if new == LOCAL => {
                let id = format!("{host}:{}", rec["socket"].as_str().unwrap_or("default"));
                to_local.push((id, crate::config::strings(&rec["attach"])));
            }
            Fate::To(new) if v["hosts"].get(&new).is_some() && map.host(&new) == Fate::Same => return Err(format!("host {host} cannot become {new}: settings.json has a host {new} already")),
            Fate::To(new) => _ = hosts.insert(new, rec),
        }
    }
    let mut attach = v["attach"].as_object().cloned().unwrap_or_default();
    for (socket, list) in std::mem::take(&mut attach) {
        match map.server(&format!("{LOCAL}:{socket}")) {
            Fate::Same => _ = attach.insert(socket, list),
            Fate::Drop => n.dropped += 1,
            Fate::To(new) => {
                n.rewritten += 1;
                to_host.push((new, crate::config::strings(&list)));
            }
        }
    }
    for (old, names) in to_local {
        if let Fate::To(new) = map.server(&old) {
            to_host.push((new, names));
        }
    }
    for (id, names) in to_host {
        let Some((host, socket)) = split_id(&id) else { continue };
        if host == LOCAL {
            add(attach.entry(socket.to_string()).or_insert(json!([])), names);
            continue;
        }
        let rec = hosts.entry(host.to_string()).or_insert_with(|| {
            notes.push(format!("host {host} added to settings.json, off: check its ssh line, then `terminum hosts on {host}`"));
            json!({"ssh": [host], "off": true})
        });
        // a host's `terminum` session is shown without being attached, and cannot be
        add(&mut rec["attach"], names.into_iter().filter(|s| s != "terminum"));
    }
    v["hosts"] = Value::Object(hosts);
    v["attach"] = Value::Object(attach);
    if let Some(themes) = v.pointer_mut("/themes/hosts") {
        object_keys(themes, |h| match map.host(h) {
            Fate::To(new) if new == LOCAL => Fate::Drop,
            f => f,
        }, n);
    }
    Ok(())
}

/// `sessions/<id(host, path)>/` of the source copied into the copy `to` under its new host's id (meta.json says
/// it), the pane keys in its files rewritten; a dropped host's left out.
pub fn sessions(from: &Path, to: &Path, map: &Map, report: &mut Report) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(from) else { return Ok(()) };
    for e in entries.flatten() {
        let meta = std::fs::read_to_string(e.path().join("meta.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
        let (host, path) = meta.as_ref().map(|m| (m["host"].as_str(), m["path"].as_str())).unwrap_or_default();
        let (Some(host), Some(path)) = (host, path) else {
            report.note(format!("sessions/{}: no meta.json naming its host and folder, not copied", e.file_name().to_string_lossy()));
            continue;
        };
        let (name, host) = match map.host(host) {
            Fate::Drop => {
                report.add("sessions/", "dropped", 1);
                continue;
            }
            Fate::To(new) => (crate::sent::id(&new, path), new),
            Fate::Same => (e.file_name().to_string_lossy().to_string(), host.to_string()),
        };
        let dir = to.join(&name);
        if dir.exists() {
            return Err(format!("sessions/{name}: two projects' folders would be one"));
        }
        super::copy_tree(&e.path(), &dir)?;
        if meta.as_ref().is_some_and(|m| m["host"] != host.as_str()) {
            crate::config::write_private(&dir.join("meta.json"), json!({"host": host, "path": path}).to_string().as_bytes()).map_err(|e| e.to_string())?;
            report.add("sessions/", "rewritten", 1);
        }
        if keys_inside(&dir, map, report)? {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            report.add("sessions/", "dropped with their project", 1);
        }
    }
    Ok(())
}

/// A project folder's files keyed by pane: ends.jsonl (a line each, its `key`), quotes.json and asked.json (by key).
/// Whether they hold no entry, having lost some or in a keep scope: the folder is no kept pane's.
fn keys_inside(dir: &Path, map: &Map, report: &mut Report) -> Result<bool, String> {
    let (mut dropped, mut left) = (0, 0);
    for file in ["quotes.json", "asked.json"] {
        edit(dir, file, report, |v, n| {
            object_keys(v, |k| map.key(k), n);
            dropped += n.dropped;
            left += v.as_object().map_or(0, |o| o.len());
        })?;
    }
    let path = dir.join("ends.jsonl");
    let Ok(text) = std::fs::read_to_string(&path) else { return Ok((dropped > 0 || map.unowned_goes()) && left == 0) };
    let mut lines: Value = Value::Array(text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect());
    let mut n = Counts::default();
    array(&mut lines, |e| e.get_mut("key"), |k| map.key(k), &mut n);
    let out: String = lines.as_array().into_iter().flatten().map(|l| l.to_string() + "\n").collect();
    crate::config::write_private(&path, out.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    report.add("ends.jsonl", "rewritten", n.rewritten);
    report.add("ends.jsonl", "dropped", n.dropped);
    Ok((dropped + n.dropped > 0 || map.unowned_goes()) && left + lines.as_array().map_or(0, Vec::len) == 0)
}

