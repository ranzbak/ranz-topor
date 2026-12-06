# draw-absorb: a drawing that absorbs small plan faults

User request 2026-11-26: "Drawing that absorbs faults: investigate into that, build plan." TopoR's metric model
recomputes the shapes of the neighbouring wires on every change, so small plan errors disappear. Our drawing commits
octilinear copper wire by wire; a wire that no longer fits is forced last, against final neighbours. Built: A0 (meter)
and A3 (opt-in band passes). A1 was built and deleted, A1b dropped; A2 and A4 are plans only.

## 1. Evidence: where the DRC items come from (main 6fbe3550, det s0, 2026-11-26)

Every engine violation belongs to a never-drop wire (only the forced paths write copper with a violation), and those
are drawn last. Each new routed-copper KiCad item is joined to the nearest drawn engine violation (named net and
layer, within 0.5 mm, as `toporlib/compass.py`), which gives the mechanism, the compass class and the hit
("movable" = another wire's track or via; "static" = a pad, board item, pair bridge or keepout). wiccon: 0 items.

**Fault classes** (`compass::fault_class`; KiCad items qm / esp):

| # | fault class | qm | esp | absorbable by a re-taut drawing? |
|---|---|---|---|---|
| F1 | forced via, static hit (no disc in its interval beside pins) | 77 | 0 | no: via-plan |
| F2 | forced via, movable hit | 28 | 0 | partly; the via pair itself is via-plan's |
| F3 | at a planned neck (`neck_loss`), movable hit | 63 | 0 | yes: the plan fits only with the wide wire necked |
| F4 | the plan's cuts fit (`drawing_loss`, `overfull_nearby`, `edge_overpredict`), movable hit | 28 | 6 | yes: room exists, the sequential commit gave it away |
| F5 | as F4, static hit | 2 | 8 | partly: the wire's own pad exit |
| F6 | every other plan class (over-full, model gap, ...) | 15 | 0 | no: the plan has no room |
| F7 | pad exit | 10 | 3 | no: pad-exit plan step 5.10 |
| - | KiCad only (engine silent) | 2 | 0 | no: checker gap |

F3 + F4 = 97 of 242 items (40 %) on 12 connections: the target. F1, F6, F7 (117) need plan steps.

## 2. Literature: how fault absorption is done

| Claim | Source (page) |
|---|---|
| Everything is routed, "even where this might entail violations"; they are removed later, automatically. | TopoR 6.3 manual p. 65 |
| Crossings are "not an error ... eliminated when the wire shape is calculated (F5)". | 6.3 manual p. 105 |
| FreeStyle: "wire shapes are recalculated, but their topological paths remain the same"; "helps maintain clearance". | 6.3 manual p. 239; p. 175 |
| Variants sorted by violations first; **Shrinkages** ("width reductions in nominally-wide wires") counted. | 6.3 manual pp. 72-73 |
| The minimum width "in bottlenecks unless a different path is available". | 6.3 manual p. 56 |
| Rubber bands: a later branch is inserted between earlier ones without shoving; spoke creation pushes wires apart. | Dayan 1997, PDF p. 32 |
| "Allow localized overflow regions ... used to direct the refinement". | Dayan 1997, PDF p. 28 |
| Rubber-band updating (RBU) is continuous; the only operation that can "incrementally move a via and propagate the results". | Su & Dai 1997, PDF pp. 2-3 |
| An unroutable cut indicates a rule violation; the ERBS "guarantees a legal geometric transformation". | Su & Dai 1997, PDF p. 4 |
| Routable iff no cut is over-full; spoke creation "will locate all of the endpoints that participate in overflowing cuts". | Staepelaere 1992, PDF pp. 12-13 |
| A layer is realised jointly by sweeps: OrderSegments, TransformLayer, StraightenLayer. | Staepelaere 1992, PDF pp. 15-20 |
| "The entire geometric wiring would have to be recomputed for even a small change"; a local version is future work. | Staepelaere 1992, PDF p. 63 |
| Given the cut contents each trace's ideal route is independent; with an over-full cut the output "need not even be a sketch". | Maley 1987, pp. 40, 44-47 |
| Per pad a circle of radius pad + widths between + clearances, then a funnel; "omitting any factor" gives violations. | Popov & Popov 2012, PDF p. 3 |
| Delay lines: elements "are automatically moved apart to eliminate possible clearance violations". | Luzin 2015, PDF p. 4 |

Silent: how TopoR updates neighbours internally (Polubasov 2010: the metric stage is "outside the scope"); any
octilinear absorption step; what to draw when spoke creation fails. Reading: TopoR absorbs by (i) recomputing every
wire from its topology (p. 239) and (ii) shrinking in bottlenecks, then counting (pp. 56, 72-73). Our ERBS does (i) for
the first pass and loses it at the first commit.

## 3. Where our drawing commits too early

1. Vias before tracks, in draw order; a via without a site is forced after the legal ones (F1 / F2).
2. Joint band commit (`joint.rs` `reserve_bands`): all bands at once; conflicts to `keep_bands`; each loser gets one
   octilinear try, then the sequential way. No band is re-realised with the conflict known.
3. Per-wire loop (`draw_wire_runs`): each run is final for every later wire; the octilinear form is a per-wire DP.
4. Never drop ([forced-draw.md](forced-draw.md)): the forced wire is drawn at the end against all copper; only
   clearance is relaxed, never width.
5. Post passes (straighten, via reduction, fuse, polish) refit one wire against fixed neighbours.
6. The drawing feedback (rip blockers, redraw through the ladder) is gone (FF-1c, 2026-12-03).

Hooks a re-taut can use: `viols_of` records `against` per violation; `exact.rs` `blockers`; `uncommit`,
`restore_wire`.

## 4. Plan and status

**Rules for every step.** The topology (sleeve, crossing order, layers, vias) never changes. No run end moves (the
pad-centre rule, [pad-centre.md](pad-centre.md)); pad ends off centre do not rise. Prices are graded with the existing
`violation` / neck / length factors; a step picks the cheaper candidate, no board-level gate. Copper is bit-identical
for any thread or lane count. Each step is an option; off = the old copper hash on eprom / wiccon / esp / qmtech. Each
step has 2-4 patterns that main fails visibly. Evidence ladder det s0 esp + qmtech.

### A0. Provenance meter (built 2026-11-26; no copper change)

- The drawing tags each violation when it writes the copper (`draw::ViolSrc`, not part of `Viol`'s equality): the
  writer (`forced_run`, `forced_via`, `gap_kept`, `junction_join`, `diff_pair`); the forced candidate (`relaxed`,
  `funnel`, `erbs`, `erbs_kept`, `attempt0..5`, `via`, `band`), the octilinear form, the band status (`CutClass`); the
  width, its floor and the narrowest drawn track; the hit wire, whether it was a reserved band, and its packed room
  away from the violation.
- result.json `violations[].prov` carries it; `compass::absorb_meter` adds the drawn compass class and the fault class.
  `route.draw_absorb` counts per fault class and connection, writer, candidate, band status, forced runs per band
  status, `retaut_room` (hit slack >= depth) and `shrink_room` (drawn width - floor >= 2 x depth).
- `toporlib/compass.py` `absorb_summary` joins the KiCad items per fault class and checks the engine's class against
  its own (`class_mismatch`, must be 0).

### A1. Shrink before violate: DELETED (FF-2 clean slate, user 2026-12-03)

Built 2026-11-26/27 as `[drawing] forced_shrink` (opt-in): the forced run and the gap-kept band necked over the hit
stretch to the width that clears it (qm det s0 DRC 223 -> 147). Deleted: the drawing no longer narrows what the plan
did not narrow. A forced run and a gap-kept band keep the plan's width and report the violation. The replacement is a
plan-side neck ([necks.md](necks.md)); the plan's own necks and `monotone_necks` stay. Test
`a_forced_run_keeps_the_plan_width_and_its_violations` pins it.

### A1b. Reserved band keeps its neck: DROPPED (user 2026-11-27)

`[drawing] reserved_keep_neck` (opt-in) kept a reserved band's neck where the octilinear form or the tip re-anchor
drew wider. Measured: the planned room the wider copper takes was 0 on qm / esp, and it contradicted the user's Q3
(the pad-axis entry at full width). Removed with its meter. Fixture `model-a1b_octi_crop.json` stays for other tests.

### A2. Re-taut neighbours of a forced wire (plan only, not built)

Before W is forced: take the drawn wires W's best candidate hits (movable, capped), uncommit them, draw W, redraw each
as the taut path in its own sleeve with the same crossing order and layers (ERBS funnel with W's copper as a sided
obstacle, then its octilinear form; not the feedback ladder), keep the joint copper if its price is below forcing W
alone. TopoR's "shapes recalculated, topology the same" (manual p. 239; Su & Dai RBU p. 2). Expected: F4 (34 items),
the wrong-side vias, F3 where moving beats shrinking. Patterns proposed: `retaut_neighbour`, `retaut_round_via`.

### A3. Iterated band realise (built 2026-11-27: `[drawing] band_passes`, default 0, range 0-8)

In `erbs.rs` `band_passes`, after a layer's ERBS and before the joint commit. One pass: the model gaps are the
non-predicted stretch-stretch violations; per gap pair the yielder is the band that yields by key first (the later in
the given order), and when its try fails the partner yields instead. The partner's ERBS segments within 2 pitches of
the yielder become sided walls (`GateSrc::Band`, grown by the pitch; spoke creation pushing bands apart, Dayan p. 32,
Su & Dai p. 2). The yielders are re-realised in parallel; a new path is kept only if its length is not below the old
one and it passes no feature the old one did not (topology), and its price (length + 10 x the violation amount it
takes part in) is lower. Passes repeat to a fixpoint or `band_passes`. Counted: `route.erbs.band_passes`,
`band_pass_tried`, `band_pass_moved`, `band_pass_gaps_before/after`.

Measured: det s0 qmtech DRC 223 -> 198 (F3 64 -> 40), esp 17 = 17; real settings (ccx33, 600 s) qmtech DRC 119 -> 124
(a new JS2_2 / JS2_3 cluster: A3's move was right in the band model, the loss is JS2_2's octilinear staircase next to a
forced run, a drawing item). So the det gain does not carry over and the key stays off (no gate on A3: no monotone
gates).

**Why no over-full cut predicted the qmtech gap pairs** (ERBS dump RCA, 2026-11-27): 22 of 24 gaps lie within 0.041 mm
of a cut carrying both bands with slack 0.345-33.7 mm (median 5.17), never below a pitch; the gaps are shallow (median
0.103 mm). Each stretch's ERBS goes through its own spoke tips; the spacing holds along each cut but not perpendicular
to an oblique segment near a neighbour's bend (Dayan p. 26 assumes per-portal consistent radii, unproven for our
inflated sketch, [inflated-sketch.md](../inflated-sketch.md) §2.5). A cut-count test cannot see it; the fix is a joint
sweep over a band component (A4).

### A4. Joint octilinear form per band component (plan only, not built)

Staepelaere's joint TransformLayer / StraightenLayer sweep (pp. 15-20) over a component of bands that share passes,
with the precedes order (`erbs::precedes`), instead of the per-wire DP. Our own design (no incremental octilinear step
in the literature, Staepelaere p. 63), the largest step. Would be `[drawing] octi_joint`.

**Not in this plan** (other owners): F1 and F2's via pair (via-plan), F6 (the plan), F7 (pad-exit step 5.10), the
KiCad-only items (the checker).

## 5. Tests

engine/tests/topo_draw_absorb.rs: A0 (`a_forced_run_against_pads_is_a_static_hit`,
`a_forced_run_against_a_neighbour_names_the_neighbour`, `a_forced_via_names_its_writer_and_the_wire_it_hits`,
`a_band_kept_across_a_model_gap_is_tagged_gap_kept`), A1's removal (`a_forced_run_keeps_the_plan_width_and_its_violations`,
`a_planned_neck_with_the_taut_exit_needs_no_shrink`),
A3 (`a_band_pass_pushes_a_model_gap_apart`, `a_band_pass_never_changes_the_class`, `no_band_pass_is_main`,
`a_band_pass_lets_the_partner_yield_when_the_first_yielder_is_put_back`); compass.rs `fault_class_follows_the_note`.
Debug `TOPO_A3DBG`.
