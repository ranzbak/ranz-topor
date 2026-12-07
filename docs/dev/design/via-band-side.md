# via-band-side: a via keeps the plan's side of every track (draw-loss-shorts M1)

Built on draw-loss-shorts (2026-11-27/28, rounds r1-r8); D replaced by keep-legal-vias (2026-12-05). Status: B, C, E
and the drawing's via size / search rules are built and on by default; F not built. Pattern `via_band_side` is
APPROVED (user, 2026-11-27: "via_band_side.png is a good pattern, lets go and fix the engine so it can handle it").
Evidence: `scratch/agent-wt/reports/draw-loss-shorts-rca-20261127-1139.md`.

## 1. Problem

Three of the four drawing-loss connections of main 316e86ef (det s0: esp IO9_BOOT, qm /rtc-spi/vbat, qm ADV_BGVDD;
9 of 11 KiCad items) are one family: a via of wire Y stands where a neighbour X's track runs or will run. The plan has
a side for X (the triangulation order puts X on one side of Y's via); the drawing lost it in three places:
- **ERBS** (esp IO9 vs the +3V3 via; qm VIN5V vs the vbat via): X's band ran through the via disc, the via was classed
  "through" (no side, no obstacle, violation predicted), and nothing pushed X to the planned side.
- **Octilinear redraw** of a kept band (qm VIN5V vs vbat): only triangulation edges were sleeve walls, so the DP took
  the geometric side.
- **Failed-wire release** (qm MAX_I2S0 vs BGVDD): a failed wire uncommitted all its ids, vias included; a later wire was
  drawn through the via's site, and never drop then forced a via onto it.

Upstream, the plan's relocation (maximin gap) moved vias onto a neighbour's band whose far side had no room (vbat's
via 3.8 mm to gap -0.284 from -0.444), and the drawing's own via placement moved the +3V3 via 72 µm into a cut.

Not an ERBS fault: the BGVDD "unrecorded wrap" compared the obstacle band (`band`, 0.400 mm from the via) instead of
the drawn centreline (`pts`, 0.683 mm, rule 0.675). Unit test: a band round a via keeps `pts` >= r + clearance + w/2.

## 2. Literature

- Dayan 1997 (PDF p. 29): vias are end points of rubber bands, so every wire has a side of every via; PDF pp. 60-61,
  Fig. 31: via relocation only when it keeps the topology.
- Su & Dai 1997 (PDF pp. 2-3): moving a via makes the obstructing branches flex round it, never cross; p. 6 Eq. 12:
  via moves are local.
- TopoR 6.3 manual p. 65, p. 105, p. 239: FreeStyle redraws shapes, keeps the topology; p. 179 "Shift vias" is metric.

So the side is part of the plan and the drawing realises it. A deficit is priced (costly, not failed), but never flips
a side.

## 3. Design

**Side of a via** (used by B and C; no stored map): the side of the via's **centre** relative to X's band. A band
through a disc runs as a chord between two of its vertices and wraps both with opposite labels, so the wrap label is
no side (r2: on esp the inside label pushed the USB pair across IO8_SCL's pad exit). A centre on the band has no side:
ERBS (`via_side_of`) keeps such a via "through" when the centre is within 1 µm (`DEEP`); C puts no wall at a via whose
disc the taut path runs through. The planned rule 3 (triangle order when the band passes over the centre) is not built.

### B. ERBS: a through via becomes a sided obstacle

`[drawing] via_band_side` (default true; with C). In `erbs.rs`, a via that the band runs through, or wraps on its
inside, gets its centre's side instead of a `through` entry; its grown points carry the side with `Detour::Auto`, so
the band is pushed to the full rule on the plan side and its outer neighbours follow through the cut and gate
machinery. The cuts at its vertices take the via's side at the via end only (far end keeps its label; tips keep the
ordinary spoke detour). An over-full cut stays priced and predicted. Pads and junctions keep the old rule.

### C. Octilinear redraw: a via is a sleeve wall

`octi.rs` `via_side_walls`: per foreign live via within its clearance plus two pitches of the taut path, a wall from
its centre away from the path, marched in 20 µm steps while inside the strip (at most `VIA_WALL_MAX`), short of any
taut crossing. A leg crossing a wall is rejected like a crossed triangulation wall; the DP's clearance test is
unchanged; the forced DP gets the same walls. The taut any-angle segments stay available, so a run always has a chain.

### D. A failed wire keeps its legal vias

keep-legal-vias (2026-12-05, root-causes action 8; lead: the plan owns the via point). A wire whose main-pass drawing
fails keeps the vias placed at the plan's site (rung `planned`); never drop draws the wire once on them by force. Its
searched or forced vias go with the failed drawing and are placed again. A kept via is a live via of a wire not drawn
yet, so never drop meets its walls (DR-6, `run_ladder`): a forced attempt across such a wall is priced as a short, never
legal and never a hard refusal. No via is left in the copper without its drawn wire (`Drawer::orphan_vias`).

Forced vias (r7/r8, `force_sites`, `class_short_gives_way`, `force_site_key`): the wire's own terminal centre is a
forced site when the interval holds it; an in-class forced site that shorts gives way to a legal site out of the
class, else to the forced site with no short. With `via_search_room` a forced site in an undrawn wire's planned room
pays that room as a short (`core::room_short`). Sizes whose drill does not carry the trace may be tried by force at
`x + x²`, `x = (w - π drill) / w`, reported per net as `SHRINK_NOT_CARRYING`.

### E. Relocation prices the deficit (graded, very high); no hard refusal

`[vias] relocate_cost` = "graded" (default) | "maximin". `viaopt::deficit_cost`: per rule neighbour n (other nets'
obstacles, the edge, other nets' wires, other vias) its deficit priced `P(d) = (d/c)² + d/c`, plus for a pushed wire
the part of the push its own far side cannot take (`beyond_n`), in units of one violation of depth c. Rules on top:
- a coupled diff pair's envelope wire (`ViaCtx::pair_net`) is kept one more clearance away (r8: the drawn pair leaves
  the taut envelope at bends and pad ends; bh26 ADV_CEC);
- a site is priced at its cheapest via size (`cheapest_size`, r2), as the drawing places the first size that fits;
- a fixed deficit (another net's pad or obstacle, the edge, another via, a pushed wire's far side) is a short:
  `short_ramp`, `S (1 - exp(-d / 3 µm))` once per via, `S = P(2 rv + c)` (the plan's no-site step at a deficit of
  `d + s`, layers.rs `site_amount`, in E's units). A wire's own deficit stays graded only.

A lower price wins; at an equal price, the maximin (ties: least potential). Every site may be tried: with the maximin
gate on top, the esp IO9_BOOT short came back. The relocation's later price terms (packing, room, length) are in
[via-reloc-pack.md](via-reloc-pack.md).

### Drawing: via size and search by planned room

- `[drawing] via_size_room` (default true, r2): of the sizes that keep every rule at the plan's site, the first whose
  disc keeps the undrawn wires' planned corridors free (`via_plan_price` 0), else the one taking the least.
- `[drawing] via_search_room` (default true, r3): when the plan's site is not free, a searched site taking another
  wire's planned chord pays the short price ramped in its room deficit (`search_short_price`), and the search goes on
  to smaller sizes while its best site takes planned room.
- `[drawing] via_reach_short` (default true, r4): the reach of a searched site over another net's drawn copper (copper
  on copper) is priced the same way (`search_short_room`: one short per site, the deeper of room and reach).
- `[drawing] via_shrink_price` (default 0.25, r5; power via rule: the net class via is the default): a smaller size
  pays `k x planned_room x d_class x (x + x²)`, `x = (d_class - d) / d_class`; it keeps `π x drill >= trace width`
  (`carrying_sizes`). Every shrunk via is listed per net (`shrunk_vias_line`).

### F. The drawing's own via placement uses E's price

Not built: IO9_BOOT is clean with E on; F would need its own RCA.

## 4. Tests

| test | kind | proves |
|---|---|---|
| `test_via_band_side_disc_height` (tests/test_drc_patterns_e2e.py, harness/dls_patterns.py) | e2e pattern | S bends round A's via on the plan side, Q makes room, 1 via, DRC 0; pinned to `[capacity] via_disc_height = "on"` (the pattern tests the disc model, not B-E) |
| `test_via_band_side_defaults` (same file) | strict xfail | at the defaults (disc height off) the plan puts A's via beside S's pad; passes once the disc height is on by default |
| `erbs_via_through_the_band_keeps_the_plan_side`, `erbs_via_chord_wraps_take_the_centre_side` (radii.rs) | unit | B: sided via, centreline keeps r + clearance + w/2; the centre's side |
| `octilinear_keeps_the_side_of_a_foreign_via` (exact.rs) | unit | C walls |
| `deficit_price_is_graded_and_convex`, `site_price_is_the_cheapest_via_size` (viaopt.rs) | unit | E |
| `engine/tests/topo_via_band_side.rs` | integration | `a_failed_wire_keeps_its_legal_via`, `a_wire_the_hook_fails_keeps_its_legal_via`; no orphan via |
| `thick_dive_grouping_wide_keeps_its_layer` | integration | a via whose centre lies on the band has no side |

## 5. Measurement (r2, det s0, vs main 316e86ef)

esp drc_new 15 -> 22, shorts 1 -> 0, crossings 1 -> 0, Cleanup emulation 60 -> 0 items; qm drc_new 146 -> 135, shorts
17 -> 4, Cleanup 180 -> 144; wiccon / eprom 0 / 0. Targets (qm vbat, qm BGVDD short, esp IO9_BOOT) clean. With E off:
esp 35 / 9 shorts and the qm vbat short back, so E stays on. The remaining new detours (qm JS1_6, U7-PVSS, ADV_AVDD)
follow the plan's own homotopy. qm runtime cpu 256 -> 300 s (r1).

## 6. Tried and rejected

- A separate side map `Drawer::via_sides` (A): not needed, B and C compute the side where they use it.
- The wrap label as the side (r1): wrong for a chord through the disc (r2 fix above).
- Flipping the far tip of a sided via's cut (r1): zigzag; ERBS 1.71x its band on qm. An `Auto` detour at the via-end
  tip (r2-r5): no fixture difference, det qm 97 -> 114 DRC, esp 11 -> 16; dropped (lead 2026-11-28).
- E with the maximin gate on top: IO9_BOOT short back.
- E sampling pockets beside the taut track (r3): qm +10 drc_new (an ADV_DDCSCL via moved 0.11 mm into a pocket and its
  bend crossed ADV_AVDD); a pocket off the corridor is another homotopy, a plan move. Patch kept out
  (wt-dls-runs/r3/r3-with-offtrack.patch).
- The via search going on to later traversals of the interval (r3): cleared qm ADV_SDA x MAX_LRCLK, but on esp IO8_SCL's
  via took the other end triangle and the USB pair crossed its run.
- `[vias] reach_price` on: +26 DRC on a test board; stays off.
- `[drawing] keep_failed_vias` (D, r1-r8: kept vias for never drop, `draw_beside_kept`, `kept_vias_win`, two via sets
  tried, `via_set_key`): removed in FF-2 (2026-12-04, user "clean slate"); FF-2's re-placement of plan-site vias then
  lost qm ADV_CEC's via (short on pad 15), so keep-legal-vias (D above) keeps only plan-site vias. A searched via is
  not kept: it may stand on the wrong side of a neighbour's planned run.

## 7. Open

- E only moves a via along its taut track (r2, topo_dvn's sliver: the pocket 1.07 mm off the track is out of reach);
  the sliver needs the plan's corridor first.
- The disc-height default (VIA-SITE-TRUTH) decides the strict xfail.
