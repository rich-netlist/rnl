import { test } from "node:test";
import assert from "node:assert/strict";
import { skeletonHit, skeletonLines } from "../viewer-ui/skeleton-geometry.js";

const doc = {
  objects: [
    { kind: "instance", name: "R1", level: 0 },
    { kind: "instance", name: "R2", level: 0 },
    { kind: "usage", name: "%flag1", level: 0 },
    { kind: "usage", name: "%dot1", level: 0 },
    { kind: "net", name: "mid", level: 0 },
    {
      kind: "pin",
      name: "pin(#R1,0)",
      level: 0,
      pin: { owner: 0, index: 0, reference: "#R1::p", at: [-2, 0], local_at: [-2, 0], dir: 180, nets: ["in"] },
    },
    {
      kind: "pin",
      name: "pin(#R1,1)",
      level: 0,
      pin: { owner: 0, index: 1, reference: "#R1::n", at: [2, 0], local_at: [2, 0], dir: 0, nets: ["mid"] },
    },
    {
      kind: "pin",
      name: "pin(#R2,0)",
      level: 0,
      pin: { owner: 1, index: 0, reference: "#R2::p", at: [8, 2], local_at: [0, 2], dir: 90, nets: ["mid"] },
    },
  ],
};

const level = {
  host: 0,
  scale: 10,
  usages: [
    { object: 2, kind: "usage", id: "%flag1", definition: "$FLAG", has_symbol: true, roles: [{ name: "p", objects: [4] }] },
    { object: 3, kind: "usage", id: "%dot1", definition: "$MARK", has_symbol: true, roles: [] },
  ],
  hits: [
    { kind: "box", points: [[-20, -10], [20, 10]], origin: [0, 0], objects: [0] },
    { kind: "box", points: [[70, -20], [90, 20]], origin: [80, 0], objects: [1] },
    { kind: "box", points: [[35, 30], [45, 50]], origin: [40, 40], objects: [2] },
    // Point-mark usage at wire T-junction: does not emit a coordinate cross
    { kind: "box", points: [[78, -2], [82, 2]], origin: [80, 0], objects: [3] },
    // Wire from (20, 0) -> (80, 0) -> (80, -20), another collinear y=0 segment (-40, 0) -> (-20, 0), and a diagonal
    { kind: "wire", points: [[20, 0], [80, 0], [80, -20]], objects: [4] },
    { kind: "wire", points: [[-40, 0], [-20, 0]], objects: [4] },
    { kind: "wire", points: [[40, 40], [80, 0]], objects: [4] },
  ],
};

test("skeletonLines builds component crosses, directional pin lines and extended wire lines, skipping point marks", () => {
  const symOnly = skeletonLines(level, doc, { symbols: true, wires: false });
  // Components: #R1 (x=0, y=0), #R2 (x=80, y=0), %flag1 (x=40, y=40); %dot1 skipped.
  // Pins: #R1::p (dir 180 -> y=0), #R1::n (dir 0 -> y=0), #R2::p (dir 90 -> x=80).
  // Distinct infinite lines for symbols+pins: x=0, y=0, x=80, x=40, y=40 -> 5 lines.
  assert.equal(symOnly.lines.length, 5);
  assert.ok(symOnly.lines.every((l) => l.kind === "symbol"));
  assert.ok(!symOnly.lines.some((l) => l.owners.some((o) => o.includes("dot1"))));

  const yZero = symOnly.lines.find((l) => Math.abs(l.a[1]) < 1e-6 && Math.abs(l.b[1]) < 1e-6);
  assert.ok(yZero);
  assert.deepEqual(yZero.owners, ["y of #R1", "y of #R2", "pin #R1::p", "pin #R1::n"]);

  const xEighty = symOnly.lines.find((l) => Math.abs(l.a[0] - 80) < 1e-6 && Math.abs(l.b[0] - 80) < 1e-6);
  assert.ok(xEighty);
  assert.deepEqual(xEighty.owners, ["x of #R2", "pin #R2::p"]);
});

test("skeletonLines deduplicates coincident component/pin and wire lines, counts collinear segments, and leaves out diagonal wires", () => {
  const wireOnly = skeletonLines(level, doc, { symbols: false, wires: true });
  // Wire segments: y=0 (2 segments), x=80 (1 segment); the diagonal x + y = 80 gives no line -> 2 distinct lines
  assert.equal(wireOnly.lines.length, 2);
  assert.ok(wireOnly.lines.every((l) => l.kind === "wire"));

  const both = skeletonLines(level, doc, { symbols: true, wires: true });
  // 5 symbol lines + 2 wire lines - 2 shared (y=0 and x=80) = 5 lines total
  assert.equal(both.lines.length, 5);
  const shared = both.lines.filter((l) => l.kind === "shared");
  assert.equal(shared.length, 2);
  assert.equal(both.lines.filter((l) => l.kind === "wire").length, 0);

  // Each line spans the padded extent, from border to border
  const [x0, y0, x1, y1] = both.extent;
  for (const line of both.lines) {
    for (const [px, py] of [line.a, line.b]) {
      const onBorder =
        Math.abs(px - x0) < 1e-5 ||
        Math.abs(px - x1) < 1e-5 ||
        Math.abs(py - y0) < 1e-5 ||
        Math.abs(py - y1) < 1e-5;
      assert.ok(onBorder);
    }
  }
});

test("a wire with slanted segments gives skeleton lines only for its horizontal and vertical ones, which alone are named and counted", () => {
  const net = { objects: [{ kind: "net", name: "x", level: 0 }] };
  const crossing = {
    hits: [
      // (0, 0) -> (40, 0), a 45° corner to (60, 20), down to (60, 60), and a slant back to (20, 100); then a segment
      // that leans by less than the tolerance, which is horizontal
      { kind: "wire", points: [[0, 0], [40, 0], [60, 20], [60, 60], [20, 100]], objects: [0] },
      { kind: "wire", points: [[0, 60], [30, 60 + 1e-9]], objects: [0] },
    ],
  };
  const { lines } = skeletonLines(crossing, net, { symbols: false, wires: true });
  const along = (l) => (Math.abs(l.a[1] - l.b[1]) < 1e-6 ? `y=${Math.round(l.a[1])}` : Math.abs(l.a[0] - l.b[0]) < 1e-6 ? `x=${Math.round(l.a[0])}` : "slanted");
  assert.deepEqual(lines.map(along).sort(), ["x=60", "y=0", "y=60"]);
  assert.ok(lines.every((l) => l.kind === "wire" && l.owners.length === 1 && l.owners[0] === "wire &x"));
  // the segments of the corners are not counted: one segment on each line
  assert.ok(lines.every((l) => !l.owners[0].includes("segments")));
  // on the line of the 45° corner, past the wire, nothing is named; on that of a straight segment, the wire is
  assert.equal(skeletonHit(lines, 80, 40, 2), null);
  assert.equal(skeletonHit(lines, 20, 100, 2), null);
  assert.equal(skeletonHit(lines, 60, 90, 2), "wire &x");
});

test("a wire segment too short to have a direction gives no skeleton line, and a straight one is laid on its axis", () => {
  const net = { objects: [{ kind: "net", name: "n", level: 0 }] };
  // across 14 pixels, then a step of under a millionth of a pixel on each axis, then down 14 pixels
  const step = 8.4e-7;
  const tiny = { hits: [{ kind: "wire", points: [[0, 0], [14, 0], [14 + step, step], [14 + step, 14]], objects: [0] }] };
  const { lines } = skeletonLines(tiny, net, { symbols: false, wires: true });
  assert.equal(lines.length, 2);
  assert.ok(lines.every((l) => Math.abs(l.a[0] - l.b[0]) < 1e-6 || Math.abs(l.a[1] - l.b[1]) < 1e-6));
  // past the wire, on the 45° line the step would give, nothing is named
  assert.equal(skeletonHit(lines, 30, 30, 2), null);
  // a short segment that leans by less than the tolerance lies on the line of the long one it continues, and is counted on it
  const lean = { hits: [{ kind: "wire", points: [[0, 0], [1000, 0]], objects: [0] }, { kind: "wire", points: [[0, 0], [0.001 + 1e-4, 1e-6]], objects: [0] }] };
  const merged = skeletonLines(lean, net, { symbols: false, wires: true }).lines;
  assert.equal(merged.length, 1);
  assert.equal(merged[0].a[1], 0);
  assert.equal(merged[0].b[1], 0);
  assert.match(merged[0].owners[0], /2 segments/);
});

test("skeletonHit reports all owners on hovered lines and falls back to box-edge pin inference when PinObjects are absent", () => {
  const both = skeletonLines(level, doc, { symbols: true, wires: true });
  const tip = skeletonHit(both.lines, -30, 0, 2);
  assert.equal(tip, ["y of #R1", "y of #R2", "pin #R1::p", "pin #R1::n", "wire &mid (2 segments)"].join("\n"));
  assert.equal(skeletonHit(both.lines, -30, 15, 2), null);

  // Fallback for 0.2/0.3 levels without PinObjects in doc.objects
  const doc03 = { objects: [{ kind: "instance", name: "U1" }, { kind: "net", name: "out" }] };
  const level03 = {
    hits: [
      { kind: "box", points: [[-10, -20], [10, 20]], origin: [0, 0], objects: [0] },
      { kind: "pin", points: [[10, 5]], objects: [1] }, // right vertical edge -> horizontal pin line y=5
    ],
  };
  const fb = skeletonLines(level03, doc03, { symbols: true, wires: false });
  assert.equal(fb.lines.length, 3); // x=0, y=0, and pin y=5
  assert.equal(skeletonHit(fb.lines, -20, 5, 1), "pin of #U1 (&out)");
  assert.equal(skeletonHit(fb.lines, 0, 5, 1), "x of #U1\npin of #U1 (&out)");
});
