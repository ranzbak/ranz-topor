# topor — topological curved-trace router for KiCad

topor routes PCB connections as smooth, taut traces (straight segments joined by tangent arcs),
using topological routing: first decide *which side of every obstacle* a wire passes, then pull
each wire tight. It respects KiCad's design rules and checks its output with KiCad's own DRC.

Engine in Rust (`engine/`), packaged as a Python wheel; KiCad 10 plugin in `plugin/` (IPC API);
test and benchmark harness in `harness/`. Linux only for now.

## Status (version 0.4.0, milestone M4b: the plugin)

| Works now, from inside KiCad 10                                                                                                                                                                                           | Comes in 0.5.0 (milestone M4a: the engine)                                                                               |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| **Topor: route** button: pre-flight findings (code, cause, fix), options, progress with Cancel, before/after preview, **Accept = one undo step for the routes** (plus one for the zone refill) / Reject = nothing changed | private-badge-b n/n routed, 0 router DRC, ≤ 10 min (now 148/n in 60 s)                                                   |
| Whole board or a selection (between / touching selected footprints); existing copper kept, or ripped and re-routed; locked copper respected                                                                               | priorities used for routing order (`@N` markers, `topor_pN` net classes, `[nets] priority` — computed and reported now)  |
| Self-documenting `topor.toml` per project, generated [reference](docs/user/configuration.md); every finding names the KiCad menu or the key to change                                                                     | pad exit stubs for fine pitch, same-net T-junctions, via rules from the board setup, bounded via relaxation, layer costs |
| Result verified by `kicad-cli` DRC on a copy before you decide; report folder (report, preview, DRC, log) per run                                                                                                         | engine-side `do_not_touch` / `ignore_pads` options (applied by the plugin's scope now)                                   |
| eprom-to-kernal 27/27 and wiccon-2023 62/62 routed, `routing_new 0`, `unconnected 0` (headless, judged by `kicad-cli`)                                                                                                    | eprom / wiccon not worse than now                                                                                        |

The plugin needs a live GUI test before the 0.4.0 gate closes:
[docs/user/gui-test-checklist.md](docs/user/gui-test-checklist.md). Known limits:
[operate.md → Limitations](docs/user/operate.md#limitations).

## Topological core (branch `topor-topo`, in development)

A new engine core, written after TopoR's approach: the board is projected into one triangulation of all pads,
holes, keepouts, copper graphics and the outline; every connection is searched there as a topological path
(which side of each obstacle it passes), its net growing as a tree (a connection may end on a pad or a branch
point of copper it joins, including through-pad junctions); layers are assigned afterwards (Polubasov's via
minimisation), then rip-up and reroute, via reduction, and finally the drawing pulls each wire taut and checks
it against KiCad's rules. Plane pads get a stub and a via into their pour before any of this, so the planner
routes around them (a pour that fills only the pad's own layers gets a track alone into the fill); a pad that
no stub can serve is joined to its net's copper by a signal connection instead; pour pieces the routed copper
cuts off are stitched back with island vias or pad stubs.

What works on this branch:

- graded social factors instead of hard thresholds, each with a weight in `topor.toml [factors]` and a line in
  the run report: via_squeeze, junction_angle, branch, blocks_pad, squeeze, congestion, ignored_rule, and more
  ([factor reference](docs/dev/factors.md));
- keepouts: track keepouts per layer, via keepouts on any copper layer (a through via spans them all), pour
  keepouts in the fill estimate; copper graphics are obstacles on their layer;
- pour-island stitching after routing, and KiCad's minimum connection width respected by vias and stubs;
- layer-aware crossings: the search knows the layers each crossed trace is held to and does not cross where
  no layer assignment can separate the two (`[search] crossing_vias = "via"` also prices the implied via;
  off by default, the crossing factor stands for it);
- net-tree junctions in the layer assignment (two layers): a T junction is one layer domain (Polubasov's tee
  rule: two arms on one layer, the via on the third), and a via next to a junction stands at the junction;
  the junction angle price follows the Steiner-tree length bound (`junction_angle`, ψ curve, 0 from 120°);
- fuse after drawing: a trace that leaves a branch point or a pad right beside another trace of its net
  starts on that trace's copper where the two part (one copper, a T there), when that is cheaper by length
  and junction angle (and, in the octilinear style, by the drawing's own bend and any-angle prices: the link
  is an elbow or Z at 0/45/90 degrees where it fits) and keeps every clearance (`[search] fuse_branches`, on
  by default);
- the drawing's exact path has no out-and-back track pieces at its joints any more.

The board ladder at commit `121e3eb` (headless, `tools/route_board.sh`, judged by `kicad-cli` DRC after a zone
refill; "unconnected" counts DRC unconnected items, the hand-routed board's own count in brackets).
`private-badge-b` in this and the tables below is a 2-layer badge (a few hundred connections, written n, USB-C, arcs) whose design files
are not public; its rows stay as measurements, the public stand-in for new runs is esp-rust-board:

| Board           | Routed  | Unconnected (hand) | New routing DRC errors | Vias |
| --------------- | ------- | ------------------ | ---------------------- | ---- |
| eprom-to-kernal | 27/27   | 0 (0)              | 0                      | 0    |
| wiccon-2023     | 60/60   | 0 (0)              | 0                      | 23   |
| private-badge-b | 189/n   | 47 (4)             | 0                      | 116  |
| qmtech          | 346/426 | 85 (0)             | 0                      | 195  |

### The topological core inside KiCad (K1)

The **Topor: route** button runs this core in KiCad 10: pre-flight findings (pads inside track keepouts), a progress dialog that names the stage and round and shows router time and
total time (`[run] timeout_s` is now 600 s, an emergency stop; the `[optimize]` work caps end a run), Cancel at any
time, a preview with the open ratsnest in blue and a yellow dot at each rule violation the engine reports (while the loop runs, smaller dots at the plan's predicted errors), findings after routing (unrouted connections by reason, pour
islands and stitches, via squeeze, necking, ignored rules, ...; [operate.md](docs/user/operate.md#findings-after-routing)),
Accept (routes = one undo step, zone refill = a second). Every `topor.toml` setting the core reads reaches it (before K1 the `[optimize]`,
`[factors]` and the other core settings were dropped as "since 0.5.0"); settings of the classic engine say so in
the [reference](docs/user/configuration.md).

Live test, automated: `tools/gui_e2e.sh <board> <out_dir> --from-hand [--harness <metrics.json>]` drives KiCad 10
on a nested X display (Xephyr) with a separate KiCad home, never yours, opens a copy of the hand-routed board,
routes with *Rip up and re-route*, accepts, checks one Ctrl+Z restores the board, saves and judges the result with
KiCad's DRC ([gui-test-checklist.md](docs/user/gui-test-checklist.md#automated-run)). Plugin in KiCad vs the
headless harness on the same board (engine at K1):

| Board           | Live plugin: routed / unconnected / routing_new / vias | Harness                | Same?                                                                                                                                                                         |
| --------------- | ------------------------------------------------------ | ---------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| wiccon-2023     | 60/60 / 0 / 0 / 23                                     | 60/60 / 0 / 0 / 23     | yes                                                                                                                                                                           |
| private-badge-b | 184/n / 52 / 0 / 110                                   | 189/n / 47 / 0 / 116   | no: the copper-graphics polygons differ by < 0.5 µm (both contain KiCad's copper); the plugin's engine input with the harness's polygons routes 189/116                       |
| qmtech          | 349/426 / 84 / 0 / 206                                 | 346/426 / 85 / 0 / 195 | no: the net numbering differs (KiCad's API has no net codes, the plugin numbers nets by sorted name); the plugin's engine input renumbered with pcbnew's codes routes 346/195 |

Every other part of the engine input is now identical between the plugin and the harness (rules, widths, net
classes and priorities, pads, pours, zone connections, keepouts, teardrops); the remaining differences are the
router's sensitivity to the copper-graphics vertices and to the net numbering, not plugin errors. The ladder above
is unchanged by K1 (eprom 27/27, wiccon 60/60, private-badge-b 189/n, qmtech 346/426, routing_new 0).

### Iterations like TopoR: "Routes stable", OK, best of N runs (M-B0)

(Since M0 this whole-route cycle loop is `[optimize] loop = "cycles"`; the default is TopoR's loop on the topology,
see *Defaults = the TopoR method (M0)* below.) A run no longer stops after a fixed four rounds. Like TopoR it keeps iterating whole-route cycles: every cycle
routes the board again with the passages the drawing found too small lowered and with fluctuating factor weights
(Polubasov 2010) whose width starts wide, narrows every cycle and widens again when the run is stuck with
connections still open (annealing with reheating; `[optimize] fluctuation`, `fluctuation_narrowing`,
`fluctuation_stuck`, `fluctuation_reheat`). Every cycle's variants are pour-stitched and judged (a pour piece left
cut off counts as an error). When the best result gains less than `stable_gain_pct` over `stable_window` cycles the
routes are *stable* (TopoR 6.3 manual p. 73: "Autorouting may be stopped"; not before level 5–10): the progress
dialog says **Routes stable**; its two buttons stay **Accept** (stop and keep the best result so far, exactly the
board shown) and **Cancel** (stop at once, take nothing: the board stays as it was). With the dialog the run keeps
iterating for marginal gains until Accept / Cancel
(user 2026-11-16: "don't stop on stable"; `finish_when_stable = true` makes it finish at stable by itself,
`finish_patience`), and headless runs stop at stable. `[optimize] runs` (default 5) seeded runs go on in
parallel on the engine's threads and the best by the pick (errors, vias, length) is offered; `[optimize] rounds` (30) is only a
safety cap and `[run] timeout_s` (600 s) the emergency stop: runs on large boards (private-badge-b, qmtech with runs = 5) may hit it
and keep the best result so far (`TIME_BUDGET_HIT`).

Scorecard (KiCad DRC after a refill; connected % of KiCad's own input count, default run and median [range] of
seeds 1–5; `harness/scorecard.py`):

| Board           | Before (fixed 4 rounds) | M-B0 (best of 5, until stable) | Router time before → after |
| --------------- | ----------------------- | ------------------------------ | -------------------------- |
| eprom-to-kernal | 100 / 100               | 100 / 100                      | 0.3 s → 2 s                |
| wiccon-2023     | 100 / 100 [98.2–100]    | 100 / 100 [100–100]            | 1 s → 27 s                 |
| private-badge-b | 77.6 / 76.2 [74.3–78.6] | 80.5 / 79.5 [77.1–80.5]        | 53 s → 442 s               |
| qmtech          | 79.6 / 78.9 [77.5–79.9] | 81.5 / 81.5 [80.6–83.2]        | 174 s → 1014 s             |

The defaults are provisional; their re-measurement with the M-B1 objective was skipped (user 2026-11-07: next
stage first).

Known limits: the complex boards (bornhack2026, hackerhotel2027, tanmatsu) are not on the ladder yet;
differential pairs are routed coupled but not length- or skew-tuned (D7, below); branching is not complete (the fuse moves copper after drawing but the
planner still reserves room for both traces; re-attaching after changes, junction relaxation toward the
Fermat point, vias as junctions and new branch points are open; the tee rule is two-layer only; a few
side-by-side pairs of one net remain, mostly at adjacent pins of one net and twin plane stubs); pour islands
are stitched afterwards, not prevented; results on the larger rungs move by a few connections with small
changes elsewhere on the board (rip-up order).

### Never drop (M-B1): violations instead of open connections

Like TopoR, a connection is no longer dropped when its drawing finds no legal geometry (a gap too narrow when
drawn, a via without a free site, a crossing that cannot be layered, a branch meeting its trace on another layer).
It stays in the router and is drawn anyway on its least violating geometry (the drawing's attempts, the exact path
with the clearance relaxed by the least amount that gives one, the funnels before the repair; a via goes to its
least violating site). Every rule it breaks is priced very high by the graded `violation` factor (1000 mm per
violation plus 1000 mm per 0.01 mm² of depth × length) and reported with its place, type and cause
(`VIOLATIONS` finding, `violations` in result.json). The best result counts errors first — connections with
violations plus connections without copper ("a design-rule violation cannot be compensated by any reduction of
wire length", Polubasov 2010) — then the least length + 25 mm per via + necking (`[optimize] pick = best`: necking = `neck_mm_per_mm2` x the copper drawn narrower than its net class width, in mm2, + `neck_via_mm` per via smaller than the class via; both defaults are guesses), then fewest shrinkages (`errors_weighted` = the old length + 25 mm per via without necking); "Routes stable" and the best of N see
the same count. The violating copper is written to the board; `[optimize] allow_violations = false` keeps the
legal-only output (such connections stay unrouted, as before). The topological core takes no DRC feedback, so the
plugin judges the result with one DRC round.

Scorecard at the defaults (best of 5 runs, measurement runs cut at 600 s of router time; default run and median
[range] of seeds 1–5; `harness/scorecard.py`, KiCad DRC after a refill):

| Board           | Connected % M-B0        | Connected % M-B1        | Total length % of hand | Engine violations (connections) | Router time        |
| --------------- | ----------------------- | ----------------------- | ---------------------- | ------------------------------- | ------------------ |
| eprom-to-kernal | 100 / 100               | 100 / 100               | 95                     | 0                               | 2 s                |
| wiccon-2023     | 100 / 100               | 100 / 100 [100–100]     | 89 / 88                | 0                               | 24 s               |
| private-badge-b | 80.5 / 79.5 [77.1–80.5] | 92.4 / 91.0 [90.0–91.4] | 62 / 63                | 236–385 (33–41)                 | 600 s (cut, all 6) |
| qmtech          | 81.5 / 81.5 [80.6–83.2] | 91.4 / 91.6 [90.9–93.3] | 96 / 96                | 445–911 (47–58)                 | 600 s (cut, all 6) |

The violations are many and some are bad (copper over foreign pads and traces, `short` about half of them): the
drawing still realises a plan whose passages are too narrow or whose crossings are on one layer. Removing them
where they arise — the drawing failure fed back to the planner as a local cut, the crossing rules applied in the
topology — is the next stage (M-B2).

### Failures feed back locally; crossing rules in the planner (M-B2)

A cycle now feeds what went wrong back to the next one *where it happened*, and the planner removes the
crossing patterns that force violations while change is still cheap:

- **Local, fading history.** A violation puts history (a price for that connection only) on the passes of its
  trace near the place, weighted by the distance (1 on it, falling smoothly), not on the whole trace (Dr. CU,
  IEEE TCAD 2020, §IV-C: history only on "the intervals with violations"); a via without a site prices only the
  passages around its interval. Everything carried over fades by `[optimize] history_fade` (0.5) per cycle, and the
  present price of an over-full passage is kept level with the largest history so history cannot dominate
  (BoxRouter 2.0, p. 32:8–9). A passage the drawing found too narrow gets a lowered room (a cut, Haas 2026
  §VI-E); when a cycle comes out worse than the best, the cuts turn into a price (`[optimize] soft_cuts`). The
  drawing's rescue rips blocking traces by a graded price instead of a count, and the traces whose via count rose
  are rerouted first (Polubasov 2010).
- **Crossing rules** (`[optimize] crossing_rules`; `engine/src/topo/xrules.rs`): a trace of another net that wraps
  around a connection's terminal pad (a clinch or half-loop at a terminal, Luzin & Popov 2012 pp. 116–118 — the
  user's qmtech ADV7511 → U4 header case), two traces crossing twice (Luzin 2013 Fig. 16) and a crossing whose
  stretches are both held to one layer (Polubasov 2001) are re-planned pairwise — the terminal's trace first, the
  other one laid on the other side — before and after the rip-up, kept when the plan scores better. The planner's
  score counts crossings that cannot be layered as predicted violations.
- The `VIOLATIONS` finding groups what is left by origin: *pad exit* (a neighbour pin of the connection's own part —
  necking and pad exits, planned in M-C), via without a site, crossing, other copper in a narrow passage, static.

Scorecard (same setup as M-B1: best of 5 runs, cut at 600 s of router time; default / median [range] of seeds 1–5):

| Board           | Connected % M-B1        | Connected % M-B2        | Engine violations M-B1 → M-B2 (connections) | shorts           | Runs cut at 600 s |
| --------------- | ----------------------- | ----------------------- | ------------------------------------------- | ---------------- | ----------------- |
| eprom-to-kernal | 100 / 100               | 100 / 100               | 0 → 0                                       | 0                | 0 / 6             |
| wiccon-2023     | 100 / 100               | 100 / 100 [100–100]     | 0 → 0                                       | 0                | 0 / 6             |
| private-badge-b | 92.4 / 91.0 [90.0–91.4] | 90.0 / 91.0 [90.5–92.4] | 236–385 (29–38) → 95–176 (21–25)            | 108–177 → 25–74  | 6 → 0 / 6         |
| qmtech          | 91.4 / 91.6 [90.9–93.3] | 91.8 / 91.8 [91.1–92.6] | 445–911 (49–58) → 139–280 (32–40)           | 234–613 → 35–154 | 6 → 6 / 6         |

Per cycle the errors now fall over the first cycles (median over all runs, private-badge-b 56.5 → 49 → 47.5 → 45;
qmtech 94 → 77.5 → 80.5 → 77 → 75); before, the violations of the later cycles grew (private-badge-b median 240 → 446).
On private-badge-b the default run's 5 more unconnected items are GND pour joins after the refill (stub and zone
pieces), not signal connections: the engine routes 222 of n in every run. On qmtech about 40 % of what is left
is at pad exits (M-C). Still open: the crossing rules leave traces of net trees with branch points alone, and a
trace drawn by force can still run over other copper for a millimetre or two.

### Widths, pad exits and via room decided in the plan (M-C)

The planner now decides what the drawing used to find out the hard way (TopoR's way: decide while change is cheap):

- **Pad exits.** A trace next to its own pad needs half its width plus the clearance to the next pin (the drawing's
  packer model); before, the one-plane routing counted no room at all there and planned exits through the 0.2 mm
  gap between fine-pitch pins, which the drawing then clipped (engine test `topo_mc`).
- **Width in the one-plane routing.** Every pass carries a width: the net width, or the minimum width (KiCad minimum
  track width / custom-rule minimum) where the passage is a bottleneck or the pad exit is too tight (TopoR 6.3
  manual p. 56: the minimum width "in bottlenecks unless a different path is available or near pads that are
  narrower than the wire"). A narrowed stretch runs from the nearest pad up to the bottleneck (`[search] neck_from_pad`), the search pays the graded *necking* factor once per stretch (TopoR 6.3 pp. 72–73: shrinkages
  are a criterion), and the layer assignment, rip-up and drawing pack the planned widths. The drawing draws the
  full width where it fits and the planned minimum only inside the planned stretches; it no longer narrows on its
  own (the option `[search] neck_in_drawing` was removed in M6, 2026-11-18).
- **Via room.** A via the plan puts at a layer change takes its spot: another net's via planned in the same small
  triangle has no site, so layer assignment and rip-up move it or reroute its trace (`[vias] reserve_sites`;
  Polubasov 2001 via intervals). The via room keeps KiCad's via rules: copper clearance (custom clearance areas
  too), hole clearance, hole to hole to every drill (the own net's too) and copper to edge; two planned vias of
  other nets keep their clearance and hole to hole even with nothing between them (via-room-split, 2026-12-01).

Scorecard (same setup as M-B2; default / median [range] of seeds 1–5; violations = the engine's report):

| Board           | Connected % M-B2        | Connected % M-C         | Connections with violations M-B2 → M-C | at a pad exit (connections) | KiCad DRC new     | Runs cut at 600 s |
| --------------- | ----------------------- | ----------------------- | -------------------------------------- | --------------------------- | ----------------- | ----------------- |
| eprom-to-kernal | 100 / 100               | 100 / 100               | 0 → 0                                  | 0 → 0                       | 0                 | 0 / 6             |
| wiccon-2023     | 100 / 100               | 100 / 100               | 0 → 0                                  | 0 → 0                       | 0                 | 0 / 6             |
| private-badge-b | 90.0 / 91.0 [90.5–92.4] | 90.5 / 90.0 [89.0–91.0] | 21–25 → 19–23                          | 12–15 → 6–14                | 250–525 → 228–596 | 0 → 1 / 6         |
| qmtech          | 91.8 / 91.8 [91.1–92.6] | 91.4 / 91.8 [91.4–92.1] | 32–40 → 13–23                          | 23–33 → 7–15                | 516–817 → 149–496 | 6 → 6 / 6         |

On qmtech the ADV7511 → FPGA header traces now leave their pins straight out (pins 57–68 without a clip in the
default run). Still open: traces from neighbouring 0.5 mm pins that all turn to 45° right at the row's tips run
closer than their clearance allows (the planner compares passes edge by edge; mechfix `fx_fine_pitch_exit`, xfail),
a via inside a pin ring (qmtech ADV_DVDD → C22 under the chip) is not preferred yet (the connection routes legally
with its via outside the ring), and private-badge-b's GND pour joins after the refill still vary with the copper.

### Octilinear drawing: straight and 45 degrees (M-45)

The drawing now has a style (`[drawing] style`, default `"octilinear"`; `"smooth"` keeps the taut any-angle path):

- **Octilinear shape in the wire's corridor** (`engine/src/topo/octi.rs`). The legal taut path (TopoR's minimum-length
  wire, Popov & Popov 2012 pp. 117–122) is redrawn with 0/45/90 degree segments by a shortest path over nodes with 8
  ports and a price per bend that grows with its angle (Bast, Brosi & Storandt 2020, §2.1 p. 3: bend costs per angle,
  §4 p. 6: paths routed one after another, earlier ones are obstacles). The nodes are the taut path's vertices and the
  vertices of the *octagons* around nearby corners (the clearance circle's circumscribed octagon, edges at 0/45/90),
  so a trace that passes a pad or another trace runs parallel to it at the clearance. Few bends (`bend_mm` per 45
  degrees, a short piece between two bends pays more: `bend_spacing_mm`), an elongated pad is left along its axis
  until past its tip, and a trace follows a trace drawn beside it (`bundle_pull`), so bundles keep their pitch
  through their bends (the report's *bundles* line gives the skew: 2 × distance × tan 22.5° = 0.83 × pitch per 45°
  bend). The trace stays in its own lane on every passage it crosses (the room the plan gave the traces not drawn
  yet is kept) and the checker has the last word; else the taut run stays.
- **45 degrees is a cost, not a law.** Where 0/45/90 does not fit (a passage at another angle, just wide enough),
  that piece of the taut path keeps its angle and pays the `any_angle` factor (15 mm per stretch + 2 per mm), a bend
  sharper than 90 degrees pays `acute_bend` (50 mm, up to twice); each is a warning with place and angle
  (`[drawing] any_angle` / `acute` = `"forbidden"` to refuse them). The style never opens a connection or adds a
  violation: a trace drawn by force (never drop) keeps its least violating shape unless an octilinear one costs no
  more.
- **The planner knows the style** (`[drawing] octilinear_room`): the packer that P3/P4 and the drawing share counts
  the room an octilinear trace takes in a passage (`demand::octi_stretch`: the octagon around a wrapped corner, up
  to 1/cos 22.5° = 1.08 of the arc; the 0 and 45 degree legs of a slanted stretch at their own crossing angles).
- TopoR itself routes at any angle in automatic mode and offers 45 degrees only as a snap in manual editing (TopoR
  6.3 manual, PDF p. 238 FAQ and pp. 124–125); its "calculate wire shapes" step chooses arcs or straight lines
  (PDF p. 83).

Mechanism fixtures (`harness/mechfix.py`, all failing on the M-C engine): `fx_octi_straight`, `fx_octi_bend`,
`fx_octi_bundle`, `fx_octi_no_fit`, and `fx_fine_pitch_exit` (open since M-C: neighbouring 0.5 mm pins turning at
the row's tips; now they leave along the pin axis and stagger their bends).

Measurement with the standard runner (`harness/score_runs.py`: CPU-time limit 2400 s, 4 threads, one run at a time,
default run + seeds 1–5, M-C and M-45 interleaved; `scratch/ab-cpu/`). Default / median [range] of seeds 1–5; new DRC
= KiCad DRC violations in the new copper, per run:

| Board           | Connected % M-C         | Connected % M-45        | New DRC M-C          | New DRC M-45         | Unconnected M-C → M-45 | CPU s (median) M-C → M-45               |
| --------------- | ----------------------- | ----------------------- | -------------------- | -------------------- | ---------------------- | --------------------------------------- |
| eprom-to-kernal | 100 / 100               | 100 / 100               | 0                    | 0                    | 0 → 0                  | 6 → 7                                   |
| wiccon-2023     | 100 / 100               | 100 / 100               | 0                    | 0                    | 0 → 0                  | 62 → 93                                 |
| private-badge-b | 90.5 / 90.0 [89.0–91.0] | 93.8 / 91.0 [91.0–92.4] | 228–596 (median 327) | 90–380 (median 193)  | 19–23 → 13–19          | 1405 → 1490                             |
| qmtech          | 91.4 / 91.6 [91.1–91.8] | 91.6 / 91.8 [91.6–92.1] | 149–496 (median 286) | 263–440 (median 327) | 34–37 → 33–35          | 2423 → 2426 (limit hit 5 of 6 → 6 of 6) |

private-badge-b gains (fewer violations and open connections). qmtech hits the CPU limit on every run, and octilinear
drawing costs about 50 % more CPU (wiccon), so fewer optimisation cycles fit in the budget; its violations against
other routed copper rose (`foreign_copper` 10–59 → 48–87 per run): the octilinear shapes take more of the passages
than the taut chords did. The structural answer (exact per-layer cut test and inflation, `docs/dev/inflated-sketch.md`)
is the next stage. The last qmtech runs of both sides ran under a load average of 10–16 (other work on the machine),
which costs work per CPU second.

### Differential pairs (D7)

Pairs are found by KiCad's own rule (`MatchDpSuffix` on the full net name, `toporlib/diffpair.py`, the one definition
the plugin hands to the engine) with KiCad's sizes: net class DP width / gap or a custom rule `diff_pair_gap`, floored
by the board minimums; via gap as KiCad's `EffectiveDiffPairViaGap`. Reference: [docs/dev/kicad-diff-pairs.md](docs/dev/kicad-diff-pairs.md).

- **Planned as one wide wire** (plan "Diff pairs = a wide wire"): the P connection carries the N connection, width
  `w + p / cos 22.5` (`p = w + gap`: both tracks, the gap and the room of a 45-degree mitre), so the demand model, the
  crossing graph, the layer assignment and the order (by width, early) see one wire; the N tree mirrors the P tree
  on partner pads. The planner works on an alias board in which the N copper carries the P net; partner pads with
  room between them get a P-net bridge there. The wire may neck to the single width at its pads: that is the
  fan-out zone (TopoR's movable split, 6.3 manual p. 171), priced by `necking`. A layer change is one via pair,
  checked as the disc around both vias.
- **Drawn as two tracks** at `+-p/2` about the drawn centre line (end legs moved onto the pad pairs' middle; 45-degree
  mitres in the octilinear style, mitred chords in smooth: there are no arcs in this core), joined to the pads by
  fan-out stubs that leave square to the pad pair first where needed (KiCad's pad gateways); each track zips at the
  nearest legal point, else the least violating one (never drop). P against N is checked against the pair gap
  (KiCad's `isCoupledDiffPair` clearance).
- **Polarity**: a connection pair whose pads swap sides is routed as two single tracks (qmtech USB_C_D, private-badge-b
  USB-C A/B rows); a coupled wire that arrives at its end pad pair from the side that swaps P and N is drawn and
  priced (`dp_polarity_cross`, the checker's violations): the planner does not choose the approach side yet.
- **Pin between P and N** (HDMI, flow-through ESD: P - GND - N): no bridge over the pin; each track leaves its own pad
  past the pin tips; two single tracks when the fan-out leaves less coupled length than the convergence costs
  (`dp_uncoupled` price of both). The fan-out picks are priced by violation size (shorts x the short weight, `[optimize] error_weights.short` / `short_weight`).
- **Report and factors**: one line per pair connection (lengths, skew and the bend estimate, coupled share at the gap,
  uncoupled length at each end, vias), `result.json` `diff_pairs`, finding `DIFF_PAIRS`; graded factors
  `dp_uncoupled`, `dp_skew`, `dp_gap_deviation`, `dp_via_unpaired`, `dp_polarity_cross`; KiCad's violation wording
  only where a custom rule sets the limit. Settings: `[diffpair]` ([configuration.md](docs/user/configuration.md)).

Scorecard (`harness.score_runs`: cpu 2400 s, 4 threads, default run + seeds 1–5; KiCad DRC after refill; A = D7
@ a98d813, B = M-45 baseline `scratch/ab-cpu/m45`; `scratch/d7/score`):

| Board           | Connected % default A / B | seeds A          | seeds B          | Routed by the engine A / B | Connections with violations A / B | CPU-limit hits A / B |
| --------------- | ------------------------- | ---------------- | ---------------- | -------------------------- | --------------------------------- | -------------------- |
| eprom-to-kernal | 100 / 100                 | 100              | 100              | 27 / 27                    | 0 / 0                             | 0 / 0 of 6           |
| wiccon-2023     | 100 / 100                 | 100              | 100              | 60 / 60                    | 0 / 0                             | 0 / 0 of 6           |
| private-badge-b | 96.7 / 93.8               | 94.8 [91.9–96.7] | 91.0 [91.0–92.4] | 230 / 222 of n             | 24–32 / 19–21                     | 2 / 0 of 6           |
| qmtech          | 95.7 / 91.6               | 95.7 [95.2–95.9] | 91.8 [91.6–92.1] | 426 / 400 of 426           | 29–37 / 22–26                     | 6 / 6 of 6           |

All 26 qmtech and 8 private-badge-b pair connections are routed (before: skipped). qmtech HDMI pairs: coupled at the
gap 14–56 % per connection (median about 35 %), |skew| up to 1.25 mm (the fan-outs at U3 and the HDMI connector are
not symmetric; no tuning yet), no via; USB_C_D (pads swap sides) as two single tracks. 4–7 pair connections per run
carry violations, mostly at the HDMI connector, where a shield pin sits between P and N and the N fan-out crosses it,
and at private-badge-b U1 (pads 1.27 mm apart: the fan-out centred on the pad pair leaves the planned corridor) and U7
(the wire arrives from the side that swaps P and N: the planner does not choose the approach side yet). One qmtech
run (seed 4, first attempt) ended ENGINE_UNRESPONSIVE at the CPU limit under heavy machine load; its rerun is in the
table. eprom and wiccon have no pairs; their higher CPU seconds (11 vs 7, 142 vs 93) come from the busier machine.

### Defaults = the TopoR method (M0)

The TopoR pipeline (Polubasov 2010; TopoR 6.3 manual pp. 65, 72–73) is now what a run does by default, step by step:
the fixed board is triangulated once; every connection is laid once, widest first, never dropped (`[optimize] initial = "once"`), its length priced as the shortest path that keeps the clearances (`[search] length = "taut"`);
layers are assigned by via minimisation with the per-edge room as the capacity price (`[capacity] model = "edges"`, `edges_test = "price"`; the method's per-layer cut test, `model = "cuts"`, is an option for now: on a
large board its prices take the whole time limit before TopoR's loop starts, user decision 2026-11-13); TopoR's loop then works on the topology only (`[optimize] loop = "topor"`: single-wire rip-up and reroute
with oscillating weights, layer re-optimisation, vias relocated between their crossings, crossing rules, an archive
of variants with restarts); the picked variant is drawn once, without drawing feedback (`[search] drawing_feedback`
only acts with `loop = "cycles"` since M6, 2026-11-18). Every judgement is one price (S = Σ weight × amount): an over-full passage, a crossing on one layer or a
trace through foreign copper is costly, never a refusal (the per-edge model's hard move tests and its lexicographic
P4 pick are `[capacity] edges_test = "refuse"`, an option). The routing before M0 is still there, value for value:
`loop = "cycles"`, `initial = "per_cycle"`, `length = "even"`, `[capacity] model = "edges"`, `edges_test = "refuse"`
(`drawing_feedback = "auto"` is on with the cycles loop).

The drawing is still sequential (each wire an obstacle for the next) until the draw-once stages land; the stage
order from here (method first, then symptoms): M1 predicted-vs-drawn report → M2 draw once → M3 radii, spokes and
octilinear bands → M4 diff pairs in the topology → M5 defaults re-check → M6 remove firefighting → M7 necks and pad
exits → M8 install → M9 re-check the parked board symptoms.

## Requirements

- Linux (x86_64), **KiCad 10.0** with `kicad-cli` (tested 10.0.8)
- **Python ≥ 3.11** as KiCad's plugin interpreter (normally `/usr/bin/python3`), with the system wxPython 4.2
- Rust toolchain (stable, tested 1.96) — <https://rustup.rs> — to build the engine wheel
- For development: the system `pcbnew` Python module (harness and tests only, never the plugin)

## User guide

1. [Install](docs/user/install.md) — build, install into KiCad, enable the KiCad API, plugin environment.
1. [Operate](docs/user/operate.md) — first run, findings, options, scope by selection, progress, preview,
   Accept / Reject / undo, report folder, priorities, limitations.
1. [Configuration reference](docs/user/configuration.md) — every `topor.toml` key (generated).
1. [Troubleshooting](docs/user/troubleshoot.md) — one section per message code, exit codes, install problems.
1. [GUI test checklist](docs/user/gui-test-checklist.md) — the manual acceptance test in KiCad.

## Quick start

```bash
git clone git@github.com:ranzbak/ranz-topor.git topor && cd topor
tools/dev-venv.sh          # creates .venv (maturin, pytest; sees the system pcbnew)
tools/build.sh             # builds the engine wheel and installs the plugin into KiCad
```

Then KiCad → **Preferences → Plugins** → tick **Enable KiCad API**, open a **copy** of a board in the PCB
Editor (KiCad creates the plugin environment the first time) and click **Topor: route**. Details:
[install.md](docs/user/install.md).

## Route a board from the command line

The harness never touches your project: it routes a **snapshot copy**.

```bash
# 1. snapshot the source boards listed in harness/paths.py into scratch/boards/<board>/<sha12>/
.venv/bin/python -m harness.snapshot
# 2. rip the copy's tracks, route it with topor, run KiCad DRC, write metrics + images
.venv/bin/python -m harness.bench eprom-to-kernal /tmp/topor-run --router topor --threads 4
```

The output directory holds the routed board in `<board>-work/<board>.kicad_pcb` (open it in KiCad to
inspect), DRC json files (original, ripped, routed), `<board>--metrics.json` (routed, vias, length,
detours, DRC) and comparison PNGs (hand vs topor). More tools (engine probes, headless plugin runs,
reproducing a plugin run): [docs/dev/debug.md](docs/dev/debug.md).

The plugin's own run flow, headless, on a board copy:

```bash
tools/route_board.sh <board|pcb> <out_dir> [--timeout S] [--set section.key=value]
```

It strips the copy's tracks, routes it, runs KiCad DRC after a zone refill and writes `<name>--metrics.json` and
`<name>-compare.png`: the hand-routed board left, topor right, each with its open ratsnest (KiCad's DRC
unconnected items) drawn in blue. Details: [docs/dev/route-board.md](docs/dev/route-board.md).

## Development

[CONTRIBUTING.md](CONTRIBUTING.md): layout, build, tests, read-only boards, configuration and message
catalogues, commit style. Benchmarks and progress images are generated locally into `docs/benchmarks/`
(`harness.bench`, `harness.progress`; not in git) — key numbers are quoted in `docs/progress/STATE.md`.
Design and research library: [docs/](docs/README.md).

Routing mechanisms found on the ladder boards get a tiny synthetic regression layout each
(`harness/mechfix.py`, one function per mechanism, built with pcbnew in seconds), routed end to end with
KiCad DRC by `tests/test_mechfix.py`; they carry the `mechfix` marker and are not in the default run.

```bash
.venv/bin/pytest                                   # unit + integration (default)
.venv/bin/pytest tests/test_mechfix.py -m mechfix  # mechanism layouts, end to end (~2 min)
.venv/bin/pytest tests/gate -m "gate or not gate"  # milestone gates (~10 min)
.venv/bin/pytest tests/scaling -m scaling          # complexity/scaling budget
(cd engine && cargo test --release && cargo clippy --all-targets -- -D warnings)
```

## Repository layout

| Path        | What                                                                                                                              |
| ----------- | --------------------------------------------------------------------------------------------------------------------------------- |
| `engine/`   | Rust engine: geometry kernel, triangulation, topological search, negotiation, smoothing, checker                                  |
| `plugin/`   | KiCad IPC plugin: `plugin.json`, entry point, `topor/` package (flow, dialogs, pre-flight, config), `wheels/`, `requirements.txt` |
| `toporlib/` | pure-Python code shared by plugin and harness (DRC, rules, DRC loop, board-file edits)                                            |
| `harness/`  | dev/test only: board snapshot/copy, rip, model export, rules, writer, DRC, render, bench                                          |
| `tools/`    | `build.sh`, `dev-venv.sh`, `bench.sh`, `render.sh`                                                                                |
| `tests/`    | pytest suites (unit, `plugin/`, `gate/`, `scaling/`)                                                                              |
| `docs/`     | user guide, developer guide, research library, design, plans, progress notes, benchmarks                                          |

## License

topor is free software, licensed under the **GNU General Public License, version 3 only**
(SPDX: `GPL-3.0-only`); see [LICENSE](LICENSE).
Copyright (C) 2026 Paul Honig and contributors. Code from other GPL routers that allow "version 3 or
later", such as the gEDA PCB toporouter (GPL-2.0-or-later), may be reused under this license; keep their
copyright notices when doing so. GPL-2.0-only code cannot be combined with it.

### No warranty

This program is free software; you can redistribute it and/or modify it under the terms of the GNU
General Public License version 3 as published by the Free Software Foundation.

This program is distributed in the hope that it will be useful, but **WITHOUT ANY WARRANTY**; without
even the implied warranty of **MERCHANTABILITY** or **FITNESS FOR A PARTICULAR PURPOSE**. See the GNU
General Public License for more details (sections 15 and 16 of [LICENSE](LICENSE)).

You should have received a copy of the GNU General Public License along with this program; if not, see
<https://www.gnu.org/licenses/>.

In particular: the copper topor produces is not guaranteed to be correct, complete or manufacturable.
Check every routed board with KiCad's DRC and your own review before you send it to a fab.
