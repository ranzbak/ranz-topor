# tw4-eval: terms of the loop's measure that see the pad exit, the neck, the via room and pour cuts

Stage TW4 of the topor-way plan, round 1 (tw4-eval, 2026-11-18/19) and round 2 (tw4-r2, 2026-11-19). Each term is a
graded part of `MeasureParts`, priced locally like loop-local's parts ([loop-local.md](loop-local.md)), and an option;
off = the copper before the term. Defaults and their measured reasons are in `plugin/topor/schema.py`.

| term | option (default) | code |
|---|---|---|
| T1 neck depth | `[factors] weight.neck_depth` (0) | `topo/factors/neck_depth.rs`, `State::pass_d` |
| T2 via cuts (CM1) on the local judge | `[capacity] via_cuts` (true since 2026-11-19) | [via-room.md](via-room.md#via-cuts-cm1-topoviacut-priced-in-refinecapmodel) |
| T3 dangling lead as a choice | `[search] dangling_lead_choice` (false) | `board.rs` `KeptEndOut::choices` |
| r2 (2) via gap at its best point | `[capacity] via_best_point` (false) | `pack.rs` `tri_site_points` |
| r2 (2b) via disc at its height | `[capacity] via_disc_height` ("auto" = on with `[vias] site_price = "graded"`) | `pack.rs`, `refine.rs` |
| r2 (1) pad exit as a plan object | `[capacity] pad_exits` (false), `pad_exit_static` (false) | `topo/padexit.rs` |
| r2 (3) graded pour-cut term | `[capacity] pour_cuts` (false), `pour_cut_cells` | `topo/pourplan.rs` |

## Why
Polubasov 2010 «Пространство решений»: the evaluation of a topology must correlate with the result ("an exact match is
not required"). Before TW4 it did not: on esp s0 the loop drove the predicted violations 141 -> 19 (rounds 1 -> 200)
while the drawn ones went 112 -> 54 and the unseen part (drawn minus the classes the measure predicts) stayed at 45-46.
Gain ratio Δdrawn/Δpredicted on esp: 0.64 (r1 -> r16, seeds 0-4), 0.48 (r1 -> r200).

At rounds = 1 the unseen part was mostly **the pad exit with its neck** (esp 33, qmtech 90 of the unseen items):
every connection drawn necked to the neck floor had violations (esp 6/6, qmtech 10/10), necked above the floor 1/8.
The plan already decided these necks (compass `necks`, `neck_from_pad`) but priced a floor neck like a 0.01 mm one.

Unseen classes found on the way, each handed on:
- **drawing crowding** (TW3 equal-budget run): a KiCad item on a drawing loss against another net's track where the
  plan said "fits" (esp IO21_TX traded its via for +6.5 mm through U3/U4: KiCad 0 -> 33 items, the plan predicted 1).
  70-78 % of KiCad's new items on esp in long runs sit on connections the plan rates clean. Not fixed in TW4.
- **pour islands**: with via_cuts on, esp unconnected rose (GND C1.2/C2.2/C3.2 cut off in 5 of 5 seeds: the +3V3 tree
  rings three capacitor GND pads that reach GND only through the F.Cu pour). Owner: r2 (3).
- **detours from a pessimistic gap cut** (esp IO6 U3.20-U4.11, 1.01 -> 1.94): owner r2 (2) / (2b).

## T1: neck depth
A planned neck costs `weight x d²` per bottleneck stretch (not per mm, user rule 2026-11-05), d = (need - room) /
(w - floor) on the stretch's tightest edge, clamped to [0, 1]: 0 where the nominal widths fit, 1 where only the floor
fits (one violation at the default violation weight 1000). Graded, no cutoff. TopoR 6.3 manual p. 56: the minimum
width is used in bottlenecks "unless a different path is available", so a deep neck must cost more than a clean path
a little longer. Prices no P2 event. Stays opt-in until an equal-time A/B on via_cuts wins (lead 2026-11-19).
The neck-from-pad rule stays (a neck may reach further back from the footprint; the planner knows the neck floor).
Compass hooks built with it: located shrinkage items (so `neck_loss` can match) and `pad_exit_items`.

## T3: dangling lead as a plan choice
With `dangling_lead_choice` the build adds the lead's points at 0 (the hand end), 1/3 and 2/3 of its length as extra
centre vertices of the lead's obstacle (an inner point nearer than `LEAD_MIN_NM` to an end is left out). Each is a
start in the end's copper group with the lead's direction (`cont_dir`), so the graded `dangling_turn` factor (1 - cos
a) prices the turn where the search starts (weight 4 with the option on, unless set). The lead up to the start is not
priced. Pricing it as length was rejected on paper: by the triangle inequality the hand end then always wins, so every
off-axis lead would vanish (Popov & Popov 2012 pp. 117-122: length and bends count from the terminal). The whole lead
stays one obstacle (conservative; freeing the unused part needs a re-triangulation). The drawing draws the lead only to
the chosen start; octi's `lead_in` holds at every start. Pattern `dangling_lead_away`.

## r2 (2) Via gap at its best point
A planned via's gap cuts are measured at the best of its triangle's site candidates (`tri_site_points`, the 9 points
the drawing tries) that has static room (`point_free >= r`): the one whose cuts are least over (`viacut::over`; ties:
the first point, so a via with no over-full cut keeps its point and copper). Maley 1987 pp. 32-33: a sketch is routable
iff no critical cut is over-full for the via at *some* position. Case: IO6's via candidates between two pads south of
the U3 row were over-full by 0.001-0.05 mm at the first site point and priced as a full violation, while the gap
widened by 0.05 mm within 0.4 mm. A via over-full at every point still costs 1 + over/pitch. Not done: a smooth price
below over = 0 (the per-edge model has the same step).

## r2 (2b) Via disc at its height
`via_best_point` took IO6's CM1 price to 0, but the sweep still left the via under the chip: the per-edge packing of
the via disc (`pack::wire_discs`) put the full disc on the entry and exit edges as if the via sat on each edge line.
**Model.** A via of wire w at point V packs on its entry and exit edge at its height h_e (distance from V to the edge
line, on the via's side); `Disc` = [d0, d1, h], h = 0 = the old numbers exactly; every term continuous in h.
- Disc against a track crossing the edge at angle θ (sin θ floored at the oblique factor's 0.4), leaning into the
  via's half-plane with signed cosine c (from the pass's taut direction, `PackItem::lean`, `pack::lean_dir`):
  requirement max(0, (R + h c) / sin θ), R = d_a/2 + g + w_b/2.
- Disc against disc, signed heights h1, h2: sqrt(max(0, R² - (h1 - h2)²)) (h1 + h2 for vias on opposite sides).
- End margin (`Packer::margin_h`, `margin_all_h`, shared `pack::disc_margin`): the smallest offset along the edge at
  which the disc centre, h_e off the line, clears the end obstacle's polygon (exact; a round pad gives room).
- A disc-only item (its wire on another layer at this edge) has only the sqrt term: 0 once the via is R off the edge.
V is the **planned** point (`vpts`), also with `via_best_point`: a best point chosen at price time from other wires'
layers would make one wire's edge items depend on others' labelling and break the repricing's exactness. A pass next
to two vias of its wire takes the nearer height. `viacheck` also compares stored discs, heights and leans with fresh
ones. Source: Maley 1987 pp. 32-33, 40 (a via is a point feature; a cut's capacity is what lies on it); Popov & Popov
2012 pp. 117-118.
Result (equal time 2026-11-19, esp s0-4 + qmtech s0): IO6 fixed in every seed, but 20-23 new detours > 1.5 per config
(ENABLE, IO7, IO5, IO10_SDA; qmtech ADV_DVDD, JS1_1, U7-PVSS) and predicted errors 197 -> 74-83 while drawn
drawing_loss rose 198 -> 229-255: the plan packed at the height, the drawing on the line. So the drawing side moved to
TW6 part A (one site room read by plan and drawing, [via-sites.md](via-sites.md#a-one-room-measure-graded)); since
then "auto" turns it on together with `site_price = "graded"`.

## r2 (1) Pad exit as a plan object
Per wire end at a pad with another net's copper closer than w + 2s (the fine-pitch test of `board::exit_stub`), the
plan holds an exit read from the plan, never from the straight line to the target (lead D1): the leaving pass (first
pass whose next triangle is outside the pad), its side against the pad axis (tip +/-, long side +/-), `w_e` = the
widest width in [floor, min(w, pad width)] whose stub keeps w_e/2 + s from neighbour copper (Maley 1987 p. 29: no
trace wider than its terminals; manual p. 56), `reach` = pad extent + s + w_e/2. `topo::padexit`: `Packer::exits_of`,
`Packer::exit_static` (cached per pad, side, net, width, clearance, floor), `exit_via_room`. Terms, each over-full one
priced 1 + over/pitch inside the wire's CM1 entry (`Frame::wire_over`), so undo log, lane overlays, `viacheck` and the
local judge cover them:
- (a) static: the stub closer than w_e/2 + s to a neighbour (only with `pad_exit_static`: it over-predicts on
  fine-pitch rows, where a wire pulled taut past a pad corner reads as a long-side exit);
- (b) crossers: CM1 gap cuts at the stub's middle and tip with the stub as the feature item;
- (c) a planned via of the wire in the exit zone (disc closer than r + s to a neighbour pin): half of qmtech's drawn
  pad_exit items were such vias (0.155 mm off the pin centre at 0.5 mm pitch).
The local judge's model wires also take the traversers of every free wire's pad-end triangles' vertex star
(`layers::via_neighbourhood_x`). Compass: located `pad_exit` items (`CapModel::exit_items`). The exit neck's `pass_d`
is not done (priced only through T1).
Result (equal time, `pad_exits` = (b) + (c)): unconnected -17, vias -17, KiCad new +79, detours 36 new / 34 gone
(+3V3 C6.1, IO7, D6-Pad2 lose a via pair and go round on one layer). (c) prices a via in the exit zone, but the only
move that removes the price is removing the via, not moving it beyond the zone, so it breaks the no-detour rule:
stays opt-in. Input to TW6 part A: `exit_via_room` should read the site room and move the via to the nearest free site.
Tests: `engine/tests/topo_pad_exit.rs` (exit side follows the leaving pass; the approved patterns `exit_tip_from_plan`
and `neck_or_detour`, `harness/fit_patterns.py`, as regressions: clean, <= 1.1 x expected length, option off and on).

## r2 (3) Graded pour-cut term
`MeasureParts.pour`: the plan's copper (every live wire's layer stretches at their pass widths, planned vias) goes
through the pour-reach check of the drawn copper (`pourcheck`, KiCad's fill approximation) at a coarser raster
(`pour_cut_cells`). Each component cut off from its net's main copper that holds a pad not cut off before routing
(`PourBase`) = 1 predicted violation, graded 1 + 0.25 per further such pad. Costly, not forbidden (planes are
terminals). Whole-board measure every call; the local judge prices the whole state after the move (a ring is decided by
the whole board). TopoR does not price this (6.3 manual p. 121: pouring "may split the copper area"; the user deletes
islands), so this goes beyond TopoR.
Result (equal time): unconnected 69 -> 59, KiCad new 854 -> 801, vias +5, 34-42 s of pour checks per 300 s run. The
gain is the judge refusing moves that cut a pour; nothing repairs an existing cut (probe `pour_ring`: the ring stays,
because a re-lay's path search does not see the term). Stays opt-in. The repair move (TW7 E) was removed with the TW7
moves ([tw7-moves.md](tw7-moves.md)); `pourplan::cut_components` still serves the compass and grid-snap.

## Test hooks
`refine::viacheck::FOCUS_ON` and `optimise::neckcheck::LAST` are process-global atomics: tests that set or read them
run in their own test binary (or serialised), never beside another test of the same binary that routes with via cuts.

## Patterns (proposed by tw4-r2; generator removed 2026-12-07, in git history)
- `via_gap_best_point`: a pin north of a gap whose width grows from need - 0.02 to need + 0.05 mm within 0.4 mm, two
  crossers through it, the target straight south on B.Cu. Expected: the via in the gap where it fits, 0 predicted.
- `pour_ring`: a VCC tree of three pads that can join round three pour-served GND pads (shorter by ~1 mm, cuts them
  off) or on the open side. Expected: the open side.
