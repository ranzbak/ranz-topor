# ho-bands (HANDOVER H2): a band's form is fitted against its neighbours' bands

Status: PROPOSED (RCA done, no engine code). Base: ho-widths 08b6ed85 (main 617dd0db + H1).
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
3. **Loser rescue for octi bands**: joint.rs:414 drops `!b.octi`. A loser's octilinear re-try is computed from its
   ERBS points against the kept bands, as for any-angle losers.
4. Pass 2 (gap_kept / selector) unchanged; a residual conflict goes the old way, counted (`reformed_octi` next to
   `necked` in result.json `erbs` and the ERBS line).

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

## Tests (after OK)

- Pattern (harness/fixtures.py, PNG to the lead before the expected answer is fixed): two wires A, B side by side
  through a channel. A's any-angle band passes a pad corner a few µm inside clearance, so the commit takes A's octi
  form, and the static-only form puts a 45° leg into B's room.
  - Base: conflict, then gap_kept or A forced.
  - Expected: A octilinear inside its own room, B as planned, 0 violations, no detour.
- Engine test on its fixture: fails on the base and on the mutants (no re-form; re-form against statics only; loser
  rescue still skipping octi bands).
- Boards: det s0 qm / bh26 (+ esp) vs main 617dd0db cached and the H1 tip; A2 by attr2.py. Copper changes reported.

## Not in this branch (findings, ranked)

1. **The any-angle ERBS breaks static rules** (pad clearance short by up to 0.16 mm, some overlapping pad copper; relocated vias). This is the source of every
   octi rescue. Via part: H4. Pad part: the ERBS grown feature vs `realise` (needs its own RCA).
2. **ERBS spikes**: 42 of 414 qm stretches (40 of 419 bh26) have back-turns > 150°, up to 0.68 mm (qm JS_MOSI).
   The funnel goes out to a spoke tip of a long pin-row cut (erbs.rs:1268 tip radius, :1297 `Detour::From`) and comes
   back. These are the ERBS crossings behind qm JS_MOSI and bh26 JS2_2 / JS1_1.
3. gap_kept is decided by a per-band flag (joint.rs:373), not by whether the ERBS have a gap at the conflict spot.
