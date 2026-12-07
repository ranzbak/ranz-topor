# topor documentation

User guide, developer guide and design notes of topor 0.4.0, and the research library behind the method (a
TopoR-style topological router as a KiCad plugin).

## User guide

- [Install](user/install.md) — build, install into KiCad 10, enable the KiCad API, plugin environment.
- [Operate](user/operate.md) — settings and where they come from, first run, findings, options, scope, progress,
  time limit, preview, Accept / Reject / undo, report folder, differential pairs, priorities, limitations.
- [Configuration reference](user/configuration.md) — every `topor.toml` key (generated from
  `plugin/topor/schema.py`; never edited by hand).
- [Troubleshooting](user/troubleshoot.md) — install problems, exit codes, one section per message code.
- [GUI test checklist](user/gui-test-checklist.md) — manual acceptance test in KiCad.

## Developer guide

- [Contributing](../CONTRIBUTING.md) — layout, build, tests, read-only boards, schema → toml → docs, commits.
- [Debugging](dev/debug.md) — route a board headless, check that a run is valid, profile it, read the report,
  the plan and the copper as numbers, replay Cleanup and stitching, reproduce a plugin run, the `TOPO_*`
  debug switches, filing a bug.
- [Writing a social factor](dev/factors.md) — the factor trait, weights, the one price set, variants.
- [MCP interface](dev/mcp.md) — the read-only tools for an assistant, DRC feedback.
- [UI wireframes](dev/ui-wireframes.md) — the plugin dialogs: layout, keys, wording (the wording table is tested
  against the code).

Reference studies:

- [How KiCad 10 handles differential pairs](dev/kicad-diff-pairs.md) — and what topor does with them.
- [Inflated sketch](dev/inflated-sketch.md) — the exact cut test and spoke inflation per layer (literature, what
  was built).
- [BGA fan-out test patterns](dev/bga-patterns.md) — the user's BGA rules and the patterns that check them.

## Design notes

One note per mechanism of the engine, in [dev/design/](dev/design/): the rule as the code has it, its invariants,
literature, tests, and what was tried and rejected. A new model or algorithm starts with a note here
(`docs/dev/design/<name>.md`); extend the note of the mechanism when there is one.

**Vias and pours**
- [via-room](dev/design/via-room.md) — one measure of a via's room, from plan to checker
- [via-sites](dev/design/via-sites.md) — a planned via without a site, priced by its shortfall
- [via-reloc-pack](dev/design/via-reloc-pack.md) — the via relocation pays for unpacking and for length
- [via-band-side](dev/design/via-band-side.md) — a via keeps the plan's side of every track
- [pour-pads](dev/design/pour-pads.md) — how a pad of a pour net is joined to its pour
- [stitch-vias](dev/design/stitch-vias.md) — stitching vias after routing, before the zone refill
- [exist-term](dev/design/exist-term.md) — existing copper as terminals of the topological core
- [diffpair-pin-bridge](dev/design/diffpair-pin-bridge.md) — diffpair-pin-bridge (plan item 3-A / 5e)

**Drawing**
- [radii-spokes](dev/design/radii-spokes.md) — cut item order, nested radii, spokes and the ERBS drawing
- [erbs](dev/design/erbs.md) — the extended rubber band of a stretch, its rules, its check and how it is drawn
- [tw2-metric](dev/design/tw2-metric.md) — ERBS as the default metric stage, every band committed at once, no cascade
- [first-draw-45](dev/design/first-draw-45.md) — the first draw's octilinear form where 45° fits
- [forced-draw](dev/design/forced-draw.md) — the never-drop pass (candidates, lazy pick, graded octilinear DP, choice key)
- [necks](dev/design/necks.md) — where a trace is narrowed (the plan decides, the drawing realises, the pick prices)
- [pad-centre](dev/design/pad-centre.md) — every trace ends at its pad's centre, as KiCad's Cleanup judges it
- [edge-clear](dev/design/edge-clear.md) — copper-to-edge as KiCad measures it, and the rule for a board edge clearance of 0
- [clearance-floor](dev/design/clearance-floor.md) — DU-5, OP-9): a net's clearance is the value KiCad's DRC uses
- [bundle-turn](dev/design/bundle-turn.md) — room at a fork, local relaxation, oblique room (2026-11-27/28)
- [grid-snap](dev/design/grid-snap.md) — drawn copper prefers the user's KiCad grid (pad snap first, packing first)
- [draw-absorb](dev/design/draw-absorb.md) — a drawing that absorbs small plan faults
- [par-draw](dev/design/par-draw.md) — parallel drawing, copper identical for any thread count

**Planning loop and prices**
- [loop-local](dev/design/loop-local.md) — price a TopoR-loop re-lay locally, layer the whole board once per cycle
- [tw3-table](dev/design/tw3-table.md) — one variant table for all runs, restarts from it, the four bests drawn
- [tw4-eval](dev/design/tw4-eval.md) — terms of the loop's measure that see the pad exit, the neck, the via room and pour cuts
- [insert-price-one](dev/design/insert-price-one.md) — one set of plan prices, one unit (mm)
- [error-kinds](dev/design/error-kinds.md) — count each kind of error, rank by kind, show every pick variable
- [thick-layer](dev/design/thick-layer.md) — wide traces among thin crossers (priority weight, planned via room, free crossings)
- [par-refine](dev/design/par-refine.md) — parallel, incremental candidate evaluation in the layer refinement
- [tw7-moves](dev/design/tw7-moves.md) — crossing-pattern detectors, the detour coefficient (the pattern moves removed)
- [tw5-escape](dev/design/tw5-escape.md) — TW5 ESCAPE (removed)

**Run control, dialog and debug outputs**
- [limit-wait](dev/design/limit-wait.md) — what the soft time limit lets finish, its graces and the wait report
- [pause-button](dev/design/pause-button.md) — a Pause in the progress dialog (cooperative pause gate in the run's clock)
- [last-preview](dev/design/last-preview.md) — the progress dialog shows the last round's result (and the best on a toggle)
- [copper-trace](dev/design/copper-trace.md) — the copper trace and the stage snapshots

## Research library (2026-10-30)

Written before the implementation. Claims not confirmed by a primary source are marked **UNVERIFIED**.

1. [00 — Overview](00-overview.md): what the method is, why it works, the pipeline.
2. [02 — Feasibility study](02-feasibility-study.md): verdict, risks, effort, open questions.
3. [KiCad constraints](kicad/30-kicad-constraints.md): what KiCad can store, read, write and verify.
4. [Rust engine and KiCad integration](kicad/31-rust-engine-and-integration.md): plugin shapes, Rust wheel, crates.
5. [42 — Pitfalls and prior attempts](design/42-pitfalls-and-open-problems.md).
6. [43 — Topola assessment](design/43-topola-assessment.md): test of the closest open-source project; decision:
   own engine.
7. [44 — Feature gap analysis](design/44-feature-gap-analysis.md): KiCad 10 design features vs. our definition.
8. [45 — MVP plan](design/45-mvp-plan.md): milestone ladder, tasks and backlog, complexity budget (historical).
9. [46 — Configuration](design/46-configuration.md): the decisions behind the settings (the settings as built
   are in the configuration reference).

**Topology** (which side of each obstacle a wire passes)
- [10 — Triangulation, routing graph, cut capacity](topology/10-triangulation-and-cuts.md)
- [11 — Shortest homotopic paths, curved funnel](topology/11-homotopic-shortest-paths.md)
- [12 — Sketch generation, ordering, rip-up](topology/12-sketch-generation.md)
- [13 — Layer assignment, via minimisation](topology/13-vias-and-layers.md)

**Geometry** (turning topology into exact segments and arcs)
- [20 — Clearance model, anchor circles](geometry/20-clearance-model.md)
- [21 — Tangent-arc paths, stacks, spokes](geometry/21-tangent-arc-paths.md)
- [22 — Smoothness, bend radius, biarcs, teardrops](geometry/22-smoothness-and-biarcs.md)
- [23 — Exact distance checks, integer-nm robustness](geometry/23-distance-and-drc-checks.md)
- [24 — Length, differential pairs, meanders](geometry/24-length-diffpairs-tuning.md)
- [25 — Relaxation, via placement, re-flow](geometry/25-relaxation-and-reflow.md)
- [26 — Impedance-controlled width/gap](geometry/26-impedance-controlled-geometry.md)

**Reference**
- [01 — Annotated bibliography](01-bibliography.md) (with reading order); the papers are in `literature/`.
- [Glossary](glossary.md)

## History and benchmarks

- Milestone history (M0 to M4 with the key numbers of each gate): in the git history, `docs/progress/STATE.md` (removed 2026-12-07).
- Benchmarks and progress images are generated locally into `docs/benchmarks/` by `harness.bench` /
  `harness.progress` (not in git).
