# Stage snapshots: a debug mode that pictures every engine stage

Status: approved by the user 2026-12-04. Scheduled after the CODE-HEALTH cleanup, before the debugging stage.

## Intent

When the produced copper shows strange behaviour, the user wants to look back through the engine's steps and see which
stage the behaviour came from. Debug mode saves one picture per stage (not per loop cycle) and the review gallery shows
them as layers of one image frame, stepped forward and backward in place.

## Goals / non-goals / anti-goals

- Goal: one picture per stage boundary of a run, same frame and scale for all, stepped in the gallery in one frame.
- Goal: usable without AI: a documented `topor.toml` setting and a pre-flight dialog tick.
- Non-goal: per-cycle pictures of the TopoR loop (only its start and end).
- Non-goal: recording during normal runs (user picked "re-run with debug on", option 2).
- Anti-goal: any cost or behaviour change when the mode is off (no sketches built, no files written, same copper).
- Anti-goal: a second renderer.

## Approaches considered

1. **Engine writes per-stage sketch data, plugin renders, gallery stacks (picked).** Reuses the progress dialog's plan
   sketch (`topo/runs.rs sketch_of`, `control.rs publish_sketch`, `plugin/topor/preview.py overlay_svg`): predicted paths
   while planning, drawn copper once drawn.
2. Engine renders PNGs itself: a second renderer to maintain. Dropped.
3. One `.kicad_pcb` per stage rendered by kicad-cli: seconds per stage, and planning stages are not copper yet. Dropped.
4. Always record a small snapshot every run, render on demand (lead's lean): rejected by the user in favour of "off by
   default, re-run with debug on".

## Design

- **Switch**: `[debug] stage_snapshots = false` (schema.py, documented with its KiCad-free meaning), plus a pre-flight
  dialog tick. Off = no sketch is built and nothing is written.
- **Stages** (builder fixes the exact list from the code; one picture each): P1 initial placement, P2 search, P3 layer
  assignment, P4 / via placement, TopoR loop start, TopoR loop end (picked variant), each drawing phase (`draw_phase`:
  place_all_vias, draw_main, never_drop, join_junctions, straighten, fuse, polish), pour stitching. About 15.
- **Engine**: at each boundary, when the switch is on, build the sketch (`sketch_of`) and write
  `stages/NN-<stage>.json` into the run's report folder, with per-stage counts: connections placed, vias, crossings,
  necks, violations.
- **Plugin**: after the run, render each JSON to `stages/NN-<stage>.png` with the existing preview renderer, all with one
  fixed board frame and scale.
- **Runs**: with `[optimize] runs = N`, each run gets its own stack (`stages/run-<k>/...`); the drawn run is marked.
- **Repeatability line**: the debug run's report states up front whether the run was repeatable (fixed seed, finished
  before the time limit). If not, the pictures may not match an earlier run the user is investigating.
- **Gallery** (`scratch/agent-wt/tools/review_gallery.py`): a stack view. One image frame, prev/next buttons and arrow
  keys, the zoom/pan kept while stepping, a caption per layer (stage name + counts), marks and comments saved with the
  step they were drawn on. Each debug run is one gallery entry next to the normal result images.

Sketch of one frame:

```
┌──────────────────────── qmtech · run 0 · seed 0 ──────────────────────┐
│                       [board image, fixed frame]                       │
├────────────────────────────────────────────────────────────────────────┤
│ ◀ prev   stage 7 / 15: after P3 layer assignment   next ▶   [zoom]     │
│ placed 412 · vias 238 · crossings 3 · necks 11 · violations 0          │
└────────────────────────────────────────────────────────────────────────┘
```

## Constraints

- Off by default; with the switch off copper and runtime are unchanged (test: copper_guard + no `stages/` folder).
- Time spent on snapshots is not counted against `[run] timeout_s`.
- Private boards never leave local (gallery binds 127.0.0.1 only, as today).

## Left to the builder

The exact stage list and names, the JSON fields beyond the sketch and counts, the gallery's stack markup, and where the
dialog tick sits.
