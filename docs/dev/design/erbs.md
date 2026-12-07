# erbs: the extended rubber band of a stretch, its rules, its check and how it is drawn

One note for the ERBS as built (erbs.rs, `[drawing] realise = "erbs"`, the default). Merged from erbs-margin (rounds h
and i, 2026-11-16/17), erbs-spikes (action 4, 2026-12-05) and erbs-clear (action 5, 2026-12-05); it also holds the
ERBS parts of the former repo-root DESIGN.md (now a pointer here) (funnel, rounds g, j, radii-m3-clear predicted event) in condensed form. The
inputs (cut item order, spoke tips, stack radii) and the M3 history are in [radii-spokes.md](radii-spokes.md).

## 1. What and how (erbs.rs module doc)

The ERBS of a stretch (one wire on one layer) is the shortest path of the band's homotopy class among point obstacles
(Dayan 1997 PDF pp. 25-26 = printed pp. 14-15: "a minimal length member of the topological class", terminals = the
RBS terminals + the spoke ends; spokes PDF p. 32). Per stretch:

1. **Obstacle points with a side label**: both spoke tips of every cut item (`a` on `p`'s side, `b` on `q`'s side of
   the band's crossing); passed corners (two crossings in a row of cuts ending at one vertex, the arc at the smaller tip
   radius); every wrap's arc at its stack radius, sampled in the wedge (the octagon's vertices in the octagonal norm, a
   circumscribed polygon of `arc_step_deg` 22.5 otherwise); other-net features grown by `w/2 + clearance + margin`; a
   frame box.
2. **Rough path** (`rough_path`): the band plus a thin loop round every point the band passes on the wrong side.
3. **Sleeve**: the edges the rough path crosses in a Delaunay triangulation of the points, back-crossings cancelled
   (Erickson, docs/literature/erickson-shortest-homotopic.html, sections "Crossing Sequences", "Sleeves"; Efrat,
   Kobourov & Lubiw 2006 PDF p. 9). A path that leaves the triangulation: no ERBS, the stretch is drawn the sequential
   way and counted (`erbs_fallback`, loud ERBS_FALLBACK).
4. **Funnel** (`topo::funnel`) through the portals: every bend lies on an obstacle point and turns toward it (Popov &
   Popov 2012 PDF p. 3 Fig. 3, p. 2 Fig. 1).

O(n log n) per stretch; deadline and Cancel checked between stretches (`erbs_none` when the limit cuts it).
**Placement margin**: tips, stack radii and grown features carry `margin_nm + DRAW_TOL_NM` (10 nm default) on every
clearance, so the copper keeps the rule after KiCad's nm rounding (before, the innermost ERBS sat at exactly the
clearance and failed the checker by < 0.5 nm; test topo_erbs_margin.rs).

## 2. Rules that keep the class (rough path and pushes)

Each rule has a unit test in erbs.rs or radii.rs. "Push" = a point whose loop the rough path takes.

- **Spoke ends, not features.** A grown feature point is the spoke end of its feature: the path goes round it only when
  the band crosses the spoke (Dayan PDF p. 32: spokes push wires away from fixed objects; round g, qmtech 1-1.4 mm
  detours before). A wrap of a feature the band runs through or wraps from inside gets no arc samples (`through`).
- **Over-full and pad-exit features push nothing.** A tip at a feature of an over-full cut the stretch is on (`skip`),
  or at a feature whose clearance zone holds a terminal of the stretch (`exit` set), is no detour: an over-full class
  cannot be made legal by spokes (Dayan PDF pp. 25-26; p. 32: spoke creation checks, it does not repair). Their
  violations are predicted, the exit ones only within `w/2 + clearance` of the band's end (round g rules 4, 4b).
- **A loop is out, round, back over the same edges** (`Step::Loop`): the conjugate `w R w^-1` of one turn round its
  point, so it never encloses another point (our own reasoning; Erickson: homotopic iff equal reduced crossing
  sequences). A point on the loop leg counts on the loop point's label side.
- **Walk cap per straight piece** (faces + 8): more steps is a cycle of the side test, never the path's size. Loops at
  one base (within 0.5 nm) go in angle order; points within 20 nm merge; tips on one ray go farther first.
- **One ray** (spikes M1): two `From` detours from one base count as on one ray only within `ON` (0.5 nm) x leg
  length, the walk's own tie (was 2 x MERGE = 40 nm: the class wound once round the near point, 21 qm stretches).
- **Settle the pushes** (`settle_pushes`): (a) opposite pushes whose spokes cross push nothing (over-full across two
  cuts: esp st 79, 565 pairs; round h); (b) a pushed spoke that crosses the spoke of a kept opposite point stops
  pushing (spikes M3); (c) a `From` point already on its label side does not push (spikes M2: the sided-via label or
  a wrap tip looped anyway). Settled gates are listed in `Erbs.settled` and their violations predicted.
- **A non-pushing point on the wrong side of the band is no obstacle** (round h rule 5; `Erbs.unenforced` counts them;
  `check_layer` still checks every segment against every feature).
- **Own terminal pad**: cuts from it crossed at the pad are no gates, and a zero spoke on it holds no room.

Measured (qm det s0, spikes M1+M2+M3 vs b83e6655): stretches with back-turns > 150 deg 42 -> 8, ERBS max ratio 2.62 ->
1.28, unpredicted ERBS violations 67 -> 14. Survivors (not fixed): collinear tips on the path out of order, opposite
tips interleaved without crossing spokes, zero-length spokes, arc / grown-feature points. Known limit: tips are per
item, so a later own visit's tip on the same cut bounds an earlier own wrap from outside (wiccon st 46, +0.07 mm).

## 3. The check: predicted violation or `erbs_gap` (`check_layer`)

All ERBS of a layer are checked against each other and the sheet's features. Spacing is measured, not assumed (Dayan
PDF p. 26 claims it; the SURF proofs were not obtained). A violation is **predicted** when an over-full cut carries both
parties, the plan crosses them, the band runs through the feature, it is a pad-exit feature, or the gate is settled.
A stretch-stretch violation A-B is also predicted when it lies within `w_A/2 + clearance` of a terminal feature f of B
(a pad, via or junction holding B's end) at which A's own violation is predicted: one event seen twice (24 of 31
unpredicted ones on the m3g4 dumps; Maley 1987 p. 29: the wire's end is part of its feature). Anything else is an
`erbs_gap`, a model gap. The flag decides nothing in the copper.

**Tips at the plan's width** (erbs-clear, decision of the lead 2026-12-05, option C): a cut tip is never narrower than
the plan's width at the cut (`radii_layer_m`, the item width `x.w`, the nearest pass's `pass_w`; the radii neck search was deleted 2026-12-07, A2). A cut that fits
only below it is over-full, so its squeeze is a predicted violation and the ERBS is judged at the width the drawing
draws (Popov & Popov 2012 PDF p. 3). Rejected: drawing the band's own necks (a draw-time neck the plan never decided,
against DR-11; the W bands' octilinear rescue was legal at full width anyway). The real fix is a plan-side neck
([necks.md](necks.md) section 4). Effect on qm det s0: 36 nets moved, 27 stretches gained a predicted violation the
report hid before. Test topo_erbs_clear.rs (crop u7pvss: PVSS against pad U7:21 now reported, 5 um `erbs_gap`).

## 4. Drawing the ERBS (draw.rs)

- **Joint commit** (joint.rs `reserve_bands`): all bands at once; conflicts go to `keep_bands`
  (`[drawing] erbs_conflict_keep`, `erbs_gap_keep_max_mm`); losers get an octilinear try, then the sequential way. A
  band in conflict is re-formed at its plan neck ([necks.md](necks.md) section 2). Opt-in band passes before the commit:
  [draw-absorb.md](draw-absorb.md) A3.
- **Length factor** (round g): a legal ERBS of length L over its band B is priced `L (1 + k max(0, L/B - 1)^2)`
  (`[drawing] erbs_length_weight` k = 1). Past `B (1 + g)` (`erbs_margin` g = 0.05, about the octagon's 5.5 % on arcs) a
  sequential run is drawn too and replaces the ERBS when `L_s (1 + g)` is below the ERBS's price. No legal sequential
  run: the ERBS stays. A legal ERBS is never dropped for its length. Finding ERBS_LONG lists them.
- **The competitor keeps the class** (round i, `competitor_keeps_class`): it replaces the ERBS only if, for every
  undrawn other-net wire, it crosses that wire's reference path (its ERBS run, else the chords of its passes,
  `build_class_ref`; a passless wire: the terminal chord on its plan layers) as often mod 2 as the ERBS does. Parity per
  (wire, path) is a homotopy invariant (Erickson, "Crossing Sequences": reduction cancels crossings two at a time).
  Sound, not complete: a different parity proves another class. Case: qmtech ADV_CLK's straight competitor crossed
  ADV_DE's planned path (28.89 -> 38.98 mm, a short). Rejected first version "no more often": raw counts are no
  invariant (bigons; qmtech HDMI5V 4 vs 2 crossings, +6 DRC).
- **Exact parity** (round j, `seg_cross_sos`, `proper_crossings`): exact orientation signs (Shewchuk 1997 pp. 36-40)
  and a symbolic shift (simulation of simplicity, Edelsbrunner & Muecke 1990): a crossing through a vertex counts 1,
  touch-and-return 0. Class test only; the seq drawing's via side tests keep `seg_proper` (a contact at a segment's
  end is decided arbitrarily by the shift). Parked: their own flaw (a crossing through a chord's interior vertex counts
  0) needs a rule open at the ends and exact inside.
- Sources: Dayan 1997 PDF pp. 25-26, 32; Polubasov 2010 section 1 (routing and metrisation are separate stages).

## 5. Tests

erbs.rs units (`crossing_spokes_share_a_passed_cell`, `loop_legs_agree_on_a_point_near_the_base`,
`many_deep_loops_walk_to_the_end`, `same_base_loops_in_angle_order`, `opposite_pushes_with_crossing_spokes_settle`,
`unpushed_wrong_side_point_is_no_obstacle`, `loop_leg_point_of_the_other_label_takes_the_loop_side`); radii.rs units
(`erbs_*`: squeezed pads, settled pushes predicted, unenforced points checked, exit violations at the exit only, band
through a terminal pad = one event, order independence, deadline); draw.rs (`erbs_length_price_and_competition`,
`class_test_*`, `crossing_count_degenerate_cases`, `crossing_parity_fuzz_against_exact_reference`); integration
topo_m3_patterns.rs (`wound_erbs_gives_way_to_the_sequential_run`), topo_m3_class_keep.rs (pattern `shortcut_across`,
harness/radii_patterns.py, APPROVED by the user 2026-11-17), topo_erbs_spike_m3.rs (pattern `erbs_spike_m3`,
harness/erbs_spike_pattern.py, APPROVED 2026-12-05), topo_erbs_clear.rs, topo_erbs_margin.rs. Board acceptance:
harness/erbs_accept.py on `TOPO_ERBS_DUMP` dumps (len/band ratios, back-turns). Debug switches: `TOPO_ERBS_SLEEVE`,
`TOPO_ERBS_DUMP`, `TOPO_ERBS_TIME`, `TOPO_ERBS_DEBUG` ([debug.md](../debug.md)).
