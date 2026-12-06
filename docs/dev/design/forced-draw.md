# forced-draw: the never-drop pass (candidates, lazy pick, graded octilinear DP, choice key)

A run with no legal attempt is drawn anyway on its best geometry, with its violations (never drop,
`[optimize] allow_violations`; "costly, not failed"). Merged from forced-draw (A1c step 2, 2026-11-2x) and nd-perf
(NEVER-DROP-PERF, 2026-11-18). The drawing never narrows a forced run beyond the plan's necks
([necks.md](necks.md)); the local relaxation at the bottleneck is [bundle-turn.md](bundle-turn.md) item 2.

## 1. Candidates and the lazy pick (nd-perf, draw.rs `pick_forced`)

- **Candidates**: the ERBS, the ladder attempts 0-5 with violations, up to 6 relaxed exact paths (`exact_fix_local`
  first, run-wide relaxation only when no local set gives a path), 3 funnels.
- **Why lazy**: every candidate was priced in full (`viols_of`: probe `check_against` calls every 0.5 mm, then every
  50 um round the hits) and only the winner's price was used. bornhack (main 551add2e): never drop 172.6 s of 193.5 s
  drawing, 85-96 % of each slow wire in checker calls (wire 519: 420 k calls, 61.3 s).
- **Rule** (F1, branch and bound): each candidate keeps its checker report; its lower-bound key comes from the same
  report without probes (`viols_measured(.., probe = false)`: each track violation's length at its floor
  `tw.min(len.max(tw))`, never above the exact length). `violation_amount = 1 + depth x len / A` does not fall when
  len grows and the merge sums in the same order, so bound <= exact for (short, total, price), in floating point too.
  Go through the candidates by ascending bound (index breaks ties), price each exactly, stop at the first bound above
  the best exact key, skip an equal bound at a larger index. The winner equals the eager `min_by` (first minimum).
  Code: `pick_by_bound` (pure, unit-tested against `min_by`), `Drawer::{lazy_cand, cand_bound, price_cand,
  pick_forced}`, `ForcedCand`.
- **F2**: `via_reach` prices its reach segments only when `[vias] reach_price` is on (default off; `reach_priced`).
- Result: copper hash = base on every board, every pick the eager pick (bornhack 105/105, qmtech 19/19); bornhack
  never drop 172.6 -> 15.8 s (shared VM: size of the effect, not a benchmark). `TOPO_FORCED_CHECK=1` re-makes every pick
  exhaustively ("FORCED CHECK wire w: same|MISMATCH, bounds held|BROKEN"); `TOPO_FORCEDBG` prints "unpriced". No
  option: the copper is the same.
- Not done: the via reduction and the feedback also call `viols_of`; 3000-point repaired attempts are hopeless
  candidates (candidate-set quality).

## 2. The forced octilinear DP: priced, not refused (octi.rs, `forced`)

- **Before**: `octilinear(.., relax)` treated every clearance shortfall up to the run's deepest violation as free and
  every deeper one as forbidden (a threshold). qmtech: 44-70 % of tested legs refused for clearance, 30-90 % of the
  "legal" ones below the full rule; result no form (72 off-45 segments) or a form the checker found worse.
- **Rule**: the DP runs at the full rule (`relax` 0) and in forced mode prices clearance: every 45° leg and every taut
  piece pays `W_violation x sum violation_amount(depth, len)` over the near objects (depth = need - distance, same
  `need_of`, own-net pads included; len = the leg's length inside the need band, by bisection from the closest point).
  Topology tests (region, strip, walls) stay hard. Everything else is the first draw's DP ([first-draw-45.md](first-draw-45.md)):
  length, bends, jog, `any_angle`, `acute_bend`, `planned_room`, bundle follow, pad exits. One scale: `violation` 1000
  per unit, `any_angle` 15 + 2/mm, so a leg below the rule is never free (Polubasov 2010, «Многовариантная
  оптимизация»: a rule violation is not compensated by length).
- **Shorts first, in two variants** (r1, qmtech `Net-(U9-~{RST})`): `seg_deficit_parts_near` splits each object's
  amount into clearance and short (copper over foreign copper that is not a hole, the edge or a keepout = KiCad
  `shorting_items`). The DP runs twice: a short priced like a clearance unit, and shorts first (`SHORT_FIRST` = 1e4 x
  `viol_nm`). Both forms are measured by the checker; the key picks among taut and the forms (`forced_form_pick`,
  strictly cheaper, first on ties). Why two: the DP prices per leg, the key per object (`merge_viols`), so shorts-first
  alone made 6 of 18 qmtech forms worse by the key. Follow-up (not built): a per-object DP price.

## 3. The choice key (draw.rs `viol_key`, `forced_form_better`)

The taut candidate and its octilinear forms are measured by the checker (`viols_of` + `graze_viols`); the one with the
lower `(short amount, W_violation x amount + W_any x any_angle + W_acute x acute + length mm)` is drawn. Shorts stay
first: KiCad Cleanup deletes a shorting track ([pad-centre.md](pad-centre.md) section 7). Weights from the factor
registry, so `[factors]` overrides apply. Forced via sites use the same short-first order plus a drill tier
([grid-snap.md](grid-snap.md) r3: `force_via_key = [shorts, drill, rest]`).

## 4. Counted, never silent

Each `any_angle` stretch is an event and a warning (core.rs `settle`). Never-drop line (core.rs `forced_free_line`):
"never drop, octilinear: K of N forced runs drawn in their octilinear form; R forced runs keep M free-angle stretches
(X mm) ...", from `stats.forced_octi` and `stats.forced_free_*`. A forced run cannot change layer here (its vias are placed before it): the plan's job
(octi-fallback-layer-first); a drawing-level via pair to the other layer is a proposed follow-up, not built.

## 5. Invariants and tests

- First-draw copper is unchanged by the forced mode (`relax == 0` path byte-identical).
- The forced DP's chosen chain never prices above its own taut chain; the drawn form is the cheaper by the key.
- Lazy pick = eager pick; bound <= exact. Copper identical for any lane count.
- Tests: `seg_deficit` fuzz against a sampling reference; `octilinear_shape_cache_matches_the_reference_loop` (forced
  mode in both loops); forced chain price <= taut price (random fields); the key as a pure function (shorts first, +1
  violation unit loses to a 10 mm free-angle stretch); the warning text; `pick_by_bound` against `min_by`; lower bound
  <= exact on random pad fields; topo_forced_set.rs.
