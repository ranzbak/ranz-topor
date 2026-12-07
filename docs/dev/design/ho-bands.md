# ho-bands (HANDOVER H2): a band's form is fitted against its neighbours' bands

Status: design OK (lead 2026-12-05), implemented (joint.rs reserve_bands). Rebased on main 99573d94 (H1 merged), r2 2026-12-06
with the loser order fix and the gap add-on (root-causes 2026-12-05 action 6, below).
RCA data: reports/ho-bands-20261205-0300.md (det s0 qm + bh26, copper = the H1 tip; dumps in hz-runs/hbr, hbr2, hbr3).

## What the RCA found (A2 on the H1 tip: qm 24 KiCad / 21 drawn, bh26 21 / 16)

Each A2 item was traced to its band in the joint commit, the band-band conflict edges, and the forms involved.

| mechanism | qm KiCad (drawn) | bh26 KiCad (drawn) |
|---|---|---|
| corner wrap (passed-corner arc at nominal radius, H1 finding 1) | 0 | 0 |
| octi jog (µm-off-axis leg, H1 finding 3) | 0 | 0 |
| **octi rescue form leaves its ERBS** and crosses a neighbour whose ERBS keeps the pitch | **20 (17)** | 5 (5) |
| ERBS spike (sharp back-turn in one stretch's ERBS) crossing neighbours | 4 (2) | 0 (1) |
| both (JS2_2: octi form vs JS2_3, ERBS spike vs JS2_6) | 0 | 16 (10) |

Realisation of those conflicts: qm 10 items gap_kept (both kept, overlap left), 14 keep-one (loser forced);
bh26 all 21 keep-one.

The chain for the octi row (qm JS_CS, ADV_DDCSCL_C, JS1_5/JS1_9; bh26 JS2_4, JS_SCK, JS2_2):
1. The band's any-angle ERBS breaks a static rule by 1-420 µm: a pad (qm 20 of 31 such bands) or a placed via
   (relocated off the plan point, H4). joint.rs:245 then takes its **octilinear form**, computed against vias and
   static copper only (joint.rs:240). That form leaves the ERBS by 0.2-2.1 mm.
2. It crosses neighbour bands whose ERBS keep the pitch at that spot (qm JS1_5 vs JS1_9: ERBS 0.299 >= pitch 0.277,
   octi form 0.205 mm off). Board-wide, 31 qm / 27 bh26 bands take this form; 12 / 13 of them are in a conflict.
   Of all 32 conflict edges, 14 (qm) / 10 (bh26) are of this kind.
3. Either the pair is gap_kept (joint.rs:373 reads a per-band `gap` flag, set by an ERBS gap elsewhere on the band),
   or the octi band loses. A loser whose form was already octilinear never gets the octilinear re-try against the
   kept bands (joint.rs:414 `!b.octi`), so it goes to the ladder and never drop (qm JS_CS: 11 drawn items along
   30 mm, forced back onto its any-angle band).

The handover sketch (the conflicting band enters the shared cuts' tip layout, funnels again) does not reach the octi
row: there the ERBS already keep the pitch. The ERBS-level overlaps (spikes, wrap-stack gaps) are plan-side geometry.
They go to the findings, not to this branch (below).

## Change (one rule, no option: a form checked only against static copper is the bug)

The joint commit fits a band's octilinear form against the other bands, as Staepelaere's transform pushes each
segment against the wiring already transformed:

1. `Band` keeps its ERBS points next to its form.
2. **Re-form on conflict** (H1's step, same pass-1 index, `par::map`, order-free). A band hit by another band, with
   no static hit, whose pass-1 form is the octilinear rescue: `band_octi` again from its ERBS points, now against the
   pass-1 index (every other band in it). The DP's legs keep the clearance to those bands as they keep it to static
   copper. Taken when `realise` passes, else the pass-1 form stays. Any-angle bands keep H1's `neck_to_fit` (unchanged).
   An octilinear band with a plan neck takes the neck first (it stays inside its own wide form); the octilinear
   re-form only where the neck alone does not clear the conflict (else the neck form). Octi first shadowed H1's neck
   (esp det s0: necked 4 -> 2, one USB_D+ run forced into a short with USB_D-).
3. **Loser rescue for octi bands**: joint.rs:414 drops `!b.octi`. A loser's octilinear re-try is computed from its
   ERBS points against the kept bands, as for any-angle losers.
4. Pass 2 (gap_kept / selector) unchanged; a residual conflict goes the old way, counted (`reformed_octi` next to
   `necked` in result.json `erbs` and the ERBS line).

## Add-on (root-causes action 6): kept across a gap only where the gap is

Before: a conflict pair up to `erbs_gap_keep_max_mm` was kept when either band had an `erbs_gap` anywhere
(`RunBand::gap`, one bool per band), so a conflict made elsewhere (an octilinear form leaving its ERBS, a neck) was
hidden as a model gap (qm JS1_5 / JS1_9). Now:

- The ERBS check hands back every place of an `erbs_gap` (`check_layer_spots`; `check_layer` keeps one worst place
  per pair, which missed the second squeeze of a symmetric pair on erbs/gap_squeeze), on both stretches of a band pair.
  `RunBand::gaps` holds them (empty = no gap; the loser class `gap` reads that).
- A pair is kept across a gap only when every one of its band-band violations lies at such a place: a gap point of
  either band within the violation's clearance zone (required clearance + the violating track's width) of the
  violating track. Otherwise the pair goes to the selector as before. No option: a gap elsewhere on the band says
  nothing about this conflict (Dayan 1997 PDF p. 26: the gap is a defect of the bands at that place).
- Test `a_band_is_kept_across_a_gap_only_where_the_gap_is` (approved erbs/river_wrap, smooth): wire 5 has gaps against
  its inner neighbours, its conflict with wire 6 (0.028 mm at (19.99, 11.92)) lies away from them. gap_kept 6 -> 5,
  wire 6 to the selector and drawn by never drop on its own ERBS (forced 0 -> 1): same copper, 18 = 18 violations.

## Literature

- Staepelaere 1992, PDF p. 15 (printed p. 7): each rubber-band segment becomes a wire that "maintains the necessary
  spacing to other wires", pushed "on top of the previously transformed segments". PDF p. 16 (p. 8): spoke creation
  guarantees the room inside the segment's parallelogram, so the octilinear form stays in its ERBS's room.
- Dayan 1997, PDF p. 26 (p. 15): the ERBS keeps the spacing; octilinear needs a conversion of the class member.
  PDF p. 33 (p. 22): two plane sweeps over the sketch, not per wire.
- Popov & Popov 2012, PDF p. 3 (journal p. 119): the radius counts every wire between w and C; PDF p. 2 (p. 118):
  omitting any factor gives violations.

## Invariants

- Order-free: every re-form sees the same pass-1 index, so copper is identical for any lane count.
- Topology: the octilinear DP's region / strip / wall tests are unchanged; a re-form is a member of the same class.
- I1 (no cascade) unchanged: a re-form replaces its own band's items (`joint.cur` = its wire).
- No new static violation: a re-form is taken only when `realise` passes against statics + all other bands.
- Unlike H1's neck, an octilinear re-form may leave its band's wide form, so two re-forms may meet (each fitted
  against the other's pass-1 form); pass 2 sees that conflict and resolves it the old way.

## Tests and results

- Synthetic patterns do not reach the mechanism. The octilinear rescue needs an any-angle band that breaks a static
  rule, and on legal patterns the ERBS does not. Probes: two wires round a block corner (with and without a round
  corner pad), end pads 0.25 / 0.3 / 0.4 / 0.6 mm, two wires on a 15 / 22.5 / 30 degree slant through a gap of two.
  All showed 0 octilinear rescues. Under a test hook that forces every band to the static-only octilinear form,
  they showed 0 band conflicts: the octilinear form of a clean ERBS stays in its room. A pattern only reached the
  rescue when its end pads were too close for a straight run into them (not a legal reference).
- Engine test `topo_ho_bands` on the esp-rust-board USB crop fixture (public). Two octilinear bands in conflict
  (USB_D- / VBUS; Net-(D6-Pad2) / Net-(J1-PadA5)) are fitted again: reformed_octi 2, gap_kept 2 -> 0, violations 2
  = 2. Copper change: only Net-(J1-PadA5) at its pad (0.1 mm left, a 45 degree stub into the pad).
- Boards det s0 (engine ee7e90dd) vs the H1 tip efdc0569 (copper_guard settings):

  | board | KiCad new | A2 KiCad / drawn | vias | detour > 1.5 | unconnected |
  |---|---|---|---|---|---|
  | qm | 104 -> 88 | 24 / 21 -> 13 / 8 | 254 -> 249 | 22 -> 23 | 17 = |
  | bh26 | 80 -> 87 | 21 / 16 -> 29 / 19 | 255 -> 258 | 17 = | 16 = |
  | esp | 4 = | - | 53 = | 15 = | 8 = |

  bh26 A2: JS_SCK's 3 drawn items go, and JS_MOSI gains 6 (against JS_SCK / JS_MISO). The re-form moves the conflict
  inside that bundle. RCA (bh26 dump hbr4): JS_SCK (octilinear loser) is now rescued before JS_MOSI (any-angle
  loser), and its rescued form lies 0.025 mm from JS_MOSI's ERBS, so JS_MOSI is forced. Fix candidate, unmeasured:
  octilinear losers after the any-angle losers (branch ho-bands-order).

## Not in this branch (findings, ranked)

1. **The any-angle ERBS breaks static rules** (pad clearance short by up to 0.16 mm, some overlapping pad copper; relocated vias). This is the source of every
   octi rescue. Via part: H4. Pad part: the ERBS grown feature vs `realise` (needs its own RCA).
2. **ERBS spikes**: 42 of 414 qm stretches (40 of 419 bh26) have back-turns > 150°, up to 0.68 mm (qm JS_MOSI).
   The funnel goes out to a spoke tip of a long pin-row cut (erbs.rs:1268 tip radius, :1297 `Detour::From`) and comes
   back. These are the ERBS crossings behind qm JS_MOSI and bh26 JS2_2 / JS1_1. `harness.erbs_accept` now counts them
   (`spikes`, `with_spikes` in the summary; qm 329 in 42 stretches, bh26 319 in 40 on the H1 tip).
3. (done in r2, add-on above) gap_kept was decided by a per-band flag, not by whether the ERBS have a gap at the conflict spot.
4. Draw order changes copper on H1's gap_middle_neck and on two wires round a corner, on the H1 tip and here alike
   (verifier's `vfy_reverse_draw_order`; reformed_octi 0 on both). The drawing's octilinear form follows whichever
   neighbour is drawn already (octi.rs `follow_x`). That is draw time, not the joint commit, so this branch does not
   fix it.
