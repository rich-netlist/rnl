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
  | `reply` | The `id` of the comment it answers |

- **A long text** is written in pieces, one string a line: inside the brackets, strings separated only by white space and comments are one string, joined as they are (3.7). Each piece is closed on its own line. Only a string written as a value is in pieces, never a quoted name.
- **Body.** It holds only marks drawn near what the comment is about: TEXT, LINE, RECTANGLE, CIRCLE, ELLIPSE, ARC and BEZIER, with their style parameters, at literal coordinates. It refers to no object: no `#`, `&`, `$` or `%` name, no `_` and no `${…}`. The body may be empty, `{}`.
- **Where the marks are drawn.** The coordinates are offsets from where the anchor is drawn: the origin of an instance or a pin, the point of a port, ground or label, the main object of a structure, the first point of a named graphic. They follow the anchor's move, not its rotation. With a net or no `anchor`, they are absolute.
- **Threads.** A reply names the comment it answers in `reply`. Each comment has its own `status`; comments are ordered by `time`.
- **What the tools do with it.** Every tool keeps comment records as they are when it writes a file: a solve, a move to another version, a rewrite. A comment record is never `type="generated"`, and the solver neither reads nor writes one. An anchor that is not found, or not placed yet, keeps its comment; only its marks are not drawn, with a hint.

## Working with comments

Write comments with the tools, not by hand. They give a new `id` and the time, write the record in the standard form, split a long text into pieces, and refuse a change that would not read back. They change only the comment's lines.

```text
rnl comments FILE [--level TITLE] [--json]
rnl comment new SOURCE --out FILE
rnl comment add --into FILE --text TEXT [--level TITLE] [--scope SUBCKT] [--anchor REF] [--by NAME] [--mark GRAPHIC]…
rnl comment reply ID --into FILE --text TEXT [--by NAME]
rnl comment resolve ID --into FILE
rnl comment reopen ID --into FILE
rnl comment edit ID --into FILE --text TEXT
rnl comment delete ID --into FILE
```

- **Read** the comments with `rnl comments FILE`: each level's threads, with their ids, status, anchor, author, time and words.
- **Where they go.** Comments go into the netlist itself, or into a comment file that includes it, so that the netlist stays as it was. `rnl comment new SOURCE --out FILE` writes such a file: a title, the include of SOURCE and a header record. Name it `<source>.comment.rnl`, or `<source>.<label>.comment.rnl` with a label of `[A-Za-z0-9_-]+`, such as `amp.sp.comment.rnl` or `amp.sp.agent.comment.rnl`, beside the source: the Viewer finds the comment files of a netlist there. The command itself has no default name; ask the user only when they want the comments somewhere else.
- **Answer a review** with `reply`, by the `id` of the comment. When the question is settled, `resolve` that comment, the one answered, not the reply: a reply has a status of its own and does not close the comment it answers. `--by` names who writes; use the name of the agent or the one the user gives.
- **Delete** only when the user asks: `delete` takes the comment out with its whole thread.
- A refusal writes nothing and names its kind, such as RNL8412 for an `id` that the file does not have, or RNL8413 for a comment kept in another file, such as the netlist a comment file includes, which is changed there.
- In a web page or Node, the npm package `@rich-netlist/runtime` makes the same changes with a request that has an `edit_comments` field ([tools.md](tools.md)).

After a change, check the file as after any other ([tools.md](tools.md)): a comment that does not read is an error of the file.
