// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
// Every browser check of the web page (web/static), against fakes of terminumd played in the
// browser (no server, no tmux), in Chromium and in WebKit; the checks that depend on the size
// run at a wide (1400×900) and a phone (390×844, touch) size themselves.
//
//   node web/test/e2e_all.mjs [chromium|webkit|firefox] [check…]     (needs `cd ui && npm ci && npm run build`)
// Firefox only when named (`node ui/node_modules/playwright-core/cli.js install firefox`), and
// only for the checks that run without a touch screen (FIREFOX_TOO).

import { check, playwright, ranToItsEnd, results, runningIn } from "./check.mjs";
import { webApp } from "./e2e_app.mjs";
import { webBoxNav } from "./e2e_boxnav.mjs";
import { webClip } from "./e2e_clip.mjs";
import { webCodex } from "./e2e_codex.mjs";
import { webNotices } from "./e2e_notices.mjs";
import { webCtxTrace } from "./e2e_ctxtrace.mjs";
import { webEdit } from "./e2e_edit.mjs";
import { webLook } from "./e2e_look.mjs";
import { webMarks } from "./e2e_marks.mjs";
import { webProgCopy } from "./e2e_progcopy.mjs";
import { webMotion } from "./e2e_motion.mjs";
import { webMove } from "./e2e_move.mjs";
import { webScreen } from "./e2e_screen.mjs";
import { webSignin } from "./e2e_signin.mjs";
import { webSent } from "./e2e_sent.mjs";
import { webSheets } from "./e2e_sheets.mjs";
import { webFold } from "./e2e_fold.mjs";
import { webHeader } from "./e2e_header.mjs";
import { webCompacts } from "./e2e_compacts.mjs";
import { webNotes } from "./e2e_notes.mjs";
import { webSplit } from "./e2e_split.mjs";
import { webTerm } from "./e2e_term.mjs";
import { webTmux } from "./e2e_tmux.mjs";
import { webTouch } from "./e2e_touch.mjs";
import { webTrace } from "./e2e_trace.mjs";
import { webWidgets } from "./e2e_widgets.mjs";
import { webWidgetFolds } from "./e2e_widgetfolds.mjs";
import { webWidgetTables } from "./e2e_widgettables.mjs";
import { webWidgetPng } from "./e2e_widgetpng.mjs";
import { webWidgetSteady } from "./e2e_widgetsteady.mjs";
import { webWidgetGrow } from "./e2e_widgetgrow.mjs";
import { webTableForms } from "./e2e_tableforms.mjs";
import { webDialogCenter } from "./e2e_dialogcenter.mjs";
import { webIdeKeys } from "./e2e_idekeys.mjs";
import { webClipboardKeys } from "./e2e_clipboardkeys.mjs";
import { webScreenFolds } from "./e2e_screenfolds.mjs";
import { webProjects } from "./e2e_projects.mjs";
import { webListDrag } from "./e2e_listdrag.mjs";
import { webPhoneRow } from "./e2e_phonerow.mjs";
import { webRows } from "./e2e_rows.mjs";
import { webResize } from "./e2e_resize.mjs";
import { webOpenEnd } from "./e2e_openend.mjs";
import { webSwitch } from "./e2e_switch.mjs";
import { webDock } from "./e2e_dock.mjs";
import { webFoot } from "./e2e_foot.mjs";
import { webMarksScope } from "./e2e_marksscope.mjs";
import { webClosing } from "./e2e_closing.mjs";
import { webListOrder } from "./e2e_listorder.mjs";
import { webDialogSize } from "./e2e_dlgsize.mjs";
import { webPlans } from "./e2e_plans.mjs";
import { webLastLines } from "./e2e_lastlines.mjs";
import { webPlansFind } from "./e2e_plansfind.mjs";
import { webPathFold } from "./e2e_pathfold.mjs";
import { webMarkNav } from "./e2e_marknav.mjs";
import { webPaneWin } from "./e2e_panewin.mjs";
import { webReview } from "./e2e_review_regressions.mjs";
import { webTips } from "./e2e_tips.mjs";
import { webHold } from "./e2e_hold.mjs";
import { webIsolation } from "./e2e_isolation.mjs";
import { webListPlace } from "./e2e_listplace.mjs";
import { webSections } from "./e2e_sections.mjs";
import { webKanbanSort } from "./e2e_kanbansort.mjs";
import { webTaskWin } from "./e2e_taskwin.mjs";
import { webSaid } from "./e2e_said.mjs";
import { webTaskRun } from "./e2e_taskrun.mjs";
import { webRequestOwners } from "./e2e_requestowners.mjs";
import { webRequests } from "./e2e_requests.mjs";
import { webSwitches } from "./e2e_switches.mjs";
import { webTaskClose } from "./e2e_taskclose.mjs";
import { webExpand } from "./e2e_expand.mjs";
import { webNewTask } from "./e2e_newtask.mjs";
import { webQueueOrder } from "./e2e_queueorder.mjs";
import { webIntegrationSlots } from "./e2e_integrationslots.mjs";
import { webKanbanKept } from "./e2e_kanbankept.mjs";
import { webCardKeys } from "./e2e_cardkeys.mjs";
import { webTaskLines } from "./e2e_tasklines.mjs";
import { webBannerProj } from "./e2e_bannerproj.mjs";
import { webNavSession } from "./e2e_navsession.mjs";
import { webBoardRail } from "./e2e_boardrail.mjs";
import { webSessBox } from "./e2e_sessbox.mjs";
import { webAskFold } from "./e2e_askfold.mjs";
import { webTouchKeys } from "./e2e_touchkeys.mjs";
import { webTabHead } from "./e2e_tabhead.mjs";
import { webDraftFiles } from "./e2e_draftfiles.mjs";
import { webTaskText } from "./e2e_tasktext.mjs";
import { webBoardPhone } from "./e2e_boardphone.mjs";
import { webBoardPanel } from "./e2e_boardpanel.mjs";
import { webBoardType } from "./e2e_boardtype.mjs";
import { webPhoneWin } from "./e2e_phonewin.mjs";

import { webSupervisor } from "./e2e_supervisor.mjs";

import { webQuestionChoices } from "./e2e_questionchoices.mjs";
import { webQuestionSeveral } from "./e2e_questionseveral.mjs";
import { webAnswerKeys } from "./e2e_answerkeys.mjs";
import { webInbox } from "./e2e_inbox.mjs";
import { webDlgKeys } from "./e2e_dlgkeys.mjs";
import { webHostLine } from "./e2e_hostline.mjs";
import { webPageKeys } from "./e2e_pagekeys.mjs";

const CHECKS = { webDlgKeys, webInbox, webQuestionChoices, webQuestionSeveral, webAnswerKeys, webSupervisor, webClipboardKeys, webTaskText, webBoardPhone, webBoardPanel, webBoardType, webPhoneWin, webRequestOwners, webRequests, webTerm, webApp, webPageKeys, webMove, webTrace, webCtxTrace, webClip, webWidgets, webWidgetFolds, webWidgetTables, webWidgetPng, webWidgetSteady, webWidgetGrow, webTableForms, webDialogCenter, webMarks, webProgCopy, webTouch, webEdit, webBoxNav,
  webSignin, webTmux, webScreen, webLook, webMotion, webCodex, webNotices, webSplit, webSent, webIdeKeys, webScreenFolds, webProjects, webListDrag, webPhoneRow, webRows, webResize, webOpenEnd, webSwitch, webDock, webSheets, webFold, webHeader, webCompacts, webNotes, webFoot, webMarksScope, webClosing, webListOrder, webPlans, webLastLines, webPlansFind, webPathFold, webMarkNav, webPaneWin, webReview, webTips, webHold, webListPlace, webIsolation, webHostLine, webSections, webDialogSize, webTaskWin, webSaid, webTaskRun, webTaskClose, webExpand, webKanbanSort, webSwitches, webNewTask, webQueueOrder, webIntegrationSlots, webKanbanKept, webCardKeys, webTaskLines, webBannerProj, webNavSession, webBoardRail, webSessBox, webAskFold, webTouchKeys, webTabHead, webDraftFiles };
const BROWSERS = ["chromium", "webkit"], KNOWN = [...BROWSERS, "firefox"];
// Checks a user saw fail in Firefox and that need no touch screen (Firefox has no isMobile).
const FIREFOX_TOO = ["webProgCopy"];
// Checks that drive the page with Chromium's own tools: a CDP touch screen, synthetic Touch events.
const CHROMIUM_ONLY = { webClip: "synthetic Touch events", webTouch: "a CDP touch screen" };

const args = process.argv.slice(2);
const browsers = args.filter((a) => KNOWN.includes(a));
const only = args.filter((a) => !KNOWN.includes(a));
const unknown = only.filter((a) => !Object.hasOwn(CHECKS, a));
if (unknown.length) {
  console.error(`unknown check: ${unknown.join(", ")}\nchecks: ${Object.keys(CHECKS).join(" ")}`);
  process.exit(2);
}
const pw = await playwright();
const red = new Set();   // the checks with a failure, said last: the full run retries them by name (AC-201)
for (const name of browsers.length ? browsers : BROWSERS) {
  const browser = await pw[name].launch();
  try {
    for (const [which, run] of Object.entries(CHECKS)) {
      if (only.length && !only.includes(which)) continue;
      if (name === "firefox" && !FIREFOX_TOO.includes(which)) continue;
      if (name !== "chromium" && CHROMIUM_ONLY[which]) { console.log(`SKIP [${name}] ${which}: needs ${CHROMIUM_ONLY[which]}`); continue; }
      runningIn(name);
      const before = results.filter((r) => !r.ok).length;
      try { await run(browser, name); } catch (e) { ranToItsEnd(e, `${which} ran to its end`); }
      if (results.filter((r) => !r.ok).length > before) red.add(which);
      for (const ctx of browser.contexts()) await ctx.close();   // a page a failed check left open
    }
  } finally { await browser.close(); }
}
runningIn("");
const by = new Map();
for (const r of results) {
  const k = r.where.trim() || "-";
  const n = by.get(k) ?? { pass: 0, fail: 0 };
  n[r.ok ? "pass" : "fail"]++;
  by.set(k, n);
}
for (const [k, n] of by) console.log(`${k}: ${n.pass} passed, ${n.fail} failed`);
if (red.size) console.log(`red checks: ${[...red].join(" ")}`);
const failed = results.filter((r) => !r.ok).length;
// A run that checked nothing proves nothing: it fails, never "PASS (0 checks)".
if (!results.length) { console.log("FAIL (0 checks ran)"); process.exit(1); }
console.log(failed ? `FAIL (${failed} of ${results.length})` : `PASS (${results.length} checks)`);
process.exit(failed ? 1 : 0);
