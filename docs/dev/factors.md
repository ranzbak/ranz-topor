# Writing a social factor

A factor prices one thing a route does. The search, the layering and every keep sum the prices of a candidate; the
router picks the cheapest. This guide is for contributors adding or changing a factor. Users change weights, scopes
and report levels in `topor.toml [factors]`; the user reference with every name and default is
[configuration.md](../user/configuration.md#factors).

Code: `engine/src/topo/factors/` (one file per factor; `mod.rs` holds the trait, events, registry and the per-move
evaluation). Pipeline names used below: P1 = projection (the triangulation of the board), P2 = initial routing (the
topological search), P3 = layer assignment, P4 = negotiated rip-up and reroute plus local moves; the TopoR loop runs
after them.

## Trust model

**Factors are trusted code.** A factor file runs inside the router with full access to the engine: there is no
sandbox and no WASM. Only add factor files you trust, and review a factor PR like any engine code. Two rules hold for
every factor:

1. **Deterministic.** No `HashMap` iteration, no clocks, no unseeded randomness. The same state and the same move give
   the same price on every run and every thread count.
2. **Read-only.** A factor reads the topology state; only moves write it. `Factor::amount` gets an event, not the
   state; the state queries below are the only way a factor learns about the State.

Hard rules are not factors. Fab limits read from KiCad (minimum width, clearance, hole size, copper to edge) never
bend. A KiCad check whose severity is set to `ignore` is not hard either; see [ignored rules](#ignored-kicad-checks).

## The pieces

| Piece | What it is |
|---|---|
| `Event` | Something a move does, with typed fields: `Length`, `Via`, `LayerForced`, `Crossing`, `PlaneLength`, `PlaneCut`, `Necking`, `Unlayerable`, `Overflow`, `Squeeze`, `ViaSqueeze`, `BlocksPad`, `Congestion`, `IgnoredRuleViolated`, `Rerouted`, `Branch`, `JunctionAngle`, `DanglingTurn`, `Violation`, `Open`, `AnyAngle`, `AcuteBend`, `DpUncoupled`, `DpSkew`, `DpGapDeviation`, `DpViaUnpaired`, `DpPolarityCross`, `ViaSite`. |
| `Factor` | Prices events: `amount(&Event) -> f64` is how many of the factor's units the event is (0 = not mine). Cost = weight x amount, in mm of copper. |
| `Registry` | The factors with weight, scope and report level resolved from `topor.toml` (`FactorConfig`). `price(event, wire)`, `cost(state, move, wire)`, `findings(events, wire)`; `Registry::local` = the same with the board factors at 0. |
| `Move` | A candidate change, read-only. Today `Insert { wire, path, tris, scale }`. `events(state, move)` derives its events. |
| State queries | `demand(e, mask)`, `room(e, layer)`, `crossings(wire)`, `passes_between(o1, o2)`: how factors and the report look at the state. |

```rust
pub trait Factor: Send + Sync {
    fn name(&self) -> &'static str;          // key in [factors] tables and in report lines
    fn doc(&self) -> &'static str;           // one sentence for the reference
    fn unit(&self) -> &'static str;          // "per mm", "per via", ...
    fn default_weight(&self) -> f64;         // mm per unit
    fn default_follows(&self) -> Option<&'static str> { None } // unset weight = this factor's weight
    fn board(&self) -> bool { false }        // true: measured on the whole board in every keep
    fn default_report(&self) -> Report { Report::Off }
    fn amount(&self, ev: &Event) -> f64;     // units of this factor in ev
    fn describe(&self, ev: &Event) -> String // one report line
}
```

## Template

Copy `engine/src/topo/factors/via.rs`:

```rust
use super::{Event, Factor};

pub struct MyFactor;

impl Factor for MyFactor {
    fn name(&self) -> &'static str { "my_factor" }
    fn doc(&self) -> &'static str { "What it prices, in one sentence." }
    fn unit(&self) -> &'static str { "per thing" }
    fn default_weight(&self) -> f64 { 0.0 }          // a new factor ships at 0 unless the plan says otherwise
    fn amount(&self, ev: &Event) -> f64 {
        match *ev { Event::Crossing { same_net: false, .. } => 1.0, _ => 0.0 }
    }
}
```

Then:

1. `mod my_factor;` and `Box::new(my_factor::MyFactor)` at the **end** of `standard_factors()` (`mod.rs`): the
   fluctuation draws one number per factor in registry order, so a factor added in the middle changes every seeded run.
2. If it needs a new event kind, add the variant to `Event` (typed fields, units in the doc comment) and emit it from
   `events()` or from the code that makes the thing happen. Existing factors ignore it.
3. Add the name and default to the `[factors] weight` text in `plugin/topor/schema.py`, run
   `PYTHONPATH=plugin python -m topor.docs_gen --write`, and extend the list in
   `the_factor_reference_matches_the_schema_text` (`engine/tests/topo_g0.rs`); `docs_gen --check` must be green.

## Weight, scope, report

```toml
[factors]
weight = { crossing = 40.0, via = 30.0 }   # mm per unit; absent = the factor's default
scope  = { via = "tier:1" }                # "all" (default) or "tier:N"
report = { crossing = "info" }             # "off" | "info" | "warning"
```

An unknown factor name or a bad value is a problem string from `Registry::from_config`; the default is used.

## The factors

Defaults, units and the user-facing meaning are in [configuration.md](../user/configuration.md#factors); this table
adds where each is priced, its formula and its source. All are graded: no cutoff, no threshold.

| Factor | Default | Where and how |
|---|---|---|
| `length` | 1 per mm x (w+s)/(w0+s0) | copper length |
| `via` | 25 per via, board factor | a via; where the layers a wire can use run out (P2's layer pin) it counts once per change. The one via price everywhere is weight x ω(wire) ([below](#one-price-for-search-and-keep)) |
| `crossing` / `same_net_crossing` | 20 / 0 per crossing | two nets cross in P2 / a net crosses itself |
| `plane_signal` / `plane_cut` | 10 per mm / 25 per cut | signal copper on a plane layer (on top of its length) / a signal wire cutting a plane; half of `plane_cut` per change into or out of the plane in the layer cost |
| `necking` | 30 per stretch x (1 + depth / width), warning | a stretch narrower than the netclass width; P2 prices it where a stretch starts to neck (the plan decides the widths, TopoR 6.3 manual p. 56, pp. 72-73) |
| `shrinkage` | 30 (follows `necking`) | prices nothing since 2026-12-04 (it was the cut capacity model's shrinkage level, removed). Kept so an old topor.toml and the factor order stay valid. No `Event` |
| `overflow` | 50 per pass, board factor | a pass through an over-full cut; inside the search an estimate, in every keep measured on the board |
| `congestion` | 10 per pass per round | a pass through a cut that was over-full in earlier P4 rounds (history, PathFinder) |
| `squeeze` | 5 per fully squeezed pass | a pass between two stretches that leaves the cut less than one track pitch of slack on its roomiest layer (linear) |
| `via_squeeze` | 5 per fully squeezed passage-layer, warning | a via whose passage next to it keeps less slack than one via diameter (linear); P3/P4 put each via where this is least; a drawn via with less than half a diameter of slack is reported ("via in a narrow pass") |
| `blocks_pad` | 30 per pad | a stretch takes the last free entry sector of another net's pad that has no wire yet |
| `ignored_rule` | 100 per violation, warning | a violated KiCad check set to ignore ([below](#ignored-kicad-checks)) |
| `reroute` | 5 per earlier reroute | a connection moved again after `count` earlier reroutes; the negotiated rip-up takes such a wire out last |
| `branch` | 1 per branch point or through-pad, subtracted | a connection end joining its net's routed copper at a branch point or a pad already carrying a trace (`[search] net_tree = "free"`); a goal-cost adjustment in the multi-source search (A* stays exact) |
| `smd_through` | 0 per extra trace end on an SMD pad | assembly cost of a through-pad (off so it does not cancel `branch`) |
| `junction_angle` | 10 x (w + s) mm x ψ(θ) | a new trace leaving a junction at angle θ to the nearest arm; ψ(θ) = (sec(60° − θ/2) − 1) · sin 60° / sin(θ/2) below 120°, 0 from 120° (Ras, Swanepoel & Thomas arXiv 1605.01172 Prop. 7.3 p. 12 times the wedge factor; Steiner optimum 120°, Popov & Popov EDN 2013); priced at the goal and when leaving a junction seed |
| `dangling_turn` | 0, opt-in (e.g. 4) x (w + s) mm x (1 − cos θ) | a trace continuing a dangling end (`[search] dangling_ends = "continue"`) at angle θ off the hand track's direction: 0 straight on, 0.29 at 45°, 1 at 90°, 2 straight back |
| `neck_depth` | 0, opt-in (e.g. 1000) per necked bottleneck stretch x d² | the TopoR loop's measure (`Predicted::with_neck`): per bottleneck cluster of a wire's planned passes (`State::refit_wire`) d = (need − room) / (w − floor) at its tightest edge, clamped to [0, 1]. TopoR 6.3 manual p. 56: the minimum width "unless a different path is available". No `Event` |
| `via_site_social` | 0, opt-in, per crossing x min(own, crossed) site amount | the search (`InitWeights::site_mm`, `init::arc_chords`): crossing another net's stretch costs weight x min(A_own, A_o); A = 1 + deficit / (d + s) without a via site, 0 with one (`Packer::site_amount`); A_o of the crossed wire's via interval through the triangle (`State::site_k`). Polubasov 2010 «Перекладка проводников» fig. 4. `Event::ViaSite` |
| `any_angle` | 15 per stretch + 2 per mm, warning | `[drawing] style = "octilinear"`: drawn copper not at 0/45/90 degrees (`Event::AnyAngle`); the octilinear drawing (`topo/octi.rs`) keeps any angle only where no 0/45/90 shape fits in the lane; `[drawing] any_angle = "forbidden"` makes it a drawing failure |
| `acute_bend` | 50 per bend x (1 + (90 − interior) / 90), warning | a bend sharper than 90 degrees (`Event::AcuteBend`); `[drawing] acute = "forbidden"` never makes one |
| `planned_room` | 5 per mm x (d/p + (d/p)²) | drawing only: a wire drawn early inside the room the plan keeps for a lane neighbour not drawn yet (d = depth, p = width + clearance; Bast, Brosi & Storandt 2020 §4.3 Fig. 8 p. 7; Dayan 1997 pp. 15-16 Fig. 6). Also the drawing's own vias (`draw.rs` `via_plan_price`, `via_pair_price`): a via disc inside another net's planned corridor, a via pair leaving the wires planned between them less than they need, and free room short of one via diameter, each `pitch x (x + x²)`; in the first triangle with a valid site the least price wins, then the most room (Dayan & Dai 1991 UCSC-CRL-91-40 §6-§8 p. 6). No `Event`, not reported |
| `violation` | 1000 per violation + 1000 per 0.01 mm² of depth x length, warning, board factor | never drop (`[optimize] allow_violations`): copper drawn on its least violating geometry (`Event::Violation`); a connection without copper is `Event::Open` (its pitch over its straight length). The archive counts each connection with violations as one error (Polubasov 2010 «Многовариантная оптимизация»: a violation is not compensated by any length). In the plan (`optimise::foreign_copper`) a traversal through copper of another net or a no-tracks area counts as one predicted violation; a surviving drawn short is a CRITICAL warning |
| `off_grid` | 0.15 per bend fully off the grid | octilinear drawing with `[drawing] grid_snap`: a bend graded by its distance to the nearest KiCad grid point over half the grid diagonal; run ends (pad centres, vias, T points) never pay. No `Event` |
| `pad_off_centre` | 0 (off) per end x (x + x²) | drawing: a trace end that KiCad's Cleanup leaves inside its pad off the centre (a first leg Cleanup deletes, a branch T in the pad), x = distance / (w + s); the run report counts these ends on every run (user 2026-11-26). No `Event` |
| `dp_uncoupled` | 1 per mm + 4 per mm past the maximum (smooth knee, `diffpair.rs` `knee`) | pair length not coupled at the gap (KiCad's measure: max(len P, len N) minus coupled length); maximum from `diff_pair_uncoupled (max ..)` or `[diffpair] max_uncoupled_mm` |
| `dp_skew` | 10 per mm + 4 per mm past the maximum | length difference P − N; the report gives the bend estimate `sum 2 s p tan(theta/2)` (0.83 x pitch per 45° bend; [kicad-diff-pairs.md](kicad-diff-pairs.md) 3.3); maximum from `skew (max ..)` or `[diffpair] skew_max_mm` |
| `dp_gap_deviation` | 5 per mm x dev / (dev + tolerance) | parallel pair tracks at a gap off the target by more than `[diffpair] gap_tolerance_mm` |
| `dp_via_unpaired` | 25 per via, warning | a via on one track of a pair without a partner via (reserved: the coupled drawing always places pairs) |
| `dp_polarity_cross` | 1000 per connection, warning | P and N swap sides between the ends of a coupled pair connection |

Do not tune a default to make a gate agree.

## Ignored KiCad checks

When a check is set to `ignore` in KiCad (Board Setup, Violation Severity; for example `copper_edge_clearance` on a
private board), topor does not treat it as a hard rule. A violation of it is an
`Event::IgnoredRuleViolated { rule, at, amount_nm }`, priced by `ignored_rule` and reported as a warning at `at`. The
rule's value is read from KiCad every run and never written into topor. P2 prices it: with the check ignored the
projection bounds the cuts at the outline with a clearance of 0 (`Projection::edge_clear_ignored` keeps the rule's
value), and a pass that fits on a layer only without the rule pays `ignored_rule` once per cut. The drawing reports
the segments that really violate it. Tested in `engine/tests/topo_s3.rs`.

## Using a factor from the search

The search holds no constants. `InitWeights::from_registry(&registry, &WireCtx { net, tier })` asks the registry for
the price of the events the search creates (a crossing, a layer-forcing pass, an overflow, one mm of length);
`route_all_reg` does it per connection, so a `scope` takes effect. `Registry::cost(&state, &Move::Insert { .. },
&wire)` is the same total over the events of a whole path, read-only on the state.

## One price for search and keep

Polubasov 2010 («Оптимизация разводки»): a wire is taken out and laid "along a cheaper path", and the path's cost is
one integral criterion `S = Σ kᵢ·xᵢ`. So the search and every keep price the same `xᵢ` with the same `kᵢ`, all in mm
(CB-3, 2026-12-04). Factors are **local** or **board** (`Factor::board`: overflow, violation, via): a board term is
an estimate in the search and is measured on the whole board in every keep.

| price | where | definition |
|---|---|---|
| insert price | `State::path_cost` (`topo/init.rs`), read through `moves::insert_price` by `Topo::path_price` (P4 moves, crossing pass) and `Placer::path_price` (the loop's re-lay; tree ends via `Placer::wire_ends`) | the search's own cost of the path with its two ends: taut length, crossings, LayerForced, overflow against the pinned layers' room, necking, squeeze, congestion, ignored rule, blocks_pad, via site, end rewards, junction angle, dangling turn; a crossing no layer separates = `Event::Unlayerable` at the violation weight. A path the search cannot walk (a bug, counted in `PRICE_MISS`, reported once) is priced as its connection left open (`Event::Open`) |
| board evaluation | `evaluation(obj, plan_criteria(..))` (`topo/optimise.rs`, `topo/core.rs`) | `Objective::value(c) + violation x errors`, `Objective::base = length + weight.via x (vias + Σ(ω − 1)) + necking`, via squeeze in mm (`MeasureParts::sq`). Read by the P4 round pick, P4 moves, the crossing pass, the loop's whole-board moves and, on drawn copper (`assemble::criteria`), by the archive and the final pick |
| relay keep | `Sp::relay` -> `reroute_set` (`topo/loop_body.rs`, `topo/optimise.rs`), single reroute and pair move alike | Σ insert price of the wires taken out with `Registry::local` (a wire outside the move, laid again by the double-crossing swaps: `Rr::other`), plus their `reroute` counters (+ the pair move's stretch price), plus the predicted violations x violation weight and `via x vias_w` of the layering after the move; kept when below the same before |
| via price | `[factors] weight.via` (default 25 mm) x ω(wire) (`layers::Omega`, `[vias] priority_weight`) | the search (LayerForced scaled by ω), the layering (`LayerCost::trans`), the board evaluation, the relay keep, the pair move's stretch unit (`viaopt.rs` `pair_len_price`). `[optimize] mm_per_via` is removed (a set key warns `CFG_REMOVED_KEY`) |
| layer cost | `LayerCost` (`topo/layers.rs`) | `trans(w, a, b) = via x ω(w) + ½ x cut x plane sides`, `unary = plane_mm x share`; one value for the domain graph, the N-layer labelling, the capacity refinement and the label moves |

On top of the insert price, for the search only (keeps price at the true weights): the loop try's coefficients
(`Sp::conn_reg`: oscillation, `crossing` at `crossing_share x via_w`, `overflow` at `violation / overflow`, `length`
raised by the detour coefficient), the detour retries (`Placer::route_one_raw`: crossings and LayerForced at x1, x0.25,
x0 when the path is a detour), the never-fail wall fallback (walls open at the violation weight), the present-cost
floor (`overflow >= congestion x max history`). Separate on purpose: the P3 capacity refinement's objective (over-full
at the `overflow` weight, a present cost, while every keep counts it at `violation`), `p4_victims` (a ranking, no
price), the via relocation's deficit (`viaopt.rs`).

## Negotiated rip-up and reroute

Code: `topo/plan_phase.rs`, `topo/refine.rs`, `topo/pack.rs`; uses `overflow`, `congestion` and `reroute`.

1. **After P2 and P3**, at most `[search] reroute_rounds` rounds. The layer assignment is first refined against
   capacity (`refine.rs`: a crossing flip or relabel that lowers layer changes plus the `overflow` price of over-full
   edge-layers; it adds no via, the layering escapes may with `[capacity] cut_vias`). What is still over-full by the
   drawing's packer (`pack.rs`) is ripped up and routed again with a history (`congestion`) on the edges that were
   over-full; P3 runs again. Per over-full edge-layer the wires are taken out least-moved first (`reroute` price), then
   routed-last first, until the rest fits; in the first round the wires whose planned via count rose go first
   (Polubasov 2010, «Оптимизация расслоения»). A via without a site puts the history only on the edges that bound its
   interval. Every round prices with fluctuating coefficients (`[optimize] fluctuation`, seeded). The present
   `overflow` price is kept level with the largest history (`max(overflow, congestion x max history)`, BoxRouter 2.0,
   Cho et al. 2009, p. 32:8-9: else history dominates and the negotiation "spins out of control"). Stops when nothing
   is over-full, after two rounds without gain, at `reroute_rounds` or at `[optimize] max_ripped`. The kept round has
   the lowest board evaluation.
2. **Crossing rules** (`topo/xrules.rs`, `[optimize] crossing_rules`, on), before and after loop 1: the patterns that
   force a crossing near a terminal or twice (a wire of another net in the ring of a terminal pad crossing the
   terminal's wire or its straight line, Luzin & Popov 2012 sign 1 and Fig. 3a; two wires crossing twice, Luzin 2013
   Fig. 16; a crossing that cannot be layered) are re-planned pairwise: both wires out, the rule's first wire routed
   first (`Topo::try_joint`), kept when the pair's price drops by more than their `reroute` prices; the pass is kept
   when the board evaluation improves. Wires of a net tree with branch points keep their place.

There is no history across routes: the whole-route cycles and their fading history (`optimize.history_fade`,
`soft_cuts`, `loop_history`) were removed 2026-12-03; the TopoR loop keeps no history between its cycles.

## Local moves (`[optimize] moves`)

Off by default; at most `[optimize] max_moves` evaluations per route (`topo/moves.rs`, `topo/descent.rs`). After the
negotiated rip-up a descent tries local moves; a wire's price is its insert price with the wire itself taken out
(`State::detach` / `State::reattach`), so the social factors it causes count. A move is kept only when the price drops
(a reroute must also beat its `reroute` price).

| move | what it changes |
|---|---|
| reroute | the wire is searched again on the current state |
| attachment | the connection goes to another pad pair across the same cut of its net's tree (3 nearest pairs) |
| merge | a stretch running parallel to a stretch of its own net is put right next to it |
| channel swap | a crossing slides to the far end of the run of edges the two wires share |
| joint move | two crossing wires are taken out and routed again in the other order |
| double-crossing swap | `State::uncross_all` |
| crossing flip | the two events of a crossing swap layers (`refine::try_move`) |
| via shift | a layer change moves over one event along its wire |
| segment lifting | a stretch between two layer changes goes onto another signal layer |

Capacity test: a topological move may not add passes through cuts over-full now or whose passes do not all fit on the
narrowest layer; a label move may not make any edge-layer more over-full and may not add vias (unless
`[capacity] cut_vias`). The descent as a whole is kept only when the board evaluation after P3 is lower. The run
report lists tried / applied moves per type.

## Result variants (`topo/archive.rs`)

Every drawn row offers one variant. The archive keeps every variant no other one beats on all four TopoR criteria
(errors = connections not routed or with a violation, vias, length, shrinkages = necked stretches), plus the
fewest-warnings variant; at most `[optimize] variants`, the champions are never pruned. Errors are ranked by kind
(short > hole > clearance > edge > width, `[optimize] error_weights`, default 1 each = the plain count of TopoR 6.3
p. 72); connections with a short are a tie-break of their own (`[optimize] pick_shorts`, on), also in the Pareto test
and the stable meter. The final order is `[optimize] pick` (default `best`, user 2026-11-18;
[configuration.md](../user/configuration.md#optimize)); only the pick differs, not the archive's membership. The
variant table is in the run report.

## Reproducibility

Every stop that changes the result is a work cap (`optimize.rounds`, `max_ripped`, `max_expansions`, `max_moves`,
`search.reroute_rounds`, the descent's fixed sweep caps); the randomness is ChaCha8 seeded by `Options::seed`.
`run.timeout_s` is only an emergency stop: when it fires the result carries "time budget hit: result may differ
between runs". `TOPO_TIMES=1` prints phase times on stderr.

The post-draw via reduction (`[vias] reduce_after_drawing`) was removed 2026-12-04 (user 2026-12-03 "clean slate"):
the drawing changes no layer and removes no via.

## Learning weights from hand routings

`topo/learn.rs` fits factor weights to hand-routed boards by maximum margin planning (Ratliff, Bagnell & Zinkevich
2006, subgradient method); the module doc defines the factor totals, the loss (hand stretches whose topology word the
engine does not reproduce) and the loss-augmented search (`State::search_hooked`). Learned weights are output only,
never applied by default:

```bash
cd engine && cargo run --release --example learn -- --board NAME HAND.json INPUT.json [--board ...] \
    --hold-out NAME --out learned.json --toml learned.toml        # one fold
.venv/bin/python -m harness.learn all --out scratch/topo-s3b      # hold-out rotation + full-engine evaluation
```

`harness.learn` writes `report.md` (default vs learned per held-out board, candidate factors from the hand vs engine
event rates) and `learned-avg.toml`, a `[factors] weight = { ... }` snippet to copy into `topor.toml` by hand.

## Tests

- A factor test lives next to the factor (`ignored_rule.rs` shows the shape) or in `engine/tests/topo_g0.rs`: price a
  hand-made `Event`, or build a small board, `events()` a move and check the price.
- Changing a default weight changes routing results; say so in the commit message.

```bash
cd engine && cargo test --release --no-fail-fast && cargo clippy --all-targets -- -D warnings
```
