// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
// AC-31: a marked agent reply as one Markdown document.
import test from "node:test";
import assert from "node:assert/strict";
import { restoreLabels } from "../static/widgetlinks.js";
import { scan } from "../static/outparse.js";
import { inkOf } from "../static/agentblocks.js";

const rows = (lines) => lines.map((text, i) => ({ text, eol: true, styled: i % 3 === 0 }));
const message = (lines) => scan(lines, lines.length, lines.length, true);
const opener = "● The review has three parts.";
const intro = [opener, "  - Keep the log", "  - Check each item", "", ...Array(9).fill("  A longer explanation follows.")];
const grid = ["  ┌───┬───┐", "  │ A │ B │", "  ├───┼───┤", "  │ x │ 1 │", "  └───┴───┘"];
const body = ["", "  ## Results", "", "  Read `$LOG` before continuing.", "", ...grid, "",
  "  | Step | Result |", "  | --- | --- |", "  | one | ready |", "", "  ~~~text", ...grid,
  "  | a |", "  | unfinished", "  | literal |", "  $ command", "  ~~~", "", "  Final paragraph."];

test("AC-31: styled lead, long prose, both table formats, literal fence and trailing prose share one reply", () => {
  for (const mark of ["●", "⏺", "•"]) {
    const reply = [...intro, ...body];
    reply[0] = mark + opener.slice(1);
    const all = rows(["● Bash(check)", "  ⎿  finished", ...reply, "", "  Worked for 43s • 11:04", "› next"]);
    const found = message(all).found;
    assert.deepEqual(found.map(r => [r.kind, r.from, r.to]), [["markdown", 2, reply.length + 1]]);
    const expected = reply.map(t => t.slice(2));
    expected.splice(expected.indexOf("┌───┬───┐"), grid.length, "| A | B |", "| --- | --: |", "| x | 1 |");
    assert.equal(found[0].text, expected.join("\n"));
  }
});

test("AC-31: an unfinished lead remains available when later rows supply the Markdown", () => {
  const prefix = rows(["before", opener, ...Array(15).fill("  More prose."), ""]);
  const { settled } = message(prefix);
  assert.ok(settled <= 1);
  const suffix = message([...prefix.slice(settled), ...rows(body)]).found;
  assert.equal(suffix.length, 1);
  assert.equal(suffix[0].from + settled, 1);
  assert.ok(suffix[0].text.endsWith("Final paragraph."));
});

test("AC-31: neighboring messages, tools and standalone tables or fences keep their boundaries", () => {
  const lines = ["● ## First", "  - a", "  - b", "  ⎿  tool output", "• ## Second", "  - c", "  - d",
    "● The totals:", ...grid, "● Sample:", "  ~~~js", "  call()", "  ~~~", "❯ next"];
  const found = message(rows(lines).map(r => ({ ...r, styled: false }))).found;
  assert.deepEqual(found.map(r => [r.kind, r.from, r.to]), [["markdown", 0, 2], ["markdown", 4, 6],
    ["table", 8, 12], ["code", 14, 16]]);
});

test("AC-31: a result gutter delimits a tool; a reply can begin with Ran", () => {
  const reply = rows(["• Ran three comparisons before writing this report.", "  ## Results", "  - one", "  - two"]);
  assert.equal(message(reply).found[0]?.from, 0);
  assert.deepEqual(scan(reply.map(r => ({ ...r, styled: true }))).found, [], "a shell's colored output stays raw");
});

test("AC-31: a long tool result cannot push the preceding answer past the document limit", () => {
  const lines = ["● ## Result", "  - one", "  - two", "  ⎿  log follows", ...Array(2000).fill("     more log")];
  const found = message(rows(lines)).found;
  assert.deepEqual(found.map(r => [r.from, r.to]), [[0, 2]]);
});

test("AC-31: a plausible intro can grow across the history boundary; a clipped fence stays raw", () => {
  const lines = rows(["• Lead", ...Array(12).fill("  Continued"), "", "  ## Plan", "  - one", "  - two",
    "  ~~~js", "  partial()", "● Next reply."]);
  for (let split = 1; split < lines.length; split++) {
    const { settled } = message(lines.slice(0, split));
    const r = message(lines.slice(settled)).found;
    assert.deepEqual(r.map(w => [w.from + settled, w.to + settled]), [[0, 16]], String(split));
  }
});

test("AC-31: an OSC link in a numeric table cell keeps its target and the prose link beside it", () => {
  const input = rows(["● ## Report", "  See the card.", ...grid]);
  const link = (row, label, href) => { row.runs = [{ start: row.text.indexOf(label), label, href }]; };
  link(input[1], "card", "file:///card.md");
  link(input[5], "1", "https://docs.example/one");
  const [region] = message(input).found;
  assert.equal(restoreLabels(region.source, region.links), region.text);
  assert.match(region.text, /\| --- \| --: \|/);
  assert.deepEqual(region.links.map(l => l.label), ["card", "1"]);
});

test("AC-31: a running tool's call ends the reply whether its dot is shown or blinked off", () => {
  const reply = ["● Meanwhile, TERM-1459:", "", "  - First cause found", "  - Second: a test's fault", "  - Checks **running**", "",
    "  Pushed e44e33a..78f3d5f.", ""];
  const tool = (dot) => [`${dot} Bash(until ssh devbox.example 'grep -q x log' 2>/dev/null; do sleep 30;`, "      done; grep -E 'PASS' log)",
    "  ⎿  Running… (1m 9s · timeout 9m 50s)", "     (ctrl+b ctrl+b (twice) to run in background)"];
  const plain = (lines) => message(rows(lines).map(r => ({ ...r, styled: false }))).found;
  const shown = plain([...reply, ...tool("●")]), blinked = plain([...reply, ...tool(" ")]);
  assert.deepEqual(shown.map(r => [r.kind, r.from, r.to]), [["markdown", 0, 6]]);
  assert.deepEqual(blinked.map(r => [r.kind, r.from, r.to, r.text]), shown.map(r => [r.kind, r.from, r.to, r.text]), "the same widget in both phases");
  const prose = plain([...reply.slice(0, -1), "  Name(s) of the parts follow.", "  ## More", "  - one"]);
  assert.equal(prose[0].to, 9, "indented text that only looks like a call, no result after it, stays in the reply");
});

// Codex draws a closed Mermaid fence itself; one it cannot draw it prints as a dim notice (wrapped
// to the width) and the fence's source, the fence gone (codex-rs tui markdown_render/mermaid.rs).
const plain = (lines) => message(lines.map(text => ({ text, eol: true, styled: false }))).found;
const source = ["flowchart TD", "    A[Events] --> B{Problem?}", "", "    B -->|Yes| C[Task]"];

test("AC-31: Codex's Mermaid fallback in a reply is a diagram fence; the prose after it stays prose", () => {
  for (const notice of [["This Mermaid diagram exceeds the terminal renderer's size limits."],
    ["This Mermaid diagram doesn't fit the", "current terminal width."],
    ["This Mermaid diagram uses features the terminal renderer doesn't support."]]) {
    const found = plain(["• ## Plan", "", "  - one", "  - two", "", ...notice.map(t => "  " + t), ...source.map(t => t && "  " + t), "",
      "  Signals feed the problem.", "", "› next"]);
    assert.deepEqual(found.map(r => [r.kind, r.from]), [["markdown", 0]]);
    assert.ok(found[0].text.includes(["```mermaid", ...source, "```", "", "Signals feed the problem."].join("\n")), found[0].text);
    assert.ok(!found[0].text.includes("This Mermaid"), "the notice is Codex's, not the document's");
  }
});

test("AC-31: Codex's Mermaid fallback alone, in a quote or a list item, is drawn; look-alikes are not", () => {
  const alone = plain(["• This Mermaid diagram exceeds the terminal renderer's size limits.", "  pie", '  "Cats": 2']);
  assert.equal(alone[0]?.text, ["```mermaid", "pie", '"Cats": 2', "```"].join("\n"));
  const quoted = plain(["• ## Diagram", "  > This Mermaid diagram uses features the", "  > terminal renderer doesn't support.", "  > pie", '  > "Cats": 2']);
  assert.ok(quoted[0].text.endsWith(["> ```mermaid", "> pie", '> "Cats": 2', "> ```"].join("\n")), quoted[0].text);
  const item = plain(["• ## Steps", "  - Diagram:", "", "    This Mermaid diagram exceeds the terminal renderer's size limits.", "    flowchart LR", "    A --> B", "", "  Done."]);
  assert.ok(item[0].text.includes(["  ```mermaid", "  flowchart LR", "  A --> B", "  ```", "", "Done."].join("\n")), item[0].text);
  for (const lines of [["• ## Notes", "  - a", "  This Mermaid diagram is too large for the slide.", "  flowchart TD"],
    ["• ## Notes", "  - a", "  This Mermaid diagram exceeds the terminal renderer's size limits.", ""]])
    assert.ok(!plain(lines)[0].text.includes("```mermaid"), lines[2]);
});

test("AC-31: a drawing in a reply (Codex's own diagram, a tree) keeps its rows as written", () => {
  const art = ["┌───┐  ┌───┐", "│ A │  │ B │", "└┬──┘  └┬──┘", " │      ▲", " └──────┘"];
  const found = plain(["• ## Flow", "", "  - one", "  - two", "", ...art.map(t => "    " + t), "", "  Done."]);
  assert.ok(found[0].text.includes(["  ```text", ...art.map(t => "  " + t), "  ```", "", "Done."].join("\n")), found[0].text);
  const two = plain(["• ## Flow", "  - one", "  - two", "  a ── b", "  c ── d"]);
  assert.ok(!two[0].text.includes("```"), "two drawn lines are prose");
});

// Codex prints a fence of a language it knows without its fence lines, every token in a 24-bit
// color, spaces too (codex-rs tui render/highlight.rs); prose stays in the terminal's color.
const BLUE = "#89b4fa", TEXT = "#cdd6f4", TEAL = "#94e2d5", GREEN = "#a6e3a1";
const inked = (runs, eol = true) => { const text = runs.map(r => r[0]).join(""); return { text, eol, styled: runs.some(r => r[1] != null), ink: inkOf(runs) }; };
const prose = (text) => inked([[text, null]]);
const shell = (indent, cmd, arg) => inked([[indent, null], [cmd, BLUE], [" ", TEXT], [arg, GREEN], [";", TEAL]]);

test("AC-31: code Codex highlighted in a reply is a fence keeping its lines; blank lines inside are its own", () => {
  const found = message([prose("• ## Steps"), prose(""), prose("  Run this:"), prose(""),
    shell("  ", "cargo", "test"), inked([["", null]]), shell("      ", "make", "land"), prose(""), prose("  Done."), prose("› next")]).found;
  assert.deepEqual(found.map(r => [r.kind, r.from]), [["markdown", 0]]);
  assert.ok(found[0].text.includes(["Run this:", "", "```", "cargo test;", "", "    make land;", "```", "", "Done."].join("\n")), found[0].text);
});

test("AC-31: Codex's colored headings, strong text, list items and palette colors stay prose", () => {
  const H = 1, I = 4;
  const cases = {
    headings: [inked([["  ## Two", "#fab387", null, H]]), inked([["  ### Three", "#f9e2af", null, H | I]])],
    strong: [inked([["  The whole sentence is strong.", "#f38ba8", null, H]]), inked([["  So is this one.", "#f38ba8", null, H]])],
    items: [inked([["  ", null], ["• ", TEAL], ["flow.flaky", GREEN]]), inked([["  ", null], ["• ", TEAL], ["flow.failed", GREEN]])],
    palette: [inked([["  ", null], ["Read 1 file", 246], [" · ", 246], ["1 failed", 211]])],
    oneColor: [inked([["  just_one_token", GREEN]]), inked([["  another_one", GREEN]])],
    touching: [prose("  Text right above:"), shell("  ", "cargo", "test")],
  };
  for (const [name, part] of Object.entries(cases)) {
    const found = message([prose("• ## Notes"), prose("  - a"), prose("  - b"), prose(""), ...part, prose(""), prose("  End.")]).found;
    assert.ok(!found[0].text.includes("```"), `${name}: ${found[0].text}`);
  }
});

test("AC-31: a highlighted line tmux wrapped is one line of the code; prose wrapped with it is no code", () => {
  const wrapped = [inked([["  ", null], ["echo", BLUE], [" ", TEXT]], false), inked([["one", GREEN]])];
  const found = message([prose("• ## Steps"), prose("  - a"), prose("  - b"), prose(""), ...wrapped, prose(""), prose("  End.")]).found;
  assert.ok(found[0].text.includes(["```", "echo one", "```"].join("\n")), found[0].text);
  const mixed = [inked([["  ", null], ["echo", BLUE], [" ", TEXT]], false), prose("one")];
  assert.ok(!message([prose("• ## Steps"), prose("  - a"), prose("  - b"), prose(""), ...mixed, prose(""), prose("  End.")]).found[0].text.includes("```"));
});
