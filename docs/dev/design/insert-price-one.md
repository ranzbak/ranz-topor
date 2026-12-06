# insert-price-one (CB-3): one set of plan prices, one unit (mm)

Built and merged 2026-12-04 (617dd0db). The rule as the code has it today is in
[factors.md, "One price for search and keep"](../factors.md#one-price-for-search-and-keep): P1 insert price = the search's
own cost of the path (`State::path_cost`, read through `moves::insert_price`), P2 one board evaluation, the relay keep,
P3 one via price (`weight.via x ω`), P4 `LayerCost`. This note keeps why it was done and what was decided.

Literature: Polubasov 2010 (`docs/literature/polubasov2010-topor-inside.html`, «Оптимизация разводки»): a wire is taken
out and laid "along a cheaper path", and the path's cost is ONE integral criterion `S = Σ kᵢ·xᵢ`. So the search and
the keep must price the same `xᵢ` with the same `kᵢ`.

## What was wrong before (code-health findings PL-2/RA-3, RA-5, PL-7, PL-8)
Twelve price functions priced a wire or a plan; the ones that disagreed:
- The keep (`insert_events` -> `path_price`) lacked terms the search priced: necking, junction angle, dangling turn,
  via site, branch / SMD end rewards, `free_mul`, the room of the pinned layers (it used the sum over the allowed
  layers). So a move the search preferred could be refused by the keep.
- The relay after uncross (`lay_price`) priced length and crossings only.
- `Topo::path_cost` priced overflow twice (the event's own price plus `over_mm` and an "unsafe pass" count).
- Two knobs for one via (`[optimize] mm_per_via` and `[factors] weight.via`, both 25); the search priced a via without
  ω, the loop keep and the layering with ω, the archive by count.
- P4's round pick and the crossing pass judged plans by their own `score` (overflow at 50 per edge-layer, no forced,
  neck depth, pour or no-site depth), the loop by another evaluation; the single reroute and the pair move kept by
  different judges.

## Decided in the build (2026-12-04)
1. `[optimize] mm_per_via` removed, not migrated: a set key warns `CFG_REMOVED_KEY`; `weight.via` is the one via price.
2. ω in the final pick too (the parked F1 case): `four_layer_wide_keeps_its_layer_through_the_variant_pick` passes.
3. The via squeeze `sq` is part of the board evaluation in mm (`MeasureParts::sq`; test
   `the_plan_prices_the_via_squeeze`).
4. Not done, still separate on purpose: the capacity refinement minimises over-full at the `overflow` weight while
   every keep counts it at `violation` (weight tuning, a decision); `p4_victims` (a ranking, not a price); the via
   relocation's deficit (CB-2, [via-room.md](via-room.md)).
5. A path the search cannot walk is a bug: counted in `PRICE_MISS`, reported once, priced as its connection left open
   (`Event::Open`), never by a second price list.

## Not built
"Look along the path for the nearest via site" (RCA2 ROOT-1): not a unification but new search work (a no-site interval
would extend its search beyond its events). Deferred as a routing feature. Related lever, a defaults decision: the site
amount is one formula (`Packer::site_amount`) priced in P2 (`via_site_social`, default 0), P3 (`site_price`, default
off) and the measure (no-site count and depth at the violation weight, on); so today the keep prices a missing site
the search does not see.

## Tests
`engine/tests/topo_insert_price.rs`: `the_search_cost_is_the_path_price`,
`a_move_the_search_prefers_is_never_refused_by_the_keep`, `relay_keeps_by_the_search_price`,
`an_overflow_pass_is_priced_once`, `the_search_prices_a_via_at_its_priority_weight`, `a_path_is_priced_to_its_own_end`,
`a_path_round_a_pad_is_walked`, `an_unwalkable_path_is_priced_as_open`, `p4_and_the_loop_judge_a_plan_by_one_evaluation`;
`engine/tests/topo_thick_layer.rs`: `one_via_price_everywhere`, `the_pick_prices_a_via_at_its_priority_weight`.
Copper changed on purpose and was reported, not chased (det s0: esp DRC 35 -> 7, qmtech 138 -> 108, bh26 = qmtech PCB
under BornHack-2026 rules 65 -> 120).
