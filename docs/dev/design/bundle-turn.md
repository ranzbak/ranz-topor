# bundle-turn: room at a fork, local relaxation, oblique room (2026-11-27/28)

RCA: scratch/agent-wt/reports/bundle-turn-rca-20261127-0949.md. Patterns `turn_fork_corner` and `hole_bundle_room`
(harness/bundle_turn_patterns.py) APPROVED by the user 2026-11-27. The rest of the octilinear DP is in
[first-draw-45.md](first-draw-45.md), the forced pass in [forced-draw.md](forced-draw.md).

## 1. Planned room where an undrawn neighbour turns off (octi.rs `octilinear_dp`, draw.rs `neighbour_fork`)

**Case.** The `planned_room` zones join the bounds of the same undrawn lane neighbour on two consecutive crossed edges.
At a fork the two wires share no next edge (the outer wire ends on a pad, or the inner one wraps the pad's corner), so
the neighbour's room cost 0 and the first-drawn wire took an equal-length early bend into its slot (qmtech JS1_5 /
JS1_9 at RN2).

**Rule.** Per crossed edge and side, when the undrawn lane neighbour's adjacent pass is not on the wire's own next
(previous) edge, one more zone runs from the bound on this edge to the neighbour's planned point beyond (its crossing
of its own next edge, `planned_x`, or its run end inside the triangle), offset by the lane spacing towards the wire. A
neighbour that changes layer in the triangle is skipped (its via has its own walls). The zone is `2 gap` deep (`gap` to
the neighbour, `gap` past it) with a tent price `x = min(d, 2 gap - d) / pitch`, highest on the neighbour's line; zones
between two bounds keep `x = d / pitch`. Rejected r1: an unbounded half plane (a leg 2.6 mm away paid `(d / pitch)^2`
and bent ADV_AVDD's pad-end leg 30 um off the axis, a hook into C19.2: topo_dvn `crop_q3_avdd_enters_along_the_pad_axis`).
A fork zone that covers the run's own end (its pad or via) is not added: the end is fixed closer than the lane spacing
(judge pattern `distant_radius` W1 14.309 vs ERBS 14.234 mm with it).

**Literature.** Bast, Brosi & Storandt 2020 §4.3 p. 7 (room kept for lines drawn later). TopoR 6.3 manual p. 239.

## 2. Forced runs relaxed only at the bottleneck (exact.rs `exact_fix_local`)

`Wp.relax_on` holds at most 8 object ids and `need_of` relaxes only those. `exact_fix_local` starts empty; for each
stretch it cannot repair it adds the objects the failing segment comes too close to, then repairs again. The f-ladder
and the bisection are unchanged. The run-wide relaxation (`exact_fix_relaxed`, which also cut corners where there was
room: JS1_9 at H2) is used only when no local set gives a path at any f, so never-drop is unchanged. Candidate tag
`relaxed-local`, counted in the never-drop line. TopoR 6.3 manual p. 237: the nominal clearance wherever wires can be
set apart, the minimal one only in the narrowest spots. Test `forced_runs_are_relaxed_only_at_their_bottleneck`.

## 3. Removed: re-fit of forced wires after straightening

`[drawing] refit_forced` (opt-in, default off since 2026-11-27) re-drew every wire with violations by force after the
straightening, kept if its `viol_key` dropped. qm det s0: about 75 s CPU for 1 fewer DRC error (15 redraws, 3 kept).
Removed in the FF-1b cleanup of 2026-12-03. Kept from it: `[drawing] straighten_passes` (default 4) and the
convergence note in the straightening line (fixpoint, or bound reached).

## 4. Over-full only when it does not fit at the factors a turn reaches (pack.rs `oblique_split`, `Taut::sq`)

**Case.** In `turn_fork_corner` the corridor fits N2 and N3 crossing square (edge 1.156 mm, pitch 0.45 mm), but the
oblique factor `infl_dir` from the taut paths that cut it diagonally (1.31 and 1.9) made it over-full; P4 rip-up put
congestion history on it and N3 went round the wall (7.99 vs 6.72 mm).

**Rule** (`[capacity] oblique_price`, opt-in, default 0 = the old rule; 1 = the measured price). An over-full
edge-layer is packed a second time with each pass at the smallest oblique factor it can reach in its sleeve
(`reach_factor`: the cone of lines from its previous portal to its next portal, sampled every 1/8 of each side of the
taut direction, plus the edge normal when inside the cone). A wire in a straight oblique sleeve keeps its full factor;
a narrow channel the zero-width taut path cuts diagonally allows down to 1. The part only the taut crossing lacks,
`over - max(reachable, 0)`, is priced `oblique_price` mm per mm in the squeeze channel; `fits_without` (P4) uses the
same rule; the drawing's lane packing uses the reachable factors only where the edge does not fit at the taut angles
and does at the reachable ones. Rejected first version: factor 1 for every pass (JS2_2's 45° bundle got overlapping
lanes, 0 -> 36 drawing_loss): a wire that runs straight on crosses the feature-pair cuts beside the CDT edge too; only
a wire that turns can trade the factor for length. Opt-in (user 2026-11-28): on qmtech-bh26 the room model
under-predicts what the drawing realises (drawing_loss 21 -> 31, planner_overfull 20 -> 12). The room model gets a
redesign later, design note first.

**Literature.** Leiserson & Maley 1985 (routable iff no cut carries more than its length, no angle term); Maley 1987
p. 32 (a wire crosses every cut on its way); TopoR 6.3 manual p. 237.

## Invariants and tests

- Copper unchanged where nothing fires: no fork zone without an undrawn neighbour that turns off; with no violating
  stretch the relax set stays empty (= `exact_fix` at f); `oblique_price` 0 = the old packing. Bit-identical for any
  thread or lane count.
- topo_bundle_turn.rs `turn_fork_corner_no_violation_no_detour` (item 4: N3 keeps the corridor; item 1: N2 has its
  reference 3 bends), exact.rs `forced_runs_are_relaxed_only_at_their_bottleneck`, pack.rs
  `reach_factor_keeps_the_oblique_sleeve_and_finds_the_normal`, octi.rs `room_and_follow_indexes_match_the_scans`
  (fork zones, half of them finite).
