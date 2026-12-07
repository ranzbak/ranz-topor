# Debug outputs: the copper trace and the stage snapshots

Two debug outputs of a run, both approved by the user 2026-12-04 and built together (merged ae496112, branch
stage-snapshots). Measurement only: neither changes the copper (copper_guard equal on qmtech, esp and bh26, snapshots
on = off). Plugin side: `plugin/topor/debugout.py` (writes both into the report folder; a file that cannot be written
is a log line, never a failed run). Tests: `engine/tests/topo_copper_trace.rs`, `tests/plugin/test_copper_trace.py`.

## Copper trace: every track and via knows where it came from
User 2026-12-04: "if the trace is cheap and it helps you debug quickly, we should have it generated with all tests";
most important: **strange copper must lead, without a re-run and without reading code, to the decision that caused it
and why that decision won.** What "useful" means came from the 15 root causes of the 44 review marks of 2026-12-03;
each needed one of four answers:

| answer | review root causes that needed it |
|---|---|
| A. plan intent vs drawn result | a planned via with no site; planned via gap 0.377 vs 0.95 needed; plan path through a pad tip |
| B. the decision, its price, the best rejected alternative and its price | resite priced length + squeeze only; forced stub via with no via-less option priced; singles vs coupled pair; shared via free within π·drill |
| C. every pass that changed the item, with the size of the change | drawing moved a via 0.72 mm into a short; neck trim grew to 4.73 mm; forced pull dropped an octi corner |
| D. the trigger: the obstacle, rule or zone that made the pass act | neck zone centred at the segment midpoint; own-pad points in the via candidates; crowd on a layer without pour |

**What it records** (`topo/trace.rs`, format `topor-trace` v1, KiCad mm rounded to 1 µm):
- `History`: one event per drawing pass that created, changed or removed a wire (marked at every pass boundary): which
  runs changed, how far each via moved, length and width change, and the trigger (its violations and what they hit,
  its necks and their zone, a note the pass left such as the fuse trunk).
- `Src`: per drawn wire its final runs (layer, how the run came about: ERBS octilinear / any-angle, replaced, cut
  class, forced; `joint::RunSrc`), its vias with how each was placed (the via rung, the planned site, why it was
  refused, the price and the best rejected site), its necks (plan neck / forced run neck with its width rule /
  monotone profile / "drawn narrower") and violations; per plane stub its site decision; per diff pair coupled or two
  singles with the prices compared; stitching items name their stitch step.
- Per output item its origin (connection, wire, run or via, source, the pass that last changed it). Items the tidy
  merges keep the union of connections and histories; a continued hand track gets its origin (a wire lead).
- **Invariant**: every output item has an origin (`debug_assert` + the pattern-board test). Copper that appears from
  nowhere fails it.

**Every run writes it**: `trace.json.gz` in the report folder (plugin, harness, copper_guard, pattern boards), keyed
by the KiCad uuid the commit returned, plus `out` rows `[engine item index, uuid or None, kind, layer, net, width,
points]`. Recording cost: 0.015 s of a 169 s qmtech run (`RouteResult.trace_s`, kept out of the deterministic trace).
Approach rejected: a trace in debug mode only (a timed-out run may not repeat; the user wanted it every run);
rebuilding origins afterwards from the plan and snapshots (guesswork once fuse / polish merged segments).

**Lookup**: `tools/trace.py <report folder> <uuid | x,y[,layer]> [--radius MM] [--json]` prints, in order: what is
there; its origin; the wire's history newest first; the plan intent (`plan.json.gz`, `[output] plan_report`) and the
gap to what was drawn; the decisions with their rejected alternatives; the rule violations within the radius. The DRC
checker / RCA tools use it per violation. Acceptance (met at the merge): 6 of 6 review marks that still reproduced were
explained by `trace.py` alone. Not built yet: a KiCad "explain selection" action and a gallery click.

## Stage snapshots: one picture per engine stage (`[debug] stage_snapshots`)
When copper looks wrong the user wants to step back through the engine's stages and see which one made it. Off by
default (user: "re-run with debug on"; always-on recording was rejected), switched in `topor.toml` or by the
pre-flight dialog tick ("Debug: save a picture of every engine stage"). Off = no sketch built, nothing written, same
copper and runtime.
- **Stages** (one picture each, not per loop cycle): plane stubs, P2 topological search (every wire on one layer), P3
  layer assignment, P4 rip-up and reroute (= the TopoR loop's start), the loop's picked plan handed to the drawing (its
  predicted violations as dots), each drawing pass (place_vias, draw_main, never_drop, join_junctions, straighten,
  fuse, polish, fuse_pour_check), diff pairs, pour stitching, the finished copper.
- **Engine**: at each boundary `RunControl::stage_snap` stores the sketch (the progress dialog's sketch,
  [last-preview.md](last-preview.md): plan paths while planning, drawn copper once drawn) with per-stage counts.
- **Plugin**: renders each to `stages/r<run>-NN-<stage>.svg` + `.json` with the dialog's renderer (`preview.live_svg`),
  one board frame and scale for all, plus `stages/index.json` (stage list, counts, the drawn runs). With `runs > 1`
  every run has its own pictures. The report says whether the run was repeatable (fixed seed, not ended by the time
  limit); if not, the pictures may differ from an earlier run. Snapshot time is not counted against `timeout_s`.
- **Gallery** (`scratch/agent-wt/tools/review_gallery.py`, 127.0.0.1 only): a stack view, one frame, prev / next and
  arrow keys, zoom kept while stepping, a caption per stage, marks saved with the step they were drawn on.
- Rejected: the engine rendering PNGs (a second renderer); one `.kicad_pcb` per stage via kicad-cli (seconds per stage,
  and planning stages are not copper).
- The copper trace's origin names the stage, so the snapshot to open is known.

Private boards: trace files and stage pictures stay in local report folders like the rest of the run.
