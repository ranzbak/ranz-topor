# error-kinds: count each kind of error, rank by kind, show every pick variable

Built and merged 2026-12-04 (9467e091); design approved by the user 2026-12-01. Code: `topo/archive.rs` (`KINDS`,
`kind_of`, `count_kinds`, `kind_weight`, `kind_extra`, `Criteria::ranked`, `decider_kind`), `topo/optimise.rs`
(`Predicted::kinds`), `control/progress.rs` (`ScoreRow`), `plugin/topor/ui_wx.py` (`SCORE_COLS`), `config.py`. The pick
order itself is in [factors.md, "Result variants"](../factors.md#result-variants-topoarchivers).

## Why
User 2026-11-29: "same amount of errors lower vias is not taken". The pick read values the progress table did not show
(shorts, the combined value length + via price + necking, shrinkages, predicted vs drawn), and one short and one
0.01 mm clearance violation both counted as one error. Asked for: every pick variable a column ("horizontal scroll bar
is okay"), one column per kind of error, and the kinds as graded ranking weights (approach B).

## Rule
- **Kinds, worst first** (user 2026-12-01): short > hole > clearance > edge > width (`KINDS`, the `error_weights` keys).
  Drawn: `short` -> short, `hole_clearance` -> hole, `edge_clearance` -> edge, `connection_width` -> width, any other
  -> clearance (`kind_of`). Plan (`Predicted::kinds`, per predicted place, not per connection): short = unlayerable
  crossings + traversals of another net's copper; clearance = the capacity model's count (over-full edges / cuts, vias
  without a site) + traversals of a no-tracks rule area; hole, edge, width = 0 (the plan cannot predict them).
- **Open is no kind** (user 2026-12-01): open connections, pour islands the stitching could not join, forced plan
  connections and cut-off pour terminals count 1 each and stay their own pick key.
- **Per connection its worst kind counts** once, so the kinds plus the errors of no kind = `errors`; no error counts
  twice (Polubasov: violations counted per connection).
- **Ranked count** = `errors + Σ (w[k] - 1) x kinds[k]` (+ the no-site shortfall at the clearance weight,
  graded-nosite-pick). `[optimize] error_weights` = a table with named keys, values >= 1 (below 1 refused), missing
  key = 1. At all weights 1 it is the plain count (TopoR 6.3 manual p. 72), so the default copper did not change.
  `short_weight` is the alias of `error_weights.short`; both set and different = the warning `CFG_WEIGHT_CONFLICT`, the
  table wins. `pick_shorts = false` turns off only the short weight (as before).
- **One rule for loop and final pick** (user point 4): the same weights in the final pick, Pareto pruning (`covers` /
  `dominates` also compare `ranked()`, so the archive keeps what the pick prefers), the stable meter, the TopoR loop's
  plan pick and the rip-up rounds' plan score, and `diffpair::viol_price`. Ranked counts compare with a 1e-9 tolerance.
- **Graded, not tiers**: strict tiers by kind ("any short is worse than any number of opens") were rejected
  (graded-factors rule). Showing only, without ranking by kind (approach A), was rejected by the user.

## Progress table and report
- Every key the pick reads is a column (`SCORE_COLS`): run, round, source (predicted / drawn), errors (ranked), short,
  clearance, vias, length, area, score (the value the pick compares), shrinkages, violations, penalty, hole, edge,
  width, open, necking. Plan rows show "–" for the drawn-only keys (`DRAWN_KEYS`). A horizontal scroll window, row
  names outside it; header tooltips give each kind's weight (from the run's options). The ranked count shows as an
  integer when all weights are integers, else with one decimal.
- Verdict line: `last_decider` plus the kind (`decider_kind`: the worst kind whose count differs, else "open"), e.g.
  "errors +1 (short)".
- The run report's variant table has the same columns. Progress fields were only added (`best_score`, `last_score`,
  `loop_score`, `runbest_score`, `last_decider_kind`, `error_weights`), so harness scripts keep working.
- A test parses the comparator's key list and fails when a pick key has no column or the order differs.

## Tests
`archive.rs` `error_kinds_worst_kind_per_connection_and_weighted_rank`; `engine/tests/topo_pick_shorts.rs`; kind
cases in `engine/tests/topo_p5_price.rs`; `tests/plugin/test_score_progress.py`; config cases (bad key, out of range,
alias conflict, alias equal = no finding).

## Open (with the user)
- Measured default weights (for example short 3, open 2): a det seed-0 ladder per candidate set, judged in KiCad,
  before any default change.
- The fewer-vias case the user saw: with the columns in place, check which key decided it.
