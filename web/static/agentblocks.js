// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
// Blocks a coding agent rendered itself inside its reply, given back as Markdown fences (AC-31):
// Codex prints a Mermaid fence it could not draw as a dim notice and the fence's source, and a
// diagram it drew, a file tree or any other drawing, as rows of box characters. Pure: lines are
// texts without the agent's gutter; outparse.js's agentReply puts the result in its document.

// Codex's notices (codex-rs/tui/src/markdown_render/mermaid.rs), wrapped at word ends to the width
const NOTICES = [
  "This Mermaid diagram uses features the terminal renderer doesn't support.",
  "This Mermaid diagram doesn't fit the current terminal width.",
  "This Mermaid diagram exceeds the terminal renderer's size limits.",
];
const NOTICE_START = /^([\s>]*)This(?:\s|$)/;   // after a quote's or a list item's indentation
const DRAWN = /[─-╿]/;                 // a box-drawing character
const MIN_DRAWN = 3;                             // the fewest drawn lines in a row that are a drawing

const indent = (t) => t.length - t.trimStart().length;

/** A fenced Markdown block for `body` (lines), its fence longer than any run of backticks in it. */
function fence(prefix, lang, body) {
  const longest = Math.max(0, ...body.flatMap((t) => (t.match(/`+/g) ?? []).map((m) => m.length)));
  const mark = "`".repeat(Math.max(3, longest + 1));
  return [prefix + mark + lang, ...body.map((t) => (t.trim() ? prefix + t : prefix.trimEnd())), prefix + mark].join("\n");
}

/** Codex's Mermaid fallback at line i (texts): its notice, whole, then the diagram's source,
 *  up to a blank line before a line no deeper than the source's first, or a line out of its
 *  quote or list: {to, text (a mermaid fence)}, or null. Its source is the agent's own fence's,
 *  which the reply's document draws as it draws any closed Mermaid fence. */
export function codexMermaid(texts, i) {
  const m = texts[i].match(NOTICE_START);
  if (!m) return null;
  const prefix = m[1], quote = prefix.trimEnd();
  const inside = (t) => t.startsWith(prefix) || (quote && t.trimEnd() === quote);
  const words = [];
  let j = i;
  for (; j < texts.length && j - i < 20 && inside(texts[j]); j++) {
    words.push(...texts[j].slice(prefix.length).trim().split(/\s+/));
    const said = words.join(" ");
    if (NOTICES.includes(said)) break;
    if (!NOTICES.some((n) => n.startsWith(said + " "))) return null;
  }
  const from = j + 1, first = texts[from];
  if (first == null || !inside(first) || !first.slice(prefix.length).trim()) return null;
  const depth = indent(first.slice(prefix.length));
  let to = from;
  for (let k = from + 1; k < texts.length && inside(texts[k]); k++) {
    const t = texts[k].slice(prefix.length);
    if (t.trim()) { to = k; continue; }
    let n = k + 1;
    while (n < texts.length && inside(texts[n]) && !texts[n].slice(prefix.length).trim()) n++;
    if (n >= texts.length || !inside(texts[n]) || indent(texts[n].slice(prefix.length)) <= depth) break;
    k = n - 1;
  }
  const body = texts.slice(from, to + 1).map((t) => t.slice(Math.min(prefix.length, t.length)));
  return { to, text: fence(prefix, "mermaid", body) };
}

/** A drawing at line i (texts): MIN_DRAWN lines or more in a row, each with a box-drawing
 *  character (Codex's own diagram, a file tree), kept as written: {to, text (a text fence)}, or
 *  null. A table among them is the caller's, looked at first. */
export function drawing(texts, i) {
  let to = i;
  while (to < texts.length && DRAWN.test(texts[to])) to++;
  if (to - i < MIN_DRAWN) return null;
  const part = texts.slice(i, to);
  const cut = Math.min(...part.map(indent));
  return { to: to - 1, text: fence(" ".repeat(cut), "text", part.map((t) => t.slice(cut))) };
}
