# tw7-moves: crossing-pattern detectors, the detour coefficient (the pattern moves removed)

**Removed (FF-1c, 2026-12-03, user decision D2 "clean slate").** Stage TW7 of the topor-way plan (2026-11-19) turned
each detected crossing pattern into one targeted loop move, judged alone (parts B, C, E, F: `pattern_moves` with the
kinds clinch, double, unlayerable, u_clinch, evasion, via_trade, pour; their work share `pattern_share` and their
order by fruitless tries `pattern_stuck`; the shared `Sp::held_relay`). All were opt-in and never promoted; the code is
deleted and the old keys get a "removed" message (`plugin/topor/schema.py`). The loop runs the batch crossing pass
(`[optimize] crossing_rules`, `topo/plan_phase.rs`) as before TW7.

Why it was tried: the repeated detour nets of the TW4 r2 / TW5 A/Bs (qmtech SDRAM_D13: 0 vias at 37-41 mm against
1 via at 23 mm in other runs; esp IO7: a via pair saved for 1.5 mm) are the trade the loop's objective makes when a via
costs 25 mm. TopoR's answer is the state that trade misses: Luzin 2015 pp. 9-10, fig. 21c (no via, +7 %), which
"cannot be obtained by a single reroute". Measured: the moves kept 3-5 % of their tries but halved the loop's cycles
at equal time; with a 0.25 work share, per connection 20 better / 20 worse (u) and 28 / 21 (u + detour 0.5); the via
trade was kept 3 times in 1849 tries on real boards. No default flip was earned.

What still lives:

## Part A: detectors (`topo/xrules.rs`)
Read-only detectors of the topology state (Luzin 2015 pp. 7-8: patterns "are easily spotted", far cheaper than
finding all routes; Luzin, Popov & Popov 2012 pp. 116-118 signs 1-4 and their removal; Luzin, Popov & Popov 2013
p. 102 figs. 16, 18). Each returns `Pair { first, second, kind }`:
- `terminal_clinches` (sign 1: another net's wire between a terminal and its wire on an edge from the terminal) and
  `double_crossings` (half-loop: two different-net wires crossing more than once): used by the crossing pass, which
  re-plans each pair in the rule's order with `Topo::try_joint` and judges the pass on the board objective.
- `u_clinches` (sign 2: another net's wire crosses the straight line between a wire's terminals and not the wire),
  `mutual_evasions` (sign 4: two wires each going round the other's end), `same_net_loops` (fig. 15: same-net
  projections cross) and `attribute`: used only by the debug dump `TOPO_PATDBG` (`topo/core.rs`): one line per live
  wire of the loop's pick with a projected detour over 1.5, naming the patterns that explain it. In the TW7 runs every
  such wire had at least one (esp 10/10, qmtech 24/24), mostly u_clinch and clinch.
- Crossing-pass profile (pre-loop, esp): detection 0.1 % of the pass, re-plans 89 %, judging 11 %; so an
  incremental detection cache was not built.
Tests: `engine/tests/topo_tw7_patterns.rs` (the approved `u_clinch` board).

## Part D: detour coefficient (`[factors] detour`, default 0)
A connection whose plan is longer than its straight distance gets its length coefficient raised at its next re-lay by
`1 + k (r - 1)²`, r = planned length / straight distance at the start of the cycle (`Sp::detour_amounts`,
`Sp::conn_reg`), oscillating like the other coefficients (Polubasov 2010 «Перекладка проводников»: per-wire
coefficients from the quality of its path). Graded, no threshold. Opt-in: k = 1 added via pairs on short connections
(Net-(D9-Pad4) 0 -> 2 vias in 5/8 seeds for ratio 1.24 -> 1.07); k = 0.5 helped qmtech vias and detours in 5/5 seeds
with the moves on. Test `detour_coefficient_leaves_the_careless_state`.

## Part E: pour cut components (`pourplan::cut_components`)
For each pour piece the plan cuts off: the net, the pads in it not cut off before routing, its islands, the bounding
plan wires of other nets, the area-weighted centroid and the area. Used by the compass (pour-cut places) and by
grid-snap (`pourplan::undo_grid_cuts`: via moves onto the grid that cut a pour go back). The pour repair move that used
it is removed; the plan-side term is r2 (3) in [tw4-eval.md](tw4-eval.md#r2-3-graded-pour-cut-term).

## Approved patterns (user 2026-11-19; `tools/tw7_sketch.py`)
- `terminal_clinch` (Luzin 2015 fig. 18): M straight past N's terminal; expected M round b1, N straight.
- `u_clinch` (fig. 19): M between N's equipotential pads; expected M round b1, N along the edge.
- `detour_trade` (fig. 21b -> c): expected A straight, rails B1 / B2 dip 45° round A's pad, packed at clearance
  (pitch changed by the user 2026-11-19: B1-B2 copper gap 0.20 mm at the V, "bundles tight-packed"). Its regression
  test went with the via-trade move.
