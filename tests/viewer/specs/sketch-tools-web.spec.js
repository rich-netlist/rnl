// Freehand sketch tools (apps/viewer-ui/comment-tools.js, comment-marks.js, sketch-geometry.js):
// Pen input with coalesced events, top canvas floating toolbar with Done, 5-layer color palette
// (light/dark + custom fallback + layer filters), exact segment-splitting eraser (LINE and BEZIER,
// scope-guarded, stylus tail eraser, zero coordinate drift), and canvas navigation while active.

import { Fingers } from "../mobile.js";
import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const simple = `* sketch-stage
* @RNL(type="header") { @VERSION("0.4") }
R1 a 0 1k
R2 b 0 2k
R3 c 0 3k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(12, 0);
*   #R3 @PLACE(24, 0)
* }
.end
`;

const layered = `* layered-stage
* @RNL(type="header") { @VERSION("0.4") }
R1 a 0 1k
R2 b 0 2k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(12, 0)
* }
* @RNL(type="comment", id="c-purple", text="default purple") {
*   @LINE(cap="round", join="round") {(0, 4) (2, 4)};
* }
* @RNL(type="comment", id="c-red", layer="red", text="red note") {
*   @LINE(cap="round", join="round") {(4, 4) (6, 4)};
* }
* @RNL(type="comment", id="c-orange", layer="orange", text="orange note") {
*   @LINE(cap="round", join="round") {(8, 4) (10, 4)};
* }
* @RNL(type="comment", id="c-blue", layer="blue", text="blue note") {
*   @LINE(cap="round", join="round") {(12, 4) (14, 4)};
* }
* @RNL(type="comment", id="c-green", layer="green", text="green note") {
*   @LINE(cap="round", join="round") {(16, 4) (18, 4)};
* }
* @RNL(type="comment", id="c-custom", layer="review", text="custom layer") {
*   @LINE(cap="round", join="round") {(20, 4) (22, 4)};
* }
.end
`;

const overlapping = `* erase-stage
* @RNL(type="header") { @VERSION("0.4") }
R1 a 0 1k
R2 b 0 2k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(8, 0)
* }
* @RNL(type="comment", id="keep", layer="blue", text="keep intact") {
*   @LINE(cap="round", join="round") {(8.125, 4.375) (10.125, 4.375) (12.125, 4.375) (14.125, 4.375)};
* }
* @RNL(type="comment", id="target", anchor="#R2", layer="red", text="editable") {
*   @LINE(cap="round", join="round") {(0.125, 4.375) (2.125, 4.375) (4.125, 4.375) (6.125, 4.375)};
*   @BEZIER(cap="round", join="round") {(0, 1) (1, 2.5) (2, 2.5) (3, 1) (4, -0.5) (5, -0.5) (6, 1)};
*   @RECTANGLE {(0, -4) (2, -2)};
* }
.end
`;

async function open(page, text = simple) {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", (route) => route.abort());
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();
  await page.locator("#file-input").setInputFiles({ name: "stage.sp", mimeType: "text/plain", buffer: Buffer.from(text) });
  await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains("busy"));
  await page.evaluate(async () => {
    window.sketch = await import("./comment-sketch.js");
    window.comments = await import("./comments.js");
    (await import("./panels.js")).setPane("comments");
    window.viewer.command("fit");
  });
}

/** Screen coordinates (clientX, clientY) for a scene coordinate (x, y with y up). */
async function screenAt(page, x, y) {
  return page.evaluate(async ([sx, sy]) => {
    const { view } = await import("./drawing.js");
    const scale = window.viewer.doc.levels[window.viewer.level].scale;
    const rect = document.getElementById("canvas").getBoundingClientRect();
    return {
      x: rect.left + (sx * scale - view.x) * view.k,
      y: rect.top + (-sy * scale - view.y) * view.k,
    };
  }, [x, y]);
}

/** Dispatch a pointer gesture with optional coalesced move samples and pointerType/button overrides. */
async function dispatchStroke(page, points, { pointerId = 7, pointerType = "mouse", button = 0, buttons = 1, coalesced = false } = {}) {
  const screenPts = [];
  for (const [x, y] of points) screenPts.push(await screenAt(page, x, y));
  await page.evaluate(({ pts, pointerId, pointerType, button, buttons, coalesced }) => {
    const canvas = document.getElementById("canvas");
    const make = (type, p, extra = {}) => new PointerEvent(type, {
      bubbles: true, cancelable: true, pointerId, pointerType, button, buttons,
      clientX: p.x, clientY: p.y, isPrimary: true, ...extra,
    });
    canvas.dispatchEvent(make("pointerdown", pts[0]));
    if (pts.length > 1) {
      if (coalesced && pts.length > 2) {
        const samples = pts.slice(1).map((p) => make("pointermove", p));
        const move = make("pointermove", pts[pts.length - 1]);
        move.getCoalescedEvents = () => samples;
        canvas.dispatchEvent(move);
      } else {
        for (const p of pts.slice(1)) canvas.dispatchEvent(make("pointermove", p));
      }
    }
    canvas.dispatchEvent(make("pointerup", pts[pts.length - 1], { buttons: 0 }));
  }, { pts: screenPts, pointerId, pointerType, button, buttons, coalesced });
}

test("pen draws coalesced curve and tap dot without floating popup, Done commits textless ink and corner badge", async ({ page }) => {
  await open(page, simple);
  await page.locator("#comments-pen").click();
  await expect(page.locator("#sketch-toolbar")).toBeVisible();
  await expect(page.locator("#canvas")).toHaveClass(/\bsketch-pen\b/);
  await expect(page.locator("#comment-float")).toHaveCount(0);

  // Curved path delivered via getCoalescedEvents on a single pointermove.
  await dispatchStroke(page, [
    [2, 2], [3, 3.6], [4.5, 4.4], [6, 4.6], [7.5, 4.1], [9, 2.8], [10, 1.5],
  ], { coalesced: true });

  await expect(page.locator("#comment-float")).toHaveCount(0);
  await expect(page.locator("#canvas g.comment-sketch-draft path")).toHaveCount(1);
  await expect(page.locator('#sketch-toolbar [data-sketch-action="finish"]')).toBeEnabled();
  await expect(page.locator('#sketch-toolbar [data-sketch-action="undo"]')).toBeEnabled();

  // Single-point tap becomes a round dot [(x, y), (x, y)].
  await dispatchStroke(page, [[4, -2]]);
  const draft = await page.evaluate(() => window.sketch.sketchState());
  expect(draft.mode).toBe("new");
  expect(draft.marks).toHaveLength(2);
  expect(draft.marks[0].kind).toBe("LINE");
  expect(draft.marks[0].params).toEqual({ cap: "round", join: "round" });
  expect(draft.marks[0].points.length).toBeGreaterThanOrEqual(3); // coalesced curve kept, not collapsed to 2 points
  for (const [x, y] of draft.marks[0].points) {
    expect(Math.round(x * 100)).toBeCloseTo(x * 100, 6);
    expect(Math.round(y * 100)).toBeCloseTo(y * 100, 6);
  }
  expect(draft.marks[1]).toMatchObject({ kind: "LINE", params: { cap: "round", join: "round" } });
  expect(draft.marks[1].points).toHaveLength(2);
  expect(draft.marks[1].points[0]).toEqual(draft.marks[1].points[1]);

  // Done on the top canvas toolbar commits textless pure ink and exits pen.
  await page.locator('#sketch-toolbar [data-sketch-action="finish"]').click();
  const dialog = page.getByRole("dialog", { name: "Where New Comments Go" });
  await dialog.getByRole("option", { name: "This netlist, stage.sp" }).click();
  await dialog.getByRole("button", { name: "Choose" }).click();
  await expect.poll(() => page.evaluate(() => window.sketch.sketchState().mode)).toBe("idle");
  await expect(page.locator("#sketch-toolbar")).toBeHidden();
  await expect(page.locator("#canvas")).not.toHaveClass(/\bsketch-pen\b/);

  const committed = await page.evaluate(() => ({
    text: window.viewer.doc.files[0].text,
    comments: window.viewer.doc.levels[0].comments,
  }));
  expect(committed.comments).toHaveLength(1);
  expect(committed.comments[0].text).toBe("");
  expect(committed.comments[0].marks).toHaveLength(2);
  expect(committed.text).toContain('@LINE(cap="round", join="round")');
  expect(committed.text).not.toContain("linecolor");

  // Unanchored sketch badge sits at the top-right corner of the sketch bounds, not at points[0].
  const badgePos = await page.evaluate(() => {
    const level = window.viewer.doc.levels[0];
    const c = level.comments[0];
    const badge = document.querySelector('#canvas g.comment-marks .comment-badge');
    const m = /translate\(([^\s)]+)\s+([^\s)]+)\)/.exec(badge.getAttribute("transform") || "");
    const xs = c.marks.flatMap((mk) => mk.points.map(([x]) => x * level.scale));
    const ys = c.marks.flatMap((mk) => mk.points.map(([, y]) => -y * level.scale));
    return {
      bx: Number(m[1]), by: Number(m[2]),
      maxX: Math.max(...xs), minY: Math.min(...ys),
      firstX: c.marks[0].points[0][0] * level.scale,
    };
  });
  expect(badgePos.bx).toBeGreaterThan(badgePos.maxX);
  expect(badgePos.by).toBeLessThan(badgePos.minY);
  expect(badgePos.bx).toBeGreaterThan(badgePos.firstX + 20);
});

test("5-layer colors match light and dark palettes, custom layers fall back to purple, and layer chips filter marks", async ({ page }) => {
  await open(page, layered);
  const toHex = (rgb) => {
    const m = rgb.match(/\d+/g).map(Number);
    return `#${m.slice(0, 3).map((v) => v.toString(16).padStart(2, "0")).join("")}`;
  };
  const readColors = () => page.evaluate(() => {
    const out = {};
    for (const g of document.querySelectorAll("#canvas g.comment-marks > g.comment")) {
      const p = g.querySelector("path:not(.hit)");
      out[g.dataset.comment] = {
        layer: g.dataset.layer,
        stroke: getComputedStyle(p).stroke,
      };
    }
    return out;
  });

  const light = await readColors();
  expect(light["c-purple"].layer).toBe("purple");
  expect(light["c-custom"].layer).toBe("purple");
  expect(toHex(light["c-purple"].stroke)).toBe("#7048e8");
  expect(toHex(light["c-red"].stroke)).toBe("#d6334c");
  expect(toHex(light["c-orange"].stroke)).toBe("#d96b00");
  expect(toHex(light["c-blue"].stroke)).toBe("#0b7285");
  expect(toHex(light["c-green"].stroke)).toBe("#2b8a3e");
  expect(toHex(light["c-custom"].stroke)).toBe("#7048e8");

  await page.evaluate(() => window.viewer.command("background-dark"));
  const dark = await readColors();
  expect(toHex(dark["c-purple"].stroke)).toBe("#9775fa");
  expect(toHex(dark["c-red"].stroke)).toBe("#ff6b7f");
  expect(toHex(dark["c-orange"].stroke)).toBe("#ffa94d");
  expect(toHex(dark["c-blue"].stroke)).toBe("#3bc9db");
  expect(toHex(dark["c-green"].stroke)).toBe("#69db7c");
  expect(toHex(dark["c-custom"].stroke)).toBe("#9775fa");

  // Layer chips in #comments-layers toggle visibility on canvas and list.
  await expect(page.locator("#comments-layers .comment-layer-chip")).toHaveCount(5);
  const redChip = page.locator('#comments-layers .comment-layer-chip[data-layer="red"]');
  await redChip.click();
  await expect(redChip).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator('#canvas g.comment-marks > g.comment[data-comment="c-red"]')).toHaveCount(0);
  await expect(page.locator('#comments-list [data-comment="c-red"]')).toHaveCount(0);
  await expect(page.locator('#canvas g.comment-marks > g.comment[data-comment="c-blue"]')).toHaveCount(1);

  // Clicking a hidden layer swatch on #sketch-toolbar unhides that layer and updates sidebar .comment-sketch.
  await page.locator("#comments-pen").click();
  await page.locator('#sketch-toolbar .sketch-swatch[data-sketch-layer="red"]').click();
  await expect(redChip).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator('#canvas g.comment-marks > g.comment[data-comment="c-red"]')).toHaveCount(1);
  await expect(page.locator("#sketch-toolbar")).toHaveAttribute("data-layer", "red");
  await dispatchStroke(page, [[2, -3], [5, -3]]);
  await expect(page.locator(".comment-sketch")).toHaveAttribute("data-layer", "red");
});

test("eraser is scope-guarded, splits LINE and BEZIER segments with zero drift, supports stylus tail, and avoids ghosting", async ({ page }) => {
  await open(page, overlapping);

  // Idle scope guard: eraser is disabled and swiping across both overlapping comments touches nothing.
  await page.evaluate(() => window.viewer.command("comment-eraser"));
  await expect(page.locator('#sketch-toolbar [data-sketch-tool="eraser"]')).toBeDisabled();
  await expect(page.locator("#sketch-toolbar .sketch-toolbar-note")).toContainText("Select a comment or draw first to erase.");
  await dispatchStroke(page, [[11.125, 3.8], [11.125, 4.9]]);
  expect(await page.evaluate(() => window.sketch.sketchState().mode)).toBe("idle");
  expect(await page.evaluate(() => window.viewer.doc.levels[0].comments.find((c) => c.id === "keep").marks[0].points)).toHaveLength(4);
  expect(await page.evaluate(() => window.viewer.doc.levels[0].comments.find((c) => c.id === "target").marks[0].points)).toHaveLength(4);

  // Explicitly select ONLY "target" via its card menu ("Sketch…").
  await page.locator('#comments-list [data-comment="target"] .comment-more-button').click();
  await page.locator(".comment-menu").getByText("Sketch…").click();
  await expect.poll(() => page.evaluate(() => window.sketch.sketchState().mode)).toBe("selected");
  await expect(page.locator('#canvas g.comment-marks > g.comment[data-comment="target"]')).toHaveClass(/\bsketch-selected\b/);
  await expect(page.locator('#sketch-toolbar [data-sketch-tool="eraser"]')).toBeEnabled();

  // Swipe across the middle segment of target's LINE (scene x=11.125, y=4.375 since origin is #R2 at (8, 0)).
  // Wait: "keep" ALSO passes right through (11.125, 4.375) and MUST NOT be touched!
  await dispatchStroke(page, [[11.125, 3.8], [11.125, 4.9]]);

  // No ghosting: committed target group is hidden while draft layer draws its edited marks.
  await expect(page.locator('#canvas g.comment-marks > g.comment[data-comment="target"]')).toHaveCount(0);
  await expect(page.locator('#canvas g.comment-marks > g.comment[data-comment="keep"]')).toHaveCount(1);
  await expect(page.locator("#canvas g.comment-sketch-draft")).toHaveCount(1);

  const afterLine = await page.evaluate(() => window.sketch.sketchState().marks);
  expect(afterLine).toHaveLength(4); // 2 split LINE pieces + BEZIER + RECTANGLE
  expect(afterLine[0].points).toEqual([[0.125, 4.375], [2.125, 4.375]]);
  expect(afterLine[1].points).toEqual([[4.125, 4.375], [6.125, 4.375]]);
  expect(afterLine[3]).toMatchObject({ kind: "RECTANGLE", points: [[0, -4], [2, -2]] });

  // Switch to Pen tool, then use stylus tail eraser (pointerType="pen", button=5, buttons=32)
  // to erase ONLY the first cubic segment of the BEZIER (around scene x=9.5, y=2.125).
  await page.locator('#sketch-toolbar [data-sketch-tool="pen"]').click();
  await dispatchStroke(page, [[9.5, 1.5], [9.5, 2.7]], { pointerType: "pen", button: 5, buttons: 32 });

  const afterBezier = await page.evaluate(() => window.sketch.sketchState().marks);
  expect(afterBezier).toHaveLength(4);
  expect(afterBezier[2]).toMatchObject({
    kind: "BEZIER",
    points: [[3, 1], [4, -0.5], [5, -0.5], [6, 1]],
  });
  expect(afterBezier[3]).toMatchObject({ kind: "RECTANGLE", points: [[0, -4], [2, -2]] });

  // Undo restores the 7-point BEZIER; Redo removes the first cubic again.
  await page.locator('#sketch-toolbar [data-sketch-action="undo"]').click();
  expect(await page.evaluate(() => window.sketch.sketchState().marks[2].points)).toHaveLength(7);
  await page.locator('#sketch-toolbar [data-sketch-action="redo"]').click();
  expect(await page.evaluate(() => window.sketch.sketchState().marks[2].points)).toEqual([[3, 1], [4, -0.5], [5, -0.5], [6, 1]]);

  // Done commits one atomic update; "keep" remains untouched with all 4 original vertices.
  await page.locator('#sketch-toolbar [data-sketch-action="finish"]').click();
  await expect.poll(() => page.evaluate(() => window.sketch.sketchState().mode)).toBe("idle");
  const final = await page.evaluate(() => {
    const comments = window.viewer.doc.levels[0].comments;
    return {
      keep: comments.find((c) => c.id === "keep").marks,
      target: comments.find((c) => c.id === "target").marks,
    };
  });
  expect(final.keep).toHaveLength(1);
  expect(final.keep[0].points).toEqual([[8.125, 4.375], [10.125, 4.375], [12.125, 4.375], [14.125, 4.375]]);
  expect(final.target.map((m) => m.kind)).toEqual(["LINE", "LINE", "BEZIER", "RECTANGLE"]);
  expect(final.target[0].points).toEqual([[0.125, 4.375], [2.125, 4.375]]);
  expect(final.target[1].points).toEqual([[4.125, 4.375], [6.125, 4.375]]);
  expect(final.target[2].points).toEqual([[3, 1], [4, -0.5], [5, -0.5], [6, 1]]);
  expect(final.target[3].points).toEqual([[0, -4], [2, -2]]);
});

test("navigation works while pen is active: wheel, middle pan, right box-zoom, 2-finger touch cancel+pinch, Esc keeps draft", async ({ page }) => {
  await open(page, simple);
  await page.locator("#comments-pen").click();
  await dispatchStroke(page, [[2, 2], [6, 2]]);
  expect(await page.evaluate(() => window.sketch.sketchState().marks)).toHaveLength(1);

  const viewBox = () => page.evaluate(() => document.querySelector("#canvas > svg").getAttribute("viewBox").split(/\s+/).map(Number));
  const center = await page.evaluate(() => {
    const r = document.getElementById("canvas").getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  });

  // 1. Wheel zoom
  const vb0 = await viewBox();
  await page.mouse.move(center.x, center.y);
  await page.mouse.wheel(0, -300);
  await expect.poll(async () => (await viewBox())[2]).toBeLessThan(vb0[2]);
  expect(await page.evaluate(() => window.viewer.checked("comment-pen"))).toBe(true);

  // 2. Middle-button drag pans without drawing a stroke or exiting pen
  const vb1 = await viewBox();
  await page.mouse.move(center.x, center.y);
  await page.mouse.down({ button: "middle" });
  await page.mouse.move(center.x + 80, center.y + 50, { steps: 4 });
  await page.mouse.up({ button: "middle" });
  const vb2 = await viewBox();
  expect(Math.abs(vb2[0] - vb1[0])).toBeGreaterThan(5);
  expect(vb2[2]).toBeCloseTo(vb1[2], 2);
  expect(await page.evaluate(() => window.sketch.sketchState().marks)).toHaveLength(1);

  // 3. Right-button drag box-zooms (does NOT cancel pen tool)
  await page.mouse.move(center.x - 70, center.y - 50);
  await page.mouse.down({ button: "right" });
  await page.mouse.move(center.x + 70, center.y + 50, { steps: 5 });
  await page.mouse.up({ button: "right" });
  const vb3 = await viewBox();
  expect(vb3[2]).toBeLessThan(vb2[2]);
  expect(await page.evaluate(() => window.viewer.checked("comment-pen"))).toBe(true);
  expect(await page.evaluate(() => window.sketch.sketchState().marks)).toHaveLength(1);

  // 4. Two-finger touch immediately cancels an unlifted stroke and hands off to pinch/pan
  await page.evaluate(({ cx, cy }) => {
    const canvas = document.getElementById("canvas");
    const ev = (type, id, x, y, buttons = 1) => new PointerEvent(type, {
      bubbles: true, cancelable: true, pointerId: id, pointerType: "touch", button: 0, buttons, clientX: x, clientY: y,
    });
    canvas.dispatchEvent(ev("pointerdown", 101, cx - 20, cy));
    canvas.dispatchEvent(ev("pointermove", 101, cx - 10, cy + 5));
  }, { cx: center.x, cy: center.y });
  await expect(page.locator("#canvas g.comment-sketch-live")).toHaveCount(1);

  await page.evaluate(({ cx, cy }) => {
    const canvas = document.getElementById("canvas");
    const ev = (type, id, x, y, buttons = 1) => new PointerEvent(type, {
      bubbles: true, cancelable: true, pointerId: id, pointerType: "touch", button: 0, buttons, clientX: x, clientY: y,
    });
    // Second finger lands -> cancels stroke and starts two-finger pinch/pan
    canvas.dispatchEvent(ev("pointerdown", 102, cx + 20, cy));
    canvas.dispatchEvent(ev("pointermove", 101, cx - 70, cy));
    canvas.dispatchEvent(ev("pointermove", 102, cx + 70, cy));
    canvas.dispatchEvent(ev("pointerup", 101, cx - 70, cy, 0));
    canvas.dispatchEvent(ev("pointerup", 102, cx + 70, cy, 0));
  }, { cx: center.x, cy: center.y });

  await expect(page.locator("#canvas g.comment-sketch-live")).toHaveCount(0);
  const vb4 = await viewBox();
  expect(vb4[2]).not.toBeCloseTo(vb3[2], 1);
  // The cancelled first touch did NOT commit a second stroke.
  expect(await page.evaluate(() => window.sketch.sketchState().marks)).toHaveLength(1);

  // 5. Esc exits pen tool while keeping the in-progress draft and top toolbar visible.
  await page.keyboard.press("Escape");
  expect(await page.evaluate(() => window.viewer.checked("comment-pen"))).toBe(false);
  await expect(page.locator("#canvas")).not.toHaveClass(/\bsketch-pen\b/);
  await expect(page.locator("#sketch-toolbar")).toBeVisible();
  expect(await page.evaluate(() => window.sketch.sketchState())).toMatchObject({ mode: "new", canFinish: true });
  expect(await page.evaluate(() => window.sketch.sketchState().marks)).toHaveLength(1);

  // Cancel discards draft and hides toolbar.
  await page.locator('#sketch-toolbar [data-sketch-action="cancel"]').click();
  await expect(page.locator("#sketch-toolbar")).toBeHidden();
  expect(await page.evaluate(() => window.sketch.sketchState().mode)).toBe("idle");
});

test("two-finger touch pan/zoom works when eraser cannot erase and stays smooth across lift-one re-touch", async ({ page }) => {
  await open(page, simple);
  const viewBox = () => page.evaluate(() => document.querySelector("#canvas > svg").getAttribute("viewBox").split(/\s+/).map(Number));
  const center = await page.evaluate(() => {
    const r = document.getElementById("canvas").getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  });

  // 1. Eraser active with no erasable target (canErase === false): two-finger pinch still zooms and pans.
  await page.evaluate(() => window.viewer.command("comment-eraser"));
  await expect(page.locator('#sketch-toolbar [data-sketch-tool="eraser"]')).toBeDisabled();
  const vb0 = await viewBox();

  await page.evaluate(({ cx, cy }) => {
    const canvas = document.getElementById("canvas");
    const ev = (type, id, x, y, buttons = 1) => new PointerEvent(type, {
      bubbles: true, cancelable: true, pointerId: id, pointerType: "touch", button: 0, buttons, clientX: x, clientY: y,
    });
    canvas.dispatchEvent(ev("pointerdown", 201, cx - 25, cy));
    canvas.dispatchEvent(ev("pointermove", 201, cx - 20, cy));
    canvas.dispatchEvent(ev("pointerdown", 202, cx + 25, cy));
    canvas.dispatchEvent(ev("pointermove", 201, cx - 80, cy));
    canvas.dispatchEvent(ev("pointermove", 202, cx + 80, cy));
  }, { cx: center.x, cy: center.y });

  const vb1 = await viewBox();
  expect(vb1[2]).toBeLessThan(vb0[2] * 0.7);

  // 2. Lift second finger, pan with first, then put a new second finger down and pinch back out.
  await page.evaluate(({ cx, cy }) => {
    const canvas = document.getElementById("canvas");
    const ev = (type, id, x, y, buttons = 1) => new PointerEvent(type, {
      bubbles: true, cancelable: true, pointerId: id, pointerType: "touch", button: 0, buttons, clientX: x, clientY: y,
    });
    canvas.dispatchEvent(ev("pointerup", 202, cx + 80, cy, 0));
    canvas.dispatchEvent(ev("pointermove", 201, cx - 60, cy + 20));
    canvas.dispatchEvent(ev("pointerdown", 203, cx + 80, cy + 20));
    canvas.dispatchEvent(ev("pointermove", 201, cx - 20, cy + 20));
    canvas.dispatchEvent(ev("pointermove", 203, cx + 20, cy + 20));
    canvas.dispatchEvent(ev("pointerup", 201, cx - 20, cy + 20, 0));
    canvas.dispatchEvent(ev("pointerup", 203, cx + 20, cy + 20, 0));
  }, { cx: center.x, cy: center.y });

  const vb2 = await viewBox();
  expect(vb2[2]).toBeGreaterThan(vb1[2] * 1.3);
  expect(await page.evaluate(() => window.sketch.sketchState().mode)).toBe("idle");

  // 3. With Pen active, lifting one finger and putting a second finger back down must not start a stray stroke.
  await page.locator('#sketch-toolbar [data-sketch-tool="pen"]').click();
  await page.evaluate(({ cx, cy }) => {
    const canvas = document.getElementById("canvas");
    const ev = (type, id, x, y, buttons = 1) => new PointerEvent(type, {
      bubbles: true, cancelable: true, pointerId: id, pointerType: "touch", button: 0, buttons, clientX: x, clientY: y,
    });
    canvas.dispatchEvent(ev("pointerdown", 301, cx - 30, cy));
    canvas.dispatchEvent(ev("pointermove", 301, cx - 25, cy));
    canvas.dispatchEvent(ev("pointerdown", 302, cx + 30, cy));
    canvas.dispatchEvent(ev("pointermove", 301, cx - 70, cy));
    canvas.dispatchEvent(ev("pointermove", 302, cx + 70, cy));
    canvas.dispatchEvent(ev("pointerup", 302, cx + 70, cy, 0));
    canvas.dispatchEvent(ev("pointerdown", 303, cx + 70, cy));
    canvas.dispatchEvent(ev("pointermove", 303, cx + 30, cy));
    canvas.dispatchEvent(ev("pointerup", 301, cx - 70, cy, 0));
    canvas.dispatchEvent(ev("pointerup", 303, cx + 30, cy, 0));
  }, { cx: center.x, cy: center.y });

  expect(await page.evaluate(() => window.sketch.sketchState().marks)).toHaveLength(0);
  // After all fingers lift, a normal single-finger pen stroke works again.
  await dispatchStroke(page, [[2, 2], [6, 2]], { pointerId: 304, pointerType: "touch" });
  expect(await page.evaluate(() => window.sketch.sketchState().marks)).toHaveLength(1);
});

for (const erased of [false, true]) {
  test(`native touch keeps eraser navigation after lifting one finger (${erased ? "erased last stroke" : "no target"})`, async ({ page, browserName }) => {
    test.skip(browserName !== "chromium", "Requires native multi-touch through CDP");
    const fingers = new Fingers(page, browserName);
    await fingers.setUp();
    await open(page);
    if (erased) {
      await page.evaluate(() => {
        window.sketch.beginStroke();
        window.sketch.finishStroke([{ kind: "LINE", points: [[2, 1], [4, 1]] }]);
      });
    }
    await page.evaluate(() => window.viewer.command("comment-eraser"));
    if (erased) {
      await fingers.press(await screenAt(page, 3, 1));
      await fingers.lift();
    }
    const state = () => page.evaluate(() => window.sketch.sketchState());
    const before = await state();
    expect(before).toMatchObject({ mode: erased ? "new" : "idle", canErase: false, marks: [] });
    const box = await page.locator("#canvas > svg").boundingBox();
    const point = (dx, dy = 0) => ({ x: box.x + box.width / 2 + dx, y: box.y + box.height / 2 + dy });
    const view = () => page.locator("#canvas > svg").evaluate(svg => {
      const { x, width } = svg.viewBox.baseVal;
      return { x, width };
    });
    const start = await view();
    await fingers.press(point(-55));
    await fingers.move(point(-30));
    await fingers.press(point(30));
    await fingers.move(point(-90), point(90));
    const zoom = await view();
    expect(zoom.width).toBeLessThan(start.width * 0.7);
    await fingers.lift(1);
    await fingers.move(point(-55, 25));
    const pan = await view();
    expect(pan.x).toBeLessThan(zoom.x);
    expect(pan.width).toBeCloseTo(zoom.width);
    await fingers.press(point(85, 25));
    await fingers.move(point(-22, 25), point(22, 25));
    await fingers.lift();
    expect((await view()).width).toBeGreaterThan(pan.width * 1.3);
    expect(await state()).toMatchObject({ mode: before.mode, marks: [], canUndo: before.canUndo, revision: before.revision });
  });
}

test("picking ink, its badge or its card edits the existing record and leaves drafts alone", async ({ page }) => {
  await open(page, overlapping);
  const state = () => page.evaluate(() => window.sketch.sketchState());
  const toolbar = page.locator("#sketch-toolbar");
  const pick = page.locator('#comments-list [data-comment="target"] .comment-text');
  await pick.click();
  expect(await state()).toMatchObject({ mode: "selected", exactSelection: { id: "target" }, layer: "red", canErase: true });
  await expect(toolbar.locator('[data-sketch-layer="red"]')).toHaveAttribute("aria-pressed", "true");
  await expect(toolbar.locator('[data-sketch-tool="eraser"]')).toBeEnabled();
  await page.keyboard.press("Escape");
  await expect(toolbar).toBeHidden();
  await page.locator('.comment-float[data-thread="target"] .comment-close').click();
  await page.locator('#canvas .comment-badge[data-thread="target"]').click();
  expect((await state()).mode).toBe("selected");
  await toolbar.locator('[data-sketch-action="cancel"]').click();
  await expect(toolbar).toBeHidden();
  await pick.click();
  await page.locator("#canvas").click({ position: { x: 9, y: 12 } });
  await expect(toolbar).toBeHidden();
  expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
  await pick.click();
  await page.keyboard.press("b");
  await dispatchStroke(page, [[3, -2], [4, -2]]);
  expect(await state()).toMatchObject({ mode: "edit", exactSelection: { id: "target" } });
  await page.locator('#comments-list [data-comment="keep"] .comment-text').click();
  expect((await state()).exactSelection.id).toBe("target");
  await toolbar.locator('[data-sketch-layer="green"]').click();
  await toolbar.locator('[data-sketch-action="finish"]').click();
  await expect.poll(async () => (await state()).mode).toBe("idle");
  const records = await page.evaluate(() => window.viewer.doc.levels[0].comments);
  expect(records).toHaveLength(2);
  const edited = records.find(c => c.id === "target");
  expect(edited.layer).toBe("green");
  expect(edited.marks).toHaveLength(4);
});

test("a stroke hit selects the exact reply and X erases only its segments", async ({ page }) => {
  const text = simple.replace(".end", `* @RNL(type="comment", id="root", text="root") { @LINE {(0,1) (5,1)} }
* @RNL(type="comment", id="blue", reply="root", text="reply", layer="blue") { @LINE {(8,1) (11,1) (14,1)} }
* @RNL(type="comment", id="words", text="plain") {}
.end`);
  await open(page, text);
  const state = () => page.evaluate(() => window.sketch.sketchState());
  const p = await screenAt(page, 10, 1);
  await page.mouse.move(p.x, p.y);
  expect((await state()).mode).toBe("idle");
  await page.mouse.click(p.x, p.y);
  expect(await state()).toMatchObject({ mode: "selected", exactSelection: { id: "blue" }, canErase: true });
  await page.locator('#comments-list [data-comment="words"] .comment-text').click();
  expect(await state()).toMatchObject({ mode: "idle", canErase: false });
  await page.locator('#comments-list [data-comment="blue"] .comment-text').click();
  await page.keyboard.press("x");
  await dispatchStroke(page, [[10, 1]]);
  expect((await state()).marks[0].points).toEqual([[11, 1], [14, 1]]);
  await page.locator('#sketch-toolbar [data-sketch-action="finish"]').click();
  await expect.poll(async () => (await state()).mode).toBe("idle");
  const records = await page.evaluate(() => window.viewer.doc.levels[0].comments);
  expect(records.find(c => c.id === "root").marks[0].points).toEqual([[0, 1], [5, 1]]);
  expect(records.find(c => c.id === "blue").marks[0].points).toEqual([[11, 1], [14, 1]]);
});

test("the canvas keeps keyboard focus for ink, and picking a device leaves it clean", async ({ page }) => {
  await open(page, overlapping);
  await page.evaluate(() => window.viewer.command("panel-hide"));
  const badge = page.locator('#canvas .comment-badge[data-thread="target"]');
  await badge.click();
  await expect(page.locator("#canvas")).toBeFocused();
  await page.keyboard.press("b");
  await expect(page.locator("#canvas")).toHaveClass(/sketch-pen/);
  await page.keyboard.press("Escape");
  await expect(page.locator("#sketch-toolbar")).toBeHidden();
  await badge.click();
  const p = await screenAt(page, 0, 0);
  await page.mouse.click(p.x, p.y);
  await expect(page.locator("#selection b")).toHaveText("R1");
  await expect(page.locator("#sketch-toolbar")).toBeHidden();
  await page.keyboard.press("b");
  await dispatchStroke(page, [[3, 1], [4, 1]]);
  expect(await page.evaluate(() => window.sketch.sketchState())).toMatchObject({ mode: "new", exactSelection: null });
});

test("arrow clicks stay out of sketch mode and a modal gets Escape before a selected sketch", async ({ page }) => {
  await open(page, simple.replace(".end", `* @RNL(type="comment", id="arrow", text="pointer") { @LINE(arrow="end") {(0,1) (6,1)} }
* @RNL(type="comment", id="ink", text="note") { @LINE {(8,1) (12,1)} }
.end`));
  const mode = () => page.evaluate(() => window.sketch.sketchState().mode);
  const p = await screenAt(page, 2, 1);
  await page.mouse.click(p.x, p.y);
  await expect(page.locator("#comment-float")).toContainText("pointer");
  expect(await mode()).toBe("idle");
  await page.locator('#comments-list [data-comment="ink"] .comment-text').click();
  expect(await mode()).toBe("selected");
  await page.evaluate(() => window.viewer.command("shortcuts"));
  const modal = page.getByRole("dialog", { name: "Keyboard Shortcuts" });
  await expect(modal).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(modal).toBeHidden();
  expect(await mode()).toBe("selected");
  await page.keyboard.press("Escape");
  expect(await mode()).toBe("idle");
});
