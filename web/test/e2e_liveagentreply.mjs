// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
// AC-31: replay the structure of a colored agent response in a private tmux pane.
// A regular program prints the transcript; the pane has the agent window name.
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { check, shownPane, until } from "./check.mjs";

export async function liveAgentReply(page, { tmux, work, shots }) {
  const previous = await shownPane(page, { tmux, work }), size = page.viewportSize();
  const file = path.join(work, "review.txt");
  const report = path.join(work, "weekly--report.html"), image = path.join(work, "review image.svg");
  const label = "⧉ Battle card";
  const linked = (href, text = label) => `\x1b]8;;${href}\x1b\\${text}\x1b]8;;\x1b\\`;
  fs.writeFileSync(report, "<!doctype html><p>Weekly report</p>");
  fs.writeFileSync(image, '<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle r="12"/></svg>');
  const grid = ["  ┌──────┬──────┐", "  │ Band │ Rule │", "  ├──────┼──────┤", "  │ one  │    5 │", "  └──────┴──────┘"];
  fs.writeFileSync(file, ["● Bash(check)", "  ⎿  finished", "", "● Here are the three changes.",
    "  - Keep the log", "  - Check each item", "  - Record the result", "", "  The same review is in \x1b[34mnotes.md\x1b[0m.",
    "", ...Array(9).fill("  This paragraph explains how the items are scored."), "", `  ## ${linked("https://docs.example/results", "Results")}`, "",
    "  #: 1", "  **Gap:** first item", "  ────────────", "  #: 2", "  *Next item*", "",
    "  Read `$LOG` once per item.", "", `  The file is ${report}.`, "",
    `  ${label}, ${linked(pathToFileURL(image))} and ${linked(pathToFileURL(report))}.`, "",
    `  The ordinary [destination](${linked("https://docs.example/outer", "weekly--report.html")}) and ${linked("ssh://devbox.example/x", "Unlinked label")}.`, "",
    "  [Report](weekly--report.html) and ![Preview](review%20image.svg). Missing: absent.png.", "",
    "  ```js", "  const sample = 'absent.png';", "  ```", "", "  ```mermaid", "  graph LR", "  A --> B", "  ```", ...grid, ...grid, "  The final paragraph stays with the reply.", "", "● Next message.", ""].join("\n"));
  const pane = tmux("new-window", "-d", "-P", "-F", "#{pane_id}", "-n", "claude", "-c", work, `cat '${file}'; exec sleep 120`);
  try {
    await page.click(`#sessions .item[data-id$=":${pane}"]`);
    for (const width of [size.width, 390]) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : size.height });
      const read = () => page.evaluate(() => {
        const hosts = [...document.querySelectorAll("#term .ln.wg-host")];
        const host = hosts.find(el => el.textContent.includes("Here are the three changes."));
        const doc = host?.shadowRoot?.querySelector(".body.markdown");
        return { hosts: hosts.length, intro: doc?.firstElementChild?.textContent, heading: doc?.querySelector("h2")?.textContent,
          tables: [...(doc?.querySelectorAll("table") ?? [])].map(t => t.tBodies[0].rows.length), list: doc?.querySelectorAll("li").length,
          end: doc?.lastElementChild?.textContent, next: [...document.querySelectorAll("#term .ln:not(.wg-hid)")].some(el => el.textContent.includes("Next message.")) };
      });
      const fields = page.locator("#term .body.markdown p").filter({ hasText: "#: 1" });
      check(`AC-31 live at ${width}px: labels and divider occupy separate lines, with bold and italic text`,
        await until(() => fields.evaluateAll(([p]) =>
          p?.innerText === "#: 1\nGap: first item\n────────────\n#: 2\nNext item"
          && p.querySelector("strong")?.textContent === "Gap:" && p.querySelector("em")?.textContent === "Next item")));
      const ok = r => r.hosts === 1 && r.intro === "Here are the three changes." && r.heading === "Results"
        && r.list === 3 && r.tables.join() === "1,1" && r.end === "The final paragraph stays with the reply." && r.next;
      check(`AC-31 live at ${width}px: one reply from the colored introduction through adjacent grids and closing prose`,
        await until(async () => ok(await read())), JSON.stringify(await read()));
      const cards = page.locator("#term .body.markdown").getByRole("link", { name: label, exact: true });
      check(`AC-31 live at ${width}px: identically named terminal links keep their own targets in rendered Markdown`,
        JSON.stringify(await cards.evaluateAll(links => links.map(a => a.dataset.path))) === JSON.stringify([image, report]));
      const heading = page.locator('#term .body.markdown h2#results a');
      check(`AC-31 live at ${width}px: a linked heading keeps its anchor and the terminal address`,
        await heading.evaluateAll(nodes => nodes[0]?.href) === "https://docs.example/results");
      if (shots) await page.locator("#term .body.markdown").screenshot({
        path: path.join(shots, `markdown-${page.context().browser().browserType().name()}-${width}.png`)
      });
    }
    const body = page.locator("#term .body.markdown");
    const bare = body.getByRole("link", { name: report, exact: true });
    const preview = body.getByRole("link", { name: /Preview/ });
    await bare.waitFor({ timeout: 8000 });
    await body.locator("img.diagram").waitFor();
    check("AC-31 live: a report path, file link and image label are links, missing paths and fenced code stay literal",
      await preview.count() === 1 && await body.getByRole("link", { name: "Unlinked label" }).count() === 0
      && await body.getByRole("link", { name: "destination" }).getAttribute("data-path") === "weekly--report.html" && await body.getByRole("link", { name: "Report", exact: true }).count() === 1
      && await body.getByRole("link", { name: "absent.png" }).count() === 0 && await body.locator("pre a").count() === 0
      && await body.locator("pre .tok-keyword").count() > 0 && await body.locator("img:not(.diagram)").count() === 0);
    check("AC-31 live: the Markdown headings stay compact and prose is one point larger than its menu size", await body.evaluate(el =>
      parseFloat(getComputedStyle(el.querySelector("h2")).fontSize) <= 1.15 * parseFloat(getComputedStyle(el).fontSize)
      && Math.abs(parseFloat(getComputedStyle(el).fontSize) - parseFloat(getComputedStyle(el).getPropertyValue("--md-size")) - 96 / 72) < .01));
    const viewer = page.frameLocator("#file");
    const cards = body.getByRole("link", { name: label, exact: true });
    await cards.first().click({ timeout: 5000 });
    await viewer.locator(".tab.active .tname", { hasText: "review image.svg" }).waitFor();
    check("AC-31 live: clicking the displayed terminal label opens its picture in File",
      await until(() => viewer.locator(".imgview img").evaluate(el => el.naturalWidth === 32)));
    await page.click('button[data-view="term"]');
    await bare.click();
    await viewer.locator(".tab.active .tname", { hasText: "weekly--report.html" }).waitFor();
    check("AC-31 live: the printed report opens in the inline HTML viewer",
      await until(() => viewer.locator("iframe.html-doc").count()));
    await page.click('button[data-view="term"]');
    await preview.click();
    const picture = viewer.locator(".imgview img");
    await picture.waitFor();
    check("AC-31 live: the embedded image label opens the named picture inline",
      await until(() => picture.evaluate(el => el.naturalWidth === 32)));
    await page.click('button[data-view="term"]');
    await page.evaluate(() => { navigator.clipboard.writeText = async s => { window.copiedReply = s; }; });
    await page.locator('#term .wg[data-kind="markdown"] [data-act="copy"]').click();
    check("AC-31 live: Copy includes the introduction, Markdown tables and closing paragraph",
      await until(() => page.evaluate(() => window.copiedReply?.startsWith("Here are the three changes.")
        && window.copiedReply.includes("⧉ Battle card, ⧉ Battle card and ⧉ Battle card.") && window.copiedReply.includes("| Band | Rule |") && window.copiedReply.endsWith("The final paragraph stays with the reply."))));
    const raw = page.locator('#term .wg[data-kind="markdown"] [data-act="raw"]');
    await raw.click({ timeout: 5000 });
    const rawRows = () => page.evaluate(() => [...document.querySelectorAll("#term .ln:not(.wg-hid)")]
      .map(el => el.textContent.replace(/[\uFE0E\uFE0F]/g, "").trim()));
    const restored = text => text.includes("● Here are the three changes.") && text.includes("The same review is in notes.md.")
      && text.filter(t => t === "┌──────┬──────┐").length === 2;
    check("AC-31 live: Raw restores the original bullet, colored file name and box rules",
      await until(async () => restored(await rawRows())));
  } finally {
    await page.setViewportSize(size);
    tmux("kill-pane", "-t", pane);
    for (const f of [file, image, report]) fs.rmSync(f, { force: true });
    await page.click(`#sessions .item[data-id$=":${previous}"]`);
  }
  await liveBlinkedTool(page, { tmux, work });
  await liveCodexRendered(page, { tmux, work });
}

// A reply over a running tool whose dot Claude Code blinks (600 ms on, 600 ms off): the reply's
// widget is drawn once and never takes the call, in either phase.
async function liveBlinkedTool(page, { tmux, work }) {
  const previous = await shownPane(page, { tmux, work });
  // a program, not a shell, in front: a window named "claude" over a shell is no agent's (titles.rs agent_of_window)
  const script = path.join(work, "blink.py");
  const call = "Bash(until grep -q EXIT log; do sleep 30;";
  const reply = ["● The checks of TERM-1 go on:", "", "  - First cause found", "  - Second: a **test** fault", "  - Third: still *running*", "",
    "  Pushed e44e33a..78f3d5f.", "", `● ${call}`, "      done; grep -E PASS log)", "  ⎿  Running… (1m 9s)", "     (ctrl+b ctrl+b (twice) to run in background)"];
  fs.writeFileSync(script, `import sys, time
def w(s): sys.stdout.buffer.write(s.encode("utf-8")); sys.stdout.flush()
w(${JSON.stringify(reply.join("\n") + "\n")})
while True:
    for dot in " ●":
        time.sleep(0.6)
        w("\\033[4A\\r" + dot + ${JSON.stringify(" " + call)} + "\\033[K\\033[4B\\r")
`);
  const pane = tmux("new-window", "-d", "-P", "-F", "#{pane_id}", "-n", "claude", "-c", work, `python3 '${script}'`);
  try {
    await page.click(`#sessions .item[data-id$=":${pane}"]`);
    const doc = () => page.evaluate(() => [...document.querySelectorAll("#term .ln.wg-host")]
      .find(el => el.textContent.includes("The checks of TERM-1 go on:"))?.shadowRoot?.querySelector(".body.markdown")?.textContent ?? null);
    const screen = () => page.evaluate(() => [...document.querySelectorAll("#term .ln")].map(el => (el.classList.contains("wg-host") ? "[widget] " : "") + el.textContent).filter(t => t.trim()).slice(-14));
    check("AC-31 live: a reply over a running tool is one widget", await until(async () => (await doc())?.includes("Pushed e44e33a..78f3d5f.")), JSON.stringify(await screen()));
    const seen = await page.evaluate(async () => {
      const find = () => [...document.querySelectorAll("#term .ln.wg-host")].find(el => el.textContent.includes("The checks of TERM-1 go on:"))
        ?.shadowRoot?.querySelector(".body.markdown");
      const first = find(), out = { redrawn: 0, call: 0, gone: 0 };
      for (const end = Date.now() + 3000; Date.now() < end; await new Promise(r => setTimeout(r, 40))) {
        const now = find();
        if (!now) out.gone++;
        else if (now !== first) out.redrawn++;
        if (now?.textContent.includes("Bash(")) out.call++;
      }
      return out;
    });
    check("AC-31 live: while the tool's dot blinks, the reply's widget is not drawn again and never takes the call",
      seen.redrawn === 0 && seen.call === 0 && seen.gone === 0, JSON.stringify(seen));
  } finally {
    tmux("kill-pane", "-t", pane);
    fs.rmSync(script, { force: true });
    await page.click(`#sessions .item[data-id$=":${previous}"]`);
  }
}

// A Codex reply as Codex prints it: a Mermaid fence it could not draw as its dim notice and the
// source, a diagram it drew as box rows, code it highlighted, the fences gone. The reply draws the
// first, keeps the second's columns and shows the third as a code block (AC-31).
async function liveCodexRendered(page, { tmux, work }) {
  const previous = await shownPane(page, { tmux, work });
  const file = path.join(work, "codex.txt");
  const art = ["┌───┐  ┌───┐", "│ A │  │ B │", "└┬──┘  └┬──┘", " │      ▲", " └──────┘"];
  const code = [["cargo", "test"], ["make", "land"]];   // highlighted as Codex does: a 24-bit color on every token
  fs.writeFileSync(file, ["• ## Supervisor plan", "", "  1. Find the problem.", "  2. Fix it.", "",
    "  \x1b[2mThis Mermaid diagram exceeds the terminal renderer's size limits.", "\x1b[0m  flowchart TD",
    "      A[Events] --> B{Problem?}", "      B -->|Yes| C[Task]", "", "  Its own drawing:", "", ...art.map(t => "  " + t), "",
    "  Run this:", "", ...code.map(([cmd, arg]) => `  \x1b[38;2;137;180;250m${cmd}\x1b[38;2;205;214;244m \x1b[38;2;166;227;161m${arg}\x1b[0m`), "",
    "  The final paragraph.", "", "› next", ""].join("\n"));
  const pane = tmux("new-window", "-d", "-P", "-F", "#{pane_id}", "-n", "codex", "-c", work, `cat '${file}'; exec sleep 120`);
  try {
    await page.click(`#sessions .item[data-id$=":${pane}"]`);
    const read = () => page.evaluate(() => {
      const doc = [...document.querySelectorAll("#term .ln.wg-host")].find(el => el.textContent.includes("Supervisor plan"))
        ?.shadowRoot?.querySelector(".body.markdown");
      return { diagram: doc?.querySelectorAll("img.diagram").length ?? -1, notice: doc?.textContent.includes("This Mermaid") ?? null,
        pre: [...(doc?.querySelectorAll("pre") ?? [])].map(p => p.textContent), end: doc?.lastElementChild?.textContent };
    });
    const ok = r => r.diagram === 1 && r.notice === false && r.pre.some(t => t.includes(art.join("\n")))
      && r.pre.some(t => t.trim() === "cargo test\nmake land") && r.end === "The final paragraph.";
    check("AC-31 live: Codex's Mermaid fallback is drawn in its reply, its own drawing keeps its columns, its highlighted code is a code block",
      await until(async () => ok(await read())), JSON.stringify(await read()));
  } finally {
    tmux("kill-pane", "-t", pane);
    fs.rmSync(file, { force: true });
    await page.click(`#sessions .item[data-id$=":${previous}"]`);
  }
}
