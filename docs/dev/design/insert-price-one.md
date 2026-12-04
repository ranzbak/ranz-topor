# insert-price-one (CB-3): one documented set of plan prices, one unit (mm)

Branch `insert-price-one` off main 8b413cb4. Phase 1 = this note; no code before the lead's reply.
Findings PL-2/RA-3, RA-5, PL-7, PL-8 (code-health parts PL, RA on 9bc76989), re-located after CH-7..CH-14 and D1-D5.
Literature: Polubasov 2010 (`docs/literature/polubasov2010-topor-inside.html`, «Оптимизация разводки»): a wire is
taken out and laid "along a cheaper path", and the path's cost is ONE integral criterion `S = Σ kᵢ·xᵢ`. The search
and the keep test therefore have to price the same `xᵢ` with the same `kᵢ`.

## 1. Today (main 8b413cb4; all paths under `engine/src/topo/`)

| # | Function (file:line) | Used for | Terms |
|---|---|---|---|
| C1 | `init.rs:542` `Search::expand`, with `arc_chords` :480, goal :554-581, `through` :615-624, cost :685-697 | P2 search, every placing | length (taut), crossing (×`free_mul`), same-net crossing, LayerForced (`pin_through` :740), overflow against the room of the PINNED layers, necking (neck floor), squeeze on the best pinned layer, congestion, ignored rule, wall, blocks_pad, site (`site_mm`), end `adj` (branch reward / SMD cost), junction angle, dangling turn |
| C2 | `factors/mod.rs:442` `insert_events` → `moves.rs:165` `path_cost`, `:184` `path_price` | loop keep (`loop_body.rs:46` `Rr::price`), crossing pass and P4 moves (`Topo::keeps` `moves.rs:242`) | length, crossing, blocks_pad, LayerForced (`layer_walk` :769), overflow against `room_across` (`init.rs:917`: the SUM over the allowed layers, the pre-D6a rule), unlayerable as Overflow, congestion, ignored rule, squeeze on `room_best_layer` (`state.rs:1701`). MISSING vs C1: necking, junction angle, dangling turn, site, branch/SMD `adj`, `free_mul`, pinned room |
| C3 | `init.rs:1185` `lay_price` | relay after uncross (`init.rs:1205`, from `plan_phase.rs:364`; `relay_after_uncross` = true by default) | length + crossings only |
| C4 | `layers.rs:1349-1354` (2 layers), `Costs` :1500-1546 + `n_cost` :1549 (N layers) | P3 labelling | `via`×ω + `cap_mm`×site amount; N: + plane length, plane cut |
| C5 | `refine.rs:76` `keep_rule`, `cost_of` :2017; closures `layers.rs:1408`, `:1445` (2 layers), `:1887-1888`, `:1912-1913` (N) | P3 capacity refinement | trans/unary as C4 without site + `overflow`×(1 + over/pitch) + via squeeze / oblique `sq` + no-site |
| C6 | `moves.rs:579` `Labels::apply` | floating up (`loop_body.rs:839`), P4 label moves (`plan_phase.rs:1138`) | `via`×ω only |
| C7 | `loop_body.rs:71-94` `Rr::violations` + `optimise.rs:995` `reroute_set`; `loop_body.rs:305` `reg_price` | loop single-wire keep | C2 (try registry, `overflow` and `via` zeroed) + `viol_mm`×graded (`Judge::measure` `plan_phase.rs:521`) + `via`(try weight)×`vias_w` |
| C8 | `archive.rs:338-348` `Objective::value/base`, `optimise.rs:898` `evaluation`, `loop_body.rs:231` `eval_now` | archive, variant pick, loop whole-board moves, `pair_move` keep | length + `mm_per_via`×vias (COUNT, no ω) + necking (Best) + `viol_mm`×graded |
| C9 | `core.rs:995` `p4_victims` | P4 victim choice | `(1+d)/(2+d)` per item: a ranking, not a price |
| C10 | `plan_phase.rs:839` `score` + `:862` `p4_better` | P4 round pick, P4 moves keep, crossing-pass keep (also inside the loop, `loop_body.rs:883`) | length/area + `mm_per_via`×`vias_w` + `cm.total()` (`overflow` = 50 per edge-layer, + `sq`) + 50×(unlayerable + foreign copper); no forced, neck depth, pour, no-site depth |
| C11 | `viaopt.rs:420` `gap_at`, `:483/:511` `deficit_cost*` | via relocation | CB-2's (one owner there), not here |
| C12 | `escape.rs` `badness`, `detour_price` | — | deleted with TW5/TW7 (D2); only `detour_k` (`loop_body.rs:281`) remains, a length coefficient |

Also: `Topo::path_cost` adds `over_mm` per Overflow event on top of the Overflow event's own price, plus an
"unsafe pass" count (`moves.rs:172-181`): overflow priced twice. `[optimize] mm_per_via` (`model.rs:1303`) and
`[factors] weight.via` (`factors/via.rs`) are two knobs for one via (both 25). The search prices a via
(LayerForced) without ω; the loop keep, layering and labels price it with ω; the archive by count. RA-5: of the four
relay copies only two are left (`Rr::place` + `reroute_set`; `pair_move` `loop_body.rs:504`); `held_relay` and
`loop_p4` went with D2. They keep by different judges (C7 vs C8).

## 2. The one set (after CB-3)

Factors get a class: **local** (length, crossing, same-net crossing, blocks_pad, congestion, ignored_rule, squeeze,
necking, junction_angle, dangling_turn, branch, smd_through, via_site_social, reroute) and **board** (overflow,
violation, via): a board term is an estimate in the search and is measured in every keep. `Factor::board()` +
`Registry::local()` replace the ad-hoc zeroing at `loop_body.rs:305`.

| Price | Replaces | Definition (mm) |
|---|---|---|
| **P1 `insert_events`** (wire insertion) | C1, C2, C3 | The events of a path with its two `TreeEnd`s. The search keeps its incremental arithmetic but takes every term from the same helpers: `State::pass_terms` (pin, pinned room, overflow, neck, squeeze; from `expand` :604-697), the crossing walk (`arc_chords`), the end terms (`end_mask`, `adj` → Branch/SmdThrough, JunctionAngle, DanglingTurn). New event `Unlayerable` (violation factor; today P2 already prices it at `viol_mm` through `Placer::weights`). Search-only steering (cross_scale retries, wall fallback, congestion floor, loop `conn_reg` scaling) becomes `Registry::scaled`, never an `InitWeights` override, so a keep with the same registry sees it. `lay_price` → `path_price`. `Topo::path_cost` = `path_price`; the `over`/unsafe double term goes. |
| **P2 `Judge::evaluate`** (one board) | C8, C10, C7's board part | `E = Objective::value(c) + viol_mm × errors` with `c` from ONE criteria builder (`Sp::criteria` and `score`'s length/area loop merge). Read by the P4 round pick, P4 moves, the crossing pass (its judge is the caller's: RA-3), `eval_now`, `try_layers`, `pair_move`, the archive. The relay keep (C7) = Σ local `path_price` (try registry) + reroute counters + E's board terms after − before; `pair_move` goes through `reroute_set` with its stretch price as `extra` (RA-5). |
| **P3 one via price** | PL-7 | `weight.via × ω(wire)` in the search (LayerForced, crossing vias), P1, C4/C5/C6, the relay keep (emphasis × oscillation on top, documented), E and the archive (`Criteria::vias_w`: plan = `lr.vias_w`, drawn = Σ ω of the drawn vias), `pair_len_price`. `[optimize] mm_per_via` goes (decision: migrate a set value to `weight.via` with a warning, or refuse). |
| **P4 `LayerCost`** | PL-8, C4/C5/C6 trans+unary | `trans(w, a, b) = via×ω(w) + ½·cut·planes`, `unary = plane_mm × share`, `site` only in the domain graph (the refinement prices sites through CM1, on purpose). Built once; passed to the domain graph, `refine*` (2 and N layers) and `Labels`. |

Stays separate, documented in docs/dev/factors.md: C5's capacity objective (P3 minimises over-full at the `overflow`
weight, a present cost, while every keep counts it at `violation`; aligning them is weight tuning → listed as a
decision, not done), C9 (ranking), C11 (CB-2). `route_all_once` (`init.rs:1302`) is a test/learn copy of
`Placer::place`; it follows P1 automatically.

## 3. Tests (failing first, all in `engine/tests/topo_p5_price.rs`, fixtures from its `board()`/`door()`)

1. `the_search_cost_is_the_event_price`: board factors zeroed in one registry; for a pinned stretch (another net's
   SMD pad), a necked pass, a junction end at an angle, an SMD-through branch, a free crossing: the goal cost the
   search returns (`search_tree` exposes it) = `path_price(events(path))` ± 1e-6. Main fails on all five.
2. `a_move_the_search_prefers_is_never_refused_by_the_keep` (the brief's test): a wire whose old path differs from
   the search's path only by local terms (necking, then junction angle) → `Sp::reroute` keeps it. Plus a fuzz over
   the `loop_local_fuzz` fixtures: whenever search cost(new) < search cost(old) by > 1e-6 and the board terms are
   equal, the keep keeps.
3. Per merge: `relay_keeps_by_the_search_price` (C3), `an_overflow_pass_is_priced_once` (Topo),
   `a_crossing_group_the_loop_values_is_kept_inside_the_pass` (RA-3), `pair_move_and_reroute_keep_by_one_price`
   (RA-5), `one_via_price_everywhere` (weight.via moves P2 and the pick alike; `mm_per_via` handled as decided),
   `layer_cost_is_one` (the 5 builders give equal numbers). Mutant per merged line.
Judged by: topo_p5_price, topo_p5_loop, loop_local, loop_local_fuzz, topo_reroute52, topo_pair58, topo_thick_layer,
factors/moves/layers in-file tests. (`escape_cost` no longer exists.)

## 4. Commit order
- **S1 moves**, copper = main on qm, esp, bh26 (det s0, copper_guard): (1) `LayerCost`; (2) one criteria builder;
  (3) `Factor::board` + `Registry::local`; (4) `pass_terms` + crossing walk + end terms out of `expand` (search
  only); (5) `Sp::relay_set` shared body for `Rr::place` and `pair_move`, today's two judges kept; (6) `Objective`
  takes its via price from one field filled where `mm_per_via` is read today.
- **S2 logic**, one commit per merged price with its failing test: (a) P1 in `insert_events` (C1 = C2);
  (b) C3 → `path_price`; (c) Topo double overflow; (d) P2 evaluation for P4 + crossing pass (RA-3); (e) relay keep
  one (RA-5); (f) one via price incl. ω and `mm_per_via` (PL-7).
- Then one det s0 run per board on the final tip (qm, esp, bh26 = the qmtech PCB under BornHack-2026 rules),
  copper reported, not chased. Defaults: ω = 1 and via = mm_per_via = 25, so (f) is copper-identical at defaults;
  (a)-(e) change copper.

## 5. VIA-PRIORITY-PICK (F1, parked) and the nearest-site idea
- F1 (`tests/topo_thick_layer.rs:574`, ignored): the variant pick values vias by count at `mm_per_via`
  (`archive.rs:344-345`), blind to ω; the P4 score and the loop keep already use `lr.vias_w`. The one via price (S2 f)
  fixes it as a SIDE EFFECT: P's via costs 25·ω(P) in the pick, as in the layering. The test is expected to pass then
  (not run). Because the user parked F1, the lead decides whether (f) takes ω into the pick now (it is the same
  formula, otherwise the via price stays two prices) or keeps the pick on count and F1 stays parked.
- "Look along the path for the nearest via site" (CB-2 note §4, RCA2 ROOT-1): NOT a unification. No price function
  does it today; it is new search work (a no-site interval extends its search beyond its events). → deferred, new
  routing feature. The unifying part is a lever, not new code: the site amount is one formula
  (`Packer::site_amount`, `pack.rs:677`), priced in P2 (`via_site_social`, default 0), P3 (`site_price`, default off)
  and the measure (no-site count + depth at `viol_mm`, on). So the keep prices a missing site that the search does
  not see: the reverse of test 2. Making P2/P3 price it at the measure's weight is a defaults flip (CB-2 S3 arm) →
  decision.

## 6. Decisions for the lead
1. `mm_per_via`: migrate to `weight.via` with a warning (proposed), or refuse.
2. F1: take ω into the pick in S2 f (proposed, same formula), or keep F1 parked.
3. `sq` (via squeeze + oblique, mm) is in C10 and in the refinement, not in the loop measure. Put it into E as an
   mm term (proposed: the layering minimises it, so the keep should see it), or drop it from P4.
4. Not done, listed: P3's capacity at `overflow` vs keeps at `violation`; P2/P3 site price at the measure weight.
Budget phase 2: Hetzner ≤ EUR 3 per brief. S1: 3 local det s0 units (qm-size). S2 end: 3 VM units.
