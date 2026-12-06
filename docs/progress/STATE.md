# Milestone history

Short history of the milestones, with the key numbers of each gate. The current state of the router is in the
[README](../../README.md); design notes of the current engine are in [dev/design/](../dev/design/). The plans, design
notes, diagnoses and gate reviews of M0 to M4 described the classic engine and were removed from the tree on
2026-12-07 (they are in the git history under `docs/superpowers/plans/` and `docs/progress/notes/`). The milestone
ladder itself is in [45 — MVP plan](../design/45-mvp-plan.md#1-milestone-ladder).

| Milestone | Done | Result |
|---|---|---|
| M0 harness (0.0.1) | 2026-10-30 | Board reader and writer on copies, geometry kernel, DRC and benchmark tools. Fuzz: 1000 random items at clearance + 5 µm, 0 new KiCad routing violations (3 seeds). |
| M1 taut smoother (0.1.0) | 2026-10-31 | eprom-to-kernal: 25 of 27 hand wires pulled taut, 2 kept (zero slack), 0 routing DRC, outside-pad length 71.5 mm (hand 76.6 mm). |
| M2 single-layer router (0.2.0) | 2026-10-31 | eprom-to-kernal: 27/27, 0 DRC, 0 unconnected, outside-pad length 67.1 mm, 0.17 s, byte-identical runs. Scaling 10 / 100 / 1000 connections passes. |
| M3 two layers + vias (0.3.0) | 2026-10-31 | eprom-to-kernal 27/27, 0 vias, 64.6 mm, 0.06 s. wiccon-2023 62/62, 37 vias, 0 new DRC, 3.4 s. Same copper for 1, 2 and 4 threads. |
| M4b KiCad plugin (0.4.0) | 2026-11-01 | IPC plugin (kipy + kicad-cli, no pcbnew/SWIG at run time), `topor.toml`, pre-flight findings, preview, Accept as one undo step, run report. Headless: eprom-to-kernal 27/27, wiccon-2023 62/62, 0 new DRC. |
| M4a engine | stopped | Own-net capacity, Steiner attachment, exit stubs and via rules were built on the classic engine. The completion gate on the dense 2-layer private board was not met. |

After M4 the classic routing loop (sketch, taut chain, slot search, negotiation) was replaced by the topological core
(`engine/src/topo/`, from 2026-11-03); the last classic modules were deleted on 2026-12-03.

Rulings from that time that still hold:

- The plugin run time uses the KiCad IPC API (kipy) and `kicad-cli`, never pcbnew/SWIG.
- Source boards are read-only; all work happens on copies.
- KiCad's DRC is the judge of the routed board.
- Run reports go to `~/.cache/kicad/10.0/topor/<project>/<timestamp>/`; `[output] report_dir` redirects them.
- Stackup roles by copper count (2: S,S; 4: S,GND,PWR,S; 6: S,GND,PWR,S,GND,S; 8: S,GND,S,PWR,GND,S,GND,S);
  `topor.toml [layers]` wins over KiCad layer types, which win over these defaults.
- Benchmarks and progress images are generated into `docs/benchmarks/` and are not in git.
