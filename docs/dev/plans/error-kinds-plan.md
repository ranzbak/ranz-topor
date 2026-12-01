# error-kinds: implementation plan

Design: docs/dev/design/error-kinds.md (approved 2026-12-01; its decisions on top win).

Kinds, worst first: short, hole, clearance, edge, width (index 0..4). Open is no kind.

Ranked count = `errors + Σ (w[k] - 1) x kinds[k]`. Each connection counts once: its worst kind, or open
when it has no violation. So `kinds` + the open-only connections = `errors`. That gives
`Σ w[k] x kinds[k] + 1 x open-only`. The open-only connections keep weight 1 (open is no kind and stays
its own key). At all weights 1 this is today's `errors + (k - 1) x shorts`, so the copper is identical.

## Tasks (in order)

1. **Engine options** (`model.rs`): `error_weights: BTreeMap<String, f64>`, empty by default (a missing
   key = 1). `archive.rs`:
   - `KINDS`.
   - `kind_of(viol kind)`: `short` -> short, `hole_clearance` -> hole, `edge_clearance` -> edge,
     `connection_width` -> width, any other -> clearance.
   - `kind_weight(opts, k)`: short = `error_weights.short` or else `short_weight`; at least 1.
   - `kind_extra(opts)`: weight - 1 per kind; short 0 with `pick_shorts` off.

   `diffpair::viol_price` uses `kind_weight(short)`.
   Tests: archive unit tests for `kind_of` and `kind_extra` (defaults, alias, `pick_shorts` off).
2. **Criteria** (`archive.rs`): `short_extra: f64` becomes `kind_extra: [f64; 5]`; new `kinds: [usize; 5]`.
   - `ranked()` is the weighted sum.
   - `covers` / `dominates` also compare `ranked()`. This changes nothing at weight 1, and the archive
     keeps what the pick prefers.
   - `decider_kind(a, b)`: the worst kind whose count differs, else "open".
   - `Objective::decider` key names stay; they are the comparator key list.

   Tests: `ranked` at the defaults equals the old formula; weights change the pick (two variants tie on
   errors but differ by kind); `covers` with weights.
3. **Drawn builder** (`core.rs::criteria`): count each violating connection under its worst kind.
   **Plan**: `Predicted.short_extra` becomes `kind_extra`. `Predicted::kinds()` comes from the parts:
   - short = unlayerable + foreign shorts;
   - clearance = cap count + foreign non-shorts;
   - forced and pour stay unkinded (weight 1).

   `shorts_ranked(on, k)` becomes `ranked_by(&Options)`, and `from_parts(parts, &opts)`.
   `criteria_of` fills `kinds`. P4 `Score` gets the clearance count; `p4_ranked` and the priced extra
   use the same weights.
   Tests: `topo_p5_price.rs` updated plus a kind case. A core unit test: a drawn hole-only connection
   counts under hole, and short + clearance counts under short.
4. **Progress + report** (`control.rs`): a new `ScoreRow` with ranked, kinds, shorts, open, vias,
   length, necking, area, score (= `ranked_value`), shrinkages, violations and penalty.
   - New fields: `best_score`, `last_score`, `loop_score`, `runbest_score`, `last_decider_kind`,
     `error_weights` (5 floats, for the tooltips).
   - `VariantRow` gets `ranked`, `kinds`, `open` and `score`.
   - `table_text` and the report `_variants` / bests markdown get the same columns.

   Fields are only added. Tests: the existing progress asserts, plus one asserting `best_score.kinds`.
5. **Config** (`schema.py` / `config.py`): `[optimize] error_weights` is a table.
   - Keys: short, hole, clearance, edge, width. Values 1..100.
   - Generic table checks: `choices` = the allowed keys, `range` = the value range.
   - Load: `short_weight` and `error_weights.short` both set and different gives the loud finding
     `CFG_WEIGHT_CONFLICT`; `error_weights.short` wins and the finding says so.
   - Docs: `configuration.md` (generated), operate.md, factors.md, README line.

   Tests: test_config cases (bad key, out of range, alias conflict, alias equal = no finding).
6. **UI** (`ui_wx.py`): `SCORE_COLS` = run, round, source, errors, short, hole, clearance, edge, width,
   shorts, open, vias, length, necking, area, score, shrinkages, violations, penalty.
   - `score_rows` reads the `*_score` dicts. Predicted rows show "–" for hole, edge and width.
   - The ranked value is shown as an integer when all weights are integers, else with 1 decimal.
   - The grid goes in a horizontal `wx.ScrolledWindow`. Header tooltips say what each column is (with
     its weight for the kinds).
   - Verdict: "errors +1 (short)".
   - The test parses `Objective::decider` in archive.rs for its key names and fails when a key has no
     column or the order differs. Plus `score_rows` cell tests.

   GUI screenshot in Xephyr :6.
7. **Copper identity at the defaults**: det s0 (rounds=1) with the cached main baselines (`baseline.py
   find`) by `copper_hash`. Local esp + fixtures if no cache matches. Then clippy, targeted tests, report.
