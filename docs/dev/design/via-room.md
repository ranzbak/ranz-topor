# via-room: one measure of a via's room, from plan to checker

Merged from four branch notes (cm1-room 2026-11-17, via-room-split 2026-12-01, plan-via-overlap 2026-12-03,
via-room-one = CB-2 2026-12-04). What a via's site costs in the plan and whether it has one at all is in
[via-sites.md](via-sites.md); moving a planned via is in [via-reloc-pack.md](via-reloc-pack.md).

## Rule

The rule numbers live in one place, `crate::vias`: `via_reach`, `via_need_copper`, `via_via_need`, `via_hole_need`,
`net_clear` (public; the margin is added once, by these functions). Every reader below takes its needs from there.
They are KiCad's Board Setup -> Constraints and custom rules, so none of them is an option; all are graded, no cutoff.
The checker (`check.rs`) is the reference.

### Static room (`pack::static_free`, `Nb::{Obs, Edge, Holes, NoVia}`)

One function gives the slack of a via centre against one static neighbour:
- `Obs`: signed free distance to another net's obstacle (`cutflow::signed_free`: inside an obstacle the room is minus
  its depth, so a maximin leads out of a pad), minus the static polygons' sagitta, minus the via reach, at the
  clearance. Custom clearance regions count, layer-bound ones too (`Projection::via_clear`, the checker's regime: per
  layer the last matching region replaces the clearance; a through via takes the largest over the obstacle's layers).
- `Holes`: KiCad `hole_to_hole` from the via's drill to every board drill, any net, the own net's too
  (`Projection::holes`, `vias::via_hole_need`, `Packer::via_hole_k`). `hole_clearance` is the via reach.
- `Edge`: `copper_edge_clearance` (`Projection::edge_dist`).
- `NoVia`: via keepouts.

Readers:
- plan: `pack::via_free_at` (site rooms, `Packer::site_room`, `cutflow::point_free`);
- relocation: `viaopt::gap_at` and `viaopt::deficit_cost_k`;
- drawing: `Drawer::point_room` / `Drawer::via_room`, with the via as its reach disc; drawn copper through
  `via_need_copper` / `via_via_need`, own-net drills included.

### Via cuts (CM1, `topo::viacut`, priced in `refine::CapModel`)

`[capacity] via_cuts` (default true since 2026-11-19; false = the model before CM1). A planned via is a feature of the
capacity test (Maley 1987 p. 32: an island of width d; p. 40: a critical cut runs from a feature to the closest point
of another feature; pp. 32-33: routable iff no critical cut is over-full). For every planned via (wire w, traversal k,
point V = the site the drawing tests first, `cutflow::via_point` / the end site; reach diameter d) on every layer:
- **Gap cuts through V.** Obstacles near V = those of the triangles sharing a vertex with V's triangle (the CDT
  neighbourhood, no distance constant), on that layer, plus the outline. For each, q = its closest point to V; the cut
  runs from q through V to the first obstacle the ray from V away from q meets (none: no cut). It is the union of the
  two collinear Maley cuts V-q and V-hit, so the via's exact place on the line cannot raise a false alarm.
  Near-parallel duplicates: the shorter kept.
- **Items**: the via (width d) and every other-net traversal in the neighbourhood on that layer whose taut segment
  (`Packer::taut`) crosses the cut, anywhere, through the disc included. Widths = pass widths (necks included); ends =
  the obstacles' bounds (`demand::Bound`; an own-net pad may be touched); need = `demand::need`.
- **Price**: over = need - length. A via-layer whose worst cut is over pays `overflow x (1 + over / pitch)` and counts
  1 in `CapModel::overfull` / violations (the loop's predicted errors, `optimise`'s via placement, compass
  `planner_overfull`). Costly, not failed. P4: an over-full via cut rips its via wire and its crossers (routed last
  first), history on the edges of the via's triangle.
- **Incremental**: the geometry per (triangle, net) is fixed for the model's life and cached (`GeoCache`); a slot per
  (via triangle, layer) with its own undo; a changed pass reprices the slots whose cuts it crosses (reverse index).

### Via-to-via cut (PAIR)

Two planned vias of other nets with nothing crossing between them keep the larger of their discs' clearance and
`hole_to_hole` (`viacut::disc_over`, `Packer::pair_hole_need`), priced in `Frame::via_over_each` when the crossers'
cut has no item. The own net keeps `hole_to_hole` (CB-2); the worse of the crossers' cut (`pair_over`) and the drill
term counts. A diff pair's two vias are no such pair (they stay coupled). Case: qm ADV_DDCSCL / ADV_DDCSDA, two forced
vias 0.37 mm apart.

### Relocation lanes

The relocation keeps the lane of the wires between two wires (`viaopt::lane_table` from `State::edge_order`): the
taut tracks alone lose the pass order (bh26 JS1_4 | JS1_9 | JS1_5). The drawing prices undrawn corridors, the
relocation taut tracks; both read their needs from `crate::vias`.

### Drawing: other wires' planned room

The via search prices a site that takes the planned room of a wire not drawn yet as a short (`via_search_room`,
`Drawer::via_room` -> `chord_room`). It reads the undrawn wires' packed chords of the via's own triangle and of the
triangles sharing a vertex with it (plan-via-overlap). Case: qm det s0, ADV_DDCSDA's via took R_EXT's planned site and
the search moved it onto ADV_HPD's corridor (HPD then necked to 0.09 mm and still violated). `viol_kind`: touching
copper (gap <= 0) is a short, as KiCad's `shorting_items`.

### Plan report: overlap with other planned vias

`Frame::pair_room` = the room the other nets' planned vias (`vpts`) leave a via at its point: per such via
`d/2 - (need - |pq|)`, need = the larger of the two reach discs plus clearance, or the drills' `hole_to_hole`
(`pair_hole_need`, the same terms as `disc_over`). Partners come from a memoised per-triangle set within the largest
pair distance (`Frame::near_tris`), not only the vertex star. Own net and diff-pair partners exempt. It enters
`via_report`'s `deficit` (plan.json) and, through it, the graded no-site depth
([via-sites.md](via-sites.md#graded-no-site-depth)). It prices nothing else.

### Violation class `pad_exit` (`route::violation_class`, `route::exit_pins`)

`pad_exit` only against a neighbour pin of the connection's terminal pad: same footprint, centre within 1.5 x that
pad's nearest same-footprint pitch (row and diagonal neighbours, BGA too). Any other pad of the part is `static` /
`foreign_copper`. Case: wiccon RST vs U1.15 / U1.20 (13-15 mm from U1.1) was hidden as pad_exit.

## Tried and rejected

- Via discs in the edge NEED lists (via-room r3): moved the whole qm topology, +32 DRC, 4x RAM.
- `pair_room` in the site test (`rank`, end site, `nosite` count, with `reserve_sites`; plan-via-overlap v1): qm DRC
  70 -> 78, shorts 3 -> 9; the binary no-site count saturates for vias already without a site in pin gaps.
- The PAIR term reaching partners beyond the vertex star (v2, commit df317bca): qm DRC 70 -> 102, 182/325 wires
  changed; the new shorts were no-site pin-field vias, not pairs. Parked until the pin-field via drawing is fixed.
- A one-scan `viaopt::rule_gaps` iterator and a `Packer::via_via` memo (CB-2 plan): not built. The shared
  `static_free` already makes gap and price one measure; `via_via_need` is O(1).
- Candidate patterns for plan-via-overlap (harness/vpo_patterns.py at df317bca): route with 0 DRC on main too, so they
  do not discriminate; not proposed.

## Known gaps

- Not built (deferred by the lead 2026-12-04): a drawing price for other wires' planned via *sites* (only their
  corridors are priced), and the report line "off-plan vias that take planned room".
- `Nb::Holes` lacks `hole_clearance` from the via's copper to a foreign drill (NPTH; needs the hole's net in
  `pr.holes`): ignored test `the_plan_keeps_hole_clearance_to_a_foreign_drill` (draw.rs).
- `draw_steps.rs` keeps its own margin-inside-`max` copy of the clearance (equal at margin 0).
- `pair_room` partners are planned via points, not drawn vias; the drawing ring covers the vertex star only.

## Literature

- Maley 1987 pp. 32-33, p. 40 (a via is a feature in the cut; critical cuts).
- Dayan & Dai 1991, UCSC-CRL-91-40 §6 p. 6 (other nets' vias are obstacles of a net's movable points).
- Dayan & Dai 1993 p. 13 (a via without room is a violation); Luzin, Popov & Popov 2013 p. 133 (graded S = Σ kᵢxᵢ).
- Polubasov 2001 p. 4 (a layer change lies between its two crossings).
- KiCad Board Setup -> Constraints (clearance, hole clearance, hole to hole).

## Tests

- `viacut.rs` units: via in a 1.0 mm pad gap with a foreign track through it -> over 0.45 mm (by hand); via out of
  the gap, foreign wire on the other layer, same-net crosser, band through the disc in open space, wide gap -> 0.
- `engine/tests/topo_cm1_room.rs`: CM1 fixture; via-pair cut keeps `hole_to_hole`; `via_report` deficit =
  `clamp(need - |pq|, 0, d)` for two planned vias, copper or hole term.
- `engine/tests/topo_via_room.rs`: hole_to_hole, hole clearance, edge, layer-bound region; `disc_over_*`.
- viaopt units: a board drill, a clearance region, the lane (`a_via_keeps_the_lane...`),
  `the_relocation_price_grows_with_the_depth_in_a_pad` (CB-2: price and gap are one measure inside a pad).
- draw.rs units: `one_site_one_room` (plan room = relocation gap = drawing room = checker), `chord_room` sees an
  undrawn wire's chord in a vertex-star triangle, `viol_kind`.
- `route.rs`: violation_class table (neighbour pin, diagonal, far pin, other part).
- Approved patterns that must stay green: cross_via_squeezed, via_pair_room (fixtures in engine/tests/fixtures/xvs/),
  via_band_side ([via-band-side.md](via-band-side.md#4-tests)).
