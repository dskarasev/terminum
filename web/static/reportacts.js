// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
// A report's footer under its body (terminum-reports.md AC-269, AC-270): Ask, Create task and Archive. Ask opens a
// message and an agent to send it to: the conversation the report was made in when it can go on (a reply, AC-270),
// else, or by choice, a new session on one of its project's agents with the message as its first prompt (+ Session's,
// terminum-dispatcher.md AC-204), the report named by its ID. Create task opens the new-task window filled from the
// report, room above for the human's words. Archive takes it out of the Inbox, undone from its toast or the
// Archived view. The footer stands while what it is built from does, so a redraw keeps a draft's focus and caret.
import { el } from "./listparts.js";
import { api, button, fillSelect, onSend } from "./kanbanutil.js";
import { sessionLink, sessionUrl } from "./tasklink.js";
import { NEW_TASK_EVENT, incidentUrl } from "./reportlink.js";
import { askWords, taskOf } from "./reportbody.js";

const REPLY = "reply";                             // the agent choice that goes on in the report's own conversation
const kept = new Map();                            // per report while the page lives: {draft, agent, asked: {name, key}}
const keptOf = (id) => kept.get(id) ?? kept.set(id, {}).get(id);
/** A button that reads as a link. */
export const link = (text, go) => button("linklike", text, go);

/** What a footer is built from: every field it reads but the answer's line, which `answerLine` writes in place. */
const viewOf = (r) => ({ id: r.id, project: r.project, replyable: !!r.replyable, why_not: r.why_not ?? "", author: r.author_name, task: r.source.task,
  incident: r.source.incident, session: r.session, archived: !!r.deleted_at });

/** "<agent> is answering", or why no answer came (AC-270). */
function answerLine(f, r) {
  const line = f.querySelector(".rpanswer");
  line.classList.toggle("rpanswering", !!r.answering);
  line.textContent = r.answering ? `${r.answering} is answering` : r.no_answer ?? "";
}

/** Report `r`'s footer: `standing`, when it was built from the same fields (its answer's line written
 *  anew), else a new one. `reopen()`: the pane reads its report again; `archive()`: the Inbox's delete with its Undo;
 *  `now()`: the report as last read, whose body a kept footer holds no copy of. */
export function footer(r, standing, { reopen, archive, now }) {
  const key = JSON.stringify(viewOf(r));
  const f = standing?.dataset.of === key ? standing : build(viewOf(r), { reopen, archive, now });
  f.dataset.of = key;
  answerLine(f, r);
  return f;
}

function build(v, { reopen, archive, now }) {
  const f = el("footer", "rpfoot");
  f.dataset.keyrow = "";
  f.append(el("p", "rpanswer"));
  if (v.archived) return f;                        // Restore stands in its body
  if (!v.replyable && v.why_not) {
    const why = el("p", "rpwhy", v.why_not);
    if (v.incident) why.append(" ", link("Open the incident", () => { location.href = incidentUrl(v.incident); }));
    else if (v.session) why.append(" ", link("Open its session", () => { location.href = sessionUrl(v.session); }));
    f.append(why);
  }
  const done = el("p", "rpasked");
  const tell = () => { const a = keptOf(v.id).asked; done.replaceChildren(...(a ? [`Asked ${a.name} in a new session · `, sessionLink(a.key)] : [])); };
  const ask = askBox(v, { reopen, tell, shown: (on) => askKey.setAttribute("aria-expanded", String(on)), back: () => askKey.focus() });
  const askKey = button("textkey", "Ask", () => (ask.node.hidden ? ask.open() : ask.hide()));
  askKey.title = "Ask an agent about this report";
  askKey.setAttribute("aria-expanded", "false");
  const make = button("textkey", "Create task", () => {
    make.focus();                                  // the window gives the focus back here when it closes (Safari does not focus a pressed key)
    dispatchEvent(new CustomEvent(NEW_TASK_EVENT, { detail: { project: v.project, ...taskOf(now()), textFirst: true, from: v.id } }));
  });
  make.title = "A new task from this report's title and message, your words above them";
  const shelve = button("textkey", "Archive", archive);
  shelve.title = "Archive (Backspace): it leaves the Inbox; Undo, or restore it from Archived reports within 30 days";
  const keys = el("div", "rpkeys");
  keys.append(askKey, make, shelve);
  f.append(done, ask.node, keys);
  tell();
  if (keptOf(v.id).draft) ask.open(false);         // a draft written before the redraw stands open
  return f;
}

/** Ask's message, its agent and Send; a refusal said under it, the message kept. */
function askBox(v, { reopen, tell, shown, back }) {
  const mine = keptOf(v.id), node = el("div", "rpask"), area = el("textarea", "field rpreply"), pick = el("select", "field rpagent"), said = el("p", "rpsaid");
  let agents = [];                                 // its project's, read as it opens
  node.hidden = true;
  area.placeholder = "Your message about this report. Markdown.";
  area.value = mine.draft ?? "";
  area.addEventListener("input", () => { mine.draft = area.value; });
  pick.setAttribute("aria-label", "The agent to ask");
  pick.addEventListener("change", () => { mine.agent = pick.value; });
  const hide = () => { node.hidden = true; shown(false); back(); };   // the draft stays for the next Ask; the pane's keys work again
  const send = button("textkey primary", "Send", async () => {
    const text = area.value.trim(), to = pick.value;
    if (!text) { said.textContent = "Write a message first."; return; }
    if (!to) { said.textContent = "Choose an agent."; return; }
    // a session that started without its message stands: Send again with the same words would open another
    if (to !== REPLY && mine.missed === `${to}\n${text}`) { said.textContent = "Its session is open: paste the message there, or change it to ask again."; return; }
    send.disabled = true;
    said.textContent = "";
    try {
      if (to === REPLY) await api(`/api/reports/${encodeURIComponent(v.id)}/reply`, { method: "POST", body: { text } });
      else {
        const got = await api(`/api/task-projects/${encodeURIComponent(v.project)}/session`, { method: "POST", body: { agent: to, prompt: askWords(v.id, text) } });
        mine.asked = { name: agents.find((a) => a.id === to)?.name ?? "the agent", key: got.key };
        tell();
        if (got.typed === false) {                 // the session stands: the message stays here to paste there
          mine.missed = `${to}\n${text}`;
          said.replaceChildren(`The session started, but the message was not typed: ${got.why}. Paste it there yourself. `, sessionLink(got.key));
          return;
        }
      }
      mine.draft = "";
      area.value = "";
      hide();
      reopen();
    } catch (e) { said.textContent = e.message; }  // the message stays in its field
    finally { send.disabled = false; }
  });
  send.title = "Send (⌘Enter)";
  onSend(area, () => send.click());
  const row = el("div", "rpaskrow");
  row.append(el("span", "rpto", "To"), pick, button("textkey", "Cancel", hide), send);
  node.append(area, row, said);
  /** The choices: the report's own conversation (AC-270) when it can go on, then each agent of its project, a new
   *  session; chosen: the user's pick, else the conversation, else the project's last used agent, else the first. */
  const fill = (read, last) => {
    const opts = [...(v.replyable ? [[REPLY, `${v.author}: goes on in ${v.task}'s conversation`]] : []), ...agents.map((a) => [a.id, `${a.name}: a new session`])];
    if (!opts.length) opts.push(["", read ? "No agents in this project" : "Reading the agents…"]);
    fillSelect(pick, opts, [mine.agent, REPLY, last].find((id) => opts.some(([o]) => o === id)));
  };
  /** Opens with the agents filled, the focus in the message when `focus`. */
  async function open(focus = true) {
    node.hidden = false;
    shown(true);
    fill(false);
    if (focus) area.focus();
    try {
      const meta = await api("/api/tasks/meta");   // the agents and the last used of now, as + Session reads them
      agents = meta.agents.filter((a) => a.project === v.project);
      fill(true, meta.last_agents?.[v.project]);
    } catch (e) { said.textContent = `The agents could not be read: ${e.message}`; }
  }
  return { node, open, hide };
}
