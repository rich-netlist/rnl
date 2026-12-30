# Comments

A comment record holds a remark about one object of a level, or about the level itself, written by a person or a tool: a review note, a question, an answer (2.10 of the standard). It is RNL only in form. It draws nothing of the circuit, binds no name, and is never input of the solver, so it does not change the drawing.

```spice
* Comments on a resistor
* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4")}
R1 a 0 1k
* @RNL { #R1 @PLACE(0, 0) }
* @RNL(type="comment", anchor="#R1", id="k3f9ab", by="reviewer", time="2026-12-07T10:02Z",
*   text="Why 1k here? A smaller value would lower the noise, "
*   "but it draws more current.") {
*   @RECTANGLE {(-2, -3) (2, 3)}
* }
* @RNL(type="comment", reply="k3f9ab", id="p2q8zz", by="agent", time="2026-12-07T10:20Z",
*   text="It sets the gain; kept at 1k") {}
.end
```

The reviewer asked, and the agent answered with a reply. Both comments are still open: a status belongs to one comment, and a reply does not close the comment it answers. Once the question is settled, resolve the reviewer's comment itself. That sets its `status="resolved"` and `modified`:

```text
rnl comment resolve k3f9ab --into amp.sp
```

## The record

- **Head.** `type="comment"`, then these fields, all optional:

  | Field | Meaning |
  | --- | --- |
  | `text` | The words, plain text: `\\` is a line break; no markup and no `${…}` |
  | `anchor` | What the comment is about: one reference, name or net of the level, such as `"#M1"`, `"%dp1"`, `"&vout"`; left out, the level |
  | `id` | The comment's identifier, unique among the comments of the file; the tools write six characters of `0-9a-z` |
  | `by` | Who wrote it |
  | `time` | When, in UTC, such as `"2026-12-07T10:02Z"` |
  | `status` | `"open"`, the default, or `"resolved"`: the state of this comment alone |
  | `layer` | One name for the whole sketch. Omit for the default purple. The Viewer also offers red, orange, blue and green. Other names keep their spelling and appear in purple. |
  | `scope` | The subcircuit of the included netlist the comment belongs to |
  | `modified` | Time of the latest edit |
  | `reply` | The `id` of the comment it answers |

- **A long text** is written in pieces, one string a line: inside the brackets, strings separated only by white space and comments are one string, joined as they are (3.7). Each piece is closed on its own line. Only a string written as a value is in pieces, never a quoted name.
- **Body.** It holds only marks drawn near what the comment is about: TEXT, LINE, RECTANGLE, CIRCLE, ELLIPSE, ARC and BEZIER, with their style parameters, at literal coordinates. It refers to no object: no `#`, `&`, `$` or `%` name, no `_` and no `${…}`. The body may be empty, `{}`.
- **Where the marks are drawn.** The coordinates are offsets from where the anchor is drawn: the origin of an instance or a pin, the point of a port, ground or label, the main object of a structure, the first point of a named graphic. They follow the anchor's move, not its rotation. With a net or no `anchor`, they are absolute.
- **Threads.** A reply names the comment it answers in `reply`. Each comment has its own `status`; comments are ordered by `time`.
- **What the tools do with it.** Every tool keeps comment records as they are when it writes a file: a solve, a move to another version, a rewrite. A comment record is never `type="generated"`, and the solver neither reads nor writes one. An anchor that is not found, or not placed yet, keeps its comment; only its marks are not drawn, with a hint.

## Working with comments

Use Core 0.6.6 or later for the comment commands (Core 0.6.7 or later adds `layer`, freehand stroke editing, `rnl comments --summary`, and `rnl render --comments` / `--comment --crop`). They give a new `id` and the time, write the record in the standard form, split a long text into pieces, and refuse a change that would not read back. The CLI writes the target file immediately. Check for unsaved Viewer drafts before editing the same file on disk.

```text
rnl comments FILE [--level TITLE] [--json]
rnl comment new SOURCE --out FILE
rnl comment add --into FILE [--text TEXT] [--layer NAME] [--level TITLE] [--scope SUBCKT] [--anchor REF] [--by NAME] [--mark GRAPHIC]…
rnl comment reply ID --into FILE --text TEXT [--by NAME]
rnl comment resolve ID --into FILE
rnl comment reopen ID --into FILE
rnl comment edit ID --into FILE [--text TEXT] [--layer NAME] [--mark GRAPHIC … | --clear-marks] [--marks-at anchor|scene]
rnl comment delete ID --into FILE
```

- **Read** the comments with `rnl comments FILE`: each level's threads, with their ids, status, anchor, author, time and words.
- **Where they go.** Comments go into the netlist itself, or into a comment file that includes it, so that the netlist stays as it was. `rnl comment new SOURCE --out FILE` writes such a file: a title, the include of SOURCE and a header record. Name it `<source>.comment.rnl`, or `<source>.<label>.comment.rnl` with a label of `[A-Za-z0-9_-]+`, such as `amp.sp.comment.rnl` or `amp.sp.agent.comment.rnl`, beside the source: the Viewer finds the comment files of a netlist there. The command itself has no default name; ask the user only when they want the comments somewhere else.
- **Answer a review** with `reply`, by the `id` of the comment. When the question is settled, `resolve` that comment, the one answered, not the reply: a reply has a status of its own and does not close the comment it answers. `--by` names who writes; use the name of the agent or the one the user gives.
- **Delete** only when the user asks: `delete` takes the comment out with its whole thread.
- A refusal writes nothing and names its kind, such as RNL8412 for an `id` that the file does not have, or RNL8413 for a comment kept in another file, such as the netlist a comment file includes, which is changed there.
- In a web page or Node, the npm package `@rich-netlist/runtime` makes the same changes with a request that has an `edit_comments` field ([tools.md](tools.md)).

After a change, check the file as after any other ([tools.md](tools.md)): a comment that does not read is an error of the file.

## Reading a sketch

Start with the actual file containing the review. Check the installed tools for sketch support.

```sh
rnl comments amp.sp.comment.rnl --summary --json
rnl render amp.sp.comment.rnl -o review --comments
rnl render amp.sp.comment.rnl -o detail --comment k3f9ab --crop context --png
```

Core 0.7.0 draws numbered marks with `--comments`. In builds from `main`,
`rnl render` draws sketches, point crosshairs, lines, rectangles, circles,
ellipses, arcs, Bézier curves and text using the same renderer as Viewer exports.
Filled shapes use a translucent layer color.
A bubble counts the selected records in each located thread with an ID.
Resolved threads appear faded. Floating text cards are never part of the image.

On `main`, `--comment-status open|resolved|all` enables the overlay by itself.
The default status is `all` when comment rendering is enabled. A resolved record
anywhere in the thread makes the whole thread resolved for filtering, even if
a layer filter hides that record. Use `--layer NAME` to select one exact layer.

Read the words, layer, anchor and bounds first. Coordinates are in scene units with y increasing upwards. Nearby objects, intersections and enclosures are hints. Confirm the intended object in the crop before acting. Use the source file and level to disambiguate IDs. Ask for the raw points with `rnl comments FILE --id ID --json` only if needed. An SVG crop retains the underlying drawing. Use PNG to share just the cropped view.

A sketch may have no words. Keep all its strokes together and set the layer on the record. Editing marks replaces the complete list. Omit marks to preserve them. After changing the netlist, check the result, read the latest review again and reply in its original file. Resolve the original only when the request is satisfied.

## Review bundles

For a **saved** review, run these commands with a Core build from `main`.
Use the file containing the comments, such as the sidecar that includes the netlist.

```sh
rnl comments amp.sp.comment.rnl --summary --with-marks --with-context --json-out review.json
rnl comments amp.sp.comment.rnl --json-out records.json
```

The first command extends the compact summary. Both detail flags require
`--summary` and work independently. The second saves the ordinary comment
records. `--json-out FILE` implies `--json` and writes UTF-8 with a final LF
directly to disk, avoiding terminal wrapping and a second copy on stdout.
It refuses to overwrite the entry, files read through includes or a local
manifest input. Choose a separate output path.

- **Marks.** Each item in a comment's `marks` keeps its local `points` and
  adds a reconstructed RNL `statement` and absolute `scene_points` (null
  without a located origin). Use the scene points to compare strokes with
  the drawing. The statement uses the original coordinate system.
- **Revision.** Each level gets a `revision`. Its `document_sha256` covers
  the paths and decoded texts of the whole reading. Each entry in `sources`
  gives `file_index`, `path`, `name` and the SHA-256 of the decoded text as
  UTF-8. `comment_files` lists the distinct paths of the selected comments
  on that level in sorted order.
- **Objects.** Each comment's `context.objects` combines the explicit anchor
  and the intersecting, enclosed and nearby candidates, once per `ref`.
  Check `kind`, `bounds` and `at`. Missing geometry is null. When available,
  `source` gives `file`, `file_index`, one-based `first_line` and `last_line`
  and a `text` excerpt from the object or the pin's owner. The line range
  describes the original span. If `truncated: true`, read that range in the
  source for the rest. Each excerpt is limited to 16 lines and 1,024 UTF-8 bytes.

With the matching runtime, call `core.commentSummary(request, { with_marks: true, with_context: true })`.
Pass filters such as `id` in the same options object.

For a **live** review, [use the session helper](tools.md#review-and-refresh-a-live-session)
to read the displayed level before saving or reloading. A bundle can contain
private circuit text and paths. Share only the excerpts needed for review.

## In the viewers

The desktop, local, web and VS Code viewers show and edit the current circuit's comments.

- **Show comments** on the right canvas toolbar (on `main`, after Viewer 0.7.1) follows the current direction button in Full, Minimal, Panel and Embed. It mirrors **View › Show Comment Marks** where available. Embed does not save this choice. There is no C shortcut.
- **Hide temporarily.** Turning comments off hides marks, thread bubbles, floating cards, draft graphics and the sketch toolbar. Turning them back on restores open cards and drafts. Selecting a thread in Comments, composing a comment or starting a mark or sketch tool also shows comments again.
- **The Comments panel** (key 8) has a card to each thread, with the replies under the first comment, and a bar to search, sort and filter: open threads, resolved ones or all, and by who wrote them. A thread whose anchor is not found is listed under *No target*.
- **A new comment.** Edit › Comment on Selection or the **+** button in Comments writes a comment about the object selected, or the level when nothing is, in a small card beside it. A click on a badge opens its thread to read and to reply. Each comment's "…" menu edits, resolves or reopens it, shows its record in the netlist, or deletes it; floating cards also show an inline delete button, and pressing **Delete** on an open comment card (including when its reply box is empty, after `Escape` returns focus to the canvas, or with an unedited sketch selected) opens the same delete confirmation dialog.
- **The name** a person's comments go with is set in the panel, *Commenting as*; left empty, their comments have no `by`.

**When posting a comment**, check its target. Outside a solve preview the desktop, local and VS Code viewers can write a clean, writable file immediately. With unsaved edits or a web download, check the draft and save it explicitly.

**While viewing a solved preview**, new comments go into the displayed file's draft. The preview stays open. Save writes the comment with the other source edits. To keep the proposed layout too, choose **Apply Solve Result** before saving. Close the preview first to use a separate comment file. After a preview comment, solve again before using **Save Solved Copy As** so the copy includes the comment.

In a live Viewer session, an agent can comment on the circuit the user is viewing in the native desktop window, the VS Code extension or an [ephemeral browser panel (`?shell=panel`)](tools.md#the-local-viewer-in-an-agents-browser-panel). From the page, use the `window.rnlViewer` API.

```js
await window.rnlViewer.run("comment-selection", { text: "Why 1k here?", anchor: "#R1", by: "agent" });
// { ok: true, result: { id: "k3f9ab", path: "amp.sp.comment.rnl", replies: [] } }
```

- `anchor` is a reference, name or net of the circuit shown, such as `"#R1"`, `"#R1:1"` (a pin), `"&vout"` or `"%dp1"`; `null` for the level; left out, the object selected.
- `by` is the agent's own name. Left out, the comment has none. The page never signs an agent's comment with the person's name.
- `marks` draws the comment's marks: a list of statements, as in the body of a comment record, with points in the coordinates of the circuit shown, as `rnl view` gives the objects' places. The core makes them offsets from where the anchor is drawn. A statement that is not a mark, a point that is not two numbers, or an anchor with no position is refused, and nothing is written.

  ```js
  await window.rnlViewer.run("comment-selection", {
    text: "R2 is too close to R3", anchor: "#R2", by: "agent",
    marks: ["@RECTANGLE {(6, -2) (10, 2)}", '@LINE(arrow="end") {(11, -5) (16, 0)}'],
  });
  ```
- Outside a solved preview, the comment goes into the file the page writes new comments into, which a person sees on the card as *Into …*: by default the netlist's comment file, named as in *Where they go* (such as `amp.sp.comment.rnl`), which the page makes beside the netlist with the first comment; the person may choose another with *Change…*. `path` in the result names it. Check the returned path and `window.rnlViewer.state().edits.unsaved`. If the Viewer returns `waiting: true`, let the user answer the dialog. On refusal or a null result, check the current document and existing thread before retrying.
- To answer, resolve or delete on disk, use `rnl comment` on the file. In a [live session](tools.md#operating-the-viewer-for-the-user), use `delete-comment` or `clear-comments` through `window.rnlViewer`, `--control` or `--panel-exec`.
- **Desktop and VS Code** write comments directly to writable files outside a solved preview. Enable **Reload Changed Files Automatically** to pick up external changes. A preview or pending edits can defer the reload.
- **Ephemeral Panel** keeps edits pending until you write them to disk with `panel.mjs pull --session-file "$SESSION" --out amp.sp.comment.rnl`. Use the actual comment path. After external edits, [refresh the snapshot](tools.md#review-and-refresh-a-live-session) with `panel.mjs sync --session-file "$SESSION" amp.sp`.


### Sketches and agent inspection

In viewers with the pen enabled, the first stroke starts a private draft. Add optional words in Comments and use **Finish** once for the sketch. Click a stroke or its entry in Comments to select that exact record. A thread badge selects the visible root sketch first, otherwise the only visible sketch. If several sketches remain possible, it selects none. Press **B** to draw or **X** to erase. **Sketch…** also selects an individual record. Press **Esc** before making changes to leave the selection and start a separate sketch. The eraser acts only within that selection or draft. It removes whole touched segments, keeping the remaining vertices and Bézier control points. Undo or add words if the last stroke is gone. Deletion is separate. Finish or cancel drafts before closing the viewer.

```js
await window.rnlViewer.run("list-comments", { offset: 0, limit: 20 });
```

The same read-only command works through `--agent-control`. It lists the displayed
circuit regardless of visibility filters and excludes unfinished sketches.
Filter by `source`, `id` or `layer` (use `default` for an omitted layer).

On `main`, Desktop (including **File › Connect Agent…**), Web, Local and Panel
accept `withMarks: true` and `withContext: true` in that call. Both default
to false. They add [mark details](#review-bundles) and object context respectively.
With context, a nonempty page also has a top-level `revision`. Advance
`offset` by the actual number of comments returned until reaching `total`,
even when a page is short. An extended page can report `truncated: true`
when it reaches the response budget. Restart if the document hash changes.

Viewer 0.7.1 omits comments from images by default. On `main`, **File › Export Image › Export SVG / Export PNG** and the agent commands `export-svg` and `export-png` follow the current comment switch, thread status and visible color layers. The image includes the selected marks and thread counts. It omits floating cards and unposted drafts.

- Pass `comments: false` alone to omit comments. Pass `comments: true` to include them with the current filters even when the switch is off.
- Supply `thread` or `layer` to select across statuses and hidden layers. Despite its name, `thread` takes one comment ID. To inspect a reply, use its own ID. An optional `layer` narrows the match.
- The layer selector matches exact names, with `default` and `purple` equivalent. A custom layer shares the purple visibility switch but can be exported by its own name.
- For a detail image, pass `thread` with `crop: "context"`. In a panel use `export-png --arg thread=k3f9ab --arg crop=context --out detail.png` with the [panel helper](tools.md#ephemeral-panel-mode-shellpanel-default). Use the CLI on the saved file if the host lacks image export.
