import test from "node:test";
import assert from "node:assert/strict";
import {
  buildStrokeMark,
  countMarkPoints,
  cubicAt,
  eraseMarks,
  isSketchComment,
  layerColor,
  layerFill,
  layerKey,
  marksBounds,
  MAX_POINTS_PER_STROKE,
  roundCoord,
  simplifyRdp,
} from "../viewer-ui/sketch-geometry.js";

test("5-layer palette matches light and dark themes and falls back to purple for custom layers", () => {
  const expected = {
    purple: ["#7048e8", "#9775fa"],
    red: ["#d6334c", "#ff6b7f"],
    orange: ["#d96b00", "#ffa94d"],
    blue: ["#0b7285", "#3bc9db"],
    green: ["#2b8a3e", "#69db7c"],
  };
  for (const [name, [light, dark]] of Object.entries(expected)) {
    assert.equal(layerKey(name), name);
    assert.equal(layerColor(name, false), light);
    assert.equal(layerColor(name, true), dark);
    assert.match(layerFill(name, false), /^rgba\(/);
    assert.match(layerFill(name, true), /^rgba\(/);
  }
  for (const custom of ["", null, undefined, "default", "review", "custom-layer"]) {
    assert.equal(layerKey(custom), "purple");
    assert.equal(layerColor(custom, false), "#7048e8");
    assert.equal(layerColor(custom, true), "#9775fa");
  }
});

test("buildStrokeMark simplifies, rounds to 2 decimals without -0, supports origin offsets, single dots, and 4096-point cap", () => {
  assert.equal(roundCoord(-0.001), 0);
  assert.ok(!Object.is(roundCoord(-0.001), -0));

  // Single tap creates a 2-point round dot with cap/join round and no linecolor.
  const dot = buildStrokeMark([[10.126, -3.444]], { origin: [2, -1], tolerance: 0.05 });
  assert.deepEqual(dot, {
    kind: "LINE",
    points: [[8.13, -2.44], [8.13, -2.44]],
    text: null,
    params: { cap: "round", join: "round" },
  });
  assert.equal("linecolor" in dot.params, false);

  // Collinear intermediate points collapse cleanly via RDP.
  const straight = [];
  for (let i = 0; i <= 50; i++) straight.push([i * 0.2, 5]);
  const simplified = buildStrokeMark(straight, { origin: [0, 0], tolerance: 0.05 });
  assert.deepEqual(simplified.points, [[0, 5], [10, 5]]);

  // Huge sawtooth stroke with 10,000 samples stays strictly within MAX_POINTS_PER_STROKE (4096).
  const huge = [];
  for (let i = 0; i < 10000; i++) huge.push([i * 0.1, (i % 2) * 5]);
  const capped = buildStrokeMark(huge, { origin: [0, 0], tolerance: 0.01, maxPoints: MAX_POINTS_PER_STROKE });
  assert.ok(capped.points.length >= 2 && capped.points.length <= MAX_POINTS_PER_STROKE);
  assert.deepEqual(capped.points[0], [0, 0]);
  assert.deepEqual(capped.points.at(-1), [999.9, 5]);

  // Budget narrower than 4096 also caps cleanly.
  const narrow = buildStrokeMark(huge.slice(0, 500), { tolerance: 0.01, maxPoints: 32 });
  assert.ok(narrow.points.length >= 2 && narrow.points.length <= 32);
  assert.equal(simplifyRdp([[0, 0], [1, 0]], 0.1).length, 2);
});

test("eraseMarks splits @LINE by deleting only hit segments with zero inserted points and zero drift", () => {
  const line = Object.freeze({
    kind: "LINE",
    points: Object.freeze([
      Object.freeze([0.13, 0.27]),
      Object.freeze([1.41, 0.27]),
      Object.freeze([2.89, 0.27]),
      Object.freeze([4.17, 0.27]),
      Object.freeze([5.63, 0.27]),
    ]),
    text: null,
    params: Object.freeze({ cap: "round", join: "round" }),
  });
  const rect = Object.freeze({
    kind: "RECTANGLE",
    points: Object.freeze([Object.freeze([0, 0]), Object.freeze([6, 2])]),
    text: null,
    params: Object.freeze({}),
  });
  const untouchedLine = Object.freeze({
    kind: "LINE",
    points: Object.freeze([Object.freeze([0, 10]), Object.freeze([5, 10])]),
    text: null,
    params: Object.freeze({ cap: "round", join: "round" }),
  });

  // Cross middle segment (1.41, 0.27)-(2.89, 0.27) vertically; fast swipe straddles it.
  const { marks, changed } = eraseMarks([line, rect, untouchedLine], [[2.1, -1], [2.1, 1.5]], 0.15);
  assert.equal(changed, true);
  assert.equal(marks.length, 4);
  // Two split pieces preserve exact original vertices, no intersection points inserted.
  assert.deepEqual(marks[0].points, [[0.13, 0.27], [1.41, 0.27]]);
  assert.deepEqual(marks[1].points, [[2.89, 0.27], [4.17, 0.27], [5.63, 0.27]]);
  assert.deepEqual(marks[0].params, { cap: "round", join: "round" });
  assert.deepEqual(marks[1].params, { cap: "round", join: "round" });
  // Non-stroke and untouched stroke keep exact original object identity.
  assert.equal(marks[2], rect);
  assert.equal(marks[3], untouchedLine);

  // Erasing a 2-point single-segment line removes it completely (no 1-point orphan).
  const single = eraseMarks([marks[0]], [[0.7, 0.27]], 0.15);
  assert.equal(single.changed, true);
  assert.deepEqual(single.marks, []);

  // Erasing a single-point dot [(x,y),(x,y)] removes it completely.
  const dot = buildStrokeMark([[3.5, 4.2]], { origin: [0, 0] });
  const erasedDot = eraseMarks([dot], [[3.52, 4.19]], 0.1);
  assert.equal(erasedDot.changed, true);
  assert.deepEqual(erasedDot.marks, []);
});

test("eraseMarks splits @BEZIER by removing only hit cubic segments without subdividing or inserting control points", () => {
  const bezier = Object.freeze({
    kind: "BEZIER",
    points: Object.freeze([
      // Segment 0: x in [0, 3]
      Object.freeze([0, 0]), Object.freeze([1, 2]), Object.freeze([2, 2]), Object.freeze([3, 0]),
      // Segment 1: x in [3, 6]
      Object.freeze([4, -2]), Object.freeze([5, -2]), Object.freeze([6, 0]),
      // Segment 2: x in [6, 9]
      Object.freeze([7, 2]), Object.freeze([8, 2]), Object.freeze([9, 0]),
    ]),
    text: null,
    params: Object.freeze({ cap: "round", join: "round" }),
  });

  // Swipe across segment 1 around (4.5, -1.5).
  const mid = eraseMarks([bezier], [[4.5, -2.5], [4.5, -0.5]], 0.2);
  assert.equal(mid.changed, true);
  assert.equal(mid.marks.length, 2);
  assert.deepEqual(mid.marks[0].points, [[0, 0], [1, 2], [2, 2], [3, 0]]);
  assert.deepEqual(mid.marks[1].points, [[6, 0], [7, 2], [8, 2], [9, 0]]);

  // Erasing a single-segment cubic removes it completely.
  const gone = eraseMarks([mid.marks[0]], [[1.5, 1.5]], 0.3);
  assert.equal(gone.changed, true);
  assert.deepEqual(gone.marks, []);

  // Missing the curve keeps exact original mark reference.
  const miss = eraseMarks([bezier], [[20, 20]], 0.5);
  assert.equal(miss.changed, false);
  assert.equal(miss.marks[0], bezier);
});

test("marksBounds and isSketchComment compute accurate scene bounds including Bezier extrema", () => {
  const bez = {
    kind: "BEZIER",
    points: [[0, 0], [0, 4], [4, 4], [4, 0]],
    text: null,
    params: {},
  };
  const b = marksBounds([bez], [10, -2]);
  assert.equal(b[0], 10);
  assert.equal(b[1], -2);
  assert.equal(b[2], 14);
  // Cubic peak at t=0.5 is y = 3 -> with origin y=-2, yMax = 1.
  assert.ok(Math.abs(b[3] - 1) < 1e-9);
  assert.equal(countMarkPoints([bez]), 4);
  assert.equal(isSketchComment({ marks: [bez] }), true);
  assert.equal(isSketchComment({ marks: [{ kind: "LINE", points: [[0, 0], [1, 1]], params: { arrow: "end" } }] }), false);
  assert.equal(isSketchComment({ marks: [{ kind: "LINE", points: [[0, 0], [1, 1]], params: { cap: "round", join: "round" } }] }), true);
});

test("eraseMarks adapts @BEZIER hit testing at high zoom without false chord hits or output subdivision", () => {
  const p0 = [0, 0], p1 = [0, 20], p2 = [20, 20], p3 = [20, 0];
  const bezier = Object.freeze({
    kind: "BEZIER",
    points: Object.freeze([
      Object.freeze(p0), Object.freeze(p1), Object.freeze(p2), Object.freeze(p3),
      Object.freeze([25, -5]), Object.freeze([30, -5]), Object.freeze([35, 0]),
    ]),
    text: null,
    params: Object.freeze({ cap: "round", join: "round" }),
  });

  // High zoom (scale=14, view.k=40 => 560 px/unit, 10px eraser => radius ~ 0.01786 units).
  const pxPerUnit = 14 * 40;
  const radius = 10 / pxPerUnit;
  // Old fixed 20-step chord between t=0.45 and t=0.50 deviates by >20px from the true curve at t=0.475.
  const c0 = cubicAt(p0, p1, p2, p3, 0.45);
  const c1 = cubicAt(p0, p1, p2, p3, 0.50);
  const chordMid = [(c0[0] + c1[0]) / 2, (c0[1] + c1[1]) / 2];
  const truePoint = cubicAt(p0, p1, p2, p3, 0.475);
  assert.ok(Math.hypot(truePoint[0] - chordMid[0], truePoint[1] - chordMid[1]) * pxPerUnit > 15);

  // Clicking on the off-curve 20-step chord midpoint must NOT erase the cubic.
  const falseCheck = eraseMarks([bezier], [chordMid], radius);
  assert.equal(falseCheck.changed, false);
  assert.equal(falseCheck.marks[0], bezier);

  // Clicking on the true curve point hits precisely and removes only the first cubic,
  // preserving the exact original 4 control points of the surviving second cubic.
  const hit = eraseMarks([bezier], [truePoint], radius);
  assert.equal(hit.changed, true);
  assert.equal(hit.marks.length, 1);
  assert.equal(hit.marks[0].kind, "BEZIER");
  assert.deepEqual(hit.marks[0].points, [[20, 0], [25, -5], [30, -5], [35, 0]]);
});
