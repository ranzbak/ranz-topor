# late-decisions (CB-5): one planned-crossing rule (GE-4)

**What.** An undrawn wire's planned crossing of an edge is computed in three places: `open_strip`
(octi.rs, P2 gates and part walls) and `neighbour_x` / `planned_pass_point` (draw.rs, lane walls,
`neighbour_bound`, `neighbour_fork`). All take the wire's ERBS crossing on the layer where it has one;
they differ in the anchor that picks among several ERBS crossings and in the fallback without an ERBS:
`open_strip` the packed nominal point (`iv.nom`), the lane walls the taut crossing (`Packer::taut`).
One function `Drawer::planned_x(pass, layer)` now serves all three (commit c29b780e, copper-identical).

**Which fallback.** The shopping list said "keep the taut rule (two of three sites)". The failing test
showed why that is the wrong one: the taut path has zero width, so where several wires wrap one vertex
their taut crossings all lie on that vertex (P2 test, edge 469: planned crossing 0 nm, the run's own
crossing next to it). The order of the two wires on the edge is then undefined, and the wall the plan
keeps for the undrawn wire shrinks to nothing. `neighbour_bound`'s own doc names the same fault
("the bound fell behind the vertex", nested_wraps B); there only the ERBS hides it. The packed
nominal point carries the widths and spacings of the lane (Dayan 1997 PDF pp. 15-16: the realisation
is spaced by the radii; the packing is the plan's spacing per edge), so it is the plan's place.

**Rule.** `planned_x(q, l)` = anchor = `iv.nom[q] * len` when the pass is packed, else its taut
crossing; the ERBS crossing on `l` nearest the anchor; else the anchor.

**Effect.** Changes copper only where a wire has no ERBS on that layer (failed sleeve, other layer,
`realise != "erbs"`), and where an ERBS crosses an edge twice (the anchor picks). [RT]: one det s0 run
per board (qm, esp, bh26), reported.

**Tests.** exact.rs `own_taut_crossings_are_portals_in_free_room` takes its planned crossing from
`planned_x` (fails on the nominal-vs-taut split); the lane-order test (`pad_rows`) checks the lane walls
against `neighbour_x`, which now is the same rule.
