// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
// terminum-dispatcher.md AC-299 against a fake terminumd (fake.mjs): the row of a session Dispatcher closes soon
// keeps its done task's mark and shows a clock with the time left, counted by the page each second with no list
// drawn again; a held wait and one past its end show the clock alone and say why; a row out of reach says nothing.
import { check, runningIn } from "./check.mjs";
import { drawn, group, item, openPage, pause, shot, SIZES } from "./fake.mjs";

const [A, B, C, D, E, F] = ["%1", "%2", "%3", "%4", "%5", "%6"].map((p) => `tmux:local:terminum:${p}`);
const WAIT = 300;
const layout = (now, a = now + 252) => [group("main", [
  item(A, "a task done and a long title of its session", { closing: { tasks: ["T-1"], at: a, wait: WAIT } }),
  item(B, "failed", { index: "2", closing: { tasks: ["T-2"], at: now + 100, wait: WAIT } }),
  item(C, "read", { index: "3", closing: { tasks: ["T-3", "T-4"], at: null, wait: WAIT } }),
  item(D, "past", { index: "4", closing: { tasks: ["T-5"], at: now - 40, wait: WAIT } }),
  item(E, "far", { index: "5", offline: true, closing: { tasks: ["T-6"], at: now + 100, wait: WAIT } }),
  item(F, "plain", { index: "6" })])];

const rows = (page) => page.evaluate(() => Object.fromEntries([...document.querySelectorAll("#sessions .item")].map((r) => {
  const c = r.querySelector(".closing");
  return [r.dataset.id.split(":").pop(), {
    marks: [...r.querySelectorAll(".taskmark")].map((m) => `${m.classList.contains("over") ? "over " : ""}${m.querySelector("svg") ? "✓" : ""}${m.textContent}|${m.title}`),
    clock: c && { time: c.textContent, state: c.dataset.state, title: c.title, label: c.getAttribute("aria-label"), icon: !!c.querySelector("svg"),
      inside: c.getBoundingClientRect().right <= r.getBoundingClientRect().right && c.getBoundingClientRect().width > 0 },
  }];
})));

export async function webClosing(browser, name) {
  for (const [size, device] of SIZES) {
    const at = `(${name} ${size})`;
    runningIn(`${name} ${size}`);
    const now = Math.floor(Date.now() / 1000);
    const f = await openPage(browser, { device, layout: layout(now) });
    const { page } = f;
    await drawn(page);
    f.say({ t: "taskmarks", marks: { [B]: ["T-2"] } });     // DONE left its row (terminum-kanban.md AC-113), FAILED stays
    await pause(page, 200);
    await shot(page, `closing-${name}-${size}`);
    const r = await rows(page);
    check(`AC-299 ${at} a closing session's row keeps its done task's mark, with a check`,
      r["%1"].marks.join() === "over ✓T-1|T-1 is done: open it on the board", JSON.stringify(r["%1"].marks));
    check(`AC-299 ${at} and shows a clock with the time left, inside the row`,
      /^4:(0\d|1[0-2])$/.test(r["%1"].clock?.time) && r["%1"].clock.icon && r["%1"].clock.inside && r["%1"].clock.state === "counting", JSON.stringify(r["%1"].clock));
    check(`AC-299 ${at} its words name the tasks and what ends the wait, for a screen reader too`,
      r["%1"].clock.title === "Finished: T-1. Dispatcher closes this session when the time runs out; activity in it starts the 5 minutes again." && r["%1"].clock.label === r["%1"].clock.title, r["%1"].clock.title);
    check(`AC-299 ${at} a failed task's mark stands once, as any open one's, beside the clock`,
      r["%2"].marks.join() === "T-2|Open T-2 on the board" && /^1:[34]\d$/.test(r["%2"].clock?.time), JSON.stringify(r["%2"]));
    check(`AC-299 ${at} a session someone reads: the clock alone, saying the wait starts when no page shows it`,
      r["%3"].clock?.time === "" && r["%3"].clock.state === "held" && r["%3"].clock.title === "Finished: T-3, T-4. Dispatcher closes this session 5 minutes after no page shows it."
      && r["%3"].marks.length === 2, JSON.stringify(r["%3"]));
    check(`AC-299 ${at} past its end and still open: the clock alone, saying what it waits for`,
      r["%4"].clock?.time === "" && r["%4"].clock.state === "due" && r["%4"].clock.title === "Finished: T-5. Dispatcher closes this session once its agent is idle and its input box is empty.", JSON.stringify(r["%4"].clock));
    check(`AC-299 ${at} a row out of reach has no clock; a session that is not closing neither`, r["%5"].clock === null && r["%6"].clock === null && r["%6"].marks.length === 0, JSON.stringify([r["%5"], r["%6"]]));

    // the time goes down by itself, the row not drawn again
    await page.evaluate(() => { document.querySelector("#sessions .item .closing").dataset.kept = "1"; });
    const before = r["%1"].clock.time;
    await pause(page, 2200);
    const after = await page.evaluate(() => { const c = document.querySelector("#sessions .item .closing"); return { time: c.textContent, kept: c.dataset.kept }; });
    check(`AC-299 ${at} the time left goes down each second in the same row, the list not drawn again`, after.kept === "1" && after.time < before && /^4:0\d$|^4:1[01]$/.test(after.time), `${before} -> ${JSON.stringify(after)}`);

    // the wait's end comes: the clock stays, its words change
    f.say({ t: "layout", groups: layout(now, Math.floor(Date.now() / 1000) + 2) });
    await pause(page, 300);
    const near = (await rows(page))["%1"].clock;
    await pause(page, 3000);
    const due = (await rows(page))["%1"].clock;
    check(`AC-299 ${at} at the wait's end the time goes and the words say what the close waits for`,
      /^0:0[12]$/.test(near?.time) && due?.time === "" && due.state === "due" && due.title.endsWith("once its agent is idle and its input box is empty."), JSON.stringify({ near, due }));

    // new work, or the session closed: terminumd's word goes, and the clock with it
    f.say({ t: "layout", groups: [group("main", [item(A, "at work again"), item(F, "plain", { index: "6" })])] });
    f.say({ t: "taskmarks", marks: { [A]: ["T-1"] } });
    await pause(page, 300);
    const again = (await rows(page))["%1"];
    check(`AC-299 ${at} run again, its row is as any working session's: its task's mark, no clock`, again.clock === null && again.marks.join() === "T-1|Open T-1 on the board", JSON.stringify(again));
    check(`no page error ${at}`, f.errors.length === 0, f.errors.join("; "));
    await f.context.close();
  }
}
