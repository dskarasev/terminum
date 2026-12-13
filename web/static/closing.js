// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
// A session Dispatcher is about to close (terminum-dispatcher.md AC-299): its run's tasks are over, and it stays
// for AC-125's wait. Its row keeps the marks of its done tasks, which AC-113 takes off it, and says how long it
// stays: a clock with the time left, by terminumd's word (`closing`: the tasks, the wait's end, the whole wait).
// The time alone is rewritten each second; the list is not drawn again for it.
import { icon } from "./icons.js";
import { el, plural } from "./listparts.js";

let ticking = 0;

/** "4:12" until `at` (seconds since the epoch); nothing once it passed. */
function left(at) {
  const s = Math.ceil(at - Date.now() / 1000);
  return s > 0 ? `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}` : "";
}

/** The mark's time and words as they stand now: counting, past its end, or held while a page shows the session. */
function say(m) {
  const held = !m.dataset.at, time = held ? "" : left(Number(m.dataset.at));
  const state = held ? "held" : time ? "counting" : "due";
  m.lastChild.textContent = time;
  if (m.dataset.state === state) return;
  m.dataset.state = state;
  const wait = plural(Math.round(Number(m.dataset.wait) / 60), "minute");
  m.title = `Finished: ${m.dataset.tasks}. Dispatcher closes this session ${{
    held: `${wait} after no page shows it`,
    counting: `when the time runs out; activity in it starts the ${wait} again`,
    due: "once its agent is idle and its input box is empty",
  }[state]}.`;
  m.setAttribute("aria-label", m.title);
}

function tick() {
  const marks = document.querySelectorAll(".closing[data-at]");
  if (!marks.length) { clearInterval(ticking); ticking = 0; return; }
  marks.forEach(say);
}

/** The tasks of `item`'s closing session that `open`, its marks, lacks: the done ones. */
export const overTasks = (item, open) => (item.closing?.tasks ?? []).filter((t) => !open.includes(t));

/** The clock of a row whose session closes soon, or null; a row out of reach says nothing of it. */
export function closingMark(item) {
  const c = item.closing;
  if (!c || item.offline) return null;
  const m = el("span", "closing");
  m.setAttribute("role", "img");
  m.append(icon("clock", 11), el("span", "cleft"));
  m.dataset.tasks = c.tasks.join(", ");
  m.dataset.wait = String(c.wait);
  if (c.at != null) m.dataset.at = String(c.at);
  say(m);
  if (!ticking) ticking = setInterval(tick, 1000);
  return m;
}
