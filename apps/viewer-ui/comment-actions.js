import { m, setAttr, setText } from "./i18n.js";
// What the Comments view changes, at the user's request (2.10, 17): a reply to a thread, a thread resolved or opened
// again, a comment's words edited, a comment deleted with its replies. Each is one change of the core's comment ops,
// written through `writeComment` (comment-files.js), which writes the file the comment is in and reads the document
// again; the panel then lists the threads anew. A refusal of the core is shown under its thread as the core words it.
// The words being written are kept while the document is read again, as an agent's reply comes in, and come back in
// their box. The name written with a reply is the user's, "Your name" in the panel, which may be empty.

import { writeComment } from "./comment-files.js";
import { decide } from "./dialog.js";
import { $, load, save } from "./util.js";

const drafts = new Map(); // "reply:<id>" or "edit:<id>" -> the words in its box, while it is open
let busy = false; // a change is being written: the others wait

const nameBox = $("comments-name");

/** The name written as `by` with the user's comments and replies; empty for none. */
export const commentName = () => {
  const name = load("comment-name", "");
  return typeof name === "string" ? name.trim() : "";
};

/** Show the saved name in the panel, once the settings are read: not in an embedded drawing, which reads none. */
export function startCommentActions() {
  nameBox.value = commentName();
}
nameBox.addEventListener("change", () => save("comment-name", nameBox.value.trim()));

/** A small button of a thread. */
function button(label, run, cls = "") {
  const b = document.createElement("button");
  b.type = "button";
  b.className = `comment-action ${cls}`.trim();
  setText(b, label);
  b.addEventListener("click", (e) => {
    e.stopPropagation();
    run();
  });
  return b;
}

/**
 * Write one change, `request` for `writeComment`, for the thread `row`: one at a time; the row's buttons wait, and a
 * refusal is shown in it. Resolves to whether it was written.
 */
async function write(row, request) {
  if (busy) return false;
  busy = true;
  row.classList.add("busy");
  for (const b of row.querySelectorAll("button, textarea")) b.disabled = true;
  row.querySelector(".comment-error")?.remove();
  try {
    await writeComment(request);
    return true;
  } catch (e) {
    const error = document.createElement("div");
    error.className = "comment-error";
    error.setAttribute("role", "alert");
    setText(error, e?.message || String(e));
    row.append(error);
    return false;
  } finally {
    busy = false;
    row.classList.remove("busy");
    for (const b of row.querySelectorAll("button, textarea")) b.disabled = false;
  }
}

/**
 * A box for words under `after` in the thread `row`, kept as `key`: `submit` writes them; Ctrl+Enter writes them too,
 * Escape closes the box. The box comes back with its words when the panel is made again.
 */
function wordsBox(row, after, key, { initial, label, action, submit }) {
  row.querySelector(`.comment-box[data-key="${CSS.escape(key)}"]`)?.remove();
  const box = document.createElement("div");
  box.className = "comment-box";
  box.dataset.key = key;
  const area = document.createElement("textarea");
  area.rows = 3;
  area.value = drafts.get(key) ?? initial;
  setAttr(area, "aria-label", label);
  setAttr(area, "placeholder", label);
  drafts.set(key, area.value);
  const close = () => {
    drafts.delete(key);
    box.remove();
  };
  const go = async () => {
    const words = area.value.replace(/\r\n?/g, "\n").trim();
    if (!words) return;
    if (await submit(words)) drafts.delete(key);
  };
  const ok = button(action, go, "primary");
  const cancel = button(m("Cancel"), close);
  const sync = () => {
    drafts.set(key, area.value);
    ok.disabled = busy || !area.value.trim();
  };
  area.addEventListener("input", sync);
  area.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      go();
    } else if (e.key === "Escape") {
      e.preventDefault();
      close();
      row.focus();
    }
  });
  area.addEventListener("click", (e) => e.stopPropagation());
  const buttons = document.createElement("div");
  buttons.className = "comment-box-buttons";
  buttons.append(ok, cancel);
  box.append(area, buttons);
  after.after(box);
  sync();
  return area;
}

/** The comments that answer `c` in its thread, and those that answer them, each once. */
export function repliesTo(c, thread) {
  const found = new Set();
  let grew = true;
  while (grew) {
    grew = false;
    for (const x of thread.comments) {
      if (x === c || found.has(x) || x.reply === null) continue;
      if (x.reply === c.id || [...found].some((y) => y.id === x.reply)) {
        found.add(x);
        grew = true;
      }
    }
  }
  return [...found];
}

/** The buttons of a thread, under its comments: Reply, and Resolve or Reopen. */
export function threadActions(thread, row) {
  const root = thread.root;
  const bar = document.createElement("div");
  bar.className = "comment-actions";
  if (root.id === null) return bar;
  const replyKey = `reply:${root.id}`;
  // a reply answers the thread's first comment
  const reply = () => wordsBox(row, bar, replyKey, {
    initial: "", label: m("Write a reply"), action: m("Reply"),
    submit: (text) => write(row, { op: { op: "reply", to: root.id, text, ...(commentName() ? { by: commentName() } : {}) }, file: root.file }),
  });
  bar.append(button(m("Reply"), () => reply().focus()));
  if (thread.resolved) {
    bar.append(button(m("Reopen"), async () => {
      // the thread is open again when none of its comments is resolved
      for (const c of thread.comments.filter((x) => x.resolved && x.id !== null)) {
        if (!(await write(row, { op: { op: "set-status", id: c.id, status: "open" }, file: c.file }))) return;
      }
    }));
  } else {
    bar.append(button(m("Resolve"), () => write(row, { op: { op: "set-status", id: root.id, status: "resolved" }, file: root.file })));
  }
  // a box left open when the panel was made again
  if (drafts.has(replyKey)) queueMicrotask(reply);
  return bar;
}

/** The buttons of one comment, in its line: Edit and Delete. */
export function commentActions(c, thread, row, textEl) {
  const bar = document.createElement("span");
  bar.className = "comment-own-actions";
  if (c.id === null) return bar;
  const key = `edit:${c.id}`;
  const edit = () => wordsBox(row, textEl, key, {
    initial: c.text, label: m("Edit the comment"), action: m("Save"),
    submit: (text) => text === c.text ? Promise.resolve(true) : write(row, { op: { op: "edit-text", id: c.id, text }, file: c.file }),
  });
  bar.append(button(m("Edit"), () => edit().focus(), "small"));
  bar.append(button(m("Delete"), async () => {
    const replies = repliesTo(c, thread).length;
    const words = c.text.length > 200 ? `${c.text.slice(0, 200)}…` : c.text;
    const answer = await decide({
      title: m("Delete the comment"),
      paragraphs: [`“${words}”`, replies ? m`Its ${replies} replies are deleted with it, and the records are taken out of the file.` : m("Its record is taken out of the file.")],
      action: "Delete",
    });
    if (answer === "Delete") await write(row, { op: { op: "delete-comment", id: c.id }, file: c.file });
  }, "small"));
  if (drafts.has(key)) queueMicrotask(() => edit());
  return bar;
}
