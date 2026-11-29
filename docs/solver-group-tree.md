# Group-tree layout

A 0.4 level can select `@SOLVER-CONFIG(layout="tree")`, or a caller can pass
`--solver-config 'layout="tree"'`. The default is the [line layout](solver-lines.md).
The tree engine arranges whole groups in nested rows and columns, aligns adjacent
pins, routes each candidate, then searches list edits, turns and mirrors. It can
bind straight pin pairs and release a recent binding when the search stalls.

The pins it aligns are those of the wires the solve draws: the nets a ROUTE asks for,
and the wires written with the default `"auto"` mode (13.1). Between neighbours whose
pins face each other, or leave the same way, the pins are pulled to one line. Between
pins at right angles, a routed net is pulled into an L, each pin left by its lead
across a clearance, and an auto wire to one height or one x, where it is drawn
straight. These pulls rank below every fact kept, and above the pull that keeps the
middles of neighbours in a list level.

![Rows before the change](images/group-tree-before.png)
![Group-tree layout](images/group-tree-after.png)

These images use the same small synthetic circuit, an explicit area objective,
and a shared work limit. They compare the previous row engine with the tree engine;
they are not a time or quality benchmark.

## Groups and facts

The runtime exports every active group. It supplies three pieces of provenance:
`identity` identifies repeated declarations on the same set, `first` says whether
this is its first valid declaration (including disabled declarations), and `direct`
says whether it was written outside a definition expansion. Failed expansions do
not occupy the first-declaration position. These fields are exported and hashed
for 0.4 only; labels do not decide group precedence.

The solver considers direct declarations before expanded declarations, later first
within each class. Equal member sets reuse the selected group; crossing sets are
omitted. Selection uses the complete member set, including ports, before the tree
projects it onto elements. The selected groups also define the scoring scopes.

Orientation alternatives are search preferences. The objects that ORIENT-RELATION
relates are one class, turned as a whole; an ORIENT list or an absolute PIN-ORIENT on a
member narrows the values its class may take, and a class left one value is drawn as the
witness has it. A narrowed class starts at the witness's value. A listed relation stays an
alternative of its own. The search tries a move that turns or mirrors more than one object
after the structural moves and the one-object turns, so that a whole class does not take a
step a smaller move would have made. The placement resolver always retains the original
predicates and all kept facts. ALIGN uses its single authored axis, and its
members are one degree of freedom. An arrangement splits a pair of members it puts in one
column for an ALIGN on y, or in one row for an ALIGN on x, where they can share no line. The
first arrangement is repaired by list edits alone until it splits none, each edit breaking
no more of the other rules, and search takes no step that splits a pair the current
arrangement keeps. An incompatible batch of alternatives is
rejected as a whole. Exact placement admits list spacing, pin alignment and overlap
repair only below the facts. Main's pin identities, nested tables and text geometry
remain in use.

A free text, one written at a point or at coordinates rather than among an object's
texts, takes no room in the lists: they pack each leaf with its own texts only, so they
can put a symbol on it, which only the crowding of the drawing would then count. The
repair of the placement also puts a symbol, with its texts, clear of a free text its box
meets, below all retained facts as for two symbols that overlap: a unit clear, else
touching, on the side it moves least. Only the symbol moves; the text stays where it is,
as nothing but the pull towards its point holds it. Where the facts hold the symbol, the
relation is dropped, and the report names it as a symbol clear of a free text.

## Search, scoring and replay

The shared time/work budget reaches tree construction, candidate enumeration,
placement, routing and refinement. Every optional admitted checkpoint costs positive
work. An interrupted operation returns a placement satisfying the kept facts.
Use the reported work amount and the same effective settings to replay a time run.
Work amounts belong to a particular solver revision.

A list containing one item has the same canonical identity as that item. Such a
wrapper adds no ordering, so repeated wrapping cannot improve a tied score or
keep greedy refinement running indefinitely when all objectives are disabled.

`limit="seed"` keeps the layout-specific initial pass: tree search includes its
greedy refinement and bindings; rows skip their additional increasing-radius search.
Under a time or work limit, rows also explore changes beyond the initial beam,
trying troubled objects first and restarting after an improvement.

Initial rows combine current depth with retained, explicitly directed vertical
ORDER, DISTRIBUTE and nonnegative DISTANCE facts. Free ports keep their attachment
orientation; ports touched by facts try the available horizontal directions.
Supply and ground preferences respect their host pins, and row extents include
pin-attached text using the runtime's geometry.

Absolute PIN-ORIENT constraints narrow the orientation class of their object, while the
original pin predicates remain authoritative. Rows also repair overlaps
between a port's text and neighboring symbols, below all retained facts.

If the shared budget expires while evaluating a challenger, it cannot replace a
completed candidate. This also applies to rerouting and straightening rounds.
When even the first candidate is interrupted, the solver retains its existing
feasible fallback. Work spent on a rejected challenger is still counted for replay.

The configurable drawing objectives include `overlaps`, `crowding`, `misleading`
and `wire_over_symbol`. For 0.4, only configured objectives rank candidates, after
one fixed key: false joins, the wires that run along another net's pin or through a
symbol and so read as connected where they are not, count first, whether or not
those objectives are configured. This ranks the drawings the search compares; it does not rule
out a false join. Where the router's search for a net runs out, by `astar_expansions` or the
level's budget, the net is still joined, by straight runs whatever they pass, and the drawing
taken can then have a false join where a larger budget would have routed around it. In the lines layout they rank right after the
facts that must hold, above broken low-priority facts. There the
group tree ranks its arrangements by the line layout's own order (`lines_order` of the
[settings table](solver-settings-table.md)): the configured objectives, then the pins
against their CURRENT, then the crossings and bends weighed by `lines_weights` (one crossing
plus four times each bend by default), and the rest of that
order, so that the tree, the line search and the choice between their drawings rank alike. The
line search draws the arrangement the tree took, its first one, those it stepped through, and the
four best by that order of those it tried and did not step to. The
released versions retain their fixed ordering before the objective layers. Default
layout and objective changes are a separate migration step. Global and group spacing
settings are reserved for the subsequent skeleton and line layouts; rows and trees
keep their existing gaps.

The tree engine has no stage, debug, screening or planned-wire switches. It uses the
full tree search with three straightening rounds and up to three binding releases.
In a level of 0.4 the solver tells no supply, ground or port: the symbol a usage makes is
an object as any other. Only the first arrangement of the tree reads one rule: the symbol
a usage of one role makes, attached (12.1) to a terminal or a net, starts beside that
terminal, or beside the pin of an instance or bundle on the net that a fact kept ties
it to, else the first, on the side the pin leaves by: next to the pin's owner in the list of
the group that owner is in, not beside the whole group. The search, the line layout, alignment,
compaction and the order then take it as any other object, the search as an item of that list. An object whose kept facts fix one of its pins to
another object's pin, on both axes or right above or below it at one distance (an ALIGN on x
and DISTANCEs on y whose least and most are one), goes with that pin and is no element of
the tree; again no name is read. The symbols of usages of one role attached to an element
(to one of its terminals, or made in such a usage, as the ground of a stub is) make one group
with it, and each group the element is in takes them in, so that this group nests in it. Within
it, a symbol the facts keep above or below the pin it is attached at, with a bound on how far,
hangs from that pin on that side, the solver's attach gap (2 units) away or as near as the
bounds allow, and as far beyond the pin the way the pin leaves when it leaves sideways, unless
a fact aligns the two pins on x; one that another fact reaches on x does not hang. The others are items of the group's list.
