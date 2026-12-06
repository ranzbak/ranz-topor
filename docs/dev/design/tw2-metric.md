# tw2-metric: ERBS as the default metric stage, every band committed at once, no cascade

Stage TW2 of the topor-way plan (2026-11-18). Code: `topo/joint.rs` (`Drawer::reserve_bands`, `release_bands`,
`hits_band`, `gap_viols`, `tally`), `topo/erbs.rs` (`keep_bands`, passed corners), `topo/draw.rs` (attempt -1 adopts
a reserved band). Tests: `engine/tests/tw2_metric.rs` (approved m3, fx and ERBS showcase fixtures; no new pattern).

## Rule
`[drawing] realise = "erbs"` is the default (`"sequential"` stays an option and is the fallback of every run whose
band is not kept). Before the per-wire drawing, all extended rubber bands of the plan are committed at once:
1. Every run with two fixed ends (pad end or placed via; a branch end on its trunk and a wire with a moved junction are
   left to the drawing) gets its band items. A band that breaks a rule against a static item (pad, via, hole,
   outline, existing copper) is rejected (class *static*). The others are committed together.
2. Each band is checked once against the index. A violation against another band is a **conflict edge**: class
   *predicted* when the plan's check predicted it (over-full cut, planned crossing), else *gap* (`RunBand::gap`).
3. **Gap kept** (lead 2026-11-18 (b)): a conflict where one band has a model gap and whose deepest clearance overlap is
   at most `[drawing] erbs_gap_keep_max_mm` (default 0.15; 0 = off) keeps both bands. The gap stays as a clearance
   violation of the band drawn second (`gap_viols`, reported once). Counted in `route.erbs.gap_kept`,
   `gap_kept_max_mm`, `gap_kept_list`. Reason: with the winner fixed, the loser of a 0.02-0.13 mm model gap had no
   legal room and went to never-drop (smooth: gap_squeeze 0 -> 12, river_wrap 6 -> 18 engine violations).
4. Per conflict component a maximum independent set is kept (`erbs::keep_bands`): `[drawing] erbs_conflict_keep` =
   `"tier"` (default, lead Q2: most kept bands of the highest priority tier first, then the next tier) or `"count"`;
   ties by the route-order rank. Exact up to 20 bands per component, greedy above (counted).
5. A band whose any-angle form breaks a static rule or loses a conflict is kept in its octilinear form when that form
   is legal against the kept bands (`octi_rescued`; losers in key order, so order-free).
6. Kept bands stay committed. `draw_wire` attempt -1 adopts the reserved handles; the octilinear form and the
   length-factor competitor replace the band only when legal against everything. Every other run (rejected band, no
   band, junction end) goes through the drawing ladder and the never-drop pass against an index that already holds
   every kept band.

Keys of the kept set: (connection tier, position in the route order `draw_order`), so it does not depend on `live`.

## Why (literature)
- Dayan 1997, PDF p. 26: the ERBS paths "satisfy the spacing requirements if, and only if, the topological class ...
  is routable" and are "a minimal length member" of the class; PDF p. 25: routable iff no cut overflows. So with no
  over-full cut no bands conflict and nothing depends on order.
- Dayan PDF p. 17: sequential routing is sensitive to net order; "in simultaneous routing ... no net gets higher
  priority than others".
- TopoR 6.3 manual p. 175 (FreeStyle: geometry "immediately calculated ... maintaining the specified clearance"),
  p. 177 (Refine: geometry without changing the topology), p. 183 (routes all connections, violations priced).
- The tier / count / rank rule is our own: the smallest rule that keeps "order-free" exact without conflicts and
  bounded with them. No rip-up or feedback in the drawing: what stays over-full goes back to the plan.

## Counting
Every drawn run carries a `RunSrc` (`WireOut::run_src`), counted once from the final wires after never-drop, so
forced runs are in the count. Partition: runs = from_erbs + replaced + cut_back + forced_erbs; cut_back = static +
predicted + gap + no band + junction + redrawn. A reserved band whose octilinear form hits another band keeps its
legal any-angle form and is counted `octi_vs_band` (lead Q1: no octilinear retry sweep; the real fix is the geometric
transform of the whole ERBS result, Dayan PDF p. 26 / Staepelaere 1992, D11). Output: one ERBS line and
`result.json` `route.erbs` (`ErbsRunReport`).

## Invariants
- I1 no cascade: a kept band leaves the copper only through its own wire (octilinear form, competitor, its own
  failure, its own forced redraw). `JointState::lost_to_other` = 0 (debug assertion).
- I2 order-free: the kept set and the kept copper (before octilinear) depend only on the plan, the static items and
  the yield rank (test hook "reverse draw order").
- I3 kept bands are pairwise legal and legal against the static items, except the gaps kept by step 3.
- I4 never-drop unchanged; `realise = "sequential"` gives the pre-TW2 copper.

## Addendum A: spokes at a passed corner (built, `erbs.rs` `corner_points`)
Finding (serpentine_bundle smooth): three stretches pass a post corner v on the same side across cuts at 0°, 21.4° and
90°. Between the tips at 21.4° and 90° the outer stretch had no point, so the funnel took the chord and sagged
r (1 - cos 34.3°) = 0.135 mm into the inner wire's room (the 2 erbs_gap of 0.136 / 0.121 mm).
**Rule.** When a stretch's band crosses two consecutive cuts A, B of one triangle that end at the same vertex v on the
same side, the stretch gets arc points round v at the smaller of its two tip radii there, strictly between the
directions of A and B. The points form the polygon circumscribed about the wedge's own arc: m = ceil((θ_B - θ_A) /
step) parts of Δ, vertices at θ_A + (i + ½)Δ, radius r / cos(Δ/2) (octagonal norm: the octagon's own vertices). The
chain tip A, V_0 .. V_{m-1}, tip B lies on tangents of the circle, so a taut path never comes closer to v than r.
Extra length vs the true arc: Δ²/12 of it (<= 1.3 % at step 22.5°; serpentine case +7 µm; +0.061 mm against the
illegal chord, which is the clearance itself). The wrap arc (`norm_dirs`, `wedge_share`) was already circumscribed.
Source: Dayan 1997 PDF pp. 32-33, fig. 11 (spokes belong to the point, in every direction the wire passes it;
octilinear spokes approximate the arc); Popov & Popov 2012 p. 2, fig. 1 (the taut thread runs along the arcs).
Test: `passed_corner_path_keeps_the_stack_radius` (distance to v >= r - 1 nm along the whole outer polyline).
