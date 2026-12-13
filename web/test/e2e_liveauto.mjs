// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
// Auto-Dispatch against a real private terminumd (terminum-dispatcher.md AC-170): its switch in the board's bar and
// its tab in the project's window, the bar's cog opening that window, a round of the picking agent starting the TODO tasks on their agents with no press, its session
// taking no slot, the severities and the wait it goes by, a task's own agent, the setting turning itself off when
// what it starts fails, and the bar with several projects shown and at a phone's size. scripts/fake_agent.py picks and
// works by the real hooks and tools: `node web/test/e2e_live.mjs auto chromium`.
import path from "node:path";
import { fileURLToPath } from "node:url";
import { boardKit, lastRunOf, startOf } from "./boardkit.mjs";
import { check, until } from "./check.mjs";

const FAKE = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../scripts/fake_agent.py");

export async function liveAuto(page, live) {
  const { j, card, open, cli, newPane, keyOf, tool, endPanes } = boardKit(page, live);
  const shot = (name) => live.shots && page.screenshot({ path: path.join(live.shots, `${name}.png`) });
  const paneIds = () => live.tmux("list-panes", "-a", "-F", "#{pane_id}").split("\n").filter(Boolean);
  const before = new Set(paneIds());
  const project = (await j("/api/task-projects", "POST", { name: "Autos", dir: live.work })).id;
  const agent = async (name, more = "", at_once = 1) => (await j("/api/task-agents", "POST", { project, name, kind: "claude", command: `python3 -I ${FAKE} ${cli} --kind claude ${more}`.trim(), at_once })).id;
  const picker = await agent("Auto picker"), runner = await agent("Auto runner", "", 2), broken = await agent("Auto broken", "--start fast"), spare = await agent("Auto spare");
  const put = (body) => j(`/api/task-projects/${project}/auto`, "PUT", body);
  const state = () => page.evaluate(() => `${document.querySelector("#autoswitch").getAttribute("aria-checked")} ${document.querySelector("#autostate").textContent}`);
  const made = async (title, more = {}) => (await j("/api/tasks", "POST", { title, project, body: "TEXT of it", ...more })).id;
  const task = (id) => j(`/api/tasks/${id}`);
  const setting = async () => (await j("/api/tasks/meta")).projects.find((p) => p.id === project).auto;
  const [a, b] = [await made("Auto first", { severity: "P1" }), await made("Auto second")];
  await open(`?project=${project}`);

  // off until a human says: nothing starts
  const made0 = await setting();
  check("AC-170 off, its switch says so and nothing starts", await until(async () => (await state()) === "false OFF") && (await task(a)).status === "TODO" && made0.on === false && made0.agent === null);
  check("AC-170 a project is made taking P0 and P1 after 10 minutes", made0.severities.join() === "P0,P1" && made0.wait_minutes === 10, JSON.stringify(made0));
  check("AC-170 the setting takes only agents of the pool", /That agent is gone/.test((await put({ agent: "nobody", default: null, off_why: null })).error ?? ""));
  check("AC-170 on needs the agent that picks", /Choose the agent that picks first/.test((await put({ on: true, off_why: null })).error ?? ""));
  check("AC-170 its settings are a tab of the project's window", await page.textContent("#projecttabauto") === "Auto-Dispatch");
  const other = newPane("no-round");
  await keyOf(other);
  const noRound = tool(other, "dispatch_task", { id: a, why: "x" });
  check("AC-170 only a round's own session starts tasks", /Only Auto-Dispatcher's round starts tasks/.test(noRound) && (await task(a)).status === "TODO", noRound.slice(-400));
  endPanes();

  // its switch, with no agent chosen yet, opens the project's window on its tab with On ticked: the agent that picks, the default one, what it takes
  await page.click("#autoswitch");
  await page.waitForSelector("#projectbox[open] #autopanel:not([hidden])");
  const rules = await page.textContent("#autorules");
  check("AC-170 its window says what it takes, in what order and when it stops, and offers the pool", /with no one pressing Run/.test(await page.textContent("#autotext")) && /What it takes/.test(rules) && /P0 first, then saved task order/.test(rules) && /display sort/.test(rules) && /It turns itself off/.test(rules)
    && (await page.$$eval("#autoagent option", (o) => o.map((x) => x.textContent))).join().startsWith("Choose one,") && await page.inputValue("#autoagent") === "" && await page.isChecked("#autoon") && await page.textContent("#projecthead") === "Autos");
  check("AC-170 its window shows the tasks of 24 hours and how many are started", await page.inputValue("#automost") === "10" && /Started in the last 24 hours: 0\./.test(await page.textContent("#autoday")));
  check("AC-170 its window shows the severities ticked and the wait", (await page.$$eval("#autoseverities input", (l) => l.map((t) => `${t.value}${t.checked ? "+" : "-"}`))).join() === "P0+,P1+,P2-,P3-" && await page.inputValue("#autowait") === "10");
  await page.click("#autook");
  check("AC-170 a Save with On and no agent is refused in the window", await until(async () => /Choose the agent that picks first/.test(await page.textContent("#autoerror"))));
  for (const p of ["P2", "P3"]) await page.check(`#autoseverities input[value="${p}"]`);
  await page.fill("#autowait", "0");
  const fits = await page.evaluate(() => { const d = document.querySelector("#projectbox"); return d.scrollWidth <= d.clientWidth + 1 && d.getBoundingClientRect().right <= innerWidth; });
  check("AC-170 its window fits the page, no sideways scroll", fits);
  const tops = await page.evaluate(() => ["#autoagent", "#autodefault", "#autowait", "#automost"].map((q) => Math.round(document.querySelector(q).getBoundingClientRect().top)));
  check("AC-170 fields side by side stand on one line, however their labels wrap", tops[0] === tops[1] && tops[2] === tops[3], tops.join());
  check("AC-170 the default agent says which tasks it runs, and what None means", /Agent for tasks that name none/.test(await page.locator("#autodefault").locator("xpath=..").textContent())
    && (await page.$eval("#autodefault option", (o) => o.textContent)) === "None: Auto-Dispatch leaves them to you");
  check("AC-170 how tasks are picked is a choice of two, each saying what it does", (await page.$$eval("#automode .choice", (l) => l.map((c) => c.querySelector("input[type=radio]") && c.querySelector(".choicetext")?.textContent.length > 20))).join() === "true,true"
    && /choose one/.test(await page.textContent("#automode legend")));
  check("AC-298 measured P1 repairs require their own permission", made0.improve === false && !await page.isChecked("#autoimprove"));
  await page.check("#autoimprove");
  await shot("auto-window");
  await page.selectOption("#autoagent", picker);
  await page.selectOption("#autodefault", runner);
  await page.click("#autook");
  check("AC-170 turned on, its switch says so and names the agent", await until(async () => (await state()) === "true ON") && /Auto picker picks Autos's TODO tasks/.test(await page.getAttribute("#autoswitch", "title")), await state());

  check("AC-298 the project keeps explicit consent", (await setting()).improve === true);
  // a round starts both on the default agent, no press
  const said = async (id, words) => (await task(id)).history.find((h) => words.test(h.text ?? ""));
  const started = async (id) => (await said(id, /^Auto-Dispatcher's round \S+ started it on /))?.text;
  check("AC-170 its round starts the TODO tasks for the free slots", await until(async () => (await task(a)).status === "IN PROGRESS" && (await task(b)).status === "IN PROGRESS", 30000), `${(await task(a)).status} ${(await task(b)).status}: ${JSON.stringify(await setting())}`);
  const line = await started(a), why = await said(a, /^Why the round chose it: RICE 3×2×1÷1 = 6/);
  check("AC-183 a task Auto-Dispatcher started keeps Dispatcher and its way", startOf(live.app, a) === "dispatcher auto", startOf(live.app, a));
  check("AC-170 a started task says which round and on which agent, in Dispatcher's words", /started it on Auto runner\.$/.test(line ?? ""), line);
  check("AC-170 and the round's reason, as its agent's words", why?.author_name === "Auto picker", JSON.stringify(why));
  check("AC-170 it runs on the default agent, its card saying so", await until(async () => (await page.textContent(`${card(a)} .cagent`).catch(() => "")) === "Auto runner"));
  const round = /round (\S+) started/.exec(line ?? "")?.[1];
  const roundTask = await task(round);
  check("AC-170 a round is Dispatcher's task with its candidates, its result in the short form", /^Auto-dispatch: \d free, 2 candidates$/.test(roundTask.title) && roundTask.text.includes(a) && roundTask.text.includes(b)
    && roundTask.history.some((h) => /Dispatcher made it/.test(h.text ?? "")), JSON.stringify({ title: roundTask.title, history: roundTask.history.map((h) => h.text) }).slice(0, 1500));
  check("AC-170 ended with its result, a round leaves the board for Archived", await until(async () => !!(await task(round)).archived_at, 20000) && (await task(round)).status === "DONE", JSON.stringify({ status: (await task(round)).status, history: (await task(round)).history.map((h) => h.text) }).slice(0, 1800));
  // its session: shown on its agent as a round, taking no slot
  const pick = `#agentbar .agentcard[data-agent="${picker}"]`;
  const dots = await page.$$eval(`${pick} .agdot`, (l) => l.map((d) => `${d.className}|${d.title}`));
  if (dots.length) check("AC-170 a round's session is a dot of its own look that takes no slot", dots.every((d) => /round/.test(d) && /takes no slot/.test(d)) && await page.locator(`${pick} .agfree`).count() === 1, JSON.stringify(dots));
  const slots = (await j(`/api/tasks?project=${project}&limit=1&counts=1`)).slots;
  check("AC-170 the picking agent is not at its limit by its round", !slots.full.includes(picker) && slots.full.includes(runner), JSON.stringify(slots.full));
  await shot("auto-on");

  // one press turns it off and on again, its agents kept; off, nothing starts
  await page.click("#autoswitch");
  check("AC-170 a press of the switch turns it off, its agents kept", await until(async () => (await state()) === "false OFF") && (await setting()).agent === picker && (await setting()).default === runner);
  const idle = await made("Auto idle: made while it is off", { severity: "P0", agent: spare });
  await page.click("#autoswitch");
  check("AC-170 a press turns it on again, no window", await until(async () => (await state()) === "true ON") && !(await page.locator("#projectbox").evaluate((d) => d.open)));
  check("AC-170 on again, it takes what stood in TODO", await until(async () => (await task(idle)).status === "IN PROGRESS", 30000), (await task(idle)).status);
  await j(`/api/tasks/${idle}/give-up`, "POST");
  // what it takes: the severities ticked, after the wait (10 minutes: 2 s at this clock)
  check("AC-170 the severities and the wait are kept", (await put({ severities: ["P0"], wait_minutes: 10, off_why: null })).ok === true && (await setting()).severities.join() === "P0" && (await setting()).wait_minutes === 10);
  check("AC-170 the tasks of 24 hours are kept, 1 to 1000", made0.day_most === 10 && /Tasks a day: 1 to 1000/.test((await put({ day_most: 0, off_why: null })).error ?? "") && (await put({ day_most: 500, off_why: null })).ok === true && (await setting()).day_most === 500);
  check("AC-170 the setting says how many it started in 24 hours", (await setting()).started_day >= 3, JSON.stringify(await setting()));
  check("AC-170 a wait past a day is refused", /Wait: 0 to 1440 minutes/.test((await put({ wait_minutes: 5000, off_why: null })).error ?? ""));
  const [low, high] = [await made("Auto low: not taken", { severity: "P1", agent: spare }), await made("Auto high: taken after the wait", { severity: "P0", agent: spare })];
  check("AC-170 a task of a severity ticked starts", await until(async () => (await task(high)).status === "IN PROGRESS", 30000), (await task(high)).status);
  const taken = await task(high), startedAt = taken.history.find((h) => /started it on Auto spare/.test(h.text ?? ""))?.at;
  check("AC-170 not before its wait passed", startedAt - taken.created_at >= 2, `${startedAt} ${taken.created_at}`);
  check("AC-170 one of a severity not ticked stays in TODO", (await task(low)).status === "TODO");
  await j(`/api/tasks/${high}/give-up`, "POST");
  await j(`/api/tasks/${low}/archive`, "POST", {});
  // the tasks of its 24 hours started: it waits, said on its switch, and goes on when the cap is raised
  const startedDay = (await setting()).started_day;
  await put({ day_most: startedDay, off_why: null });
  const capped = await made("Auto capped: waits for the day's cap", { severity: "P0", agent: spare });
  await new Promise((r) => setTimeout(r, 6000));                // its wait (2 s at this clock) and several walks
  check("AC-170 at the cap of its 24 hours nothing more starts", (await task(capped)).status === "TODO" && (await setting()).started_day === startedDay, `${(await task(capped)).status} ${JSON.stringify(await setting())}`);
  await open(`?project=${project}`);
  check("AC-170 its switch says it waits for the cap", /tasks of 24 hours are started: it waits/.test(await page.getAttribute("#autoswitch", "title")), await page.getAttribute("#autoswitch", "title"));
  await put({ day_most: 500, off_why: null });
  check("AC-170 the cap raised, it goes on", await until(async () => (await task(capped)).status === "IN PROGRESS", 30000), (await task(capped)).status);
  await put({ severities: ["P0", "P1", "P2", "P3"], wait_minutes: 0, off_why: null });

  // the other way of picking: by priority and saved order, terminumd itself, no agent and no round
  await page.click("#projectcog");
  await page.waitForSelector("#projectbox[open]");
  check("AC-170 the bar's cog opens the shown project's window on General", await page.textContent("#projecthead") === "Autos" && await page.getAttribute("#projecttabgeneral", "aria-selected") === "true" && await page.isVisible("#projectname"));
  await page.click("#projecttabauto");
  await page.waitForSelector("#projectbox[open] #autopanel:not([hidden])");
  check("AC-170 its window offers the two ways of picking, an agent's first", (await page.$$eval("#automode input[type=radio]", (l) => l.map((b) => `${b.value}:${b.checked}`))).join() === "agent:true,order:false" && await page.locator("#autoagentrow").isVisible());
  await page.click('#automode .choice:has(input[value="order"]) .choicetitle');   // the whole choice takes the press, not only its radio
  check("AC-170 by priority and saved order no agent is chosen, and its words say what that means", await page.locator("#autoagentrow").isHidden() && await page.locator("#autorules .byorder").isVisible() && await page.locator("#autorules .byagent").isHidden()
    && /No agent reads the tasks/.test(await page.textContent("#autorules .byorder")));
  await shot("auto-order");
  await page.click("#autook");
  check("AC-170 the way of picking is kept, said on the switch", await until(async () => (await setting()).mode === "order" && /Autos's TODO tasks start by priority and saved order/.test(await page.getAttribute("#autoswitch", "title"))), await page.getAttribute("#autoswitch", "title"));
  check("AC-170 another way is refused", /mode: agent or order/.test((await put({ mode: "dice", off_why: null })).error ?? ""));
  // Hold the agent's only slot until both ordering candidates exist (TERM-117).
  const [later, sooner] = [await made("Auto later: P1, by order", { severity: "P1", agent: spare }), await made("Auto sooner: P0, by order", { severity: "P0", agent: spare })];
  check("AC-170 both ordering candidates wait while the slot is held", (await task(later)).status === "TODO" && (await task(sooner)).status === "TODO");
  await j(`/api/tasks/${capped}/give-up`, "POST");
  check("AC-170 by priority and saved order the P0 starts first on its agent's one slot", await until(async () => (await task(sooner)).status === "IN PROGRESS", 30000) && (await task(later)).status === "TODO", `${(await task(sooner)).status} ${(await task(later)).status}`);
  const byOrder = (await task(sooner)).history.map((h) => h.text ?? "");
  check("AC-170 it says so in Dispatcher's words, and no round was made for it", byOrder.some((t) => /^Auto-Dispatcher started it on Auto spare, by priority and saved order\.$/.test(t)) && !byOrder.some((t) => /round/.test(t)), JSON.stringify(byOrder));
  await j(`/api/tasks/${sooner}/give-up`, "POST");
  check("AC-170 its slot free again, the next in order starts", await until(async () => (await task(later)).status === "IN PROGRESS", 30000), (await task(later)).status);
  await j(`/api/tasks/${later}/give-up`, "POST");
  check("AC-170 back to an agent's picking", (await put({ mode: "agent", off_why: null })).ok === true && (await setting()).mode === "agent");

  // a task's own agent: chosen by a human in its window
  const c = await made("Auto third: names its agent");
  check("AC-170 a new task names no agent", (await task(c)).runs_on === null);
  check("AC-170 an agent's tools do not set it: only a human's route", /That agent is gone/.test((await j(`/api/tasks/${c}/agent`, "PUT", { agent: "nobody" })).error ?? ""));
  await page.goto(`${live.base}/kanban/${c}?project=${project}`);
  await page.waitForSelector("#taskbox[open]");
  const field = page.locator("#taskbox label.fieldrow", { hasText: /^Agent/ }).locator("select");   // its own label: a session's title may say Agent too
  await field.selectOption(broken);
  check("AC-170 its window's Agent names the one that runs it", await until(async () => (await task(c)).runs_on === broken) && (await task(c)).history.some((h) => /Its agent: Auto broken/.test(h.text ?? "")));
  await page.keyboard.press("Escape");

  // what it starts fails twice: it turns itself off, said on the board; nothing more is touched
  const d = await made("Auto fourth: on the broken one", { agent: broken });
  check("AC-170 a task made with its agent keeps it", (await task(d)).runs_on === broken);
  const left = await made("Auto fifth: stays where it is", { agent: broken });
  check("AC-170 two tasks it started failing turn it off, saying why", await until(async () => /the last two tasks it started failed/.test((await setting()).off_why ?? ""), 60000), JSON.stringify(await setting()));
  const ended = [await task(c), await task(d), await task(left)].map((t) => t.status);
  check("AC-170 off, the rest of TODO stays, its agents still chosen", ended.filter((s) => s === "FAILED").length === 2 && ended.filter((s) => s === "TODO").length === 1 && (await setting()).on === false && (await setting()).agent === picker, ended.join());
  await open(`?project=${project}`);
  check("AC-170 its switch says it turned itself off", await until(async () => (await state()) === "false OFF" && await page.evaluate(() => document.querySelector("#autoswitch").classList.contains("stopped"))
    && /turned itself off for Autos: the last two tasks/.test(await page.getAttribute("#autoswitch", "title"))), await page.getAttribute("#autoswitch", "title"));
  const unseen = await put({ on: true, off_why: null });
  check("AC-170 a page that did not show why it stopped does not turn it on again", /It turned itself off meanwhile: the last two tasks/.test(unseen.error ?? "") && (await setting()).on === false, JSON.stringify(unseen));
  await page.click("#autoswitch");
  await page.waitForSelector("#projectbox[open] #autopanel:not([hidden])");
  check("AC-170 a press of the switch then opens the window, which says why: it is not on again unread", /It turned itself off: the last two tasks it started failed/.test(await page.textContent("#autowhy")) && await page.inputValue("#autoagent") === picker && await page.isChecked("#autoon") && (await setting()).on === false);
  await page.fill("#autowait", "");
  await page.click("#autook");
  check("AC-170 an empty wait is refused, never taken as none", await until(async () => /Wait: 0 to 1440 minutes/.test(await page.textContent("#autoerror"))) && (await setting()).on === false);
  await shot("auto-stopped");
  await page.click('#projectbox button[value="cancel"]');
  await j(`/api/tasks/${left}/archive`, "POST", {});                // nothing left for it to start

  // several projects shown: how many it is on for; a press turns those off, and turning on is a project's own, in its window
  const offWhy = (await setting()).off_why;
  check("AC-170 a page that showed why turns it on again", (await put({ on: true, off_why: offWhy })).ok === true && (await setting()).on === true && (await setting()).off_why === null);
  const every = (await j("/api/tasks/meta")).projects.map((p) => p.id), count = every.length;
  await open(`?project=${every.join(",")}`);                    // named: this browser remembers the project it showed last (AC-135)
  check("AC-170 with several projects its switch says for how many it is on", count > 1 && await until(async () => (await state()) === `true 1 of ${count}`) && /On for Autos\. Press to turn it off for them/.test(await page.getAttribute("#autoswitch", "title")), await state());
  await page.click("#autoswitch");
  check("AC-170 a press turns it off for those it is on for", await until(async () => (await state()) === `false 0 of ${count}`) && (await setting()).on === false, await state());
  await page.click("#autoswitch");
  check("AC-170 with none on, a press says to select one project: no press turns several on", await until(async () => /Multiple projects are selected: select only one to turn Auto-Dispatch on/.test(await page.textContent("#toast")))
    && !(await page.locator("#projectbox").evaluate((d) => d.open)) && (await setting()).on === false, await page.textContent("#toast"));
  await page.click("#projectcog");
  check("AC-170 with several shown, the cog says to select one project", await until(async () => /Multiple projects are selected: select only one to edit its settings/.test(await page.textContent("#toast")))
    && !(await page.locator("#projectbox").evaluate((d) => d.open)), await page.textContent("#toast"));

  // a phone's size: the switch stands in the sheet the board's line opens, the cog in the head (terminum-kanban.md AC-105), the window fits
  const size = page.viewportSize();
  await page.setViewportSize({ width: 390, height: 844 });
  await page.click("#poolline");
  await page.waitForSelector("#pool[data-sheet]");
  const phone = await page.evaluate(() => { const r = (id) => document.querySelector(id).getBoundingClientRect(), [k, c] = [r("#autoswitch"), r("#projectcog")];
    return { in: k.left >= 0 && c.right <= innerWidth && k.width > 0 && c.width > 0, sheet: !!document.querySelector("#pool #autoswitch"), head: !!document.querySelector("#bar #projectcog"), tall: Math.min(k.height, c.height), wide: document.documentElement.scrollWidth <= innerWidth }; });
  check("AC-170 at a phone's size its switch is in the line's sheet, the cog in the head, a finger's height, no sideways scroll", phone.in && phone.sheet && phone.head && phone.tall >= 40 && phone.wide, JSON.stringify(phone));
  await page.keyboard.press("Escape");
  await open(`?project=${project}`);
  await page.click("#projectcog");
  await page.click("#projecttabauto");
  await page.waitForSelector("#projectbox[open] #autopanel:not([hidden])");
  const fitsPhone = await page.evaluate(() => { const d = document.querySelector("#projectbox"), r = d.getBoundingClientRect(); return { wide: d.scrollWidth <= d.clientWidth + 1, left: r.left, right: r.right, bottom: r.bottom, w: innerWidth, h: innerHeight }; });
  const stacked = await page.evaluate(() => ["#autowait", "#automost"].map((q) => document.querySelector(q).getBoundingClientRect().top));
  check("AC-170 at a phone's size its fields stand in one column", stacked[0] < stacked[1], stacked.join());
  check("AC-170 at a phone's size its window fits", fitsPhone.wide && fitsPhone.left >= 0 && fitsPhone.right <= fitsPhone.w && fitsPhone.bottom <= fitsPhone.h + 1, JSON.stringify(fitsPhone));
  await shot("auto-phone");
  await page.click("#projectbox .dhead .x");   // a phone's window: × is its Cancel (terminum.md AC-173)
  await page.setViewportSize(size);

  // the sessions it started are given up, so no slot stays held for the suites after
  for (const id of [a, b]) await j(`/api/tasks/${id}/give-up`, "POST");
  // and their panes end with the suite: a window a later check opens without a target would land in their session
  const own = () => paneIds().filter((id) => !before.has(id));
  check("the suite leaves no pane of the sessions it started", await until(() => { for (const id of own()) live.tmux("kill-pane", "-t", id); return own().length === 0; }), own().join());
}

// AC-210: one human RUN, one worker slot, and an unstarted P1 blocking its cleanup.
export async function livePrerequisite(page, live) {
  const { j, cli } = boardKit(page, live);
  const project = (await j("/api/task-projects", "POST", { name: "Prerequisites", dir: live.work })).id;
  const task = async (title) => (await j("/api/tasks", "POST", { project, title, severity: "P1" })).id;
  const card = (id) => j(`/api/tasks/${id}`);
  const fix = await task("Remove duplicates"), parent = await task("DEPENDENCY cleanup");
  const agent = (await j("/api/task-agents", "POST", { project, name: "Dependency worker", kind: "codex",
    command: `python3 -I ${FAKE} ${cli} --kind codex --wait-on ${fix} --finish-dependency`, at_once: 1 })).id;
  await j(`/api/tasks/${parent}/run`, "POST", { agent });
  check("AC-210 worker registers its wait with no human question", await until(async () =>
    (await card(parent)).history.some((e) => e.text?.includes(`It waits for ${fix}`)), 20000));
  const original = lastRunOf(live.app, parent, "r.agent_session").agent_session;
  check("AC-210 Auto-Dispatch off leaves the prerequisite in TODO", Boolean(original) && (await card(fix)).status === "TODO");
  await j(`/api/task-projects/${project}/auto`, "PUT", { on: true, agent, default: agent, mode: "agent", wait_minutes: 0 });
  check("AC-210 Dispatcher finishes the blocker and resumes cleanup on the same slot", await until(async () =>
    (await card(parent)).status === "DONE", 45000), (await card(parent)).status);
  const child = await card(fix), cleanup = await card(parent);
  check("AC-210 exactly one automatic prerequisite start with its parent recorded", child.status === "DONE"
    && startOf(live.app, fix) === "dispatcher auto"
    && child.history.filter((e) => e.text === `Auto-Dispatcher started this prerequisite because ${parent} waits for it.`).length === 1);
  check("AC-210 same parent conversation and no WAIT FOR HUMAN", original === lastRunOf(live.app, parent, "r.agent_session").agent_session
    && !cleanup.history.some((e) => e.kind === "move" && e.text?.includes("WAIT FOR HUMAN")));
  await j(`/api/task-projects/${project}/auto`, "PUT", { on: false });
}
