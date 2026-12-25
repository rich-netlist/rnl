// The fake shell: the Shell of apps/viewer-ui/shell.js for the page tests, which the test server
// serves as shells/fake.js, so that `?shell=fake` loads it. It opens the fixtures, Documents that
// the global setup built natively with `rnl view`; it records what the page asks of it, and does
// what a test tells it through `window.fakeShell`.
//
// The URL sets it up: `open=NAME` opens the fixture NAME at start; `fail-start=MESSAGE` rejects the
// question of what to open at start with that plain message, as Tauri's invoke rejects; and
// `platform=desktop` offers the desktop's commands with the menu shown natively, as the desktop
// shell does, and what Help > Check for Updates needs, the version that runs being the one
// `version=VERSION` gives, 0.1.0 by default, and what the Solve menu needs: a solve gives the
// fixture NAME-preview of the source, which `rnl preview` printed, and the table of the solver's settings, which
// Solve > Settings draws its dialog from, is TABLE below; otherwise it offers the web's commands and the page
// shows its own menu bar.
//
// A build gives the Document as the real shells' cores do: without the drawings of the objects that
// have no position, which it keeps and gives on request (`unplacedDrawings`), the fixture having
// them; a solve's Document carries them, as the desktop's does.

import { fileFormats } from "../formats.js";
import { sourcePath } from "../source-path.js";
import { load, save } from "../util.js";

const params = new URLSearchParams(location.search);
// the core's parse formats, as Document.formats lists them, with the suffixes a frontend lists (rnl_view::formats)
const FORMATS = [
  { name: "spice", title: "SPICE", extensions: [], fallback: true,
    listed: ["sp", "spi", "spice", "cir", "ckt", "net", "netlist", "inc", "lib"], entries: ["sp", "spi", "spice", "cir", "ckt", "net", "netlist"] },
  { name: "spectre", title: "Spectre", extensions: ["scs"], fallback: false, listed: ["scs"], entries: ["scs"] },
  { name: "rnl", title: "RNL package", extensions: ["rnl"], fallback: false, listed: ["rnl"], entries: [] },
  { name: "text", title: "Text", extensions: ["va", "vams", "v", "vh", "sv", "svh", "vhd", "vhdl"], fallback: false, listed: ["va", "vams"], entries: [] },
];
// as the core detects (rnl_view::detect_format), for the fixtures' files: `.scs` is Spectre; a file whose first record
// starts a line and is a header record with PACKAGE is a package, and so is a `.rnl` file whose first record starts a
// line, or that is empty; any other is SPICE, a `.rnl` whose records are in comments among them
const detect = (path, text = "") => {
  if (/\.scs$/i.test(path)) return "spectre";
  const first = /^([^\n]*?)@RNL\b/m.exec(text);
  const starts = !!first && /^[ \t]*$/.test(first[1]);
  if (starts && /^\s*@RNL\(type="header"\)\s*\{[^}]*@PACKAGE\(/.test(text.slice(first.index))) return "rnl";
  return /\.rnl$/i.test(path) && (starts || text === "") ? "rnl" : "spice";
};
const platform = params.get("platform") === "desktop" ? "desktop" : "web";
const NO_PACKAGES = { bundled: false, catalog: "", fetched: "", packages: [], licenses: [] };
const BUNDLED_PACKAGES = {
  bundled: true, catalog: "https://rich-netlist.github.io/rnl-packages/catalog.json", fetched: "2026-10-27",
  packages: [["analog-canvas-extensions", "0.4", "extension"], ["eda-style", "0.1", "extension"], ["eda-symbol", "0.1", "extension"], ["pdk-sky130", "0.1", "pdk"]]
    .map(([name, version, kind]) => ({ name, version, kind, path: `/app/public-packages/${name}/${version}/${name}.rnl` })),
  licenses: ["/app/public-packages/LICENSES/MIT.txt"],
};

/** A source: a fixture, by its name or as { name, fixture }; null for nothing. */
const source = (s) => (s === null || s === undefined ? null : typeof s === "string" ? { name: s, fixture: s } : s);

let handler = null; // the page's handler of the commands chosen in the platform's menu

/**
 * The table of the solver's settings, as `rnl solver-defaults --json` printed it when this was written
 * (docs/solver-settings-table.md), which the desktop's `solver_table` gives: the page draws the settings
 * dialog from it and keeps none of the settings itself, so what the tests need is that it has the shape,
 * not that it is the solver's present table.
 */
const TABLE = {
  version: 2,
  groups: [
    {"name":"layout","what":"Layout"},
    {"name":"search","what":"Search and preferences"},
    {"name":"run","what":"Limit of each level's solve"},
    {"name":"caps","what":"Caps on the search and the router"},
    {"name":"report","what":"Report"},
  ],
  settings: [
    {"key":"spacing_x","group":"layout","type":"integer","min":-1,"max":20,"default":0,"in_file":true,"what":"Grid units added to the gaps between columns of the line layout, -1 to close them up; respacing uses it in every layout."},
    {"key":"spacing_y","group":"layout","type":"integer","min":-1,"max":20,"default":0,"in_file":true,"what":"Grid units added to the gaps between rows of the line layout, -1 to close them up; respacing uses it in every layout."},
    {"key":"lines_weights","group":"layout","type":"integers","length":2,"labels":["crossing","bend"],"min":0,"max":1000,"default":[1,4],"in_file":true,"what":"The weights of a crossing and of a bend in the line layout, as [crossing, bend], not both 0: its drawings rank by crossing × crossings + bend × bends, after the facts, the false joins, the annotations, the objectives it takes and the pins against their CURRENT. Only their ratio matters: [2, 8] ranks as [1, 4] does."},
    {"key":"virtual_weight","group":"layout","type":"number","min":0,"max":1,"default":0.5,"in_file":true,"what":"How much a row or column of the symbols counts in the line layout's symbol_lines when only virtual symbols take it, the objects of usages such as supply, ground or port symbols, whatever joins them, from 0 to 1; one an instance of the netlist, a source too, takes counts 1."},
    {"key":"lines_order","group":"layout","type":"objectives","default":"current,crossings_and_bends,hidden_ports,mirror_pairs,dots_near_pins,length,symbol_lines+wire_lines,area","in_file":true,"what":"What the line layout ranks its drawings by after the facts, the false joins, the annotations and the objectives it takes, the most important first: layers separated by commas, the items of a layer joined by +, a weight as name*2, no tolerance. The items are current, crossings_and_bends, hidden_ports, rail_heights, mirror_pairs, dots_near_pins, length, wire_lines, symbol_lines and area; one left out does not rank, none ranks by none.","items":[{"name":"current","what":"Fewer pins whose wire leaves other than along their CURRENT."},{"name":"crossings_and_bends","what":"Fewer crossings and bends of the wires, weighed by lines_weights: the crossings plus four times the bends by default."},{"name":"hidden_ports","what":"Fewer ports whose way out a symbol or another net's wire shuts in."},{"name":"rail_heights","what":"The grounds and the supplies at fewer heights."},{"name":"mirror_pairs","what":"Fewer mirror pairs off the axis they share."},{"name":"dots_near_pins","what":"Fewer junction dots less than two from a pin."},{"name":"length","what":"Shorter wires."},{"name":"wire_lines","what":"The wires on fewer lines: by default one layer with symbol_lines."},{"name":"symbol_lines","what":"The symbols on fewer rows and columns; a row or column only virtual symbols take counts virtual_weight."},{"name":"area","what":"A smaller drawing."}],"tolerance":false},
    {"key":"join_trees","group":"layout","type":"boolean","default":false,"in_file":true,"what":"Route the wire trees of each net as one, so that a net that several structures wire is drawn connected rather than in pieces joined by its name."},
    {"key":"reroute_nets","group":"layout","type":"boolean","default":false,"in_file":true,"what":"Route each net of three pins or more again, one wire at a time, and keep a wire routed again where the net then has fewer crossings and bends, or as many and is shorter. It takes longer."},
    {"key":"junction","group":"layout","type":"string","in_file":true,"what":"The definition drawn where wires meet in a junction dot, by its name; an empty string draws none."},
    {"key":"objectives","group":"search","type":"objectives","default":"crowding","in_file":true,"what":"What the line layout prefers among the drawings that keep every fact, after its fixed ranks and before lines_order, the most important first: layers separated by commas, the objectives of a layer joined by +, a weight as name*2, a tolerance of a layer as ~0.5; none for no preference."},
    {"key":"grid","group":"search","type":"number-or-false","min_exclusive":0,"default":1,"in_file":true,"what":"The step the positions are rounded to.","false_what":"Positions are not rounded to a grid."},
    {"key":"tolerance","group":"search","type":"number","min":0,"default":0.000001,"in_file":true,"what":"How far a coordinate may miss a fixed value of a fact and the fact still hold."},
    {"key":"limit","group":"run","type":"choice","choices":[{"value":"time","what":"Each level stops after the given seconds."},{"value":"work","what":"Each level stops after the given work: the same result on every machine."},{"value":"seed","what":"Each level takes the layout's first pass, with its own quick improvements, and searches no further."}],"default":"time","in_file":false,"what":"What ends the solve of each level."},
    {"key":"seconds","group":"run","type":"number","min":0,"default":10,"in_file":false,"what":"The seconds each level's solve may take.","shown_when":{"limit":["time"]}},
    {"key":"work","group":"run","type":"integer","min":0,"max":9007199254740992,"in_file":false,"what":"The work each level's solve may do; a solve reports the work it did, to be run again alike.","shown_when":{"limit":["work"]},"required_when":{"limit":["work"]}},
    {"key":"safety_seconds","group":"run","type":"number","min":0,"default":30,"in_file":false,"what":"The seconds after which a solve limited by work or to the seed stops all the same.","shown_when":{"limit":["work","seed"]}},
    {"key":"astar_expansions","group":"caps","type":"integer","min":0,"max":9007199254740992,"default":200000,"in_file":false,"what":"The most cells the router expands for one net."},
    {"key":"tree_work","group":"caps","type":"number-or-false","min":0,"max":9007199254740992,"in_file":false,"what":"The work of the level at which the lines layout's group-tree start stops refining its arrangement. Left out, it is the lesser of the solver's estimate of 5 seconds and 0.3 of the level's limit.","false_what":"The group-tree start refines until its search ends or the budget runs out.","shown_when":{"limit":["time","work"]}},
    {"key":"report_hints","group":"report","type":"boolean","default":false,"in_file":false,"what":"Give every conflict of a discarded fact of priority low in the report, which can take much longer."},
  ],
  objectives: [
    {"name":"overlaps","what":"No symbols overlapping."},
    {"name":"crowding","what":"Nothing drawn too close, and no text over another symbol."},
    {"name":"misleading","what":"No wires that seem to connect what they do not."},
    {"name":"wire_over_symbol","what":"No wire through a symbol."},
  ],
  default_objectives: [
    {"items":[{"name":"crowding","weight":1}],"tolerance":0},
  ],
  stages: [
    {"name":"resolve","what":"Checking the facts against each other"},
    {"name":"structure","what":"Reading the circuit's structure and groups"},
    {"name":"search","what":"Searching for placements"},
    {"name":"lines","what":"Laying out along the signal lines"},
    {"name":"respace","what":"Spacing the drawing again"},
    {"name":"junctions","what":"Placing the junction dots"},
    {"name":"write","what":"Writing the record back"},
  ],
  lines_order: {"what":"The lines layout ranks the drawings it makes in this order, the first rank deciding first. Up to its rules the order is fixed, but for the objectives given: overlaps, crowding, misleading and wire_over_symbol, layer by layer. After them it ranks by the layers of lines_order, from current to area, each the weighted sum of its items; an item left out of lines_order does not rank. The same order ranks the group-tree layout it starts from and chooses between the two drawings.","ranks":[{"name":"complete","what":"A drawing of the whole level made.","fixed":true},{"name":"facts","what":"Fewer kept facts broken.","fixed":true},{"name":"false_joins","what":"Fewer places where wires read as joined where they are not.","fixed":true},{"name":"low_facts","what":"Fewer kept facts of priority low broken.","fixed":true},{"name":"groups","what":"Fewer groups dissolved or stretched.","fixed":true},{"name":"routed","what":"Fewer parts of the nets left unrouted.","fixed":true},{"name":"merge","what":"Fewer conflicts where the drawings of the groups are joined.","fixed":true},{"name":"annotations","what":"Fewer overlaps of annotations, then fewer wires through them.","fixed":true},{"name":"rules","what":"The objectives it takes, layer by layer, as configured.","fixed":true},{"name":"current","what":"Fewer pins whose wire leaves other than along their CURRENT.","fixed":false},{"name":"crossings_and_bends","what":"Fewer crossings and bends of the wires, weighed by lines_weights: the crossings plus four times the bends by default.","fixed":false},{"name":"hidden_ports","what":"Fewer ports whose way out a symbol or another net's wire shuts in.","fixed":false},{"name":"rail_heights","what":"The grounds and the supplies at fewer heights.","fixed":false},{"name":"mirror_pairs","what":"Fewer mirror pairs off the axis they share.","fixed":false},{"name":"dots_near_pins","what":"Fewer junction dots less than two from a pin.","fixed":false},{"name":"length","what":"Shorter wires.","fixed":false},{"name":"wire_lines","what":"The wires on fewer lines: by default one layer with symbol_lines.","fixed":false},{"name":"symbol_lines","what":"The symbols on fewer rows and columns; a row or column only virtual symbols take counts virtual_weight.","fixed":false},{"name":"area","what":"A smaller drawing.","fixed":false}]},
};

/** What the page asked of the shell, and what it should do next. */
const fake = {
  /**
   * The calls, in order: ["initial"], ["pick", kind], ["build", name], or ["build", name, text] for
   * a source that holds its text, ["setCheck", id, checked], ["browse", url], and on the desktop
   * ["version"].
   */
  calls: [],
  packages: {},
  pathErrors: {},
  /** Deliver a source as a desktop drop or other unsolicited open. */
  open(src) { if (opening) opening(source(src)); },
  /** The check marks as the platform's menu shows them, by command id. */
  checks: {},
  /** What the next picks choose, in order: a source each; nothing is chosen once it is empty. */
  picks: [],
  /** A message the next build rejects with, as a shell does when it cannot read the source. */
  fail: null,
  /**
   * A fixture that the next build returns instead of its source's, as if the file had changed; the
   * one a source that holds its text builds, which has none of its own.
   */
  next: null,
  /** Choose a command in the platform's menu. */
  menu(id) {
    if (handler) handler(id);
  },
  /** A message the next solve rejects with. */
  solveFail: null,
  /** Whether a solve waits, once it has its fixture, until `release()` or a cancel. */
  hold: false,
  /** Let a solve that waits give its result. */
  release() {
    if (held) held.resolve();
    held = null;
  },
  /** Whether the table's arrays of numbers have neither `length` nor `labels`. */
  tableWithoutLengths: false,
  /** Whether the solver's table of settings waits, when it is asked for, until `releaseTable()`. */
  holdTable: false,
  /** Let the table that waits be given. */
  releaseTable() {
    if (heldTable) heldTable();
    heldTable = null;
  },
  /** Tell the page of one event of the solve under way (docs/solver-progress.md), as the desktop does. */
  step(event) {
    if (progress) progress(event);
  },
  /** The edits each build was given, in order: undefined for a build of the files as they are. */
  buildEdits: [],
  /** The format choices each build was given, in order, `{ path: format }`, as the shell sends them. */
  buildFormats: [],
  /** Whether each build was asked for the constraints of the levels, in order. */
  buildConstraints: [],
  /** The parameters each build was asked to bind, in order, `{ subckt, params }`, or undefined. */
  buildBinds: [],
  /** The default formats `detectFormat` gives, by path; otherwise by the `.scs` extension. */
  detected: {},
  /** Whether a format chosen for a file is kept in the settings (`keepsFormat`); true by default. */
  keepsFormat: true,
  /** The edits each solve was given, in order. */
  solveEdits: [],
  /** The files each Save was asked to write, in order: [{ path, name, text }, ...]. */
  writes: [],
  /** A message the next Save rejects with, as a shell does when it cannot write. */
  writeFail: null,
  /** The names of files that another program changed since they were read: the next Save, unless it overwrites, writes nothing and says so. */
  changedOnDisk: null,
  /** Whether each Save, written or not, was to overwrite, in order. */
  overwrites: [],
  /** What the next Save As gives: a source, a fixture's name or { name, fixture }; null when the user cancels. */
  savedAs: null,
  /** The files each Save As was asked to write, in order. */
  writesAs: [],
  /** Ask the page to close the window, as the platform does while changes are not saved. */
  requestClose() {
    if (closing) closing();
  },
  /** What the next copy saved says, or a message it rejects with when `saveFail` is set. */
  // what the desktop gives of a copy saved: where, and how many files the solve wrote and only read (the page says it)
  saved: { to: "/copies/solved.sp", written: 1, copied: 0 },
  saveFail: null,
  /** The check each level of the next solves' reports carries, as `rnl solve --check --json` gives a level's: `{ settings, warnings, errors }`; none leaves what the fixture has. */
  levelCheck: null,
  /** What the solver says is wrong with the settings it is asked to check, `{ key, message }` each; none when they will do. */
  settingErrors: [],
  /**
   * Whether the next builds carry the drawings of the objects without a position in their
   * Documents, as the Documents of a core that was not asked to leave them out do; then no build
   * keeps them to give on request.
   */
  carry: false,
  /** A message the next request for drawings rejects with. */
  drawingsFail: null,
  /** Whether requests for drawings wait, once the shell has them, until `releaseDrawings()`. */
  holdDrawings: false,
  /** Let the requests for drawings that wait give them. */
  releaseDrawings() {
    for (const resolve of heldDrawings.splice(0)) resolve();
  },
  /** Recorded controlled network calls when `?network=ipc` is active. */
  networkCalls: [],
  /** Optional custom handler for `?network=ipc` allowed fetches. */
  networkHandler: null,
};
window.fakeShell = fake;

let held = null; // the solve that waits: { resolve, reject }
let heldTable = null; // the table of settings that waits: its resolve
let solveCancelled = false; // cancellation can arrive before the fixture fetch finishes
let heldDrawings = []; // the requests for drawings that wait: their resolve
let kept = null; // the drawings of the last build that left them out of its Document, by level: { names, drawings }
let closing = null; // the page's handler of a request to close the window
let progress = null; // the page's handler of the events of a solve
let opening = null;
let fakeNetworkSession = false;
window.addEventListener("network-access-changed", (e) => {
  if (e.detail?.enabled === false) fakeNetworkSession = false;
});

function bytesToBase64(bytes) {
  let binary = "";
  for (let i = 0; i < bytes.length; i += 1) binary += String.fromCharCode(bytes[i]);
  return btoa(binary);
}

const networkMode = params.get("network");
const bridgeMode = platform === "desktop" ? params.get("agent-bridge") : null;
const bridgeTransport = (() => {
  if (!bridgeMode) return {};
  let running = bridgeMode === "running";
  let portSeq = 27300;
  let tokenSeq = 0;
  let port = running ? ++portSeq : null;
  const nextToken = () => `${(++tokenSeq).toString(16).padStart(8, "0")}${"a1b2c3d4e5f60718".repeat(3)}90abcdef`;
  let token = running ? nextToken() : null;
  let controlActive = false;
  let wakeControl = null;
  let heldStop = null;
  let heldDone = null;
  const queue = [];
  const snapshot = () => running
    ? { running: true, port, url: `http://127.0.0.1:${port}/control`, token }
    : { running: false, port: null, url: null, token: null };
  const bridge = {
    activeListeners: 0,
    controlStarts: 0,
    controlStops: 0,
    controlNextCalls: 0,
    answers: [],
    fail: null,
    holdStop: false,
    releaseStop() {
      const release = heldStop;
      heldStop = null;
      release?.();
    },
    holdDoneReject: false,
    rejectHeldDone(error = "send failed") {
      const reject = heldDone;
      heldDone = null;
      reject?.(error);
    },
    enqueue(id, request) {
      queue.push({ id, request });
      const wake = wakeControl;
      wakeControl = null;
      wake?.();
    },
    status: snapshot,
  };
  fake.bridge = bridge;
  return {
    agentBridge: {
      async status() {
        fake.calls.push(["agentBridge.status"]);
        if (bridge.fail === "status") { bridge.fail = null; throw "status failed"; }
        return snapshot();
      },
      async start() {
        fake.calls.push(["agentBridge.start"]);
        if (bridge.fail === "start") { bridge.fail = null; throw "bind failed"; }
        if (!running) {
          running = true;
          port = ++portSeq;
          token = nextToken();
        }
        return snapshot();
      },
      async stop() {
        fake.calls.push(["agentBridge.stop"]);
        if (bridge.holdStop) {
          bridge.holdStop = false;
          await new Promise((resolve) => { heldStop = resolve; });
        }
        if (bridge.fail === "stop") { bridge.fail = null; throw "stop failed"; }
        running = false;
        port = null;
        token = null;
        return snapshot();
      },
      async rotate() {
        fake.calls.push(["agentBridge.rotate"]);
        if (bridge.fail === "rotate") { bridge.fail = null; throw "rotate failed"; }
        if (!running) throw "agent bridge is not running";
        token = nextToken();
        return snapshot();
      },
    },
    async controlStart() {
      fake.calls.push(["controlStart"]);
      bridge.controlStarts += 1;
      if (!running) return false;
      if (!controlActive) {
        controlActive = true;
        bridge.activeListeners += 1;
      }
      return true;
    },
    controlStop() {
      fake.calls.push(["controlStop"]);
      bridge.controlStops += 1;
      if (controlActive) {
        controlActive = false;
        bridge.activeListeners = Math.max(0, bridge.activeListeners - 1);
      }
      const wake = wakeControl;
      wakeControl = null;
      wake?.();
    },
    async controlNext() {
      bridge.controlNextCalls += 1;
      for (;;) {
        if (!controlActive) return null;
        if (queue.length > 0) return queue.shift();
        await new Promise((resolve) => { wakeControl = resolve; });
      }
    },
    async controlDone(id, answer) {
      fake.calls.push(["controlDone", id]);
      if (bridge.holdDoneReject) {
        bridge.holdDoneReject = false;
        await new Promise((_, reject) => { heldDone = reject; });
      }
      bridge.answers.push({ id, answer });
    },
  };
})();
const networkTransport = networkMode === "offline"
  ? { networkOffline: true }
  : networkMode === "ipc"
    ? {
        async networkFetch(request) {
          fake.calls.push(["networkFetch", request]);
          fake.networkCalls.push({ kind: "fetch", request });
          let origin = null;
          try {
            const parsed = new URL(request.url);
            if (parsed.protocol === "https:" || parsed.protocol === "http:") origin = parsed.origin;
          } catch {
            origin = null;
          }
          if (!origin || !["manifest", "file", "package", "update"].includes(request.purpose)) {
            return { ok: false, kind: "network-denied", message: "Unsupported network request." };
          }
          const allowed = fakeNetworkSession || load("network-access", false) === true;
          if (!allowed) {
            return { ok: false, kind: "network-denied", message: "Network access is turned off.", origin };
          }
          if (fake.networkHandler) return fake.networkHandler(request);
          try {
            const response = await fetch(request.url, {
              ...(request.accept ? { headers: { Accept: request.accept } } : {}),
              cache: "no-store",
            });
            if (response.status === 404) {
              return { ok: false, kind: "not-found", message: `404 ${response.statusText || "Not Found"}`.trim() };
            }
            if (!response.ok) {
              return { ok: false, kind: "fetch-failed", message: `${response.status} ${response.statusText || ""}`.trim() };
            }
            const bytes = new Uint8Array(await response.arrayBuffer());
            return {
              ok: true,
              bytes: bytesToBase64(bytes),
              contentType: response.headers.get("content-type") ?? undefined,
              finalUrl: response.url || request.url,
            };
          } catch {
            return { ok: false, kind: "fetch-failed", message: "The server could not be reached" };
          }
        },
        async networkGrant(request) {
          fake.calls.push(["networkGrant", request]);
          fake.networkCalls.push({ kind: "grant", request });
          if (request?.scope === "session") fakeNetworkSession = true;
          else if (request?.scope === "always") {
            fakeNetworkSession = true;
            await save("network-access", true);
          }
          return { ok: true };
        },
      }
    : {};

/**
 * The desktop's Solve menu: a solve records ["solve", name, settings] and gives the fixture
 * NAME-preview; a cancel ["cancelSolve"], and rejects a solve that waits as the desktop does; a copy
 * ["saveSolved"]; the solver's table of settings ["solverTable"]; and whether it takes some settings
 * ["checkSettings", config], which `settingErrors` makes it refuse.
 */
const solving = {
  async solverTable() {
    fake.calls.push(["solverTable"]);
    if (fake.holdTable) await new Promise((resolve) => (heldTable = resolve));
    const table = structuredClone(TABLE);
    // a table as the solver gave it before it said of an array how long it is and what its numbers are
    if (fake.tableWithoutLengths) for (const s of table.settings) if (s.type === "integers") (delete s.length, delete s.labels);
    return table;
  },
  async checkSettings(config) {
    fake.calls.push(["checkSettings", config]);
    // what `rnl solve --check --json` gives for a text with no file: one level, with its problems by key
    const errors = fake.settingErrors;
    if (errors.length > 0) {
      const checked = { ok: false, levels: [{ title: null, settings: {}, warnings: [], errors }] };
      return checked;
    }
    return { ok: true, levels: [{ title: null, settings: {}, warnings: [], errors: [] }] };
  },
  async solve(src, settings, edits) {
    solveCancelled = false;
    fake.calls.push(["solve", src.name, settings]);
    fake.solveEdits.push(edits);
    const fail = fake.solveFail;
    fake.solveFail = null;
    if (fail !== null) throw fail;
    const response = await fetch(`/fixtures/${encodeURIComponent(src.fixture)}-preview.json`);
    if (!response.ok) throw `${src.name}: there is no such preview`;
    const solved = await response.json();
    if (settings?.respace) solved.report.mode = "respace";
    if (solveCancelled) throw "the solve was cancelled";
    if (fake.hold) await new Promise((resolve, reject) => (held = { resolve, reject }));
    // what the check of each level's settings found, as a solve's report gives it (`levels[].check`)
    if (fake.levelCheck) for (const level of solved.report.levels) level.check = structuredClone(fake.levelCheck);
    return solved;
  },
  cancelSolve() {
    solveCancelled = true;
    fake.calls.push(["cancelSolve"]);
    if (held) held.reject("the solve was cancelled");
    held = null;
  },
  // File > Export Image: the requests it was asked, `preview` among them, and an image as small as can be
  async exportSvg(request) {
    fake.calls.push(["exportSvg", request.preview === true]);
    return '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>';
  },
  async saveImage(name, blob, kind) {
    fake.calls.push(["saveImage", kind]);
    return name;
  },
  async saveSolved(encoding) {
    (fake.encodings ||= []).push(["saveSolved", encoding]);
    fake.calls.push(["saveSolved"]);
    const fail = fake.saveFail;
    fake.saveFail = null;
    if (fail !== null) throw fail;
    return fake.saved;
  },
  onSolveProgress(h) {
    progress = h;
  },
};

/** The version that runs, which Help > Check for Updates asks of the desktop. */
async function version() {
  fake.calls.push(["version"]);
  return params.get("version") || "0.1.0";
}

// A language only these tests offer, with `pseudo` in the URL: every text the catalogs translate, its
// letters accented and made 40% longer, in brackets ［…］, its placeholders, its shortcut after a tab
// and its & kept. A text of the interface that no catalog has shows as plain English among them, and
// one that a longer language would not fit shows so (decision 0015).
const PSEUDO = { code: "qps-ploc", lang: "qps", name: "Pseudo", english: "Pseudo", matches: [] };
const ACCENTS = Object.fromEntries([..."abcdefghijklmnopqrstuvwxyz"].map((c, i) => [c, [..."áƀçðéƒĝĥíĵķĺɱñóþǫŕšţúṽŵẋýž"][i]]));
export function pseudo(text) {
  const [label, keys] = text.split("\t");
  const body = label.split(/(\{\d+\})/).map((part, i) => i % 2 ? part : [...part].map((c) => {
    const a = ACCENTS[c.toLowerCase()];
    return !a ? c : c === c.toLowerCase() ? a : a.toUpperCase();
  }).join("")).join("");
  return `［${body}${"·".repeat(Math.ceil(label.length * 0.4))}］${keys === undefined ? "" : `\t${keys}`}`;
}
const locales = async (name) => (await fetch(`locales/${name}`)).json();

/** @type {import("../../apps/viewer-ui/shell.js").Shell} */
/** Save As: the file is written where the user says, and the source of the file written is the netlist from then on. */
async function saveAs(src, file, encoding) {
  (fake.encodings ||= []).push(["saveAs", encoding]);
  fake.calls.push(["saveAs", src.name]);
  fake.writesAs.push(file);
  const fail = fake.writeFail;
  fake.writeFail = null;
  if (fail !== null) throw fail;
  const next = fake.savedAs;
  fake.savedAs = null;
  return source(next);
}

export default {
  systemLanguages: window.fakeSystemLanguages,
  async uiLanguages() {
    const languages = await locales("languages.json");
    return params.has("pseudo") ? [...languages, PSEUDO] : languages;
  },
  async uiCatalog(code) {
    if (code !== PSEUDO.code) return locales(`${code}.json`);
    const keys = new Set();
    for (const { code: other } of (await locales("languages.json")).slice(1)) {
      for (const key of Object.keys(await locales(`${other}.json`))) keys.add(key);
    }
    const walk = (items) => {
      for (const it of items) {
        if (it === "-") continue;
        if (it.label && !it.id?.startsWith("language-")) keys.add(it.label);
        if (it.items) walk(it.items);
      }
    };
    walk((await fetch("commands.json").then((r) => r.json())).menus);
    return Object.fromEntries([...keys].map((key) => [key, pseudo(key)]));
  },
  // Most fixtures exercise same-document UI. A test can supply independent file fixtures.
  sourceForFile(src, document, index) { return fake.fileSources?.[document.files[index].path] || src; },
  sourceForPath(src, path) { fake.calls.push(["sourceForPath", path]); return fake.fileSources?.[path] || { ...src, path, fake: path }; },
  newWindow(session) { fake.calls.push(["newWindow", JSON.parse(JSON.stringify(session))]); },
  // the session a new window starts with, as the desktop gives it: what a test put in `window.fakeInitialSession`
  initialSession: async () => window.fakeInitialSession ?? null,
  include: async (kind) => { fake.calls.push(["include", kind]); return fake.includes || []; },
  ...(params.has("pool") ? {
    bundledFiles: async () => ({ "<bundled>/0.3/rnl-std.rnl": "@RNL(type=\"header\") { @PACKAGE(name=\"rnl-std\", version=\"0.3\") }" }),
    include: async (kind) => { fake.calls.push(["include", kind]); return fake.includes || []; },
    setPool: (items, reload = false, refresh = []) => {
      fake.pool = items.filter((item) => !item.builtin).map((item) => item.path);
      fake.calls.push(["setPool", [...fake.pool], reload]);
      fake.poolRefreshes ??= [];
      fake.poolRefreshes.push(refresh);
      return fake.libraryErrors || [];
    },
    ...(platform === "desktop" ? {
      pickPath: async () => fake.path || null,
      // a directory alone gives its files; with its sub-folders, `deepPackages` and `truncated` say what
      pathPackages: async (dir, subfolders = false) => {
        fake.calls.push(subfolders ? ["pathPackages", dir, "subfolders"] : ["pathPackages", dir]);
        if (fake.pathErrors[dir]) throw fake.pathErrors[dir];
        if (!subfolders) return fake.packages[dir] || [];
        return { files: fake.deepPackages?.[dir] || fake.packages[dir] || [], truncated: !!fake.truncated?.[dir] };
      },
      // projects (project.js): the files on `disk`, the archive saved, the one to open and where it goes
      readFile: async (path) => {
        fake.calls.push(["readFile", path]);
        if (fake.disk?.[path] === undefined) throw new Error(`${path}: there is no such file`);
        return new TextEncoder().encode(fake.disk[path]);
      },
      saveProject: async (name, build) => {
        fake.savedProject = { name, bytes: Array.from(new Uint8Array(await (await build()).arrayBuffer())) };
        return `C:/saved/${name}`;
      },
      pickProject: async () => fake.project ? { name: fake.project.name, path: `C:/projects/${fake.project.name}`, bytes: new Uint8Array(fake.project.bytes) } : null,
      projectRoot: async () => fake.projectRoot ?? null,
      projectSource: async (read) => {
        fake.written = Object.keys(read.bytes);
        return { source: { name: read.entry, path: read.entry, fixture: "04-hierarchy" },
          items: read.pool.map((path) => ({ path, name: path, source: { path, name: path } })) };
      },
    } : { includeLibrary: async () => [] }),
  } : {}),
  ...(params.has("settings") ? {
    loadSettings: async (legacy) => {
      fake.legacy = legacy;
      const values = JSON.parse(sessionStorage.getItem("fake-settings") || JSON.stringify(legacy));
      sessionStorage.setItem("fake-settings", JSON.stringify(values));
      return { path: "/user/config/settings.json", values };
    },
    saveSetting: async (key, value) => {
      const values = JSON.parse(sessionStorage.getItem("fake-settings"));
      values[key] = value;
      sessionStorage.setItem("fake-settings", JSON.stringify(values));
    },
  } : {}),
  platform,
  nativeMenu: platform === "desktop",
  // where a file of an earlier version is sent: the desktop's release page, or as `old-viewer=` says (the local program's)
  oldViewer: params.get("old-viewer") ?? (platform === "desktop" ? "release" : "page"),
  // the desktop draws the menu bar the page plans (native-menu.js)
  ...(platform === "desktop" ? { setMenu: async (plan) => { fake.calls.push(["setMenu", plan]); } } : {}),
  formats: async () => { fake.calls.push(["formats"]); return FORMATS; },
  // the desktop's bundled public packages (public_packages.rs): `bundled=1` in the address is a build that has them
  ...(platform === "desktop" ? { bundledPackages: async () => (params.has("bundled") ? BUNDLED_PACKAGES : NO_PACKAGES) } : {}),
  // given the text of the file too, as the shells give it to the core: that of the fixture a Library file is of
  detectFormat: async (path) => {
    fake.calls.push(["detectFormat", path]);
    if (fake.detected[path]) return fake.detected[path];
    const fixture = (fake.includes || []).find((item) => item.path === path)?.source?.fixture;
    const text = fixture ? (await (await fetch(`/fixtures/${encodeURIComponent(fixture)}.json`)).json()).files[0].text : "";
    return detect(path, text);
  },
  keepsFormat: () => fake.keepsFormat,
  ...(platform === "desktop" ? { version, ...solving } : {}),
  // the web viewer's version, as the site's about.json gives it: `version=VERSION` in the address
  ...(platform !== "desktop" && params.has("version") ? { version } : {}),
  async initial() {
    fake.calls.push(["initial"]);
    if (params.has("fail-start")) throw params.get("fail-start");
    return source(params.get("open"));
  },
  async pick(kind) {
    fake.calls.push(["pick", kind]);
    return source(fake.picks.shift());
  },
  async build(src, edits, _progress, _packages, _signal, { bind, constraints } = {}) {
    fake.calls.push(src.text === undefined ? ["build", src.name] : ["build", src.name, src.text]);
    fake.buildEdits.push(edits);
    fake.buildBinds.push(bind);
    fake.buildConstraints.push(!!constraints);
    const formats = fileFormats();
    fake.buildFormats.push(formats);
    const [fail, name] = [fake.fail, fake.next || src.fixture || (params.has("pool") ? "04-hierarchy" : undefined)];
    fake.fail = null;
    fake.next = null;
    // a plain message, as the desktop shell's invoke rejects with
    if (fail !== null) throw fail;
    // a build asked for the constraints gives the fixture NAME-constraints, `rnl view --constraints`, where there is one
    let response = constraints ? await fetch(`/fixtures/${encodeURIComponent(name)}-constraints.json`) : { ok: false };
    if (!response.ok) response = await fetch(`/fixtures/${encodeURIComponent(name)}.json`);
    if (!response.ok) throw `${src.name}: there is no such fixture`;
    const document = await response.json();
    if (params.has("pool") && src.temporary) {
      src.fixture = name;
      document.files[0].text = edits?.[document.files[0].path] ?? src.text;
    }
    for (const file of document.files) if (edits?.[file.path] !== undefined) file.text = edits[file.path];
    // what the core does with `bind`: the parameters of that subcircuit take the values, and nothing else changes
    for (const level of document.levels) {
      if (!bind || level.title !== bind.subckt) continue;
      for (const p of level.params || []) {
        const text = bind.params?.[p.name];
        if (text === undefined) continue;
        // a number with an SI suffix, as a netlist writes it; anything else the core would evaluate, which this does not
        const [, digits, suffix] = /^([-+]?[\d.]+(?:e[-+]?\d+)?)(f|p|n|u|m|k|meg|g)?$/i.exec(text) || [];
        const scale = { f: 1e-15, p: 1e-12, n: 1e-9, u: 1e-6, m: 1e-3, k: 1e3, meg: 1e6, g: 1e9 }[suffix?.toLowerCase()] ?? 1;
        Object.assign(p, { value: text, number: digits === undefined ? null : Number(digits) * scale, from: "bound" });
      }
    }
    // the formats a core gives: each host file's default and, where the build was given one, the choice
    document.formats ??= FORMATS;
    for (const file of document.files) {
      if (file.format === null) { file.default_format = null; continue; }
      file.default_format ??= file.format ?? detect(file.path, file.text);
      file.format = formats[sourcePath(document, file)] ?? file.default_format;
    }
    if (!fake.carry) {
      kept = document.levels.map((level) => ({
        names: level.unplaced.map((u) => u.name),
        drawings: level.unplaced.map(({ svg, primitives }) => ({ svg, primitives })),
      }));
      for (const u of document.levels.flatMap((level) => level.unplaced)) {
        delete u.svg;
        delete u.primitives;
      }
    }
    return document;
  },
  /**
   * The drawings the last build kept, of the objects at `items` of a level, which must be those of
   * `names`: the core refuses a request about a Document that was built since.
   */
  async unplacedDrawings(level, items, names) {
    fake.calls.push(["unplacedDrawings", level, items]);
    if (fake.holdDrawings) await new Promise((resolve) => heldDrawings.push(resolve));
    const fail = fake.drawingsFail;
    fake.drawingsFail = null;
    if (fail !== null) throw fail;
    if (kept === null) throw "no document has kept drawings";
    const there = kept[level];
    if (!there || items.some((i) => !(i in there.drawings))) throw `level ${level} lists no unplaced object in ${items}`;
    if (items.some((i, k) => there.names[i] !== names[k])) throw "the document was built again";
    return items.map((i) => there.drawings[i]);
  },
  setCheck(id, checked) {
    fake.calls.push(["setCheck", id, checked]);
    fake.checks[id] = checked;
  },
  onCommand(h) {
    handler = h;
  },
  onOpen(h) { opening = h; },
  browse(url) {
    fake.calls.push(["browse", url]);
  },
  /**
   * A change to comment records (comment-files.js `writeComment`): recorded, with the stamp and the edits it was given,
   * as ["editComments", file, op]; it gives the file's text with a line added that names the op, as a core gives the
   * file's new text, or rejects with `commentFail`, a refusal `{ message, code, diagnosticName }`.
   */
  async editComments({ doc, file, op, stamp, edits }) {
    fake.calls.push(["editComments", file, op]);
    (fake.commentStamps ||= []).push(stamp);
    (fake.commentEdits ||= []).push(edits);
    const fail = fake.commentFail;
    fake.commentFail = null;
    if (fail) throw Object.assign(new Error(fail.message), fail);
    const text = doc.files.find((f) => f.path === file).text;
    return { path: file, text: `${text}${text.endsWith("\n") ? "" : "\n"}* comment: ${op.op}\n`, id: "k3f9ab", replies: 0 };
  },
  async commentFile(src, dialect) {
    fake.calls.push(["commentFile", src, dialect]);
    return `* comments for ${src}\n`;
  },
  /**
   * A new comment file, recorded as ["createFile", path, text]; `createFail`, a message, refuses the next one. Only when
   * a test sets `createFiles`: without it the shell makes no file, so a new comment goes into the file shown.
   */
  get createFile() {
    if (!fake.createFiles) return undefined;
    return async (_src, path, text) => {
      fake.calls.push(["createFile", path, text]);
      const fail = fake.createFail;
      fake.createFail = null;
      if (fail) throw new Error(fail);
    };
  },
  /**
   * The comment files beside a netlist (comment-files.js): `commentNames`, the names a test says the folder has and
   * whether its system ignores case, recorded as ["commentNames", path]; `confirmCommentFile`, whether a candidate
   * includes the netlist, true for the paths of `confirmed`, recorded as ["confirmCommentFile", candidate, netlist, format].
   */
  async commentNames(_src, path) {
    fake.calls.push(["commentNames", path]);
    return { names: fake.commentNamesGiven ?? [], caseless: fake.caseless === true };
  },
  async confirmCommentFile(_src, candidate, netlist, format) {
    fake.calls.push(["confirmCommentFile", candidate, netlist, format]);
    return (fake.confirmed ?? []).includes(candidate);
  },
  /** Decision 0011: Save writes the files and says so; on the desktop Save As asks where; the platform is told of changes not saved. */
  async save(src, files, overwrite, encoding) {
    (fake.encodings ||= []).push(["save", encoding]);
    fake.calls.push(["save", src.name]);
    fake.overwrites.push(overwrite === true);
    if (fake.changedOnDisk !== null && overwrite !== true) {
      const changed = fake.changedOnDisk;
      fake.changedOnDisk = null;
      return { changed };
    }
    fake.changedOnDisk = null;
    if (fake.readOnly && files.length === 1 && files[0].copy_if_read_only) return { readOnly: true };
    fake.writes.push(files);
    const fail = fake.writeFail;
    fake.writeFail = null;
    if (fail !== null) throw fail;
    // the names of the files written, as the desktop gives them: the page says it
    return { written: files.map((f) => f.name) };
  },
  ...(platform === "desktop"
    ? {
        saveAs,
        // the files of the document shown, which the page gives to be looked at, and what a test says changed on disk
        watchFiles(paths) {
          fake.watched = paths;
        },
        async watchCommentFolder(path) {
          fake.calls.push(["watchCommentFolder", path]);
        },
        // (as the shells answer: what changed after the version `since` the page has, once)
        fileChanges: async (since) => {
          const changes = fake.changesOnDisk;
          return changes && changes.version > since ? changes : { version: Math.max(since, changes?.version ?? 0), changed: [] };
        },
        onCloseRequested(h) {
          closing = h;
        },
        quit() {
          fake.calls.push(["quit"]);
        },
      }
    : {}),
  ...networkTransport,
  ...bridgeTransport,
  setDirty(dirty) {
    fake.calls.push(["setDirty", dirty]);
  },
};
