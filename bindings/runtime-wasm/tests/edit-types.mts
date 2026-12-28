// Compile consumer requests against the declarations shipped beside the built core.
import type {
  Commented,
  CommentOp,
  Core,
  EditCommentsRequest,
  FileHints,
  FileRest,
  Op,
  SymbolPin,
  Vertex,
  WriteRequest,
} from "../dist/core.js";
import { startCore } from "../dist/client.js";

export const pins: SymbolPin[] = [
  { terminals: [1], names: ["p", "alias"], at: [-1, 0] },
  { terminals: [1], names: ["bus"], bus: true, at: [1, 0] },
  { terminals: [], names: ["free"], at: [0, 1] },
];
export const endpoint: Vertex = { owner: "#R1", pin: 2, reference: "#R1::free" };
export const text: Op = { op: "add-text", level: "file", attach: "#R1", markup: "R", fix_rotate: true };
export const rule: Op = {
  op: "add-rule",
  level: "file",
  select: { kind: "instance", params: { name: "R*" } },
  action: { op: "add-text", markup: "", key: "name" },
};
export const dots: Op = {
  op: "add-rule",
  level: "file",
  select: { kind: "usage", definition: "$JUNCTION", params: { recursive: true } },
  action: { op: "set", symbol: "$BIG_DOT" },
};
export const request: WriteRequest = {
  write: {
    language_version: "0.4",
    dialect: "spice",
    netlist: "* typed write\nR1 a b 1k\n",
    author: "test",
    ops: [
      { op: "use-package", name: "roles", version: "0.4" },
      { op: "define-symbol", level: "file", name: "$S", pins, prims: [{ shape: "circle", points: [[0, 0]], params: { radius: 1 } }] },
      { op: "set", level: "file", object: "#R1", symbol: "$S", at: [0, 0] },
      { op: "add-wire", level: "file", nets: [], via: [endpoint, { at: [2, 1] }] },
      { op: "add-usage", level: "file", definition: "$D", attach: { members: ["#R1", [0, 1]] } },
      text,
    ],
  },
  std: false,
  package_dirs: ["/defs"],
  files: {
    "/defs/roles.rnl": '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="roles",version="0.4") }\n@RNL { $D = @DEFINE(roles=["{members}"]) {} }\n',
  },
};
export const released: WriteRequest = {
  write: { dialect: "spice", netlist: "* old\nR1 a b 1k\n", author: "test", ops: [] },
};

// Reject malformed identities and option types at the consumer boundary.
// @ts-expect-error a pin index without its writable reference is not a vertex
export const missingReference: Vertex = { owner: "#R1", pin: 2 };
// @ts-expect-error the flag is a boolean, not its spelling as text
export const wrongFlag: Op = { op: "add-text", markup: "R", fix_rotate: "true" };
// @ts-expect-error edit role collections contain ids or points, not nested collections
export const nestedRole: Op = { op: "add-usage", definition: "$D", attach: { members: [["#R1"]] } };

// @ts-expect-error a rule's text goes on what it selects, so it takes no place of its own
export const placedRule: Op = { op: "add-rule", level: "file", select: { kind: "net" }, action: { op: "add-text", markup: "", attach: "#R1" } };

export function write(core: Core) {
  core.write(released);
  return core.write(request);
}

export async function writeInWorker() {
  const worker = startCore();
  try {
    return await worker.write(request);
  } finally {
    worker.terminate();
  }
}

// the answers of `respond` to `hints_of` and `rest_of`
export function restOf(core: Core): FileRest | FileHints | null {
  const rest = core.respond({ entry: "/w/top.sp", files: {}, rest_of: "/w/top.sp" });
  if ("rest" in rest) return rest.rest;
  const hints = core.respond({ entry: "/w/top.sp", files: {}, hints_of: "/w/top.sp" });
  if ("hints" in hints) return hints.hints;
  return null;
}

// a comment change and a comment file, through the core and through the Worker
export const comment: EditCommentsRequest = {
  edit_comments: { op: "add-comment", anchor: "#M1", text: "Why 4u?", marks: ["@RECTANGLE {(-2, -3) (10, 6)}"], marks_at: "scene" },
  stamp: { seconds: 1796812285, seed: 1 },
  entry: "/w/review.sp",
};
// @ts-expect-error a status is open or resolved
export const pending: CommentOp = { op: "set-status", id: "k3f9ab", status: "pending" };

export async function commentInWorker(core: Core): Promise<Commented> {
  const input = { entry: "/w/review.sp", files: {} };
  const ink: CommentOp = { op: "add-comment", layer: "blue", marks: ["@LINE {(0,0) (1,2)}"] };
  core.editComments({ ...comment, edit_comments: ink });
  core.editComments({ ...comment, edit_comments: { op: "update-comment", id: "x", layer: "", text: "OK", marks: [] } });
  core.commentSummary(input, { layer: "red" })[0].comments[0].intersects.map(hit => hit.ref);
  core.commentSvg(input, { id: "x", crop: "context" })[0].svg;
  core.commentFile("amp.sp", "spice");
  const worker = startCore();
  try {
    const [review] = await worker.commentSummary(input, { source: "review.sp", with_marks: true, with_context: true });
    review.revision?.sources.map(file => file.sha256);
    review.comments[0].marks?.map(mark => mark.scene_points);
    review.comments[0].context?.objects.map(object => object.source?.first_line);
    await worker.commentSvg(input, { id: "x", crop: "context", dark: true });
    await worker.commentFile("amp.sp", "spectre");
    return await worker.editComments(comment);
  } finally {
    worker.terminate();
  }
}

import { mergeManifests, parseManifest, validateManifest, type TrustOrigin } from "../dist/manifest-api.js";
import type { BuildContext } from "../dist/client.js";

export function unified(core: Core): TrustOrigin {
  const manifest = { format: 3, files: { "main.sp": {} } };
  const parsed = parseManifest(core, manifest, { origin: "agent", base: "/w" });
  validateManifest(core, manifest);
  const context: BuildContext = {
    registered_packages: [],
    file_paths: { "main.sp": [{ path: "lib", for: ["autoInclude"] }] },
    include_redirects: { "": { "a.lib": { kind: "direct", to: "b.lib", section: null } } },
    catalog: { "lib/cell.sp": ["cell"] },
    bindings: [{ name: "x", from: "main.sp", entry: "a.sp", definition: "x", candidates: [] }],
  };
  core.build({ ...context, entry: "main.sp" });
  return mergeManifests(core, [{ manifest }]).files["main.sp"].trust ?? parsed.trust;
}

export function usageMetadata(core: Core) {
  const snapshot = core.snapshot({ entry: "main.sp", parts: { host: true, model: true } });
  const usage = snapshot.levels[0].model?.objects.find(o => o.kind === "usage");
  const state: string | undefined = usage?.state;
  const source: (typeof snapshot.packages)[number] | undefined = usage?.definition_package;
  const effective: NonNullable<typeof usage>["params"] = usage?.effective_params;
  return { state, source, effective };
}
