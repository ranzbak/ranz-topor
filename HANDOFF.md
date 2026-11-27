# HANDOFF: draw-loss-shorts → implement via-band-side

**State.** Branch `draw-loss-shorts`, tip after this file. main 316e86ef is merged in. There is no engine change yet.

**Read first.**
- `docs/dev/design/via-band-side.md`: the design, steps A-F, tests and acceptance.
- `scratch/agent-wt/reports/draw-loss-shorts-rca-20261127-1139.md`: the RCA, including the BGVDD correction.

**Pattern.** `harness/dls_patterns.py`, `via_band_side`, still PROPOSED.
- Generate it with `PYTHONPATH=. .venv/bin/python -m harness.dls_patterns OUT via_band_side --drc`. The reference gives DRC 0.
- Route it with `LABEL=x CFGS=default TOPOR_VENV=<venv> ../slot.sh tools/drc_patterns_run.sh OUT RUNS <engine site> via_band_side`.
- Render it with `python -m harness.dls_patterns --png RUNS PNGDIR`.
- It reproduced on 36ee0053 (dab3 engine), wheel at `../wt-dls-runs/site`. It has **not yet been re-checked on 316e86ef**: build a main wheel first.

**Debug kit.**
- `tools/dls_crop.py` makes plan|drawn crop PNGs; `tools/dls_near.py` lists copper near a point.
- Env vars: `TOPO_ERBS_DUMP`, `TOPO_VIADBG`, `TOPO_RUNPROV`, `TOPO_FORCEDBG`, `TOPO_VIAREL`.
- In ERBS dumps, `pts` is the centreline and `band` is the bare obstacle band.

**Runs.** Old debug runs are in `../wt-dls-runs/{espd,espv,espv2,qmv2}`: dab3-identical copper, err.txt, dump/.

**Order suggested.**
1. D: keep the vias of a failed wire. Smallest; fixes BGVDD.
2. B + C: sided via in the ERBS, via wall in octi. Fix VIN5V/vbat, esp IO9 and the pattern.
3. E: graded relocation cost.
4. F: only if esp IO9 still fails.

**Budget.** €0 spent so far. The cap is ≤ €0.80 on Hetzner; run local det first (one slot, 6 threads).
