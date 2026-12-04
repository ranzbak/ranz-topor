# via-room-one (CB-2): one via-room owner for plan, relocation and drawing

Branch `via-room-one` off main 16361146. Phase 1 = this note; no code before the lead's reply.
Findings re-located on 16361146 (code-health parts DU, DR, RB, PL; tree 9bc76989 then).

## 1. Each finding today
| id | today (file:line) | state |
|---|---|---|
| DU-1 / RB-5 / DR-3.1 disc | `draw.rs:2286 via_room`, `:2297 chord_room`, `:2467 point_room` take the copper `d`; callers `draw.rs:2729` (search), `:3061`, `:3066` (force), `planes.rs:429`, `:941` (plane stubs) pass `sz.d`. `via_plan_price` (`:2613`, `:2742`) and `via_pair_price` (`:2422`) already use the reach. | open. `via_room_copper` is now `point_room` (CH-12). `core.rs via_set_key` was deleted by FF-2 (RB-4), so that part is moot. |
| DR-3.2 lanes | drawing: nominal chords of the vertex star (`chord_room`) and taut + nominal chords (`via_plan_price_in` `:2377`); relocation: taut + `lane_table` (`viaopt.rs:356`). | open, **kept on purpose**: the drawing prices undrawn corridors, the relocation prices taut tracks. Both read their needs from the owner. Merging the two geometries belongs to 3-VR, not here. |
| DR-3.3 planned sites | `via_site_price` and its gate were deleted with `via_shift_mm` (c65ea5d7, D5). `draw.rs` reads `self.via_site` only for the wire's own via (`:2585`, `:2882`). | **worse than reported**: no drawing price sees another wire's planned via. An earlier wire's searched or forced via can take a later wire's site (the plan-via-overlap R_EXT / DDCSDA case). |
| DR-3.4, own-net drills | `point_room` skips every own-net entity (`draw.rs:2475`), so the price has no hole_to_hole to own-net drills or drawn vias. The checker has it (`check.rs:740`, before `is_exempt`). | open |
| new: regions | `point_room` has no clearance regions; the plan side has them (`state.rs:482 via_clear`). | open |
| new: sag | the drawing grows static polygons by `ob.sag`; `pack.rs:339 via_free_at` and `viaopt` measure the bare polygon, which lies inside the copper by its sagitta. | open: the plan is optimistic by `sag` |
| PL-1 / DU-3 | `viaopt.rs:420 gap_at` and `:511 deficit_cost_k`. They still differ: `signed_free` vs `dist_poly` (`:524`), holes at size 0 vs k, TW6 D pair need only in `gap_at`, soft pair term only in the deficit. The maximin gate is at `:932` (opt-in `[vias] pair_room`). | open |
| DU-2 | no `no_via` in `viaopt` (grep: only `pack.rs:353`, `board.rs:1248`) | open |
| DU-4 + 3-E (b) | own net skipped at `refine.rs:1007` (`pair_room`, report only), `:1845` (via cuts), `viacut.rs:315` (`disc_over` returns `None`) | open (qm MAX_I2S0, two own-net vias 0.34 mm apart) |
| 3-E (c) | `refine.rs:1859` `pair_over(..).or_else(disc)`: when `pair_over` prices the cut, the hole_to_hole term is lost | open |
| DU-7 | five via-to-via forms remain: `vias::via_via_need` (relocation), `disc_over` + `pair_hole_need` (plan), `via_pair_price` (own wire), `reserve_sites`, and none in the drawing. `draw::via_site_price` is gone. | open, one form fewer |
| DU-8 | `draw_steps.rs:20` closure copies the private `vias::net_clear` and puts the margin inside `max` | open (equal at margin 0) |
| DU-6 rest (via-room B) | `layers.rs:689`, `:731` copper-only `free_radius >= via_site_r`; feeds the `vias_no_site` report only | open, copper-neutral |
| RCA2 fix 1 (ROOT-1) | `[vias] site_price` off (`model.rs`), `[factors] via_site_social` 0: the plan keeps vias with no site (`init.rs:466`, `layers.rs:1352`) | the levers exist, both opt-in |

Ladder rules: qm HDMI_TX 0.45/0.3 vias and bh26 USB_2.0 0.4/0.25 vias are hole-dominated (reach − d/2 = 48 µm and 25 µm). All other classes, and esp, are copper-dominated. So the disc fix moves diff-pair vias only. Own-net hole_to_hole binds on every board (qm 0.8/0.4: 0.65 mm centre to centre).

## 2. The owner
- **Rule numbers**: `crate::vias`, the only formulas: `via_reach`, `via_need_copper`, `via_via_need`, `via_hole_need`. Change: `net_clear` becomes `pub`, and the `draw_steps.rs` closure is deleted. The margin is added once, by these fns.
- **Static slack, one fn** (new, `topo/pack.rs`):
  `pub(super) fn static_slack(pr: &Projection, q: Vec2, nb: Nb, net: i32, s: f64, rv: f64, hk: f64) -> f64`.
  It returns the slack in nm (≥ 0: the rule holds) against one neighbour `Nb::{Obs(o), Hole(h), Edge, NoVia(k)}`:
  - `Obs`: `signed_free − sag − rv − via_clear` (regions included).
  - `Hole`: hole_to_hole to any net's drill, plus hole_clearance to a foreign drill (`pr.holes` gets the net).
  - `Edge`: the edge clearance.
  - `NoVia`: the keepout.
- **Three scans call it.** Each keeps its own neighbour lookup:
  - plan: `via_free_at` over all obstacles (site rooms, `point_free`, M3).
  - relocation: one scan, `viaopt::rule_gaps(cx, tracks, near, sites, me, net, k, kt, p) -> impl Iterator<(gap, fixed)>`. `gap_at` takes its minimum, `deficit_cost_k` prices it; static terms through `static_slack`.
  - drawing: `Drawer::via_room(w, k, p, sz: ViaSize)` / `point_room(p, sz, net)`. Static entities `id < n_obs` go through `static_slack`; drawn copper through `via_need_copper` / `via_via_need`, own-net drills included (`Ent` gets the via drill).
- **Via-to-via, one form**: `Packer::via_via(na, nb) -> f64` = `via_via_need` on the first sizes, kept in a memo per net pair. It is read by `disc_over` (own net keeps hole_to_hole; diff-pair partners still skip) and by `refine` `pair_room` and the via cuts. The relocation `via_via` closure calls it too. The drawing search adds a term in `via_plan_price_in`: the planned sites (`self.via_site`) of undrawn other wires, depth `via_via_need(net, sz, o.net, first(o)) − dist`, graded like the corridor term.
- **Callers**: plan (P2 site_own / P3 site_amount / P4 rank + cuts), relocation (`draw_steps::relocate_plan_vias`), drawing (`via_planned`, `via_search`, `via_fallback`, plane stubs, never drop through `place_vias`).

## 3. Plan room = drawing room: the tests (failing first, all on main)
1. `one_site_one_room` (draw.rs test module, hand-built model).
   - Neighbours: a round foreign SMD pad (sag > 0) under a clearance region, a foreign PTH, an own-net PTH, an NPTH, a no-via keepout, the edge.
   - Vias: 0.45/0.3 (hole-dominated) and 0.8/0.4.
   - Sites: on rays through each neighbour.
   - Asserts: `via_free_at − rv` = relocation static gap = `point_room` (± 1 nm). `check_ok(via at q)` equals `slack ≥ 0` wherever |slack| > 2 µm.
   - Main fails on the disc, regions, sag, own-net drill and keepout.
2. `relocation_refuses_a_no_via_keepout` (DU-2).
3. `disc_over_is_graded_and_own_net_keeps_hole_to_hole`: this rewrites `topo_via_room::disc_over_is_graded_and_own_net_free`. Plus `pair_cut_keeps_hole_to_hole_when_the_cut_is_over` (3-E c).
4. `gap_and_deficit_agree`: a fuzz over 200 small neighbourhoods. `gap < 0 ⇔ fixed + rule deficit > 0`, soft pair term apart.
5. `search_prices_a_later_wires_planned_site` (DR-3.3): two wires. On main the first drawn wire takes the second wire's site.
6. `a_drawn_via_prices_own_net_hole_to_hole`.

Each fix gets its mutant. "Judged by": topo_via_room, topo_cm1_room, check_via_holes, topo_tw6*, diffpair_via_disc, topo_d6a, topo_via_band_side, the viaopt tests, plus `harness/via_patterns.py`, the plan-via-overlap control arm and cross_via_squeezed. Graded, never refused: legality stays the checker's. The `:932` maximin gate becomes a price inside `rule_gaps`.

## 4. Order, A/B, budget
- **S1 moves**: these must leave the copper as it is.
  - `static_slack` extracted (sag, regions and keepout not yet read).
  - `rule_gaps` with today's per-side differences as explicit flags.
  - `pub net_clear`.
  - layers.rs uses the packer site room.
  - Check: copper hash = main on qm, esp and bh26, det s0. bh26 is the qmtech PCB under the BornHack-2026 rules.
- **S2 logic**, one commit per row (DU-1, regions/sag/keepout/own-net, DU-3, DU-4 + 3-E c, DR-3.3/DU-7). A/B against the cached main 16361146 (qm 97/15/239, esp 17/6/64, bh26 65/15/235). Measured by:
  - ladder_diff `--json` and drc_digest per type;
  - `sited.py` (0 via_site/forced_via on plan-sited vias);
  - shorts + crossings totals with diff pairs counted apart;
  - `planned_sites_missed`;
  - every changed connection judged in context.
  - No monotone gate.
- **S3, RCA2 fix 1**: arm `[vias] site_price = "graded"` on the S2 tip, existing code. Check the ROOT-1 vias (MAX_SCLK, MAX_I2S0, ADV_AVDD, ADV_SCL, pattern 6). A defaults flip is the lead's/user's call, and then needs every test binary (rule 14c). Looking along the path for the nearest site is new search work → CB-3.
- **Budget**: Hetzner ≤ EUR 1.5, about 2 Opus rounds plus 1 verifier.
  - Runs: S1 3 units, local slot (det s0, qm-size boards are allowed); S2 3 units and S3 3 units on the VM, so 6 VM units.
  - Base: cached, no runs.

## 5. Other via branches
- **Land CB-2 on main first**; re-port the others afterwards, as CB-4 did.
- **via-room (3-VR, 22bebf34, 13 commits, 196 behind)**: its defaults are already off. Its r3 RCA blames the drawing for not realising the denser plan, which is the mismatch CB-2 removes. Porting now means conflicts across the split core/state/refine/layers/planes for no copper change (≈ 1 round). After CB-2:
  - re-try A (`pass_v` discs in the need lists) fresh on main;
  - B is done here (layers.rs);
  - C/D (stub via size) belong with POUR-PAD-VIA.
- **VIA-CLAIM (via-class-a, DON'T MERGE, 21 commits, 198 behind)**: its blocking finding (the claim ledger and the via-pair cut disagree on hole_to_hole) is exactly a second owner. If revived, its claim test calls `Packer::via_via` + `static_slack`. Porting now: ≥ 1-2 rounds, with 2 broken main tests.
- **3-E**: (b) and (c) are in S2. (a) the M13 `lane_table` fixture stays in 3-E (the lane term passes through `rule_gaps` unchanged). (d) the esp TOP_GND island is a pour issue.

## 6. What CB-4's re-try gets
CB-4 found two problems: wires drawn into room that the plan freed, and drawn wires pushed by unplanned vias. CB-2 gives it:
1. One room number per site, from plan to checker, so its whole-wire pinch test reads the via discs the drawing will place.
2. Searched and forced vias priced against undrawn wires' planned sites and corridors. This is the "unplanned via pushes" mechanism.
3. A copper-neutral run-report line: vias planned / searched / forced, and of those off-plan, how many take planned room (`via_plan_price > 0` at the drawn site). This is CB-4's attribution.

The gate: CB-4 re-runs its `exit_taut = true` arm (3 units, its budget) on CB-2's main. The cached arm runs (qm 115, esp 38, bh26 132) are the comparison.

## 7. As built (2026-12-04; user: "the code needs to be clean", CB-2 = unification only)
- **Built**: `pack::static_free` + `Nb::{Obs, Edge, Holes, NoVia}` (the plan's `via_free_at`, the relocation's `gap_at` / `deficit_cost_k`, the drawing's `point_room`; sagitta included), `vias::net_clear` shared, drawing via room by the reach disc and `via_via_need` (own-net drills too), own-net hole_to_hole in the plan's via-to-via cut and site room (`ViaGeom::wires` holds the own net's wires), the worse of cut and drills counts (3-E c). layers.rs: the copper-only site count is deleted (no reader), not switched to the packer room.
- **Not as planned**: `rule_gaps` one-scan iterator not built (the shared `static_free` makes gap and price one measure; a merge is not bit-identical, float order); no `Packer::via_via` memo (`via_via_need` is O(1)); DU-8 margin-inside-max left (equal at margin 0).
- **Deferred to after the cleanup (lead 2026-12-04, not built)**: DR-3.3 drawing price for other wires' planned sites and the off-plan-room report line (section 6 items 2 and 3); S3 `site_price = "graded"` arm; `Nb::Holes` lacks `hole_clearance` from the via's copper to a foreign drill (NPTH; needs the hole's net in `pr.holes`), ignored test `the_plan_keeps_hole_clearance_to_a_foreign_drill`.

## Literature
- Maley 1987 pp. 32-33 (a via is a feature in the cut).
- Dayan & Dai 1991, UCSC-CRL-91-40 §6-7 p. 6 (other nets' vias are obstacles of each net's movable points).
- Polubasov 2001 p. 4 (a via lies in the interval between its events).
- KiCad Board Setup → Constraints (clearance, hole clearance, hole to hole; the checker `check.rs:704-830` is the reference).
