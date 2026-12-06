# thick-layer: wide traces among thin crossers (priority weight, planned via room, free crossings)

Branch thick-layer, merged 2026-11-23 (a4bad429), every new option off by default (copper at defaults = main on eprom,
wiccon, esp, qmtech). Built: M1, M3 and the P2 free-crossing price. Removed: the one-side pair move. **Not built:**
M2's re-attach and group candidates, M4 stacking, M5 via windows (kept below as a short plan). Code: `topo/layers.rs`
(`Omega`, `LayerCost`), `topo/refine.rs` (`shifted_lanes_of`, `neighbour_stop_of`, end sites), `topo/viaopt.rs`,
`topo/state.rs` (`free_crossing`). Tests: `engine/tests/topo_thick_layer.rs` (fixtures `thick_dive_grouping`,
`wide_one_side`, `four_layer`). Measuring tool: the plan of the drawn row in `plan.json.gz` (`[output] plan_report`).

## Problem
qmtech VIN5V F3.2-F1.2 (1.0 mm, via 0.9/0.5) was planned with 4 vias: its crossers alternate F F F F | B | F F | B B B
along it. Via 4 had no real site, so the drawing put it against U404 and ran B.Cu over three SD signals; the plan
predicted 0 errors. The pattern `thick_dive_grouping` (PROPOSED) reproduces it. User 2026-11-22:
- wide traces have higher priority: they go first, and moving them or changing their layer costs more;
- they are not locked: they may be shoved or change layer when the whole board gains;
- the planner should not stack F and B traces in the same place unless they form a solid block (always on 2 signal
  layers);
- bundles make the free space navigable.
Both outcomes the user named must come from one priced search, not a rule: (a) the thin crossers grouped by layer and
the wide trace weaving once per group; (b) the wide trace on one side and the signals on the other.

## M1: priority weight of a wire's own vias (`[vias] priority_weight` = [a_w, a_t], default [0, 0])
ω(w) = 1 + a_w · max(0, w / w_def - 1) + a_t (the a_t term only when wider than the Default netclass width w_def);
ω >= 1, smooth. It multiplies only the plain via price of that wire's own vias, wherever a via is priced (the one via
price `weight.via x ω`, [insert-price-one.md](insert-price-one.md)): the P3 domain-graph via edges, the N-layer
transitions, the refinement, the search, every keep and the final pick. Power, diff-pair, BGA and via-site prices stay
as they are; a crosser's via keeps ω = 1; the table's `vias` count stays a count (TopoR 6.3 manual p. 73).
Why the outcomes follow: the global layering (exact for 2 layers; Polubasov 2001, 2010 «Оптимизация расслоения") trades
2ω for one dive of the wide trace against 2 per thin crosser that dives instead; with one crosser the crosser dives
(b), with k >= ω same-layer crossers grouped one wide dive is cheaper (a). Moving a wide trace sideways is already
dearer (the `length` factor scales with width + clearance). Literature prices all vias the same (TopoR manual p. 73,
p. 57; Dayan & Dai 1993 p. 6, one via cost Kv); a per-wire weight is our graded extension. Off by default: on the test
boards [1, 0.5] moved the signals' vias into crowded fan-outs. Tests `omega_formula`,
`thick_dive_grouping_wide_keeps_its_layer`, `four_layer_wide_keeps_its_layer[_through_the_variant_pick]`.

## M3: a planned via's room against the planned crossers (`[vias] site_planned`, default false)
Before, a via site was tested against static room only; CM1's gap cuts start at static features, so on
`thick_dive_grouping` they ran parallel to the crossers and never counted them (S1 diagnosis: P planned with 3 vias,
every via `site: true`, predicted 0, drawn 2 shorts; the end site was chosen on the pass-point polyline, where two
crossings are ~1 mm apart, while on the taut lines the drawing realises the gap left 0.5 mm for a 0.9 mm via).
With `site_planned` the site test also counts the other nets' planned lanes (taut segment ± (w/2 + s), every layer:
a through via blocks all) and measures the gap between the two crossers that bound the via event at their taut
positions. No room = a via without a site, priced by the graded deficit, not refused.
- `[vias] site_slack` (default 1.0): a crosser that can still shift inside its passage is not a wall. The shift is
  measured per pass (its span on its edge, cut at its planned neighbours there); the room is that of the crosser's
  allowed position farthest from the via. The drawing uses the same model (`shifted_lanes_of`, `neighbour_stop_of`;
  `viaopt::relocate_vias`; `Drawer::via_pair_price` counts only crossers whose taut track runs between the two vias),
  so predicted = drawn; ERBS then bends the crossers round the placed vias.
- `[vias] site_window` = `"farthest"` (default) | `"taut"`: where the room between two crossers ends. "taut" keeps a
  site on the window's side of the crossers' taut tracks (crossers only bend away), because ERBS takes a via's side
  of a crosser from the geometry and does not bend a crosser past a via sited beyond its taut crossing; on qmtech
  "farthest" let the relocation move ~50 vias by up to 5 mm (DRC 113 -> 139). The DRC count rose with either value on
  the test boards.
- `[vias] site_lanes` (default false, only with `site_planned`): also a via with whole triangles of its trace to itself
  is measured against the planned lanes around it. Off: it predicts vias without room that the drawing does place.
- Off by default: on the test boards M3 predicts no room where the drawing makes room by moving a thin trace aside.
- `thick_dive_grouping_predicts_what_it_draws` is ignored since FF-2 (2026-12-04): it was held only by the deleted
  kept-vias repair; at defaults P draws 2 shorts the plan does not predict (plan-side owner: CB-2,
  [via-room.md](via-room.md)).
RCA (r4): an esp "flip" (58 -> 72 predicted violations) was two different runs, not a keep bug: site_planned and ω
change the pre-loop plan (166 vs 82 at the loop's start), and one loop cycle could not reach the off plan's 58.

## P2 crossing price of a layer-free connection (`[search] free_crossing`, default 1)
P2 prices every different-net crossing at a flat `crossing` price (20 mm) for the via it generally costs one of the
two wires. A connection whose two pads are both drilled pays no via when it crosses: it takes the layer the other wire
does not use. So its crossing price is multiplied by `free_crossing` (0..1) when the connection is layer-free and the
crossing leaves it a free layer (`cross_pin` = Free). A crossing that pins it (Via, Unlayerable) keeps the full price
plus the forced-layer price. Graded by the path's own pin state; any crosser width. Target `wide_one_side`: 86.00 mm
with no detour at 0, 91.41 mm at 1 (tests `wide_one_side_free_crossing`, `wide_one_side_full_crossing_detours`).
Risk: a crossing of many undecided wires stays Free in the search while the layering may need a via later.
Literature: SURF (Dayan & Dai, UCSC-CRL-93-04, summarised in docs/topology/13-vias-and-layers.md section 2) prices a
conflict by what resolving it costs, which is no via for a net that may take either layer (`free_crossing = 0`); the
graded value in between is our own. No page citation; the default stays 1 until the det s0 A/B per connection.

## Removed
The one-side pair move (`[vias] pair_one_side`, `pair_hold`: a wire's whole stretch held to its end layer, all its
crossers re-laid, the hold priced `pair_hold` via prices x ω per event off that layer): off by default, never promoted,
removed FF-1c 2026-12-03.

## Not built (plan)
- **M2 moves** (Luzin 2015 pp. 9-10, fig. 21c: "cannot be achieved by rerouting individual wires"; Luzin, Popov &
  Popov 2013 pp. 134-135): in `pair_move` also offer the obstructing tree branches re-attached together (LPP 2013 p. 134
  fig. 2: a wire detached and joined to another, a branch point); a group candidate for a wire with >= 2 layer changes
  (re-lay each run of crossers between two dives to cross inside the neighbouring same-layer group, ordered by ω x vias
  saved). Kept by the board's evaluation like every move. The pattern-move slot they were to use is removed
  ([tw7-moves.md](tw7-moves.md)).
- **M4 stacking**: F and B lanes overlapping in plan view block every through via there (and every crossing on 2
  signal layers). Per edge with passes on >= 2 signal layers: need_∪ = the edge's passes packed as one row
  (`State::edge_need`); overlap o = clamp(need_∪ - len, 0, min per-layer need); price k_stack x o x ℓ x share (ℓ =
  the stack's depth along the wires, share = occupied signal layers / signal layers; planes never count). A per-edge
  slot of the CapModel like `via_squeeze`, factor `stacking`. Closest TopoR precedent: Polubasov 2010 fig. 4 (crossing
  a stretch that carries a via is priced). Nothing found on stacking in the TopoR manual or the 5.0 help.
- **M5 via windows**: per planned via interval n_win = its triangles with an M3 site; price k_win / (1 + n_win). The
  layer-blind packing of M4 keeps the F and B bands side by side; the gap between them is the window. Polubasov 2010
  names «вклинивание между участками других проводников» (wedging between other wires' sections) as a factor; Duncan,
  Efrat, Kobourov & Wenk 2001 pp. 2, 4 spread for maximum separation, the opposite; we bundle (user, bundles
  tight-packed).
- Proposed patterns (PNG + text for the user first, not in the suite): `thick_dive_grouping` (P with 1 via at a real
  site, KiCad DRC 0), `wide_one_side` (S1-S5 on B.Cu straight, P straight on F.Cu with 0 vias, S6 dives under P; tests
  M1 alone), `bus_side_by_side` (two 4-wire buses side by side with one via window; tests M4 + M5).
