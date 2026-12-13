// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
// Session navigator: tmux sessions (a host's session: the host) as groups, their windows and
// panes as rows.
// A row: its folder's bar (full for the session shown, pulsing while its agent works), an orange
// strip when it has bookmarks (AC-57), the window
// number and title, then host · program · folder · titles, and a coding agent's state in a
// column of its own.
import { openReport } from "./reportlink.js";
import { folderHues, folderKey, hostHues } from "./dircolors.js";
import { subOf } from "./follow.js";
import { icon } from "./icons.js";
import { glide } from "./listmove.js";
import { planPct, planTrack } from "./planrow.js";
import { arranged } from "./reorder.js";
import { PROJECT_HUES, el, hueColor, iconButton, plural, pointerKey, projectColor, projectHue } from "./listparts.js";
import { boardUrl, taskUrl } from "./tasklink.js";
import { atWork } from "./cardstate.js";
import { closingMark, overTasks } from "./closing.js";
import { headWords, hostLine, hostState, hostsInside, innerLine } from "./navhost.js";

// A coding agent's state: waiting for the user, failed; working is its bar's pulse (folderBar), done nothing
// but a quiet terminal mark and that pulse (atWork) while a shell, a monitor or a task it started still runs
// (terminumd reads Claude Code's footer, AC-39).
const STATES = {
  waiting: { label: "Waiting for your answer", icon: "circle-help" },
  failed: { label: "Failed", icon: "triangle-alert" },
  background: { label: "Done; a shell, a monitor or a task it started still runs", icon: "terminal", size: 14 },
};
// Waiting sessions the user showed (AC-39): their ? goes at once, until they wait anew.
const seenWaits = new Set();
/** Marks the waiting rows of `groups` the user saw (`shown`: the session shown now) with `seen`;
 *  a row that stopped waiting is forgotten. */
export function seeWaits(groups, shown) {
  for (const it of (groups ?? []).flatMap((g) => g.items ?? [])) {
    if (it.state !== "waiting") { seenWaits.delete(it.id); continue; }
    if (it.id === shown) seenWaits.add(it.id);
    it.seen = seenWaits.has(it.id);
  }
}
/** A row's state as its mark shows it: a waiting one the user saw shows none, a done one whose
 *  shell still runs "background". */
export const shownState = (it) => (it.state === "waiting" && it.seen ? null : it.state === "done" && it.background ? "background" : it.state);

export function stateIcon(state, size) {
  const s = STATES[state];
  if (!s) return null;
  size ??= s.size ?? 16;
  const wrap = document.createElement("span");
  wrap.className = `state ${state}`;
  wrap.title = s.label;
  wrap.setAttribute("role", "img");
  wrap.setAttribute("aria-label", s.label);
  wrap.append(icon(s.icon, size));
  return wrap;
}

let hues = new Map();                  // each folder's hue (AC-01): the last list's, for a row drawn without one too (a card's, terminum-kanban.md AC-134)
let hostHue = new Map();               // each host's hue (AC-01): the last list's, for the shown pane's header too
/** A host's color (AC-01), null for a host the list has not shown. */
const hostColor = (host) => { const h = hostHue.get(host); return h == null ? null : hueColor(h, "host"); };
// a coding agent's own mark (their owners' trademarks, outside terminum's licenses: NOTICE)
const MARKS = { claude: ["agents/claude.svg", "Claude Code"], codex: ["agents/codex.svg", "Codex"] };
// a program shown by its mark alone, by its name as tmux has it (no coding agent's input box: its own full screen)
const PROGRAM_MARKS = { opencode: ["agents/opencode.svg", "OpenCode"] };
const markOf = (item) => MARKS[item.agent] ?? PROGRAM_MARKS[[...(item.sub ?? []), item.title].find((p) => Object.hasOwn(PROGRAM_MARKS, p))];

/** A coding agent's name ("Claude Code"), undefined for another program. */
export const agentName = (agent) => MARKS[agent]?.[1];

/** What runs in a pane, as an icon: a coding agent's or OpenCode's mark, else the terminal's (also when a mark
 *  file was left out of the build). */
export function agentMark(item, size = 14) {
  const [src, name] = markOf(item) ?? [];
  const wrap = el("span", "agmark");
  wrap.title = name ?? "Terminal";
  const terminal = () => { wrap.classList.add("term"); return icon("terminal", Math.round(size * 0.72)); };   // white on a dark gray tile (style.css)
  if (!src) { wrap.append(terminal()); return wrap; }
  const img = Object.assign(document.createElement("img"), { src, alt: "", width: size, height: size, draggable: false });
  img.addEventListener("error", () => img.replaceWith(terminal()));
  wrap.append(img);
  return wrap;
}
let lastShown;                         // the session shown when the list was last drawn

/** The bar beside a session's two lines in its folder's color: at full strength for the session
 *  the page shows, half otherwise, pulsing while a coding agent in it works. (A dot read as "unread".) */
export function folderBar(item, shown = false, busy = false, project = null) {
  const d = el("span", "pbar" + (shown ? " on" : "") + (busy ? " busy" : ""));
  const key = folderKey(item), hue = key && hues.get(key);
  if (busy) d.style.animationDelay = `-${Math.round(performance.now()) % 1400}ms`;   // one breath, however often its row is drawn anew (style.css pulse-bar)
  if (project) d.style.setProperty("--dot", projectColor(project));   // a project's rows: its color, not the folder's (AC-92)
  else if (hue != null) d.style.setProperty("--dot", hueColor(hue.toFixed(1), "dir"));
  d.title = (key ? `Folder ${key.split("\n")[1]}` : "No folder") + (busy ? (item.state === "working" ? ", working" : ", its background work runs") : "");
  return d;
}

/** The hue of the `n`th tmux group (AC-92): the palette's from its turn on, the first at least 60° from
 *  the part's over it (`above`; null: none) and from a project's under it (`below`, fixed; null: none). */
export function groupHue(n, above, below = null) {
  const off = (h, o) => o === null || Math.abs(((h - o + 540) % 360) - 180) >= 60;
  const far = (h) => off(h, above) && off(h, below);
  const turn = PROJECT_HUES.map((_, i) => PROJECT_HUES[(n + i) % PROJECT_HUES.length]);
  return turn.find(far) ?? turn[0];
}

/** A row's second line (AC-01): host and folder first, then its titles; what runs there (the
 *  program, a quick shell's mark) at the right edge. */
function rowLine(item) {
  const sub = subOf(item), dir = sub.findIndex((p) => /^[~/]/.test(p));
  const progs = dir > 0 ? sub.slice(0, dir) : dir < 0 ? sub.slice(0, 1) : [];
  const rest = dir >= 0 ? sub.slice(dir) : sub.slice(1);
  const s = metaLine([...(item.host ? [item.host] : []), ...rest], !!item.host);
  if (progs.length) {
    const r = el("span", "progs");
    progs.forEach((p, i) => { if (i) r.append(el("span", "sep", "·")); r.append(el("span", ["prog", AGENT_WORDS[p]].filter(Boolean).join(" "), p)); });
    s.append(r);
  }
  return s;
}

const AGENT_WORDS = { claude: "ag-claude", codex: "ag-codex", opencode: "ag-opencode" };   // the program's own name, in its color

/** "a · b · c" as spans: the last part (a title, else the folder) shortens first, a program's
 *  name (a word right after the host) never. */
export function metaLine(parts, hostFirst) {
  const s = el("span", "s");
  const prog = hostFirst ? 1 : 0;
  parts.forEach((p, i) => {
    if (i) s.append(el("span", "sep", "·"));
    const cls = i === 0 && hostFirst ? "host" : i === parts.length - 1 ? "last" : i === prog && /^[\w.+-]+$/.test(p) ? "prog" : "";
    const part = el("span", [cls, AGENT_WORDS[p]].filter(Boolean).join(" "), p);
    if (cls === "host") part.style.setProperty("--hostc", hostColor(p));   // null: none, the list's fallback
    s.append(part);
  });
  return s;
}

/** The key a group's collapsed state is remembered by: its window or tmux session, and host. */
export const groupKey = (g) => `${g.kind}\n${g.label}${g.session ? " " + g.session : ""}\n${g.host ?? ""}`;

function matches(item, q) {
  if (!q) return true;
  return [item.title, item.host ?? "", ...subOf(item)].join(" ").toLowerCase().includes(q);
}

/** A group's count: its sessions (its rows, not their panes or quick shells under them), said in words. */
const sessionCount = (n) => el("span", "count", n ? plural(n, "session") : "");   // a group without rows says its state instead


/** Open tasks by session (terminumd's): a row shows them, each opening its window on the board (AC-113). */
let taskMarks = {}, projectTasks = {};
/** terminumd's `taskmarks`: open tasks by session, tasks by project. */
export function setTaskMarks(m) {
  taskMarks = m.marks ?? {}; projectTasks = m.counts ?? {}; reportMarks = m.reports?.sessions ?? {};
  for (const heard of marksHeard) heard(m);
}
/** Each session's unread reports, newest first (terminum-reports.md AC-273); what else hears the marks (the Inbox). */
let reportMarks = {};
const marksHeard = [];
export const onTaskMarks = (fn) => marksHeard.push(fn);
export const taskMarksOf = (id) => taskMarks[id] ?? [];
export const tasksOfProject = (id) => projectTasks[id] ?? 0;

/** One session's row: the list's, and a card's on the board (terminum-kanban.md AC-134). */
export function row(item, current, onPick, movable, child = false, marked = new Map(), opts = {}) {
  const li = document.createElement("li");
  if (movable) li.dataset.drag = "row";           // dragged by its body (reorder.js); not while a filter shows a subset
  const b = el("button", "item" + (child ? " child" : "") + (item.id === current ? " on" : "") + (item.offline ? " offline" : ""));
  b.type = "button";
  b.dataset.id = item.id;
  if (item.id === current) b.setAttribute("aria-current", "true");
  const txt = el("span", "txt");
  const head = el("span", "head");
  const idx = el("span", "idx", child ? "" : item.index || "");
  if (item.index && !child) idx.title = item.host ?? "This machine";     // where the window runs
  head.append(idx, agentMark(item), el("span", "t", item.title));
  const reports = reportMarks[item.id] ?? [];          // the unread reports it made (terminum-reports.md AC-273)
  if (reports.length) {
    const m = el("span", "taskmark reportmark");
    m.append(icon("mail", 12), String(reports.length));
    m.title = `${reports.length === 1 ? "An unread report" : `${reports.length} unread reports`}: open ${reports[0]}`;
    m.addEventListener("click", (e) => { e.stopPropagation(); openReport(reports[0]); });
    head.append(m);
  }
  const open = taskMarksOf(item.id), over = overTasks(item, open);   // its done tasks stay while it closes (terminum-dispatcher.md AC-299)
  for (const task of [...over, ...open]) {
    const t = el("span", "taskmark", task);
    if (over.includes(task)) { t.classList.add("over"); t.prepend(icon("check", 11)); }
    t.title = over.includes(task) ? `${task} is done: open it on the board` : `Open ${task} on the board`;
    t.addEventListener("click", (e) => { e.stopPropagation(); if (opts.onTask) opts.onTask(task); else location.href = taskUrl(task); });
    head.append(t);
  }
  const closing = closingMark(item);
  if (closing) head.append(closing);
  if (item.plan) head.append(planPct(item, onPick));
  txt.append(head);
  if (item.plan) txt.append(planTrack(item.plan));
  if (item.host || item.sub?.length) txt.append(rowLine(item));
  const st = el("span", "st");
  const clone = opts.onClone && !child;
  if (item.unread) {                               // its agent finished a turn nobody has looked at (AC-93): the row hatched (projects.css)
    b.classList.add("unread");
    b.title = "Unread: its agent finished";
    b.setAttribute("aria-description", b.title);
  }
  const mark = stateIcon(shownState(item));
  const said = item.why || item.tool;              // what its agent's hooks say it waits for or runs (AC-39)
  if (mark && said) { mark.title = `${mark.title}: ${said}`; mark.setAttribute("aria-label", mark.title); }
  if (mark) st.append(mark);
  if (item.manager) {                              // its project's manager, terminumd's word (terminum-agents.md AC-174)
    const crown = el("span", "mgr");
    crown.append(icon("crown", 12));
    crown.title = "Manager: it runs its project by terminum's tools";
    crown.setAttribute("role", "img");
    crown.setAttribute("aria-label", "Manager");
    st.append(crown);
  }
  if (item.subagents) {
    const n = el("span", "subs");
    n.append(icon("bot", 11), String(item.subagents));
    n.title = plural(item.subagents, "subagent");
    st.append(n);
  }
  const bar = folderBar(item, item.id === current, atWork(item), opts.project);
  b.append(bar, txt, st);
  // its bookmarks and open reminders: a wavy orange and a wavy pink line at the row's right edge
  const has = marked.get(item.id);
  if (has) {
    const waves = el("span", "waves");
    for (const [on, cls, title] of [[has.mark, "wave mark", "It has bookmarks"], [has.remind, "wave remind", "It has open reminders"]]) {
      if (!on) continue;
      const w = el("span", cls);
      w.title = title;
      waves.append(w);
    }
    b.append(waves);
  }
  b.addEventListener("click", () => onPick(item.id));
  li.append(b);
  // a new window beside it, in its folder (AC-07)
  if (clone) li.append(iconButton("clone", "copy-plus", `Clone ${item.title}`, "Clone: a new window in its folder", () => opts.onClone(item)));
  return li;
}

export { hostState, serverDown, stalls } from "./navhost.js";

// A group's header collapses and expands it; while a filter is typed every match is shown. A
// host's group has a menu of its own (onHost(group, button)), also while it has no rows, and
// while its tmux runs other sessions an icon that offers them (onImport(group), AC-89).
// Projects (AC-92) stand among them in one order, each its sessions with their panes and quick shells,
// which their tmux groups then leave out; every row has its Clone button (onClone(item)).
/** Which rows go where: a project's session takes its window's other panes and its quick shells
 *  with it, and they leave their group. {kids(top), topsOf(project), leftOf(group)}. terminumd's
 *  raise (terminumd/src/page/raise.rs `place_of`) holds the same rule. */
function membership(groups, projects) {
  const all = groups.flatMap((g) => g.items), win = (it) => it.id.slice(0, it.id.lastIndexOf(":") + 1) + it.window;
  const byId = new Map(all.map((it) => [it.id, it]));
  const under = new Map();                         // a window's first pane or a quick shell's pane -> what goes under it
  const firsts = new Map(all.filter((it) => !(it.pane > 1)).map((it) => [win(it), it]));
  for (const it of all) {
    const top = it.quickOf ? byId.get(it.quickOf) : it.pane > 1 ? firsts.get(win(it)) : null;
    if (top) under.set(top.id, [...(under.get(top.id) ?? []), it]);
  }
  const kids = (top) => under.get(top.id) ?? [];
  const taken = new Set(projects.flatMap((p) => p.members).flatMap((k) => [k, ...(byId.has(k) ? kids(byId.get(k)).map((it) => it.id) : [])]));
  return { kids, topsOf: (p) => p.members.map((k) => byId.get(k)).filter(Boolean), leftOf: (g) => g.items.filter((it) => !taken.has(it.id)) };
}

/** The project that holds session `id` as the list places it (a window's other panes and quick shells go with their
 *  session), or null (terminum-agents.md AC-39): one map a layout and projects, however many ask. */
let placed = { groups: null, projects: null, of: new Map() };
export function projectOfSession(groups, projects, id) {
  if (placed.groups !== groups || placed.projects !== projects) {
    const { kids, topsOf } = membership(groups, projects), of = new Map();
    for (const p of projects) for (const t of topsOf(p)) for (const it of [t, ...kids(t)]) of.set(it.id, p);
    placed = { groups, projects, of };
  }
  return placed.of.get(id) ?? null;
}

const projectKey = (p) => `project\n${p.id}`;

/** The sessions among a group's rows `left`: a window's first pane, not the panes and quick shells under it. */
const sessionsOf = (left) => left.filter((it) => !(it.pane > 1) && !(it.quickOf && left.some((x) => x.id === it.quickOf)));

/** The sessions the tmux group `wid` lists, in order, whether it is collapsed or filtered: its
 *  menu's New Window and Close Group. */
export function groupRows(groups, projects, wid) {
  return listParts(groups, projects).find((part) => part.place === `group\n${wid}`)?.tops.map((it) => it.id) ?? [];
}

/** The list's parts as drawn (`order`: terminumd's, projects and groups together), whether collapsed
 *  or filtered: {place, tops, rows}: `tops` its sessions, `rows` with the panes under them. */
export function listParts(groups, projects, order = []) {
  const { kids, topsOf, leftOf } = membership(groups, projects);
  return arranged(groups, projects, order).map(({ project: p, group: g }) => {
    if (p) {
      const tops = topsOf(p);
      return { place: projectKey(p), tops, rows: tops.flatMap((t) => [t, ...kids(t)]) };
    }
    const rows = leftOf(g);
    return { place: `group\n${g.wid}`, tops: sessionsOf(rows), rows };
  }).filter((part) => part.rows.length);
}

export function renderNav(list, groups, current, query, onPick, collapsed, onToggle, marked = new Map(), onHost = null, onCopy = null, onImport = null,
  { projects = [], order = [], onClone = null, onProjectNew = null, onGroupNew = null, onProjectMenu = null, onProjectRename = null, onGroupMenu = null, onReconnect = null, onTask = null, show = () => true, boardShown = null, empty = "No tmux sessions." } = {}) {
  const q = query.trim().toLowerCase();
  const frag = document.createDocumentFragment();
  // a session of the user's tmux on a host that is down waits for that host: the same state, the same look
  hues = folderHues(groups.flatMap((g) => g.items.map(folderKey)));
  hostHue = hostHues(groups.flatMap((g) => [g.host, ...g.items.map((it) => it.host)]));
  const down = new Map(groups.filter((g) => g.host && !g.attached && g.state && g.state !== "attached").map((g) => [g.host, g.state]));
  let shown = 0;
  const { kids, topsOf, leftOf } = membership(groups, projects);
  const { inside, placed } = q ? { inside: new Map(), placed: new Set() } : hostsInside(groups, leftOf, (g) => sessionsOf(g.items).map((it) => projectOfSession(groups, projects, it.id)), show);
  let above = null, tinted = 0;                    // the hue of the part drawn last; the groups tinted so far
  // New Window, a header's first button: one [+] for a project and a tmux session's group
  const newButton = (name, where, act) => iconButton("new", "plus", `New window in ${name}`, `A new window in ${where}`, act);
  // what it is, left of its name: a dot in a project's color (a tag on what the user gathered), a thin >_ for a tmux session
  const kindMark = (cls, title, inner = []) => { const k = el("span", `gkind ${cls}`); k.title = title; k.append(...inner); return k; };
  const drawProject = (p, id) => {
    const tops = topsOf(p);
    const rows = tops.filter((t) => [t, ...kids(t)].some((it) => matches(it, q)));
    if (q && !rows.length) return;                 // a project with no session stands unless a filter is on
    shown += rows.length;
    const key = projectKey(p), closed = !q && collapsed.has(key);
    const sec = el("section", "grp project");
    sec.dataset.pid = p.id;
    sec.dataset.part = id;
    sec.style.setProperty("--proj", projectColor(p));
    above = projectHue(p);
    const h = el("h2");
    if (!q) h.dataset.drag = "part";
    const t = el("button", "toggle");
    t.type = "button";
    t.setAttribute("aria-expanded", String(!closed));
    t.addEventListener("click", () => onToggle(key));
    const count = sessionCount(tops.length);
    if (closed && tops.some((it) => it.id === current || kids(it).some((k) => k.id === current))) count.classList.add("on");
    const name = el("span", "label", p.name);
    if (onProjectRename) {                         // its name, double-clicked, is renamed (also ⋯ Rename…)
      name.title = "Double-click to rename";
      name.addEventListener("dblclick", (e) => { e.stopPropagation(); onProjectRename(p); });
    }
    t.append(icon("chevron-down", 14), kindMark("isproject", "Project: sessions you gathered"), name, count);
    const acts = el("span", "acts");               // a fixed column: the counts line up whatever buttons follow
    h.append(t, acts);
    if (onProjectNew) acts.append(newButton(p.name, p.dir || "its folder", () => onProjectNew(p, tops.at(-1))));
    if (p.id !== boardShown) {                     // its tasks on the board: a link, so ⌘-click opens a tab (AC-92)
      const a = pointerKey(el("a", "boardkey"));
      Object.assign(a, { href: boardUrl(p.id), title: `${p.name}'s tasks on the board`, draggable: false });
      a.setAttribute("aria-label", `Board of ${p.name}`);
      a.append(icon("board", 14));
      acts.append(a);
    }
    if (onProjectMenu) {
      const m = iconButton("hostbtn", "ellipsis", `Project ${p.name}`, `${p.name}: new session, rename, move, delete, close`, (b) => onProjectMenu(p, b));
      m.setAttribute("aria-haspopup", "true");
      acts.append(m);
    }
    sec.append(h);
    if (!closed) {
      const ul = el("ul");
      ul.dataset.project = p.id;
      for (const top of rows) {
        const li = row(top, current, onPick, !q, false, marked, { onClone, onTask, project: p });
        const ks = kids(top);
        if (ks.length) {
          const kl = el("ul", "kids");
          for (const k of ks) kl.append(row(k, current, onPick, false, true, marked, { onTask, project: p }));
          li.append(kl);
        }
        ul.append(li);
      }
      sec.append(ul);
    }
    for (const g of inside.get(p.id) ?? []) drawGroup(g, null, null, { sec, p });   // its host, at its foot (AC-290)
    frag.append(sec);
  };
  const drawGroup = (g, id, below, into = null) => {
    const left = leftOf(g), items = left.filter((it) => matches(it, q));
    const own = g.host || g.attached;            // a host's group, or a session of the user's tmux (AC-89)
    if (!items.length && !(own && !q)) return;
    shown += items.length;
    const key = groupKey(g);
    const closed = !q && collapsed.has(key);
    const gs = g.state === "absent" && g.host && down.has(g.host) ? down.get(g.host) : g.state;
    const state = own ? hostState(g) : "";
    // its one line instead of a list: a string (maybe "") at a project's foot or for a host all in projects, else null
    const line = into ? innerLine(g, state, into.p) : q ? null : hostLine(g, left, state, () => sessionsOf(g.items).map((it) => projectOfSession(groups, projects, it.id)));
    const sec = el("section", `grp ${into ? "hostin" : "tinted"} ${g.kind}` + (g.host ? " hostgrp" : "") + (line ? " compact" : "") + (gs && gs !== "attached" ? ` ${gs}` : ""));
    if (!into) sec.style.setProperty("--proj", hueColor(above = groupHue(tinted++, above, below)));
    if (g.host) sec.style.setProperty("--hostc", hostColor(g.host));
    if (g.wid) sec.dataset.wid = g.wid;
    if (!into) sec.dataset.part = id;            // inside a project it moves with it
    const h = el("h2");
    if (g.wid && !q && !into) h.dataset.drag = "part";
    const t = el("button", "toggle");
    t.type = "button";
    t.setAttribute("aria-expanded", String(!closed));
    t.addEventListener("click", () => onToggle(key));
    const chevron = icon("chevron-down", 14);
    if (line != null) chevron.style.visibility = "hidden";   // nothing to open; kept, so the names line up
    t.append(chevron, kindMark("istmux", g.host ? `tmux session on ${g.host}` : "tmux session", [icon("terminal", 12)]), el("span", "label", g.label));
    t.append(...headWords(g, line));
    // its sessions: the rows it lists (a project's are counted there), not the panes and quick shells under them
    const count = sessionCount(sessionsOf(left).length);
    if (closed && items.some((it) => it.id === current)) count.classList.add("on");   // the shown session is inside
    t.append(count);
    const acts = el("span", "acts");
    h.append(t, acts);
    if (g.new && g.wid && onGroupNew) {
      const start = `Start session ${g.label} on ${g.host ? `${g.host}'s` : "your"} tmux`;   // the user's own that does not run (AC-89)
      acts.append(g.state === "absent" ? iconButton("new", "plus", start, start, () => onGroupNew(g))
        : newButton(g.label, g.session ?? g.label, () => onGroupNew(g, sessionsOf(left).at(-1))));
    }
    if (g.attach && onCopy) {                    // attach from another terminal (tmux -L … / ssh -t …)
      acts.append(iconButton("attach", "copy", `Copy the command that attaches to ${g.session ?? g.label}`, `Copy: ${g.attach}`, () => onCopy(g.attach), 13));
    }
    if (g.host && !g.attached && g.others > 0 && onImport) {
      const said = `Attach tmux sessions running on ${g.host} (${g.others})`;
      acts.append(iconButton("import", "import", said, said, () => onImport(g)));
    }
    if (own && onHost) {
      const m = iconButton("hostbtn", "ellipsis", g.attached ? `Session ${g.label} of your tmux${g.host ? ` on ${g.host}` : ""}` : `Host ${g.host}`,
        g.attached ? `${g.label}: detach from terminum` : `${g.host}: retry, off, on, remove`, (b) => onHost(g, b));
      m.setAttribute("aria-haspopup", "true");
      acts.append(m);
    } else if (g.wid && onGroupMenu) {             // a tmux session's group: its menu (as a right click on its header)
      const m = iconButton("hostbtn", "ellipsis", `Session group ${g.label}`, `${g.label}: new session, move, close`, (b) => onGroupMenu(g.wid, b));
      m.setAttribute("aria-haspopup", "true");
      acts.append(m);
    }
    sec.append(h);
    if (state) sec.append(el("p", "gstate", state));   // under the name, wrapped: ssh's words can be long
    if (g.reconnect && onReconnect) {                  // no more tries by itself (AC-81)
      const again = el("button", "reconnect", "Reconnect");
      again.type = "button";
      again.onclick = () => onReconnect(g);
      sec.append(again);
    }
    if (!closed && line == null) {
      const ul = el("ul");
      if (g.wid) ul.dataset.wid = g.wid;
      // a tab's panes after its first (a coding agent's subagents) go under it, and a pane's quick
      // shell (AC-88) under that pane wherever tmux has its window; a filter shows them flat
      const quickOf = new Map();
      if (!q) for (const it of items) if (it.quickOf && items.some((x) => x.id === it.quickOf)) quickOf.set(it.quickOf, [...(quickOf.get(it.quickOf) ?? []), it]);
      let parent = null;
      const kid = (it) => {
        if (!parent.kids) parent.append(parent.kids = el("ul", "kids"));
        parent.kids.append(row(it, current, onPick, false, true, marked, { onTask }));   // no Clone: a pane of its window
      };
      const quicks = (it) => { for (const k of quickOf.get(it.id) ?? []) kid(k); };
      for (const it of items) {
        if (quickOf.has(it.quickOf)) continue;     // listed under its pane
        if (!q && it.pane > 1 && parent) { kid(it); quicks(it); continue; }
        parent = row(it, current, onPick, !!g.wid && !q, false, marked, { onTask, onClone: g.new ? onClone : null });   // no tmux, no Clone
        ul.append(parent);
        quicks(it);
      }
      sec.append(ul);
    }
    (into?.sec ?? frag).append(sec);
  };
  arranged(groups, projects, order).forEach(({ id, project, group }, i, parts) => {
    if (!show(project)) return;                    // the board's chosen projects (terminum-kanban.md AC-135)
    if (project) drawProject(project, id);
    else if (!placed.has(group)) drawGroup(group, id, parts[i + 1]?.project ? projectHue(parts[i + 1].project) : null);
  });
  // the counts stand in one column: as wide as the header with the most buttons
  list.style.setProperty("--acts-n", String(Math.max(2, ...[...frag.querySelectorAll(".acts")].map((a) => a.childElementCount))));
  if (!shown) {
    frag.append(el("p", "empty", q ? "No session matches. Clear the filter to see all." : empty));
  }
  if (lastShown !== undefined && current !== lastShown) frag.querySelector(".item.on")?.classList.add("fresh");   // it settles once (motion.css)
  lastShown = current;
  glide(list, frag);                               // a project's sessions that changed order glide there (AC-92)
}

export function findItem(groups, id) {
  for (const g of groups) for (const it of g.items) if (it.id === id) return { group: g, item: it };
  return null;
}
