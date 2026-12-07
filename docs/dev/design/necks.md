# necks: where a trace is narrowed (the plan decides, the drawing realises, the pick prices)

One note for the neck mechanism. Merged from neck-regrow (2026-11-26/27), draw-via-neck part B (2026-11-23/26),
pick-necks (2026-11-27), ho-widths (HANDOVER H1, 2026-12-05) and neck-one (CB-4, 2026-12-03/04). Pad-end rules (pad
centre, tip anchor, KiCad's in-pad test) are in [pad-centre.md](pad-centre.md).

**User rules.** 2026-11-05: a longer neck costs no capacity, the narrowest part sets the current. 2026-11-07: never
narrow-wide-narrow; a neck runs back to the T split. 2026-11-26: never wider again after a neck (also across vias).
2026-11-27: necking is priced in the final pick (`necking width reduced * length * constant`).
**Literature.** TopoR 6.3 manual p. 56: the minimum width only "in bottlenecks unless a different path is available or
near pads that are narrower than the wire"; pp. 72-73: shrinkages are a variant criterion. Popov & Popov 2012 PDF p. 3
(journal p. 119): the drawn width must be the width the spacing assumed. Maley 1987 thesis pp. 32-33, 40 (the critical
cut, for the open gap below).

## 1. The plan decides (`State::refit_wire`, state.rs)

- **Floor.** `pack::neck_floor` (pack.rs): max(KiCad minimum track width, the net's custom-rule `min_width`,
  2 x minimum connection width), never above the wire's width. `State::w_min` reads the per-net floors. Every caller
  uses this one function (pack.rs, plan_phase.rs, draw.rs, stitch.rs `dogbone`: CB-4 DU-10).
- **Bottleneck.** A pass is a bottleneck when the passes of its edge at nominal widths need more than the room of the
  layers its stretch is held to (`edge_need_at` vs `room_for`). A bottleneck pass takes the floor (binary width).
- **Depth (a price, not a width).** Per bottleneck cluster `d = (need - room) / (W - floor)` clamped to 0..1; the
  deepest pass's `d^2` goes on the cluster's first pass (`pass_d`, `neck_depth_of`; tw4 T1, test topo_neck_depth.rs).
- **Clusters and extent** (CB-4). Bottleneck passes at most `NECK_JOIN` (2) full-width passes apart are one cluster
  (`neck_clusters`). With `[search] neck_from_pad` (default true) a cluster necks back to an end (`neck_end`): the only
  pad end if the wire has one, else the nearer end, ties `a`. A node-node wire therefore necks back to its nearer T
  split (PL-5). Without `neck_from_pad` the bottleneck passes are necked where they are (mid necks).
- **Pad exits** (`State::exit_tight`). An end whose first two passes come closer than `w/2 + clearance` to
  other-net copper or the outline necks those passes. A clearance region (KiCad custom rule) at the wall replaces both
  clearances (CB-4 DU-9, `regime_at`). `[search] exit_taut` picks the test:
  - false (default): the stretch through the even pass points of the first two passes;
  - true: own-pad passes skipped, only passes nearer this end than the other, the relaxed taut path at nominal width
    (`taut_prefix` + funnel, bent out round clearance discs), the board outline as a wall, then the drawing's axis
    leg of an elongated pad (`pad_axis`, long side > 1.2 x short side).
  - Why false stays the default: measured 2026-11-27 (defaults-flip-a1) and again 2026-12-04 (det s0: drc_new qm
    97 -> 115, esp 17 -> 38, bh26 = qmtech PCB under BornHack-2026 rules 65 -> 132). The truer exits free room that
    the plan then fills with vias that have no legal site; the drawing loses it. Gate for the flip: via-site truth.
    The user patterns `neck_both_ends` and `neck_reentry` match only with it on.
- **Both ends necked.** The plan keeps two end necks and full-width room in the middle (neighbours laid out as without
  a join). Tried and rejected (r1): joining them in the plan freed room the drawing could not use (qmtech DRC 223 ->
  255). The drawing necks the whole wire (section 2).

## 2. The drawing realises (draw.rs)

- **Zones** (`Drawer::plan_neck`). Slot 0 / 1: a circle round end `a` / `b` reaching one pitch (`w + s`) past the far
  end of the last necked pass's edge. Both ends necked (not a coupled pair's envelope): one whole-wire zone (slot 0,
  infinite radius). Mid zones (only without `neck_from_pad`) from `exact::MID_ZONE` on, one per run of necked passes.
  The drawing never creates a neck of its own: every drawn neck sits on a plan neck (DR-11 / FF-2, 2026-12-03; the
  draw-time A1 shrink was deleted, see [draw-absorb.md](draw-absorb.md) A1).
- **Narrowing** (`neck_items`). An end zone narrows only the contiguous stretch from its own end: the first run from
  the pad to its first exit from the circle (slot 0), the last run likewise (slot 1); a run that re-enters the circle,
  or another run of the wire passing it, keeps full width. Mid zones narrow every piece inside their circle.
- **Width** (`plan_neck_run`). Full width first. Else the widest width in `[floor, W]` the checker accepts (bisection).
  No width passes (a violation width cannot remove, e.g. a terminal nearer the edge than the edge clearance): the widest
  width that adds no violated object to the floor's (`plan_neck_widest`, with `neck_trim`), not the floor.
- **Extent** (`[drawing] neck_trim`, default true). `fit_neck`: each zone shrinks to the smallest radius the checker
  accepts (`trim_neck`; a whole-wire zone tried from either end, slot 0 from `a`, slot 1 from `b`, judged by
  violations first, then length). Between that radius and the plan's, the radius of least
  `necked length + planned-room price of the full-width part` (`via_plan_price` of undrawn wires) wins: the neck goes
  further only where another trace needs the room. The fitted copper is checked again (`trim_checked`); where it breaks
  a rule, the plan's zones are drawn (never a silent full-width run).
- **In-pad step.** `neck_out_of_pad`: a zone that covers any part of a run inside its own end pad grows to
  `NECK_PAD_OUT` (20 um) past the outline, so no width step lies inside the pad (KiCad Cleanup deletes the narrow
  in-pad piece). A run that never leaves its pad is necked to its end. Only at a pad on the run's layer.
- **Forced runs** (`forced_necks`). The plan's zones at the widest legal width, each trimmed; with violations the
  widest that adds none. No zone is added for a hit (see [forced-draw.md](forced-draw.md)).
- **Monotone across vias** (`monotone_necks`, after a wire's last run). The widths from `a` to `b` are made monotone by
  narrowing only: the cheaper (narrowed width x length) of the running minimum from either end. Narrower copper keeps
  every clearance, so no rule breaks. Not for pair envelopes, per-segment widths or `neck_from_pad = false`. Then the
  necks are read off the copper, one entry per contiguous stretch; a pad-end stub it narrows is moved out of the pad.
- **Joint commit, neck on conflict** (ho-widths H1, joint.rs). The bands are first committed in their wide form and
  checked once against the index. A band in conflict with another band whose wire has a plan neck is formed again on
  the same points: the plan's zones (untrimmed) at the widest width in `[floor, w_wide]` clean against the others' wide
  forms, else the floor (`neck_to_fit`). All re-forms are computed against one index (order-free, `par::map`), then
  swapped in. A band with no conflict keeps its wide form. Its final form lies inside its wide form, so a re-form adds
  no conflict; the joint check still runs on the final forms. Rejected alternative: the ERBS width profile (`Erbs::w`):
  at a plan neck it is the floor by construction, and per segment it can be narrow-wide-narrow.
- **Warnings.** Each neck is a `Necking` event ("necked from x mm to y mm over z mm"). A whole-wire neck on a net wider
  than the board default adds "the whole wire (both ends needed a neck; a supply-width net ...)" (`whole_supply`).
  The "never wider again" profile line counts the joins.

## 3. The final pick prices necking (`[optimize] pick = "best"`)

`pick = "best"` ranks drawn variants by fewest errors, fewest connections with a short (`pick_shorts`), then one value
`length + vias + necking` (mm equivalent), then fewest shrinkages. Necking is a price, not a strict key (a strict key
let 0.14 mm of graded neck outrank 118 mm-eq of length + vias, qmtech r4):

    necking = K x sum over drawn copper of (class width - drawn width) x length   [K = neck_mm_per_mm2]
            + neck_via_mm x (vias smaller than the class / pair via)

- Measured on the drawn items (`core::drawn_necking`): each segment or arc at its own width (a taper counts each step);
  full width = `Connection.width`, for a diff pair the pair rule width; full via = the real rules' first via size of
  the net (a pair's own via). Both nets of a pair count.
- `[optimize] neck_via_mm` = 10, `neck_mm_per_mm2` = 10 (both guesses, user r2: neck_via_mm stays 10; 0 switches a
  term off). Scale: a 0.2 mm cut over 5 mm = 1 mm2 = 10 mm-eq = one necked via.
- Only `Objective::Best` adds it to its value; it is in `covers` / `dominates`, so the archive never prunes a row that
  necks less. Plans carry 0 (the search does not price it). The round line and dialog name the decider `necking` when it
  turns the comparison.
- Literature: TopoR 6.3 manual pp. 72-73 sorts by violations, then length, with shrinkages a criterion of their own;
  here the shrinkage is priced into the length value by the user's decision.

## 4. Not built (open)

- **Plan pinch where the CDT edge has room** (CB-4 S2). The forced violations of FF-2 lie where the plan sees no
  bottleneck: its room is the CDT edge length between two blocking vertices, infinite for an edge with a free end
  (state.rs room), not the critical cut (Maley 1987 pp. 32-33, 40). A whole-wire taut pinch test was measured with
  `exit_taut` (section 1): the room it frees is lost in the drawing. Waits for via-site truth (CB-2).
- **Counted fallback neck** (`NECK_FALLBACK`, CB-4 S3; waits for the user) and path-length zones instead of circles.
  Known limit today: exact.rs pieces and the octi pricing use the circle zones (search approximation; copper uses
  `neck_items`). Test `topo_draw_absorb::a_forced_run_keeps_the_plan_width_and_its_violations` pins today's rule.
- **One `neck_span` extent price** (necked area vs a narrow-wide-narrow step, neck-plan `neck_nwn_mm`) and pad width
  first (a stretch at or above its pad's width is no neck, user 2026-12-01): not built.
- **Power necks from the source pin** (memory power-neck-from-source): the model does not carry the pad pintype.
- `State::neck_stretches_with` still duplicates `neck_runs` (PL-5 leftover).

## 5. Tests and patterns

- Engine: topo_neck_regrow.rs (exit tests, clearance regions, both-ends join, re-entry, via wire one neck),
  topo_neck_depth.rs, topo_ho_widths.rs, topo_pick_necks.rs, topo_dvn.rs, in-module draw.rs (`monotone_necks`, fit
  slots, trim check), state.rs `neck_end_takes_the_nearer_pad_end`, archive.rs `best_pick_necking_is_part_of_the_value`,
  `necking_is_a_pareto_criterion`, core.rs `drawn_necking_per_segment_width`, `necking_term_prices`.
- Patterns: harness/neckrg_patterns.py `neck_both_ends`, `neck_reentry` (APPROVED by the user 2026-11-26);
  harness/howidth_patterns.py (two bands through a gap that fits nominal + floor only: the neck in the gap only);
  harness/dvn_patterns.py `neck_in_pad_row` (expected: neck only to 0.286 mm past the row tip), `neck_shared_channel`
  (neck on to where the signal beside it leaves) are PROPOSED, not in the suite; engine fixtures (engine/tests/fixtures/dvn)
  `neck_edge_terminal` (terminal 0.15 mm from the edge: 0.3 at the row, not the 0.25 floor) and the public qmtech crops
  `dvn_crop_q2` / `dvn_crop_q3`.
- Debug: `TOPO_NECKDBG` (EXITTIGHT, PLANNECK, NECKWHY, NECKFIT, NECKWIDEST); see [debug.md](../debug.md).

## Removed: the drawing's via shift (draw-via-neck A, 2026-11-23 .. 2026-12-03)

`[drawing] via_shift_mm` let `place_vias` move a via off the plan's interval sites (rings round the planned site,
graded shift price, neighbour room priced by slack). Opt-in since 2026-11-26 (user), removed in the FF-1b cleanup of
2026-12-03: the drawing always takes the plan's via site; vias are placed by the plan (`[vias] relocate_cost`). Rule
kept from it: no via site outside the plan's via interval (it would put the run on the wrong layer at the bounding
event; widening the interval is the plan's job).
