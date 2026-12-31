import { m, setText } from "./i18n.js";

// Bound per-line highlight DOM on pathological single-line inputs while always keeping the active match marked.
const MAX_MARKS_PER_LINE = 64;

function unwrapMarks(code) {
  if (!code) return;
  const marks = code.querySelectorAll("mark.find-match");
  if (!marks.length) return;
  const parents = new Set();
  for (const mark of marks) {
    const parent = mark.parentNode;
    if (!parent) continue;
    parents.add(parent);
    mark.replaceWith(...mark.childNodes);
  }
  for (const parent of parents) parent.normalize();
}

function wrapLineMatches(code, list, currentIndex) {
  if (!code || !list?.length) return;
  let picked = list;
  if (list.length > MAX_MARKS_PER_LINE) {
    const slice = list.slice(0, MAX_MARKS_PER_LINE);
    const active = list.find((item) => item.index === currentIndex);
    if (active && !slice.includes(active)) {
      slice[slice.length - 1] = active;
      slice.sort((a, b) => a.col - b.col);
    }
    picked = slice;
  }
  const walker = document.createTreeWalker(code, NodeFilter.SHOW_TEXT);
  const slices = [];
  let offset = 0, matchPos = 0, node;
  while (matchPos < picked.length && (node = walker.nextNode())) {
    const len = node.length;
    const nodeEnd = offset + len;
    while (matchPos < picked.length && picked[matchPos].col + picked[matchPos].length <= offset) matchPos++;
    for (let k = matchPos; k < picked.length; k++) {
      const item = picked[k];
      const start = item.col, end = item.col + item.length;
      if (start >= nodeEnd) break;
      const from = Math.max(start, offset), to = Math.min(end, nodeEnd);
      if (from < to) {
        slices.push({
          node,
          localStart: from - offset,
          localEnd: to - offset,
          current: item.index === currentIndex,
          isStart: from === start,
          isEnd: to === end,
        });
      }
    }
    offset = nodeEnd;
  }
  // Split from right to left so earlier offsets within the same text node stay valid.
  for (let i = slices.length - 1; i >= 0; i--) {
    const { node: textNode, localStart, localEnd, current, isStart, isEnd } = slices[i];
    let target = textNode;
    if (localEnd < target.length) target.splitText(localEnd);
    if (localStart > 0) target = target.splitText(localStart);
    const mark = document.createElement("mark");
    mark.className = "find-match";
    if (current) {
      mark.classList.add("find-current");
      mark.dataset.findCurrent = "true";
    }
    if (isStart) mark.classList.add("find-start");
    if (isEnd) mark.classList.add("find-end");
    target.parentNode.insertBefore(mark, target);
    mark.append(target);
  }
}

// Search the full text model in short slices, reveal the active match, and mark matches inline
// without touching window.getSelection() so keyboard focus stays in the query box.
export class TextFind {
  constructor(view, reveal) {
    this.view = view;
    this.reveal = reveal;
    this.bar = document.getElementById("netlist-find");
    this.input = document.getElementById("netlist-query");
    this.count = document.getElementById("netlist-matches");
    this.previous = document.getElementById("netlist-previous");
    this.next = document.getElementById("netlist-next");
    this.matches = [];
    this.matchesByLine = new Map();
    this.highlightedView = null;
    this.highlightedLine = -1;
    this.highlightEpoch = 0;
    this.markedRows = new WeakSet();
    this.rowStamp = new WeakMap();
    this.timer = 0;
    this.version = 0;
    this.index = 0;
    this.input.addEventListener("input", () => {
      ++this.version;
      clearTimeout(this.timer);
      this.timer = 0;
      if (!this.input.value) { void this.scan(); return; }
      this.timer = setTimeout(() => { this.timer = 0; void this.scan(); }, 100);
    });
    this.input.addEventListener("keydown", e => {
      if (e.isComposing || e.keyCode === 229) return;
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "f") { e.preventDefault(); this.input.select(); }
      if (e.key === "Enter") { e.preventDefault(); this.move(e.shiftKey ? -1 : 1); }
    });
    this.bar.addEventListener("keydown", e => {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); this.close(); }
    });
    for (const button of [this.previous, this.next]) {
      button.addEventListener("mousedown", e => e.preventDefault());
    }
    this.previous.addEventListener("click", () => this.move(-1));
    this.next.addEventListener("click", () => this.move(1));
    document.getElementById("netlist-find-close").addEventListener("click", () => this.close());
  }
  open() {
    this.bar.hidden = false;
    this.input.focus();
    this.input.select();
    void this.scan();
  }
  clearHighlight() {
    this.highlightEpoch++;
    const view = this.highlightedView;
    if (view?.rendered) {
      for (const el of view.rendered.values()) {
        if (!this.markedRows.has(el)) continue;
        unwrapMarks(el.querySelector(".code"));
        this.markedRows.delete(el);
        this.rowStamp.delete(el);
      }
    }
    this.matchesByLine.clear();
    this.highlightedView = null;
    this.highlightedLine = -1;
  }
  decorateLine(view, line, el) {
    if (!el) return;
    const active = view && view === this.highlightedView ? this.matchesByLine.get(line) : null;
    if (!active?.length) {
      if (this.markedRows.has(el)) {
        unwrapMarks(el.querySelector(".code"));
        this.markedRows.delete(el);
        this.rowStamp.delete(el);
      }
      return;
    }
    const current = this.matches[this.index];
    const currentHere = current && current.line === line ? this.index : -1;
    const stamp = `${this.highlightEpoch}:${currentHere}`;
    if (this.rowStamp.get(el) === stamp && this.markedRows.has(el)) return;
    const code = el.querySelector(".code");
    if (!code) return;
    unwrapMarks(code);
    wrapLineMatches(code, active, currentHere);
    this.markedRows.add(el);
    this.rowStamp.set(el, stamp);
  }
  scrollHorizontally(view, row) {
    const marks = row?.querySelectorAll("mark.find-current");
    if (!marks?.length || !view?.source) return;
    const sourceRect = view.source.getBoundingClientRect();
    if (sourceRect.width <= 0) return;
    let left = Infinity, right = -Infinity;
    for (const mark of marks) {
      const rect = mark.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      if (rect.left < left) left = rect.left;
      if (rect.right > right) right = rect.right;
    }
    if (!Number.isFinite(left) || !Number.isFinite(right)) return;
    const gutter = row.querySelector(".no")?.getBoundingClientRect().width ?? 0;
    const visibleLeft = Math.min(sourceRect.left + gutter + 8, sourceRect.left + sourceRect.width * 0.25);
    const visibleRight = sourceRect.right - 16;
    const visibleWidth = Math.max(0, visibleRight - visibleLeft);
    if (right - left > visibleWidth || left < visibleLeft) {
      view.source.scrollLeft = Math.max(0, view.source.scrollLeft + left - visibleLeft);
    } else if (right > visibleRight) {
      view.source.scrollLeft += right - visibleRight;
    }
  }
  changed(force = false) {
    if (!force && this.model === this.view()?.model) return;
    this.model = this.view()?.model;
    ++this.version;
    clearTimeout(this.timer);
    this.timer = 0;
    this.clearHighlight();
    if (!this.bar.hidden) void this.scan();
  }
  async scan(direction = 1) {
    clearTimeout(this.timer);
    this.timer = 0;
    const version = ++this.version, view = this.view(), query = this.input.value;
    this.matches = [];
    this.index = 0;
    this.clearHighlight();
    this.previous.disabled = this.next.disabled = true;
    setText(this.count, query ? m("Searching…") : "");
    if (!query || !view) return;
    this.model = view.model;
    const pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
    const matches = [];
    let yielded = performance.now();
    for (let line = 0; line < view.model.texts.length; line++) {
      if (!view.allows(line)) continue;
      pattern.lastIndex = 0;
      let match;
      while ((match = pattern.exec(view.model.texts[line]))) {
        matches.push({ index: matches.length, line, col: match.index, length: match[0].length });
      }
      if (line % 256 === 0 && performance.now() - yielded > 8) {
        await new Promise(resolve => setTimeout(resolve, 0));
        if (version !== this.version) return;
        yielded = performance.now();
      }
    }
    if (version !== this.version || this.bar.hidden || view !== this.view()) return;
    this.matches = matches;
    this.index = direction < 0 && matches.length ? matches.length - 1 : 0;
    this.highlightedView = view;
    this.highlightEpoch++;
    for (const item of matches) {
      let bucket = this.matchesByLine.get(item.line);
      if (!bucket) { bucket = []; this.matchesByLine.set(item.line, bucket); }
      bucket.push(item);
    }
    this.previous.disabled = this.next.disabled = matches.length === 0;
    for (const [line, el] of view.rendered) this.decorateLine(view, line, el);
    this.show();
  }
  move(by) {
    if (this.timer) {
      clearTimeout(this.timer);
      this.timer = 0;
      void this.scan(by);
      return;
    }
    if (!this.matches.length) return;
    this.index = (this.index + by + this.matches.length) % this.matches.length;
    this.show();
  }
  show() {
    const match = this.matches[this.index], view = this.view();
    setText(this.count, match ? `${this.index + 1} / ${this.matches.length}` : m("No matches"));
    if (!match || !view) return;
    const previousLine = this.highlightedLine;
    this.highlightedLine = match.line;
    if (previousLine >= 0 && previousLine !== match.line) {
      this.decorateLine(view, previousLine, view.lines[previousLine]);
    }
    this.reveal(match.line + 1);
    const row = view.lines[match.line];
    if (!row) return;
    this.decorateLine(view, match.line, row);
    this.scrollHorizontally(view, row);
  }
  close(focus = true) {
    ++this.version;
    clearTimeout(this.timer);
    this.timer = 0;
    this.matches = [];
    this.index = 0;
    this.clearHighlight();
    this.bar.hidden = true;
    if (focus) this.view()?.source.focus({ preventScroll: true });
  }
}
