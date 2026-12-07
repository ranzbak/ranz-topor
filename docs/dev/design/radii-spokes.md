# radii-spokes (M3): cut item order, nested radii, spokes and the ERBS drawing (shopping list 6.2 + Q1 + Q2)

Moved from docs/progress/notes/m3-radii-spokes-design.md (branch radii-m3, 2026-11-13 .. 14) and condensed to what the
code has today. Section numbers are kept from the original because the code cites them (§4.1, §4.2, §4.3, §10, §15);
the dropped sections were the code survey of main 69e389d and the M6 inventory (done). The ERBS itself (funnel,
class rules, check, drawing) is in [erbs.md](erbs.md). Literature pages are PDF pages, with the printed page where it
differs (Dayan 1997: PDF = printed + 11).

## 0. Summary

- **Goal.** The drawing realises the plan's topology: every stretch (one wire on one layer) is drawn on its own from
  the plan's radii as an extended rubber band (ERBS), not by a sequential search against the copper drawn so far, so
  the draw order no longer decides who loses (Dayan's "puzzle", Dayan PDF 20, Fig. 1).
- **Input.** The per-layer sheets with critical cuts (`sheet.rs`), the stretches pulled taut with their wraps
  (`cutflow.rs::band`), the items of every cut (`cutflow.rs::flow_items_into`).
- **Steps.** a: attachment stacks and one topological order of the items on every cut (radii.rs, §4.1). b: spoke tips
  and stack radii (radii.rs, §4.2). c: the ERBS per stretch, then the octilinear form in precedes order (erbs.rs, §4.3).
- **Option.** `[drawing] realise = "erbs" | "sequential"`; default `erbs` since 2026-11-18 (tw2-metric).

## 1. Literature

- **Dayan 1997** (`dayan1997-rubberband-topological-router-thesis.pdf`). PDF 26 (pr. 15), Fig. 6: spokes turn the RBS
  into the ERBS, "a minimal length member of the topological class"; its paths satisfy the spacing iff the class is
  routable; octilinear needs a further transformation (Staepelaere). PDF 32 (pr. 21): spokes push wires away from fixed
  objects; a later branch is inserted between earlier ones without shoving. PDF 33, Fig. 11: octilinear spokes
  approximate the arc. PDF 125 (pr. 114), Fig. 59: per terminal the attached nets are kept inside-out (Q1). PDF 126,
  Fig. 60: arcs at radii in stack order. PDF 152, Fig. 79: sequential shortest paths cannot reach the optimal embedding.
- **Popov & Popov 2012** (`popov2012-min-length-wire-path.pdf`, journal pages). p. 118: a wire's shape may depend on a
  pad at any distance; radius from pad C for wire w = C's radius + widths of the wires between + w's half width +
  clearances. p. 119: ignoring distant pads gives violations; polygons as round primitives at the vertices; Fig. 3: the
  path is a funnel of tangents to ordered left / right circles. pp. 120-121: the radius wave in two stages (Q2).
- **Staepelaere 1992** (`staepelaere1992-ucsc-crl-92-39.pdf`). PDF 13: input an ERBS with all spatial constraints met.
  PDF 20: octilinear cases O1/O2. PDF 29: OrderSegments, "is below" DAG, topological sort. PDF 18-19, 33-34: each
  segment pushed onto the transformed ones. PDF 62: one spacing per layer only. PDF 63: no local update.
- **Su & Dai 1997** PDF 3: spoke creation per terminal; once all spokes exist the ERBS is routable.
- **Polubasov 2010** (`polubasov2010-topor-inside.html`), intro: routing and metrisation are separate stages.
- **TopoR 6.3 manual**: p. 83 (F5 with arcs or straight lines; TopoR has no 45 degree mode, our octilinear default is
  our own choice for KiCad), p. 237 (nominal clearance wherever wires can be set apart), p. 239 (shapes recalculated,
  topology kept).
- Background: [inflated-sketch.md](../inflated-sketch.md) §2.2, §2.5 (SURF proofs not obtained), §4.5-4.6.

## 3. Data (radii.rs)

Per signal layer, built once per drawing from the picked plan and the placed vias: `LayerOrder` holds the cuts with
items (`CutItems`: items sorted by key, `cap`, `need`, `slack`), each `CutItem` (stretch, kind crosses / wraps p / wraps
q, `t_band`, curve `key`, `w`, `s`, net, `tip_p`, `tip_q`), the `Stack`s (vertex, side, members inside-out,
radius per member) and the `OrderReport`. Spokes are per (cut, item, end): the tip is the nearest point the item's
centre line may come to that end along the cut. Polygon pads are sets of vertices; the sheet's feet cuts give "no
sagging" between primitives (Popov p. 119).

## 4. Algorithm

### 4.1 Step a: attachment stacks and the topological order of cut items (Q1)

1. **Sketch** as `cutflow::measure`, with the via features at the drawing's placed via points.
2. **Curve key**: per item, where the stretch's projection curve (terminal, pass points, terminal; pass points spread
   in `edge_order`) crosses the cut, as a fraction from `p`. Crossing items: the crossing nearest `t_band`; wraps at `p`
   (`q`): the crossing nearest `p` (`q`). Curves that do not cross keep their order along any cut, so the key orders
   the items topologically and breaks the ties of coinciding bands (nested wraps, bundles) by topology, not by id. A
   curve that does not cross the cut keeps its band `t` and is counted (`keyless`).
3. **Order**: by key, then band `t`, stretch, kind (total). Pairs whose band order contradicts the key are reported
   (a same-layer crossing of the curves; 0 on a planar plan), never repaired.
4. **Stacks** per (vertex, side): the wraps of every cut at the vertex, inside-out by key, plus one ranking along the
   members' mean outward bisector, merged by a topological sort of "inside of" pairs (`merge_stack`). A cycle is broken
   at the node of least mean depth and counted.

The planner's cut items (cutmodel.rs `item_order`) still order by band `t`, ties by wire id (D1 below).

### 4.2 Step b: nested radii including distant pads (Q2)

1. **Spoke tips** per cut, items in key order, from each end: `tip_p(i) = end_p + sum_{j<i} (w_j + g_j) + w_i / 2`,
   `end_p` = the end feature's bound (its clearance to the first item, the copper-to-edge rule at the outline, the half
   width at an own-net junction). Same terms as the plan's need (`demand::need_by`: `[capacity] mixed_clearance`,
   default conservative; a clearance region replaces the clearances). Distances in the sheet's norm: octagonal for
   octilinear (Staepelaere eq. 1.2, PDF 12), Euclidean for smooth (`cut_tips`, `tip_point`).
2. **Stack radius** per member: the largest tip from the vertex over the cuts that carry it, the smallest over
   over-full cuts, then an inside-out pass (each member at least its inner neighbour's radius + the two half widths +
   their gap; Dayan Fig. 60, Popov p. 118). A member pushed past its far tip on a carrying cut is counted
   (`radius_pushed`), never cut off.
3. **Distant features** (Popov pp. 120-121): the sheet keeps every critical cut from every vertex to every visible
   feature side, no distance cap (`[capacity] cut_radius_mm` = 0). Popov's stage 1 is the visibility window; stage 2
   (circles cut back per segment) is the per-item tip (`tip_p(i)` counts the items before i only). No new search.
4. **Over-full cuts** (never drop; graded). The deficit is spread over the gaps of the cut (every gap scaled by
   `(sum gaps - deficit) / sum gaps`); the squeeze is the cut's predicted violation. Two over-full cuts sharing an item
   take, per item, the smaller tip from each end. A cut is over-full at `slack < -1 nm`. Necks first in the original
   design (each item down to its floor by one equal fraction of `w - floor` before any gap shrinks): since erbs-clear
   (2026-12-05) the tip floor is the plan's own width, so the radii neck nothing, and the neck search was deleted 2026-12-07 (A2); see
   [erbs.md](erbs.md) section 3.

### 4.3 Step c: ERBS per stretch, then octilinear

- **ERBS**: the shortest path of the stretch's class keeping out of its own spokes and stack arcs; no drawn copper
  takes part, every stretch is independent. Built as the funnel over a sleeve (§15, [erbs.md](erbs.md)).
- **Check**: all ERBS of a layer against each other and the static board; a violation no cut predicted is an
  `erbs_gap`, counted in the ERBS report line; a band that breaks a rule is drawn the sequential way (counted).
- **Octilinear: c1 built.** `octi.rs` on the ERBS, in Staepelaere's precedes order (`erbs::precedes`: a wire that
  bends at a cut's spoke tip comes after that cut's items between it and that end, one that bends on a stack arc after
  the inner members; `[drawing] octi_order` = sweep adds the sweep relation, see
  [first-draw-45.md](first-draw-45.md)). Any-angle stays the per-stretch fallback, priced by `any_angle`, never an
  open wire. c2 (Staepelaere's TransformLayer / StraightenLayer sweep proper) is not built; it is draw-absorb A4.
- **Branches**: a branch ends on its trunk's copper (`end_at`); trunks come first in the precedes order.

## 5. Widths and clearances (board rules are the authority)

The item width is the plan's width at that crossing (`Stretch::width_at_idx`, the necked `pass_w`); there is no width
rule of the drawing's own. Clearance between neighbours: `[capacity] mixed_clearance` (`pairwise` = KiCad's max of the
two nets' clearances; `conservative` = the largest clearance on the cut). End bounds: a pad max(pad, net clearance);
the outline the copper-to-edge rule (0 when that check is ignored: then the graded `ignored_rule` price); an own-net end
or junction its half width. A stretch never refuses a portal: an empty portal gets the deficit spread (§4.2 item 4).
Nominal clearance / even wire distribution (TopoR p. 237, Su & Dai EWD) is not built (D4).

## 10. Test patterns

Generator `harness/radii_patterns.py`; rules Default 0.25 mm / 0.20 mm, board minimum width = class width,
copper-to-edge 0.50, a PWR class 0.40 / 0.20; B.Cu closed by a rule area (one layer); each reference built at exact
radii and KiCad-DRC clean; `rules_assumed = board` (`harness/validity.py audit`). Run by engine/tests/topo_m3_patterns.rs
with `realise = "erbs"`.

1. **`three_diagonals`**: J1 three pads at 0.8 mm pitch to three pads of a 0.65 mm module row; the outer wires PWR
   0.4 mm, the middle 0.25 mm drawn last. Expected: three nested octilinear wires (vertical, 45 deg, vertical), no via,
   DRC 0.
2. **`nested_wraps`**: three wires wrap the top-right corner of a large foreign pad; net names make wire-id order the
   reverse of inside-out (catches "wraps ordered by stretch id"). Expected: concentric octagonal wraps at 0.325 / 0.85
   / 1.45 mm from the corner (C, B, A), no via, DRC 0.
3. **`distant_radius`** (Popov Figs. 5-6): `w1`, `w2` wrap pad A; `w3` passes above pads B, C, separated from A by edge
   B-C, but A's radius through `w1`, `w2` (1.625 mm) reaches past it; `w3` is drawn first. Expected: `w3` bows over A's
   stack at 1.625 mm, `w1`, `w2` nest under it, DRC 0.
4. **`shortcut_across`** (round i of [erbs.md](erbs.md), approved by the user 2026-11-17).

## 12. Decisions

- **D1** (open): curve-key order also in the planner's cut pricing (`cutmodel.rs item_order`)? Today the drawing only.
- **D2** (done): c1 (`octi.rs` in precedes order) built; c2 not built.
- **D3** (done): `realise` default `erbs` since 2026-11-18.
- **D4** (open): nominal clearance / even wire distribution is a new item, needs permission.
- **D5** (done): `erbs_gap` is counted in the ERBS report (`report.erbs_gap`), not folded into `drawing_loss`.

## 14. History: the gate-order solve (2026-11-13 .. 14, replaced)

The first ERBS solved per stretch for the gate positions on every cut in a guessed free-meeting order (symmetric
Gauss-Seidel, then a Newton interior-point solve with a tridiagonal Hessian, lazy gates by row generation, a sparse
order and a swap screen; Boyd & Vandenberghe 2004 §11.2-11.3; Dantzig, Fulkerson & Johnson 1954). Rejected: it had no
notion of side, zigzagged through fans of cuts (eprom stretch 2: 11.06 mm against a 9.15 mm band) and did not finish
the big boards in the 600 s limit (ladder at 8bfa82f: qmtech DRC 421 -> 580 with every stretch falling back). Kept
from that round: with `realise = "erbs"` a neighbour's planned crossing is its ERBS crossing, not its zero-width taut
crossing (`neighbour_bound`, nested_wraps B: the taut crossings of three wires round one corner all lie on the vertex,
see [first-draw-45.md](first-draw-45.md), planned crossing). Pad-exit legs inside the ERBS were measured and left off
(they moved the wire off the tips the radii gave the others): pad exits belong in the plan.

## 15. ERBS rebuilt as the funnel over a sleeve (2026-11-14, user decision)

The ERBS is Dayan's definition taken literally: the shortest path of the class among labelled points (spoke tips, arc
samples, grown features), found as the funnel through the reduced sleeve of the rough path in a Delaunay triangulation
(Hershberger & Snoeyink 1994; Efrat, Kobourov & Lubiw 2006 PDF p. 9; Popov & Popov 2012 PDF pp. 2-3). Arc samples: in
the octagonal norm the 8 vertices of the circumscribed octagon (a bend on a sample is a 45 degree bend, the arc length
equals the octagonal-norm arc); in the Euclidean norm a circumscribed polygon of `arc_step_deg` (22.5: at most 1.3 %
longer than the round arc). Steps, rules and check: [erbs.md](erbs.md).
