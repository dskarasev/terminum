// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
// Blocks a coding agent rendered itself inside its reply, given back as Markdown fences (AC-31):
// Codex prints a Mermaid fence it could not draw as a dim notice and the fence's source, a
// diagram it drew, a file tree or any other drawing as rows of box characters, and a fence of a
// language it knows as rows colored token by token. Pure: lines are {text, ink} without the
// agent's gutter; outparse.js's agentReply puts the result in its document.

// Codex's notices (codex-rs/tui/src/markdown_render/mermaid.rs), wrapped at word ends to the width
const NOTICES = [
  "This Mermaid diagram uses features the terminal renderer doesn't support.",
  "This Mermaid diagram doesn't fit the current terminal width.",
  "This Mermaid diagram exceeds the terminal renderer's size limits.",
];
const NOTICE_START = /^([\s>]*)This(?:\s|$)/;   // after a quote's or a list item's indentation
const NOTICE_LINES = 20;                         // the most rows one notice takes, wrapped
// a row of a drawing starts with a box-drawing character or an arrow (wider than drawntable.js's
// boxLine: a tree's "└──", a diagram's arrow rows), never one in the middle of a sentence
const DRAWN = /^\s*[─-╿▲▼◀▶◄►]/;
const MIN_DRAWN = 3;                             // the fewest drawn rows in a row that are a drawing
const BOLD = 1, ITALIC = 4;                      // run flags (render.js)
const LIST_MARK = /^\s*(?:[•◦▪‣]|\d{1,3}[.)])\s/;   // Codex's list items: their marks colored, inline code after them
const MIN_INKS = 2;                              // the fewest colors of highlighted code (inline code, a link, a heading: one)

const indent = (t) => t.length - t.trimStart().length;

/** A fenced Markdown block for `body` (lines), its fence longer than any run of backticks in it. */
function fence(prefix, lang, body) {
  const longest = Math.max(0, ...body.flatMap((t) => (t.match(/`+/g) ?? []).map((m) => m.length)));
  const mark = "`".repeat(Math.max(3, longest + 1));
  return [prefix + mark + lang, ...body.map((t) => (t.trim() ? prefix + t : prefix.trimEnd())), prefix + mark].join("\n");
}

// Codex's Mermaid fallback at line i: its notice, whole, then the diagram's source, up to a blank
// line before a line no deeper than the source's first, or a line out of its quote or list item.
// Its source is the agent's own fence's, drawn as the reply draws any closed Mermaid fence.
function codexMermaid(texts, i) {
  const m = texts[i].match(NOTICE_START);
  if (!m) return null;
  const prefix = m[1], quote = prefix.trimEnd();
  const inside = (k) => k < texts.length && (texts[k].startsWith(prefix) || (!!quote && texts[k].trimEnd() === quote));
  const rest = (k) => texts[k].slice(prefix.length);
  const words = [];
  let j = i;
  for (;; j++) {
    if (!inside(j) || j - i >= NOTICE_LINES) return null;
    words.push(...rest(j).trim().split(/\s+/));
    const said = words.join(" ");
    if (NOTICES.includes(said)) break;
    if (!NOTICES.some((n) => n.startsWith(said + " "))) return null;
  }
  const from = j + 1;
  if (!inside(from) || !rest(from).trim()) return null;
  const depth = indent(rest(from));
  let to = from, gap = false;
  for (let k = from + 1; inside(k); k++) {
    const t = rest(k);
    if (!t.trim()) { gap = true; continue; }
    if (gap && indent(t) <= depth) break;
    to = k; gap = false;
  }
  const body = texts.slice(from, to + 1).map((t) => t.slice(prefix.length));
  return { to, text: fence(prefix, "mermaid", body), diagram: true };
}

// A drawing at line i: MIN_DRAWN rows or more in a row (Codex's own diagram, a file tree), kept as written.
function drawing(texts, i) {
  let to = i;
  while (to < texts.length && DRAWN.test(texts[to])) to++;
  if (to - i < MIN_DRAWN) return null;
  const part = texts.slice(i, to);
  const cut = Math.min(...part.map(indent));
  return { to: to - 1, text: fence(" ".repeat(cut), "text", part.map((t) => t.slice(cut))), diagram: false };
}

/** A row's ink, from its runs ([text, fg, bg, flags], as terminumd sends them): the distinct
 *  colors of its text when a 24-bit color ("#rrggbb", as Codex highlights code) is on every
 *  character but spaces, [] for a blank row, else null: text in the terminal's own color or a
 *  palette's (prose, an agent's own lines), all bold or any italic (Codex's headings and strong
 *  text; it draws code in neither). */
export function inkOf(runs) {
  const inks = new Set();
  let bold = true;
  for (const [text, fg, , flags = 0] of runs) {
    if (!(Array.isArray(text) ? text.join("") : text).trim()) continue;
    if (typeof fg !== "string" || fg[0] !== "#" || flags & ITALIC) return null;
    bold &&= !!(flags & BOLD);
    inks.add(String(fg));
  }
  return inks.size && bold ? null : [...inks];
}

/** The ink of two rows of one line (a row wrapped): null when either has none. */
export const joinInk = (a, b) => (a && b ? [...new Set([...a, ...b])] : null);

// Highlighted code at line i: after a blank line or at the start, inked lines up to a blank line
// or the end (blank lines between inked ones are its own), of MIN_INKS colors or more, no list item.
function code(lines, i) {
  const inked = (k) => !!lines[k]?.ink && !!lines[k].text.trim();
  if (!inked(i) || lines[i - 1]?.text.trim()) return null;
  let to = i;
  for (let k = i + 1; k < lines.length && lines[k].ink; k++) if (inked(k)) to = k;
  if (lines[to + 1]?.text.trim()) return null;
  const part = lines.slice(i, to + 1);
  if (new Set(part.flatMap((l) => l.ink)).size < MIN_INKS || part.some((l) => LIST_MARK.test(l.text))) return null;
  const texts = part.map((l) => l.text), cut = Math.min(...texts.filter((t) => t.trim()).map(indent));
  return { to, text: fence(" ".repeat(cut), "", texts.map((t) => t.slice(cut))), diagram: false };
}

/** What the agent rendered itself at line i of `lines` ({text, ink}), its fence gone: {to, text (a
 *  Markdown fence), diagram (a Mermaid one)}, or null. A table there is the caller's, looked at first. */
export function agentBlock(lines, i) {
  const t = lines[i].text;
  if (!NOTICE_START.test(t) && !DRAWN.test(t)) return code(lines, i);
  const texts = lines.map((l) => l.text);
  return codexMermaid(texts, i) ?? drawing(texts, i) ?? code(lines, i);
}
