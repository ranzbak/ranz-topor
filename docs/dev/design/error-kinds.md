# error-kinds: count each kind of error, rank by kind, show every pick variable

Status: design APPROVED by the user 2026-12-01 with changes (kind order, open not a kind, weighted sum). Not built.

## User decisions 2026-12-01

- Kinds, worst first: short > hole > clearance > edge > width. Open is not a kind: it stays its own pick key as today (lead's reading of the user's list; user may correct).
- Compare by a weighted sum (approach B), weights descending in that order; defaults chosen by measurement, the starting point 1 each (= today's copper).
- The plan uses the same order and weights (point 4): the loop and the final pick must judge by one rule, else the loop keeps variants the final pick rejects. Kinds the plan cannot predict count 0 there.
- Points 5 (table columns), 6 (verdict names the deciding key), 7 (report variant table) approved.

## Why

User, 2026-11-29: "same amount of errors lower vias is not taken". Two results showed the same
error count and the one with fewer vias lost, and the progress table could not say why. The
pick uses values the table does not show (shorts, one combined value length + mm_per_via x vias
+ neck cost, shrinkages, and whether a row is a predicted plan or drawn copper). The user also
wants errors told apart by kind, because one short and one 0.01 mm clearance violation both
count as one error today.

Asked for:
1. Every variable the pick uses is a column in the UI table ("if there are hidden variables they
   need to be included in the UI table, horizontal scroll bar is okay").
2. One column per kind of error.
3. Approach B: the kinds also become ranking criteria, as graded weights.

## Goals

- G1. Per connection, count its errors by kind in the drawn copper and in the plan.
- G2. A weight per kind in the ranked error count, used wherever today's ranked count is used
  (final pick, Pareto pruning, stable meter, TopoR loop plan pick, rip-up rounds' plan score).
- G3. The progress dialog's score table shows every pick key in pick order plus the per-kind
  counts; a horizontal scroll bar when it does not fit.
- G4. The verdict line names the key that decided (it does today: `last_decider`) and the run
  report's variant table has the same columns.

## Non-goals

- No change of copper at the defaults: all kind weights default to 1 (today's count), and
  `short_weight` keeps its meaning. Better defaults are a separate, measured step (see Open).
- No new violation checks: the kinds are the ones the engine already reports.
- No change to the order of the keys after the error count (shorts, open, combined value,
  shrinkages stay as they are).

## Anti-goals

- Hard tiers ("any short is worse than any number of opens"): user rule, graded factors not
  thresholds.
- A table that still hides a key the pick uses: then the feature failed even if it works.
- Columns that mix predicted and drawn values without saying so.

## How it works today (recon 2026-11-29)

- `archive.rs` `Criteria`: `errors` (connections open or with a violation in their copper,
  counted once per connection), `shorts` (of `errors`), `short_extra` (= short_weight - 1),
  `open`, `violations`, `penalty`, `vias`, `length_mm`, `shrinkages`, `neck_mm2`.
  `Criteria::ranked` = errors + short_extra x shorts.
- Drawn kinds already reported per violation (`route.rs` `ViolationReport::kind`): `short`,
  `clearance`, `hole_clearance`, `edge_clearance`, `connection_width`; plus open connections.
- Plan: `optimise.rs` `Predicted` sums the capacity model's count (over-full edges/cuts, vias
  without a site), unlayerable crossings, forced connections, foreign-copper traversals; `shorts`
  = unlayerable + foreign copper. Compass classes (`compass.rs:32`) name them.
- UI: `ui_wx.py` `SCORE_COLS` = run, round, errors, open, vias, length, source; `score_rows`
  builds the Last round / Last run / Best so far rows; `score_delta` / `last_decider` give the
  verdict line.

## Design (lead's calls, user may correct)

1. One kind list for both phases, named after what the error is on the finished board:

   | kind | drawn (KiCad) | plan (compass class) |
   |---|---|---|
   | short | `short` | `unlayerable`, `foreign_copper` |
   | open | open connection | `forced_path` |
   | clearance | `clearance` | `planner_overfull`, `via_site`, `pad_exit` |
   | hole | `hole_clearance` | (none) |
   | edge | `edge_clearance` | (none) |
   | width | `connection_width` | (none; shrinkage stays its own criterion) |

   Why one list: one weight table, the plan prices an error by what it becomes when drawn.
2. Per connection, its worst kind counts (order short, hole, clearance, edge, width; user 2026-12-01), so
   the sum over kinds equals today's `errors` and an error is never counted twice (Polubasov:
   violations counted per connection).
3. Ranked count = sum over kinds of weight[kind] x count[kind]. Options `[optimize]
   error_weights` (one float per kind, 1 .. 100, default 1 each). `short_weight` stays as the
   short weight's alias (one of the two set = that value; both set and different = loud
   pre-flight finding). At the defaults the ranked count equals today's.
4. The plan's `Predicted` carries the same per-kind counts; the loop's plan pick and rip-up
   score use the same weights.
5. UI score table, columns in pick order: run, round, source (predicted / drawn), ranked
   errors, then one column per kind, shorts, open, value (length + mm_per_via x vias + neck
   cost, the number the pick compares), vias, length, neck cost, shrinkages. A horizontal
   scroll window around the table; header tooltips say what each column is and its weight.
6. The verdict line keeps `last_decider` and names the kind when a kind decided.
7. Run report variant table: the same columns.

## Calls after the builder check (lead, 2026-11-29; user may correct)

- C1 Plan unit: the plan counts per predicted place (as `Predicted::count` already does: an
  over-full edge/cut is one place, shared by its wires), each place under its kind. No new
  per-connection attribution. Plan and drawn counts stay different units, as today; rows say
  "predicted" or "drawn".
- C2 Open: a kind inside the ranked count (weight `open`). The later `open` key in the pick
  order stays where it is, unchanged.
- C3 Options: `[optimize] error_weights` is a table with named keys (`short`, `open`, `hole`,
  `edge`, `clearance`, `width`); a missing key = 1. `short_weight` stays the alias of
  `error_weights.short`; both set and different = loud pre-flight finding. `pick_shorts` off
  turns off only the short weight (as today) and the shorts key.
- C4 Floats: ranked counts compare with a 1e-9 tolerance; the column shows an integer when all
  weights are integers, else one decimal.
- C5 Columns: the authoritative pick order is what the code compares (archive.rs comparator
  and every builder: optimise.rs, core.rs p4_ranked, schedule.rs incomplete). Every key the
  active pick mode reads gets a column, in that order; `value` is one column and its parts
  (length, vias, neck cost) are columns too; `violations` and `penalty` are shown (penalty
  only when the mode reads it). A test reads the comparator's key list and fails when a key has
  no column.
- C6 schedule.rs `incomplete`: in scope if the pick reads it (then it gets the weights and a
  column). Report JSON: new fields added, existing fields kept (harness scripts keep working).
- C7 Plan rows show "–" (not 0) for kinds the plan cannot predict (hole, edge, width).

## Approaches considered

- A. Show only (all columns, no ranking change). Safe, but the user wants kinds to judge by.
- B. Show + graded weight per kind (picked by the user). Defaults keep today's copper.
- C. Strict tiers by kind. Rejected: a hard cutoff, against the graded-factors rule.

## Left to the builder

- Where the per-kind counts are filled (the checker output vs the archive builders), and the
  Progress fields that carry them to the plugin.
- Widget for the scroll (wx.ScrolledWindow or similar), column widths, wording.
- Tests: a unit test per kind mapping, `Criteria::ranked` with weights (defaults = today),
  a synthetic board where two variants tie on errors and differ in kind, plugin table test
  that every `Criteria` key in the pick order has a column (so no key can be hidden again).

## Open (after the build, with the user)

- Measured default weights (e.g. short 3, open 2): a det seed-0 ladder run per candidate set,
  judged in KiCad, before any default change (defaults flip rule: verifier + every test binary).
- The fewer-vias case the user saw: once the columns exist, check which key decided it.
