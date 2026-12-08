# rank-order: one configurable order for judging results

User 2026-12-08: "Can you make the order and weight the PCB's are judged by configurable?"
Today the weights are options, the order is code: `Objective::better` / `decider` in
engine/src/topo/archive.rs hard-code "ranked errors, shorts, then a per-pick order".

## What

One new option, `[optimize] rank` (list of key names, default `[]` = the preset of `pick`).
A lexicographic order: the first key that differs (by more than 1e-9) decides, lower is better.

| key | value of a variant | unit |
|---|---|---|
| `errors` | ranked error count (`Criteria::ranked`: `error_weights` / `short_weight`, nosite) | count |
| `shorts` | connections with a short | count |
| `open` | connections without copper | count |
| `vias` | vias | count |
| `length` | total length | mm |
| `necking` | `neck_mm_per_mm2 x mm2 + neck_via_mm x vias` | mm-eq |
| `score` | the pick's combined value (below) | mm (mm² for objective = area) |
| `area` | occupied area | mm² |
| `penalty` | graded violation price | mm |
| `shrinkages` | necked stretches | count |

`score` stays the one weighted sum the pick already defines (`Objective::ranked_value`):
`best` = length + weight.via x (vias + ω extra) + necking (+ penalty with `best_penalty`);
`errors_weighted` = length + weight.via x vias + penalty; `objective = area` = area + penalty.
Every weight in it is already an option (`[factors] weight.via`, `[vias] priority_weight`,
`neck_mm_per_mm2`, `neck_via_mm`, `best_penalty`); `errors` uses `error_weights`, `short_weight`,
`nosite_depth`. No new weight.

Presets (`pick` expands to its list when `rank` is empty; exactly today's order):
- `best`, `errors`, `shortest`, `vias`, `errors_weighted`, objective `area`: `[errors, shorts, score, shrinkages]`
- `errors_vias_length`: `[errors, shorts, open, vias, length, shrinkages]`

Explicit `rank` overrides only the order; `pick` still says which of the four bests goes to KiCad
and what `score` sums. Validation (engine, loud): unknown name = error naming the valid keys
(serde enum), a repeated key = error; `rank` not starting with `errors` = load warning
("errors not first: Polubasov 2010, «Многовариантная оптимизация»: a violation cannot be
compensated by any reduction of length"). Python schema: list of choices, same checks.

## Where it is used (one order everywhere a pick is made)

`Objective` becomes `{ value: <today's enum, the score / internal prices>, rank: [RankKey; 10] + len }`. `warnings` dropped as a key: it has no score-table column (the dialog shows every pick key).
`better()` and `decider()` loop over the rank keys (decider names: key name; `score` keeps its
today's names "area" / "necking" / "score"). So the final pick, the four bests (overall + their
`obj.better` tie-breaks), the run coordinator's picks (runs.rs), the TopoR loop plan pick
(plan_phase), the progress `last_decider` and the round log line all follow `rank`.
Unchanged on purpose (internal prices, not the pick): `Objective::value` / `base` (P4 round
score, stable meter, schedule), the `Errors` / `Shortest` / `Vias` roles' own keys and the
"fewest errors" pool / champions (they protect variants, they never remove one).

## Archive invariants

1. covers/dominates: `a` covers `b` only when, besides today's Criteria fields, `a <= b` on every
   rank key (`Objective::covers`). So a variant the pick ranks worse never covers (refuses) or
   dominates (removes) one it ranks better, for any rank. Default `best`: `score` is implied by
   length, vias, necking unless `[vias] priority_weight` is non-zero (ω extra = 0 at the default),
   so the default archive is bit-identical. Fixes for non-default configs today: errors_vias_length
   (`open` not in covers), area (`area` not in covers), priority_weight (ω).
2. Cap pruning: the pick and the four bests are never pruned (both from `rank`). The worst-to-prune
   order stays today's (ranked, shorts, value, index) when `rank` equals the pick's preset (bit-exact
   default); a custom rank prunes the worst by the rank order first, then today's key. Note: today's
   default prune key uses value with penalty while the default pick does not; left as is (default
   must not change); a pruned variant can never become the pick later (the pick only improves).

## Literature
Polubasov 2010 «Многовариантная оптимизация» (errors first); TopoR 6.3 manual p. 72 (variant table
sorted by violations, then length), p. 73 (25 mm/via).

## Tests (targeted, rule 14c)
- archive unit tests: each preset's rank list = its old order (better + decider on the existing grid
  test, per preset); a non-default rank on a synthetic archive (`[errors, vias, length]` picks the
  fewest-vias variant, decider names `vias`); `[length, errors]` picks a longer-error variant +
  warning; archive invariant: for a custom rank no kept variant is ranked better than one refused
  or removed by covers (small fuzz over random criteria).
- model.rs: unknown key / duplicate = Err, errors-not-first = load warning; pytest for schema.
- copper hash = main on qm / bh26 / esp det s0 (default unchanged), runs <= 3 units.
