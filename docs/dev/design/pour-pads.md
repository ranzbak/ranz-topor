# pour-pads: how a pad of a pour net is joined to its pour

Merged from three branch notes: pad-pour-via (2026-11-22), pour-pad-join and pour-pads (root-causes action 10,
2026-12-05/06). Stitching vias for cut pour pieces are in [stitch-vias.md](stitch-vias.md); a pour as a terminal is
the memory rule "planes are terminals".

A pad of a pour net is joined, in this order of decision:
1. before routing, by the fill (the decomposition decides which pads the fill joins: no plan connection);
2. before routing, by its own fan-out stub + via (`[planes] fanout`), placed by the plane stage, fixed for the run;
3. after routing, by its thermal spokes as KiCad 10 refills them (the pour check's estimate);
4. after routing, if every spoke is cut, by a dog-bone stub + via (`[planes] stitch_dogbone`, stitching class 1).

## 1. Which pads the fill joins

**Spoke rule = KiCad 10** (`pourcheck`; KiCad `pcbnew/zone_filler.cpp`, 10.0 branch as of 10.0.8:
`ZONE_FILLER::fillCopperZone` "Add thermal relief spokes", lines 2954-3046, and `ZONE_FILLER::buildThermalSpokes`,
lines 3392-3760). Lead 2026-11-22: "KiCad's zone_filler spoke rule is the spec".
- The relief of every own thermal pad (pad grown by the thermal gap) is knocked out before the opening; the pre-route
  fill no longer holds the old spokes.
- Test points as KiCad's (`spoke_test_points`: the pad-frame bbox grown by gap + `m_maxError` + min_width/2; the test
  point is `spoke.CPoint(3)`). Hit: within half_min + 0.5 cell of the opened fill (`SPOKE_TOL_CELLS`).
- No spokes when the spoke width, clamped to the pad's minor size, is below the zone's minimum width.
- Spoke survival (`spoke_joins`): the spoke is added, the clearance holes subtracted again and the fill opened by half
  the minimum width, in a patch round the spoke; a spoke that foreign copper narrows on its way is gone.
- Facing spokes: a spoke whose test point lies in another spoke whose test point lies in it is kept (KiCad issue
  13316); the two pads join (qm C31.2 / X2.2).
- Checked on the qm r3 replay world (KiCad refill, connectivity per pad, 85 pads judged cut): 5 false cut, 13 false
  connected (old estimate 5 / 15). The 13 left (U7, U9, USB1, U1.3) are not the spoke rule.

**Same-numbered pads** (`decompose_with`). A pour lists the pads it reaches as `REF.NUM`, so a footprint with several
pads of one number (shields `SH`, mounting pads `MP`) is listed several times, and a first-match lookup joined only one
of them (a private board: 3 phantom pad-to-pour connections on GND). Now every pad with that number is its own
terminal; when a label names more than one pad on a pour layer, `pourcheck::pour_joined_pads` (the spoke rule above,
raster islands) decides which the fill joins. "Joined" = joined to one of that pour's own islands, also when the pour
is not in the net's main component. Labels naming one pad: no pourcheck call, copper unchanged.

## 2. Fan-out pads (`[planes] fanout`)

User decisions 2026-12-05: every pour pad gets its own via; a pad joined to its own-layer pour by a spoke counts as
connected (a via with no room = warning, not a violation); today's via rules stay (share_vias = outside_bga,
via_in_pad opt-in, the smallest Board Setup via only between diff pairs, never block signal fan-out); the via as near
the pad as the rules allow (not on it), short wide stub, on 2-pad parts off the long side. Why: a pad the fill joined
got no plan connection, so the plan cut its spokes for free and only stitching after the drawing could repair it (qm:
156 F.Cu + 15 B.Cu SMD GND pads; GND had 40 of 41 open pieces while 3V3, whose pads all had stubs, had 0).

**Fan-out pad** = a pad of a pour net with a same-net pour fill below it: on a layer the pad has no copper on, covering
the pad's centre (`planes::in_fill_on`). THT pads and pads of a pour on their own layer only keep the fill's join.

**Modes** (`decompose::fanout_mode`): `never` = before action 10 (bit-identical); `at_risk` = only pads in a pin row (a
footprint of 3+ pads with a foreign-net pad of it within one via diameter + 2 clearances) or with foreign-net pads of
other parts within that reach on both sides (a 2-pad part's own other pad never counts); `all`; `auto` (default) =
`all` with 4+ copper layers, else `never` (user 2026-12-06: no fan-out vias on 2 layers until action 9 prices fan-out
blocking; wiccon-2023 went 0 -> 4 clearance + 1 mask bridge and esp 8 -> 59 with a new VBUS open under `at_risk`).
A pad flanked by the P and N pins of one diff pair (both of its footprint, within the reach, opposite sides) gets no
fan-out (qm U3: GND pins sharing a via on the TMDS pairs' course, drc_new 79 -> 622).

**Where**: before the topology, fixed for the run. `decompose` makes a fill-joined fan-out pad its own cluster, so pour
completion gives it a Pad -> Pour connection. The plane stage (`plane_stage.rs`, `planes::place`) sites stub + via as
for any plane pad (via / share / track rungs, resite of shared vias, BGA last resort; the via must stand in live fill on
a layer the pad lacks). The stubs are copper of the projection (`planes::extras`): the planner routes round them.

**Pricing** (`planes::place`, graded, no cutoff):
- site = stub length x `length` price + `via_squeeze` of the room left + `via` price; a share pays length +
  `load_price`, a ball share `bga_share_cost`. Net-class via first, smaller predefined ones as fallback
  (`vias::sizes_for`). Stub width = net width.
- **Exit rectangles**: the signal pads' exits (`fixed::exit_requests` -> `board.exit_stubs`) of a board built for them
  alone (in the stage's own board they would be a keep-out). A via or stub reaching into one pays
  `[planes] fanout_exit_cost` (100) x `via` price x depth fraction (intrusion incl. clearance / (via d + 2 clearances)).
- **Long side of 2-pad parts** (fan-out pads only): `[planes] fanout_side_mm` (0.5) x `length` price x
  (1 - |cos θ|) x e, θ = stub direction vs the long edge's normal, e = pad elongation (0 square .. 1 long).
- **Share stub length**: a fan-out pad's stub to a shared via pays `[planes] fanout_share_excess` (1) x `via` price per
  mm beyond the stub to its own via site, in the share choice (length after the resite to the Weber point) and in the
  resite price (qm: 11 new DRC items at shares with 2-2.5 mm stubs).
- **Fan-out courses** (`[planes] fanout_course_cost`, default 0, off): a via or stub on a signal pin's straight course
  (first `COURSE_REACH` = 2 mm toward the connection's other end, both ways, width = wire + clearance) pays
  cost x `via` price x depth x (1 - distance along / 2 mm). Off since r4: on qm it moved ADV7511.31's stub into the
  pocket behind the pin row, drc_new 129 -> 255. Action 9 decides: default on with planner-aware via room, or delete.

**Rungs**: own via (every allowed size at its best site, `[planes] small_via_mm`; fanout-via-size.md) -> shared via ->
join a nearby passive pad's via (`planes::join_pad`, fanout-via-size.md) -> a track into its own-layer fill
(`planes::place_track`, counter `fanout_track`) -> none (the pad is joined to its pour by its spokes again, no signal
connection). For a fan-out pad the track comes after the join (RCA 2026-12-07 A1: its spokes join that fill too), but
before none (lead 2026-12-07, never drop: qm ADV7511.18, whose spokes the routes cut); old plane stubs price the track
against the vias as before. Join, track and none get an engine note per pad ("pour pad X: no fan-out via site ..."),
no violation; exit and course intrusions get a note each and a counter
(`route.counters.plane`, `course_intrusions`). The missing-via price is constant across loop variants (the stage is
outside the loop): reported, not a loop criterion.

Stitching shrinks by itself: a pad with its own via reaches the inner GND, so class 1 is left with spoke-only pads.

## 3. Dog-bone for a pad whose spokes are all cut (`[planes] stitch_dogbone`)

`stitch.rs`, class 1 fallback after the radial and fine pad stubs fail; placed after routing against the drawn copper,
so it never takes routed copper or planned room. The radial stub has no answer in a 0.5 mm-pitch row: a straight line
leaves the row only along the pad axis.
- Candidates: leg 1 from the pad centre along one of the pad's 4 spoke axes, past the pad edge; then straight, ±45° or
  ±90° leg 2; a net-class via at the end, or an existing own-net via (shared). Lattice 0.05 mm, up to 3 mm + 2 mm.
- Price (nm, cheapest first): length past the pad edge + 0.25 mm per 45° bend (0.5 mm per 90°); `via_squeeze` on both
  layers, foreign-pad proximity, the antipad-neck price ([stitch-vias.md](stitch-vias.md#site-area-and-price)); the BGA
  price (100 via prices); the off-grid price.
- Grid first (lead 2026-11-23): with a via grid every grid-point via and every shared via is tried before any off-grid
  one; an off-grid via is the fallback, with a warning (finding `STITCH_OFF_GRID`).
- Legal only: the checker against routed copper and the stitches so far, the mask-opening rule, the own-pad and
  own-copper sliver rules, the via in solid main fill of another pour layer (`main_elsewhere`, depth r + ring).
- Stub width: net width (at most the pad's minor size), necked in steps (0.75, 0.5, board minimum) at a graded price.
- Each part is checked alone (leg 1, via, leg 2), failures remembered, so the `DOG_TRIES` checker queries per pad go to
  new geometry.
- No fit: the note "no dog-bone via fits for pad X.N (all thermal spokes cut; boxed in by NET ...)" names the foreign
  nets hit, or the commonest reason ends were refused before the checker.

Measured (qm r3 replay, KiCad refill): dog-bones on U3.3, U3.36, ADV7511.20/.27/.37/.78; GND unconnected 27 -> 21, DRC
counts unchanged. Stitching time on qm 2.5 -> 18.9 s (shared VM, indicative).

## 4. Same branch: complete boards fail fast

From pour-pad-join (a complete board spun the dialog loop at thousands of cycles per second until the time limit):
- **Nothing to route**: with 0 connections the route returns at once (stop reason `nothing_to_route`, no projection,
  no loop, no copper). The pours' stitching (classes 2-4) still runs; if it adds vias the stop reason is
  `stitch_only` (normal preview / Accept). Finding `NOTHING_TO_ROUTE` at info severity, shown in a "Topor — Notice"
  dialog; only info findings get the notice look. The check sits at the start of the engine's route (the pre-flight has
  no connection count yet).
- **Bounded per-cycle text**: the loop report lists the first and last cycles only (`optimise.rs` `LINES_HEAD` /
  `LINES_TAIL`) and says how many are left out. Text only.

## 5. `tree::apart`: a re-laid wire joins the part still apart

Engine-wide, found here. With `net_tree = free` a wire ends where the multi-source search picked. Planned A-B and B-C;
the re-lays could end with A-B joined twice and C apart (qm JS1_1 and ADV_DVDD each lost one pad's only wire).
`tree::apart` gives the destination components: the planned one, or, when the planned pads are already joined, every
other component of the net's connection pads. Pads joined only through a pour terminal (`tree::pour_joined_only`) get
the direct pad-to-pad wire as before (esp `never` lost +3V3 U2.8 without this). The decision lives in
`tree::search_ends`. Follow-up: P4's `try_reroute` / `try_attach` (moves.rs) still use the planned pads; in the
pour-terminal sub-case a part still apart is not searched for.

## Tried and rejected

- Exit rectangles as copper of the stage's own board (f9da2934): a keep-out, exit intrusions 0 on qm, wrong.
- `at_risk` counting a 2-pad part's own other pad: every 0402/0603 GND pad was at risk (esp 39 pads, drc_new 90).
- `auto` = `at_risk` on 2 layers (r5): see the modes above.
- The long-side price on every 2-pad plane stub: broke `never` = main (esp drc_new 4 -> 26); now fan-out pads only.

## Open (owned by root-causes action 9, "the plan owns the via point")

- A plan via the loop moves, shares or drops (C-step 2); fan-out vias are fixed before the topology here.
- `gap <= reach` in `at_risk` is a cutoff (kept with a `shortcut:` comment). Proposal: risk r = smoothstep over gap in
  [reach - clr, reach + clr]; the site pays (1 - r) x `via` price extra; a request whose best site costs more than
  `fanout_exit_cost` x `via` falls back to spokes.
- Pattern `pour_pad_row` stays PROPOSED: U1.2's via lands between the fans below the test pads and S1 / S2 jog round
  it (detour 1.061), against the user's rule; the fix is the course price.
- The diff-pair flank follow-up: an own smallest Board Setup via at the pad's inner tip (user rule 2026-11-11).
- The side term for all plane stubs, not only fan-out pads (lead backlog 2026-12-06).
- Accepted regression: qm ADV7511 fan-out (user 2026-12-06), and the esp VBUS open under an explicit 2-layer mode.

## Literature

- TopoR 5.0 help, Plane Nets (`eremex-topor50-help.txt:133`): vias near plane pads; TopoR 6.3 manual p. 65: "only
  fanouts will be placing for nets to internal plane layers".
- Xilinx UG483 p. 30: one via per decoupling pad.
- Memory "qmtech hand-fix lessons": the user fixed qm by hand with GND pad vias and nudges <= 0.3 mm.

## Invariants

- No fan-out pad (fanout != never) is silently pour-served: own via, share, track rung or a note.
- Every dog-bone via is the class via, checker-legal, in solid fill on >= 2 layers. No new DRC class.
- A pad the pour reaches is joined (no phantom connection); one it does not reach keeps a real connection.
- Same copper for any thread count; `fanout = never` and `stitch_islands = false` keep their older copper.

## Tests

- `engine/tests/topo_pour_pads.rs`: a fill-joined pad over a pour gets its own connection; at_risk (pin row only, a
  2-pad part only when squeezed from both sides); auto = never on 2 layers, all on 4; via next to the pad; no via room
  -> spokes; 2-pad part via off the outer long side; via lands in the pour below.
- `engine/tests/topo_pad_pour_via.rs`: spoke test points, min-width cut, spoke cut inside the relief, facing spokes,
  dog-bone along the axis, a blocked axis turns it, no-fit notes, necking and neck floor, shared via, BGA, grid first.
- `engine/tests/decompose_nets.rs`: same-numbered shield pads (all in fill -> 0 connections; one outside -> 1; second
  pour; one pad in each of two pours).
- `engine/tests/topo_d5.rs`: `a_wire_laid_again_joins_the_part_still_apart`,
  `a_join_through_a_pour_terminal_alone_does_not_count`,
  `a_connection_joined_only_through_a_pour_terminal_goes_pad_to_pad`.
- Core: 0 connections -> `nothing_to_route`; a complete board with a thin pour neck -> `stitch_only` with the vias a
  full route stitches; per-cycle text bounded. Python: a complete synthetic board -> `NOTHING_TO_ROUTE` in seconds.
- Patterns: `pad_dogbone` (harness/pad_pour_patterns.py, APPROVED by user 2026-11-22: via at (10, 6.85), DRC 0; it sets
  the spoke angle to 90°, else the neighbours cut every spoke before routing); `pour_pad_0805`, `pour_pad_row`
  (harness/pour_pad_patterns.py, PROPOSED).
- Dev tools: `engine/examples/stitch_replay.rs`, `tools/stitch_replay_dump.py` (maps items by net name: the model numbers
  its nets itself).
