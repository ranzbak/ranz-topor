# Inflated sketch: the exact cut test and spoke inflation per layer

Design written 2026-11-07 for the user's request to "inflate" the traces during the topological phase, while changes
are still cheap, so the drawing only realises a plan that already fits. Sections 1-2 are the theory and literature;
sections 3-8 the design, each with what was built from it.

**Status (2026-12-07).**

| Part | State | Where |
|---|---|---|
| Layer sheets and per-layer critical cuts (U0, §4.1-4.2) | built | `engine/src/topo/sheet.rs` |
| Cut flows of a labelled plan (U1, §4.3) | built; also feed the ERBS drawing and the via-room measure | `engine/src/topo/cutflow.rs` |
| Violation classification against the cut test (U1, §6.1) | built | `harness/cutclass.py`, `[capacity] cut_report` |
| Compass: predicted vs drawn vs KiCad per class (M1, §6.1, §6.3) | built | `engine/src/topo/compass.rs`, `toporlib/compass.py`, `harness/predict_vs_drawn.py` |
| Cut capacity model pricing P3/P4 by φ (U2/U3, §4.4) | built as `[capacity] model = "cuts"`, **removed 2026-12-04** (FF-1d, user "clean slate"); P3/P4 price the per-edge room again (`refine.rs`) | `engine/src/topo/cutmodel.rs` stays as the read-only check `[capacity] compass_cut_check` |
| Spoke radii and ERBS drawing (U4, §4.5) | built, default `[drawing] realise = "erbs"` | `engine/src/topo/radii.rs`, `erbs.rs`; design note `docs/dev/design/radii-spokes.md` |
| Octilinear form of the ERBS (U5, §4.5 step 4) | built: Staepelaere's segment order, `[drawing] octi_order = "sweep"` (default), then `octi.rs` | `engine/src/topo/erbs.rs`, `octi.rs` |
| Necks and pad exits from the per-layer cut flow (U6, §4.6) | not built as designed; necks stay per projection edge (`State::refit_wire`); the pad exit as a plan object is `[capacity] pad_exits` (off by default) | `state.rs`, `padexit.rs` |
| A planned via as a cut feature (CM1) | built, `[capacity] via_cuts = true` (default since 2026-11-19) | `engine/src/topo/viacut.rs` |
| Hard gates in P3/P4 moves replaced by prices (§3.2 item 6) | done (M0, 2026-11-12); P4 ranks by one graded sum | `moves.rs`, `core.rs` |

Options still in use: `[capacity] mixed_clearance` (§8 item 6), `cut_radius_mm` (§4.2 item 5), `cut_report`,
`compass_cut_check`. Removed: `[capacity] model`, `overflow_softness`, `edges_test` (`plugin/topor/schema.py`
removed-keys list).

Conventions:

- Literature pages are **PDF pages** (the page of the file) and, where it differs, the printed page ("pr.").
  - Dayan 1997: PDF = pr. + 11.
  - Staepelaere 1992: PDF = pr. + 8.
  - Maley 1987: PDF = pr. up to pr. 150. The scan skips printed 151–303, and from there PDF = pr. − 104.
- "Unverified" marks a claim not checked against a source or the code. "Inferred" marks reasoning from a cited
  statement.
- Code references without a line number; they described the code at commit ccd4a3a (2026-11-07) where noted.

## 0. Summary

1. **Theorem.** The Leiserson–Maley theorem: a single-layer sketch is routable iff no nonempty cut is unsafe
   (congestion > capacity). It suffices to check the **critical cuts**: from every feature endpoint to the closest
   point of every other feature (Maley 1987 pp. 32–33, 40).
   - It holds per layer with polygon pads, mixed widths and any norm (Maley pp. 29, 32, 314).
   - It needs five conditions: spacing folded into per-element widths, a planar sketch per layer, point terminals,
     fixed vias and junctions, polygons that enclose the copper (§1.2).
2. **Nearby pairs alone are not provable.** Maley: "none of these principles can be justified formally" (p. 53).
   - The provable reduction is **shadowing**: a cut pq is implied when ‖p−q‖ = ‖p−r‖ + ‖r−q‖ for a feature point r
     (p. 55).
   - In the Euclidean norm this removes almost nothing; in the **octagonal norm** (Staepelaere eq. 1.2, PDF p. 12),
     which 45° drawing needs anyway, shadows are wide cones. So plan in the octagonal norm for the octilinear style.
3. **What was wrong in 2026-11 (§3.2).** Cuts came from one projection over all layers, the cut set was incomplete,
   flows counted projection passes instead of per-layer rubber-band crossings, and the drawing realised the plan wire
   by wire (Dayan's "puzzle", Fig. 1, PDF p. 20).
4. **Design.** Per signal layer a *layer sheet* (a CDT over that layer's features) with its critical cuts; every
   stretch gets its rubber band in the sheet; every cut its ordered crossings and slack; a smooth overflow price per
   cut; the drawing gets the **spoke radii** for all wires at once and draws each stretch independently through its
   spoke tips (the extended rubber-band sketch, ERBS), then makes it octilinear.
5. **Built** as in the status table: sheets, flows, ERBS drawing and the compass are in use; the cut test no longer
   prices the plan (removed 2026-12-04) and is a measurement.

## 1. Short answers

### 1.1 Which cuts

The theorem is stated over *all* cuts: segments that touch features only at their ends (Maley p. 32). Three
reductions are proven and one is not:

| Reduction | Status | Source |
|---|---|---|
| Only **nonempty** cuts: congestion > 0 and the ends on different islands | proven | Maley p. 33 |
| Only **critical** cuts: feature endpoint → closest point (in the wiring norm) on another feature; O(\|F\|²) of them | proven ("decisive") | Maley p. 40 |
| Drop **shadowed** cuts: pq is implied if some feature point r has ‖p−q‖ = ‖p−r‖ + ‖r−q‖. Keep the diagonal (norm-breakpoint) cuts, O(\|F\|) of them. Typically O(\|F\| log \|F\|) cuts remain in the rectilinear norm | proven implication; the count is average-case only | Maley pp. 55–56 |
| Only **local** cuts (bins, nearby terminals) | **not provable**. An unsafe cut found proves unroutability; none found proves nothing | Maley p. 53 ("None of these principles can be justified formally") |

Why a shadowed cut is implied (inferred from eq. 1-3 on p. 55): with r on a feature and the norm additive along
p→r→q, capacity(pq) = capacity(pr) + capacity(rq) + width(r); every trace that crosses pq crosses pr or rq, or wraps
r; so pq overflows only if pr or rq does.

In the Euclidean norm eq. 1-3 holds only for r on segment pq, and then pq is no cut (Maley p. 55: "this shadow would
be nothing more than the ray"). In a piecewise-linear norm the shadow is a cone.

- **Octagonal norm** ‖(x, y)‖ = max(|x|, |y|, (|x| + |y|)/√2): Staepelaere's octilinear capacity, eq. 1.2, PDF p. 12,
  for zero-width wires at unit spacing.
- It is linear inside each 45° cone between the breakpoint directions 22.5° + k·45°; so is its shadow (inferred).
  `sheet.rs` documents the exact shadow parallelogram it uses.

SURF itself checks only "the cuts with respect to other nearby terminals" before it creates spokes (Su & Dai, ICCAD
1997, PDF p. 4): a practical heuristic, not a theorem.

**Rule.** Use the critical cuts of each layer, pruned by shadowing in the planning norm. A locality radius is an
*option* only (`[capacity] cut_radius_mm`, default 0 = off): it is unsafe exactly where the user worried, a squeeze
between two non-neighbouring obstacles (boardlet B2, §6.2). The fallback for too many cuts is Maley's dual-walk
evaluation: O(log n) plus O(1) per cable crossed (p. 54).

### 1.2 Is the theorem valid per layer with our pads and mixed widths?

Yes, under these conditions, each met by topor or with a stated workaround.

| Condition (Maley's model) | Source | topor | Workaround |
|---|---|---|---|
| One layer, traces do not intersect (a planar sketch) | p. 29 | P3 forbids same-net-different crossings per layer; an *unlayerable* crossing (M-B2) breaks planarity | price unlayerable crossings separately; leave that region out of the theorem's claim |
| Features are **points or line segments**; curved features are not handled (pp. 28, 310) | p. 29 | pads are polygons (`Obstacle.poly`); round parts are polygonised *inside* the copper (`sag`) | grow each polygon by `sag` so it contains the copper (the drawing does the same) |
| **Mixed widths**: every element has its own width; territory = points closer than width/2 | p. 29; congestion = Σ width · entanglement, p. 32 | per-pass widths, necked or not | none needed |
| **Spacing** folded into the widths: two elements interact iff their territories overlap | p. 29 | KiCad uses max(s_i, s_j) between nets and 0 within one net (`demand.rs`) | **exact** when all nets on a layer share one clearance; otherwise territory w_i/2 + s_max/2 (conservative). Same-net zero gap is outside the model; treat it as allowed merging (inferred safe) |
| **Terminals are isolated points** | p. 29 (4) | wires end at pad centres *inside* the pad polygon | model the pad as an obstacle island plus a terminal point at its planned exit; the terminal-to-own-pad cut is degenerate and skipped, as `demand.rs` does with "own-net end = half width" (inferred; Maley's "terminal merging", p. 310, is related) |
| One **wiring norm** for all elements, any norm | p. 29; any norm via a surrogate polygonal norm, pp. 314–315 | KiCad checks Euclidean clearance | plan in Euclid for `style = smooth`, in the octagonal norm for `octilinear`. Octagonal ≤ Euclidean, so conservative: up to 1/cos 22.5° = 8.2 % more length (inferred from eq. 1.2) |
| **Fixed** terminals | p. 29 | vias are intervals until placed; junctions can slide (D5) | fix every via at a site point before the test (`pack::tri_site_points`). A through via is a terminal on its two layers and a feature on all layers |
| **Two-terminal traces**; multi-terminal wires are not representable | p. 28 | net trees are split into 2-terminal wires with node terminals | junction points are fixed point terminals of the net, as in SURF's 2-Nets (Dayan PDF p. 32) |

So the per-layer test is **exact** for single-clearance layers and **conservative** otherwise.

- It is *necessary* in every case: along a straight segment the copper of consecutive crossings must be at least
  w/2 + w'/2 + s apart (inferred).
- It is *sufficient* only under the conditions above; the proofs are in Maley's chapters 6–8, missing from the scan
  (§2.5).

The need of a cut used by the code (`demand::need_in`, `harness/fit_patterns.py`): Σ widths + the clearances between
neighbouring items of different nets + the end clearances, no oblique factor (Maley's congestion is a plain width
sum, p. 32).

### 1.3 Corrections to the agreed proposal (2026-11-07)

1. **"Capacity = distance; flow = widths + terminal radii + spacing"** (Dayan PDF p. 25) is right, but the metric
   must be the drawing's norm (octagonal for 45°), and the 1/sin oblique factor of `pack.rs` must not be applied on
   critical cuts (Maley's congestion is a plain width sum, p. 32). The factor is only a proxy for missing cuts.
2. **Corner stacks are exact, not an estimate.** Traces that wrap a corner p contribute to every cut from p inside
   their wrapped wedge (inferred from entanglement, p. 32). The corner stack is the *wrap part* of the flow; a cut
   adds the traces that cross its open segment.
3. **Test the rubber-band sketch per layer**, not projection passes: a stretch can wind round another layer's pad in
   the projection (over-counting), and the true per-layer cut can run *through* another layer's pad region.
4. **"In Euclidean metric the ERBS is the final embedding"** (Dayan PDF p. 26), but SURF uses *octilinear* spokes
   to approximate the arc even for any-angle wiring (PDF p. 33, Fig. 11). A Euclidean drawing through spoke tips 45°
   apart loses 1 − cos 22.5° = 7.6 % of the radius between the tips: flatten with circumscribed tips (as `exact.rs`
   does at 22.5° steps, 1.9 %), or plan in the norm the spokes realise.
5. **Staepelaere's octilinear capacity, scaled by real widths**: he assumes one spacing per layer and widths that are
   "a function solely of that segment" (PDF p. 62); KiCad's max(s_i, s_j) violates that, so use the conservative
   territory. His spacing guarantee rests on Kong 1992's S-route argument (PDF pp. 18–19), not obtained.

## 2. Literature

### 2.1 The Leiserson–Maley theorem (Maley 1987 thesis; L&M 1985 not obtained)

Read from Maley's MIT PhD thesis "Single-Layer Wire Routing" (1987, MIT DSpace 1721.1/14657, scanned, no OCR);
pp. 29, 32, 33, 40, 53–56, 310, 314 checked from the page images.

- **Model (p. 29).** A *feature* is a point or line segment. A *trace* is a piecewise-linear path that touches
  features only at its endpoints (its terminals); each terminal is an isolated point. Every element has a *width*;
  its territory is the set of points at distance < width/2. One "wiring norm" for all elements. Islands are connected
  groups of features.
- **Cut, capacity, congestion (p. 32).** A cut is a segment that touches features only at its ends.
  capacity(pq) = length(pq) − width(P)/2 − width(Q)/2, length in the wiring norm. entanglement(trace, pq) = the
  minimum number of crossings of pq over all routes of the trace in its class (crossings at p or q excluded).
  congestion(pq) = Σ width · entanglement.
- **Theorem (p. 33).** "If a sketch is safe, then it is routable. Conversely, every routable sketch is safe" (the
  *sketch routability theorem*). A sketch is safe iff all its nonempty cuts are safe. The *sketch routing theorem*
  gives the minimum-length ("ideal") realisation; its construction is in the missing chapters.
- **Critical cuts (p. 40).** "A critical cut is a cut that begins at a feature endpoint and travels to the closest
  point on another feature … there are O(|F|²) of them." Testing takes O(|F|² log |F|) given the condensed
  rubber-band equivalent (RBE).
- **RBE (pp. 33–40).** The shortest homotopic band of every trace, built in O(|F||T| log |S|) (p. 34).
- **Congestion by the dual walk (p. 54).** Every cut is a path in the dual of the triangulated condensed RBE; its
  congestion costs O(log n) plus O(1) per cable crossed; expected total Θ(n log n), worst case Θ(n³).
- **Locality (p. 53).** "it is highly unlikely that a long nonempty critical cut is unsafe without some shorter
  nonempty critical cut being unsafe also. None of these principles can be justified formally". A bin-local scan
  "has the drawback of relying on the locality principle for correctness".
- **Shadowing (pp. 55–56).** Eq. 1-3, with Cole & Siegel as an independent source. Euclidean shadows are only a ray;
  piecewise-linear shadows are substantial; typical O(|F|^{3/2} log |F|) time.
- **Norms (ch. 10B, pp. 310–315).** The rectilinear norm keeps the routability theorem (p. 311). Any norm, curvilinear
  too, via a surrogate polygonal norm that circumscribes the unit circle (pp. 314–315). No octagon-specific section;
  applying it to 45° is inferred.
- **Not in the scan:** chapters 6–8, printed pp. 151–303: the formal statements and proofs, including §6D "Cuts That
  Decide Routability" (pr. p. 196 per the table of contents).

Secondary statements about L&M 1985 (not read): grid / L∞ model (Duncan, Efrat, Kobourov, Wenk, "fat edges", printed
p. 2); they introduced the RBE, the rubber-band sketch and spokes (Staepelaere PDF p. 65; Hama & Etoh 1998, PDF p. 1).

### 2.2 How spokes are created (SURF)

- **What.** Spokes are open-ended segments radiating from the endpoints (terminals, vias, junctions) of the RBS; they
  "prop up" the bands so the spacing holds (Staepelaere PDF p. 10, pr. 2). Rectilinear wiring uses up to 4 spokes per
  point, octilinear up to 8 (Dayan PDF p. 32, pr. 21). For any-angle wiring SURF still uses the 8 octilinear spokes
  "as an approximation to the arc" (Dayan PDF p. 33, Fig. 11).
- **Result.** The bands with spokes form the ERBS. "The branch paths in the ERBS satisfy the spacing requirements if,
  and only if, the topological class represented by the RBS is routable" (Dayan PDF p. 26). The ERBS is a
  minimal-length member of the class; in the Euclidean metric it is "the final geometrical embedding"; the test is
  constructive. On failure, spoke creation "will locate all of the endpoints that participate in overflowing cuts"
  (Staepelaere PDF p. 13).
- **How (SURF).** Spoke creation is "an incremental layer based operation", each terminal in turn: first the cuts to
  nearby terminals (flow ≤ capacity), then spokes that take "the terminal geometry, spacing rules, and branch width"
  into account (Su & Dai 1997, PDF p. 4). L&M generate spokes "from all the features"; Dai's algorithm "traces each
  wire and generates spokes only where they are necessary" (Hama & Etoh 1998,
  `docs/literature/hama-etoh1998-curvilinear.pdf`, PDF p. 1). The SURF spoke algorithm proper (Dai, Kong & Sato, DAC
  1991 pp. 45–48; Kong's MS thesis 1992) was **not obtained**.
- **Complexity.** Not stated in any source read. Maley's testing is O(|F|² log |F|) (p. 40); SURF's spoke cost is
  **unverified**.
- **Rubber-band data structure.** Each layer's RBS is built on an incrementally maintained constrained Delaunay
  triangulation (Dayan PDF p. 29, pr. 18). A later branch can be inserted between two earlier ones "without the need
  for explicit shoving" (PDF p. 32).

### 2.3 Staepelaere 1992: geometric transformation to octilinear

`docs/literature/staepelaere1992-ucsc-crl-92-39.pdf`.

- **Input.** An ERBS where "all of the width and spacing constraints have been met" (PDF p. 13).
- **Method.** Each layer separately (PDF p. 16, Fig. 2.1): OrderSegments, a "precedes" DAG plus a topological sort,
  O(n log n) (PDF p. 29); TransformLayer, a bottom-up enhanced plane sweep with a "previous boundary" that pushes each
  band segment into the lower triangle of its routing parallelogram (PDF pp. 18, 33–34); StraightenLayer, a top-down
  sweep that removes jogs (PDF p. 16).
- **Octilinear cases (PDF p. 20).** Steep segments (O1) use vertical + 45°; shallow ones (O2) horizontal + 45°. The
  length equals the octilinear distance, the minimum.
- **Spacing.** Each pushed segment "always maintains minimum design rules from the segments below it"; that room
  exists is "guaranteed by the spoke creation phase", via Kong's S-route argument (PDF pp. 18–19). The ordering
  slides one-sided endpoints and adds overlap segments at two-sided endpoints (PDF pp. 29–31); same-net segments that
  meet need a "double-width previous boundary" (PDF pp. 44–46). So spacing holds **only if the ERBS was built with
  spokes for the target geometry**; a rectilinear ERBS also serves the octilinear output (PDF p. 55), because
  rectilinear capacity ≤ octilinear capacity.
- **Cost.** O(n log n + m) for n band segments and m output segments; m is Θ(n²) worst case (PDF pp. 7, 43). Jogs on
  an MCM layer: octilinear 357 initial → 322 after straightening (PDF p. 54).
- **Limits (stated by the author).** Uniform width per segment; **one spacing per layer** (PDF p. 62); endpoints
  larger than the wire are future work with "no conceptual difficulty" (PDF p. 61); recompute from scratch on any
  change (PDF p. 63).

### 2.4 SURF: vias, layers, polygonal terminals

- **Layers.** Layer assignment first, then single-layer sub-problems ("bin-layers") routed independently (Dayan PDF
  p. 3; p. 31, pr. 20). Conflict between nets is a continuous cost (estimated detour), not go/no-go (PDF p. 32).
- **Vias.** Assignment chooses among 1–5 candidate via points along a 2-Net (PDF p. 59). A force-driven post-processor
  moves vias and Steiner points by the "tension" of the bands until no single relocation shortens the wiring (PDF
  p. 60, Fig. 31; Dayan & Dai 1991, `dayan-dai1991-ucsc-crl-91-40`). After assignment, vias are ordinary
  **terminals** of each bin-layer, as are bin-boundary crossings (PDF p. 100). Our through vias are also *features*
  on every other layer.
- **Polygonal terminals.** Dayan's model has zero-width point terminals; obstacles and keep-outs "can be handled in a
  similar way" (PDF p. 21); the flow adds "the radius of the end-terminals" (PDF p. 25). Maley allows segment
  features, so polygons are segment sets (p. 29). **No source describes non-convex or rotated pad polygons.**

### 2.5 Missing papers (please add to `docs/literature/` if you can get them)

| Citation | Why | Tried |
|---|---|---|
| C. E. Leiserson, F. M. Maley, "Algorithms for routing and testing routability of planar VLSI layouts", STOC 1985, pp. 69–78, doi 10.1145/22145.22153 | the original theorem and the spoke construction | ACM DL: 403 (Cloudflare); no free copy |
| F. M. Maley, *Single-Layer Wire Routing and Compaction*, MIT Press 1990 (book of the thesis) | ch. 6–8 (proofs, §6D "Cuts That Decide Routability") missing from the scan | archive.org `singlelayerwirer00fmil`: borrow only |
| F. M. Maley, "Testing homotopic routability under polygonal wiring rules", Algorithmica 15 (1996) 1–16, doi 10.1007/BF01942604 | **octilinear/polygonal norms explicitly** | Springer: login |
| W. W.-M. Dai, R. Kong, M. Sato, "Routability of a rubber-band sketch", DAC 1991, pp. 45–48 | **SURF spoke creation** | ACM: 403 |
| W. W.-M. Dai, T. Dayan, D. Staepelaere, "Topological routing in SURF: generating a rubber-band sketch", DAC 1991, pp. 39–44 (doi 10.1145/127601.127622) | RBS generation | ACM: 403 |
| R. Kong, "Incremental routability test for planar topological routing", MS thesis, UCSC, Dec. 1992 | **incremental cut test**; S-route proof the transform relies on | not searched online (UCSC tech report archive likely) |
| W. Dai, R. Kong, J. Jue, M. Sato, "Rubber band routing and dynamic data representation", ICCAD 1990, pp. 52–55 | dynamic RBS updates | not fetched |
| H. Chen, D. T. Lee, "A faster algorithm for rubber-band equivalents of planar graphs" | faster batch DRC than Maley (Su & Dai PDF p. 2) | not located |
| Gao, Jerrum, Kaufmann, Mehlhorn, Rülling, Storb, "On continuous homotopic one layer routing", SoCG 1988, pp. 392–402 | Euclidean (curvilinear) version, O(n³ log n) per Hama & Etoh | blocked |
| McMurchie & Ebeling 1995 (PathFinder) | the negotiated-congestion formula | already on the INDEX "no free URL" list |

Read from a scratchpad, not in `docs/literature/`: the Maley 1987 thesis scan, Su & Dai ICCAD 1997, Duncan et al.
"fat edges".

## 3. Starting point (2026-11-07, commit ccd4a3a)

### 3.1 What already approximated the cut test

- Critical cuts: `cuts.rs` inserts LCT feet (vertex → nearest point of another obstacle side) into the projection
  CDT, nearest per (vertex, owner), within `lct_mm = 3.0`, only if it crosses no kept cut. Still so today: the
  projection is unchanged; the full per-layer cut set lives in the sheets.
- Need: `demand.rs` (§1.2). Capacity: edge length per layer (`state.rs` `room`), margins against the real end polygon
  (`pack.rs`). Prefix sums `lmin` / `rmax` in `pack.rs` are spoke lengths per projection edge.
- Wrap detection and nested radii existed on the projection (`pack.rs`) and sequentially in the drawing (`exact.rs`:
  a wire drawn earlier is an obstacle, which reaches the cumulative radius one wire at a time).

### 3.2 What was missing or inconsistent

1. **Per-layer cuts are not projection edges.** The projection is one CDT over all layers' obstacles; on layer l an
   edge ending on an obstacle absent from l had infinite room and no margin, so the real layer-l cut behind the
   other-layer pad was never formed. (qmtech: 814 pads touch F.Cu but only 243 B.Cu.) Fixed by the sheets
   (`sheet.rs`).
2. **The cut set was incomplete**: crossing cuts dropped, a 3 mm cap, nearest per owner instead of per side. The
   sheets keep every critical cut per side, no cap, crossing cuts as records.
3. **Flow counted projection passes**, not rubber-band crossings (Maley's entanglement is the minimum crossing count,
   p. 32; the rubber band achieves it, inferred). `cutflow.rs` walks each stretch through the sheet and funnels it.
4. **The taut path was per wire, not per layer** (least margin over all layers). The sheets pull each per-layer
   stretch taut.
5. **Vias are intervals**; the cut test needs points. `cutflow.rs` takes the first static site of the planned triangle
   in the drawing's order (`pack::tri_site_points`).
6. **Step costs and hard gates against graded factors**: a price jump at over = 0, a flat `overflow_mm`, moves
   "refused whatever its price", lexicographic P4 scoring. Turned into prices by M0 (2026-11-12); P4 ranks by one
   graded sum (Polubasov 2010, S = Σkᵢxᵢ). The hard `edges_test = "refuse"` option was removed 2026-12-03.
7. **The drawing was sequential**: per-edge interval packing, "the checker will tell" on over-full edges, earlier wires
   as obstacles, never-drop relaxing clearance; the wire order decided who lost (Dayan PDF p. 20, Fig. 1). Replaced by
   the ERBS drawing (§4.5); the sequential drawing remains as `[drawing] realise = "sequential"` and as the fallback.

Evidence that motivated it (qmtech run 2026-11-07, 309 wires): the plan handed 18 over-full edge-layers and 7 vias
without a site to the drawing; 0 edge-layers planned to fit were over-full when drawn, yet 61 runs were rejected
(repair 51) and 28 drawn by force. The drawing failed where the per-edge model saw room: missing cuts (items 1–3) or
sequential drawing (item 7).

## 4. The algorithm

### 4.1 Data structures (per signal layer l)

A **layer sheet**: a CDT over the layer's features (pad polygons on l grown by `sag`, drilled holes, other nets' TH
pads, keepouts, board edge, junction points, terminal points; planned via discs); its critical cuts (§4.2) with a
spatial grid and per-vertex cut lists. A **cut** has its two ends, capacity in the planning norm, the end bounds of
`demand.rs` and the courtyard regime. A **stretch** is one wire's run on l between two terminals (pad exit, via point,
junction point) with its per-pass widths (necks), its rubber band and its wraps. A **cut flow** is the ordered list of
stretches crossing or wrapping a cut, with need and slack. As built: `sheet.rs` (sheets, cuts), `cutflow.rs`
(stretches, bands, flows).

Diff pairs (D7) are one stretch with the pair's width and clearance; their pad ends are merged into one envelope
terminal (inferred; see [kicad-diff-pairs.md](kicad-diff-pairs.md)).

### 4.2 The cut set

For each layer l:

1. **Critical cuts.** For every feature vertex p and every other feature side s visible from p, the closest point q of
   s to p in the planning norm (ties by Euclid; Maley p. 40). Per side, not per owner; no distance cap; crossing cuts
   are records, not CDT constraints.
2. **Vertex–vertex cuts** between feature vertices that see each other (with a polygonal norm the closest point is
   often a vertex).
3. **Shadow pruning** (Maley eq. 1-3, p. 55): drop pq when a feature point r satisfies ‖p−q‖ = ‖p−r‖ + ‖r−q‖ (± ε).
   The query is "any feature vertex or side inside the shadow parallelogram", answered by the grid. (This design
   named Staepelaere's routing parallelogram, PDF p. 20; `sheet.rs` uses the parallelogram along the norm's
   breakpoint directions, which is the right one for this capacity norm.) Euclidean: almost no pruning.
4. **Empty cuts** (same island, or no flow) stay in the index at no cost.
5. **Optional locality** `[capacity] cut_radius_mm` (default 0 = off). With it on, the report says "routability not
   proven" (Maley p. 53).

Built in `sheet.rs`, including the 8 breakpoint-direction cuts from every vertex (§8 item 12).

### 4.3 Flow bookkeeping

Per layer, after P3 labels and after every P4 round (batch mode):

1. **Stretches** from the labels plus the via sites (a concrete point per via, the drawing's order).
2. **Homotopy in the sheet.** Map the stretch's projection traversal to a curve (the pass points), walk it through the
   sheet, cancel back-and-forth crossings (the reduced form), funnel it (zero-width portals) to get the rubber band
   and its wraps. O(length in sheet triangles).
3. **Order of stretches** along a cut by crossing position; coincident positions (bands wrapping one vertex) by the
   projection's edge order (as built: by stretch id in `cutflow.rs`, by the plan's curve order in `radii.rs`).
4. **Flow of cut c = (p, q):** the stretches whose band crosses the open segment, plus those that wrap p (or q) with
   c's direction inside their wrapped wedge; `need = demand::need_in(regime, items, bp, bq)` with the per-pass widths
   and no oblique factor; `slack = cap − need`.

Zero-width bands of a planar sketch depend only on their own class and the features (inferred from the RBS
definition, Dayan PDF p. 24; SURF inserts a branch "without the need for explicit shoving", PDF p. 32), so inserting
a stretch changes no other band; only features (vias, junctions) do.

An incremental mode (insert/remove/relabel per move, vias as sheet vertices) was designed for U3. As built, the
removed cut model kept the sheet static and counted a planned via as an item of every cut within `r + s` of it
(`cutmodel.rs`); the exact via-as-feature model needs a sheet update per via move (shopping list 3.1, open).

### 4.4 The overflow price (graded)

With u = −slack / pitch (overflow in pitches; pitch = mean w + s of the cut's items) and softness τ = 0.1:

```text
φ(u) = overflow_mm · ( logistic(u/τ) + τ · ln(1 + e^{u/τ}) )
```

For u ≫ τ this is `overflow_mm · (1 + u)`, the per-edge price of `refine.rs`, so the weights carry over; at u = 0
about 0.57 · `overflow_mm`; for u ≪ 0 it goes smoothly to 0. No jump, no cutoff. Negotiation (PathFinder style;
formula from memory, page unverified): cost_c = (1 + h_c) · φ(u_c), history per (cut, layer).

The plan was φ in P3 (instead of the per-edge step), Σφ in the P4 objective, Δφ for label and topo moves. Built as
`[capacity] model = "cuts"` with `overflow_softness`, then removed 2026-12-04 (user "clean slate"); φ survives in
`cutmodel.rs` `CutPrice` for the read-only compass check. P3/P4 price the per-edge room with `overflow_mm · (1 +
over / pitch)`.

### 4.5 Drawing: spokes, then octilinear

Per layer, after the plan is final:

1. **Spoke radii.** For every cut c = (p, q) and stretch s crossing it at order index i: ρ_p(s, c) = c_p + Σ_{j<i}
   (w_j + g_{j,j+1}) + w_s/2, ρ_q likewise from q. No overflow ⇒ ρ_p + ρ_q ≤ cap.
2. **ERBS per stretch**: the shortest path in the stretch's class that passes every crossed cut beyond both spoke
   tips and goes round every wrapped vertex outside its tips (arc samples at the circumscribed radius). All radii
   come from the plan, so **every stretch is drawn independently** (no order, no puzzle), in parallel.
3. **Checker.** Every drawn run is still checked. The equivalence of this construction to Maley's ideal realisation is
   **unproven here** (the SURF spoke papers were not obtained, §2.5); the boardlets test it.
4. **45° (default style).** Staepelaere's transform (§2.3) or `octi.rs` fed with the ERBS, planned in the octagonal
   norm so what fits in the plan fits at 45°.
5. **Fallback**: a run the checker rejects is drawn the sequential way and counted ("drawing loss", §6.1).

As built: `radii.rs` (item order on every sheet cut, attachment stacks, spoke tips, stack radii), `erbs.rs` (the
ERBS as the funnel through the sleeve of the tips, the joint check of all bands, conflicts resolved by
`[drawing] erbs_conflict_keep`, fallback counted as `erbs_fallback` / ERBS_FALLBACK), octilinear form ordered by
Staepelaere's OrderSegments (`[drawing] octi_order = "sweep"`) and shaped by `octi.rs`. Details:
`docs/dev/design/radii-spokes.md` and the module docs.

### 4.6 Never drop, necking, pad exits, vias

- **Never drop.** An over-full cut has deficit δ = −slack > 0, known in the plan. The least-violating realisation first
  narrows widths toward their neck floors, then shrinks every gap by the same factor; the ERBS uses the shrunk radii,
  so the violation is drawn where the plan said and is a predicted violation (built in `radii.rs`, step 6).
- **Necking** (memories neck-from-pad-rule, route-order-and-neck-rule): a cut that overflows at nominal widths but not
  at floor widths is resolved by necking first: from the nearest pad end back to the T split, never
  narrow-wide-narrow; width ladder pad width, default, widest that fits plus a warning. Designed to replace the
  bottleneck test of `State::refit_wire`; **not built** (the necks are per projection edge).
- **Pad exits.** The terminal point at the planned exit is a feature-terminal of the sheet; exit cuts (own pad vertex →
  neighbour pad side) are critical cuts whose flow is the half-width own run plus anything passing between. Planned
  pad-exit stubs exist as `[capacity] pad_exits` (off by default); the compass classes pad-exit violations (§6.3).
- **Vias.** Through vias are features on all layers and terminals on their two layers; the disc plus clearance is the
  feature's width (Maley p. 29 allows a terminal width). As built, `[capacity] via_cuts` (CM1, default on) adds cuts
  through a planned via to the capacity test (`viacut.rs`).

## 5. Complexity with real sizes

Estimates from 2026-11-07 (unverified except where measured later): per signal layer the sheet has up to about
15 k vertices (qmtech F.Cu ~12.5 k polygon vertices, 814 features), built in O(V log V), a few ms. Critical cuts
before pruning ~V × (sides in sight), 5–10 per vertex: qmtech F ~60–120 k; after octagonal shadow pruning at most
~10^5 (Maley: O(|F| log |F|) typical, p. 55). Nonempty cut crossings ~10^4 on qmtech, the order of the loaded
projection edges (8,766). The ERBS is one funnel per stretch, much cheaper than the exact A* per run, and the sheets
and stretches run in parallel within the thread cap (`[drawing] draw_lanes`).

## 6. Verification plan

### 6.1 Violation classification (M-A)

For every drawn violation (layer, place, wire, against), the first class that matches:

- **planner: via site**: a via the plan placed without a site.
- **planner: over-full cut**: a cut on that layer near the place (two pitches), crossed or wrapped by the wire, has
  slack < 0. Sub-classes *static* (the wire alone overflows), *neck not planned* (fits at floor widths).
- **drawing loss**: no over-full cut nearby. Sub-classes by the forced kind and the engine's class (e.g. pad_exit).
- **model gap**: the per-edge packer says "fits" while the cut test says over-full (the effect of §3.2 items 1–3).

Output: a table per class, compared with the engine's `class` field. Built: `harness/cutclass.py` (from a
`[capacity] cut_report` dump: classes via site, no static room, over-full cut with sub-classes static / neck not
planned / model gap / seen by both, over-full cut nearby, drawing loss, drawing off the plan, other) and the compass
(§6.3), whose `model_gap` class uses `[capacity] compass_cut_check`.

### 6.2 Synthetic boardlets

`harness/mechfix.py` style (memory synthetic-test-layouts), 2 layers, routed end to end with KiCad DRC.

| ID | Board | Expect | Built |
|---|---|---|---|
| B1 corner bundle | 4 wires wrap one pad corner, then pass a second pad. Gap exactly the need (a) and 1 µm less (b) | a: no over-full cut, ERBS DRC-clean at pitch. b: exactly one over-full cut, δ = 1 µm, one priced violation where the plan says | `fx_b1_corner_bundle`, `fx_b1b_corner_bundle` |
| B2 non-neighbour squeeze | pads A, C 2 mm apart on one line; small pads B, D at (L/2, ±0.7 mm), so LCT keeps BD and drops AC; wires sized so AB, AD, BC, CD fit but AC overflows (inferred condition \|AB\| + \|BC\| − L > 2·c_B) | per-edge packer fits; cut test: AC overflows | `fx_b2_squeeze` |
| B3 must reroute | a gap of capacity 2 on the only allowed layer, 3 wires planned through, a 5 mm longer alternative | P4 moves one wire round; 0 violations; detour ratio reported | not built |
| B4 45° bundle bend | 4 wires bending 45° round a pad corner | octagonal capacity; pitch kept through the bend; no any-angle fallback | not built as such (`fx_octi_bundle` covers a 45° bundle) |
| B5 other-layer pad | two F.Cu pads 1.0 mm apart with a B.Cu-only pad between, 3 F wires through | the projection sees two cuts ending at the B pad (room INF); the sheet sees one F–F cut with the true slack | `fx_b5_other_layer_pad` |
| B6 SDRAM_A0 crop | a qmtech region (IC1, U4 pins, SDRAM_A0..A5) as a fixture | no same-layer crossing; §6.1 reproduced; 0 forced relaxed runs | not built |
| B7 fine-pitch exit | 0.5 mm pitch exit | exit cuts are critical cuts; graded neck or planned violation, no drawing loss | not built as such (`fx_fine_pitch_exit` exists) |

`tests/test_mechfix.py` checks what the cut test sees on B1, B2 and B5.

### 6.3 What the scorecard should show

Only via `harness/score_runs.py` (memory time-limit-fixed), which turns `compass_cut_check` on. Per board:

- **Violation classes**: the compass classes (`compass.rs` `CLASSES`): planner over-full, shrinkage, via site,
  unlayerable, foreign copper, forced path, pad exit, model gap, per-edge over-predicted, drawing loss, open. Target:
  drawing loss near 0, model gap 0.
- **Planned over-full** before drawing vs **over-full when drawn**; per-edge and per-layer-cut counts side by side.
- **Forced runs** (relaxed exact / funnel / attempt), from the never-drop line.
- KiCad new DRC, routed, violating connections, **detour ratio** (memory no-detours), vias, runtime (cpu clock).
- **Per-connection loss analysis** for any connection that routes worse, not a monotone gate (memory
  no-monotone-gates).

## 7. Staging

The units ran after D7, one agent each, an Opus check per gate, the ladder re-run per fix (memory
board-ladder-testing). Outcome per unit:

| Unit | Content | Outcome |
|---|---|---|
| U0 sheets | per-layer sheets, critical cuts per side, octagonal norm, shadow pruning | built (`sheet.rs`) |
| U1 measure | per-layer bands of the final plan, cut flows, `cut_report`, classification | built (`cutflow.rs`, `harness/cutclass.py`) |
| U2 price in P3 | `CutModel` with φ in P3, octagonal capacity, no oblique factor | built, removed 2026-12-04 |
| U3 incremental + P4 | per-move updates, Δφ for moves, gates replaced by prices | per-wire updates with undo built in the cut model (removed with it; the code stays in `cutmodel.rs` `CutPrice`); gates replaced by prices (M0, kept); vias as sheet features not built |
| U4 ERBS drawing | spoke radii from the plan, independent funnel per stretch, deficit spreading | built (`radii.rs`, `erbs.rs`), default |
| U5 octilinear | Staepelaere order or `octi.rs` on the ERBS | both combined: `octi_order = "sweep"` + `octi.rs` |
| U6 necks and exits | cut flow drives `refit_wire`; pad-exit terminal points | not built as designed (§4.6) |

## 8. Risks and open points

Numbered as in the design; code cites some numbers.

1. *Resolved.* The plan file (`wise-hatching-bunny.md`) called the cut test a "measuring tool, not the engine". The
   cut model made it the P3/P4 authority for a while; since 2026-12-04 it is a measurement again, the drawing's
   ERBS still uses the sheets.
2. *Resolved.* The plan called the per-edge check "exact per layer"; it is not (§3.2 items 1–3), hence the sheets.
3. *Resolved.* The fit check for the octilinear style uses the octagonal norm (the sheets' planning norm), or 45°
   drawings would not fit where the plan says (up to 8.2 %). TopoR itself draws any-angle in automatic mode (TopoR 6.3
   manual p. 238), so 45° is our choice and its cost belongs in the plan.
4. *Resolved.* Lexicographic P4 scoring was replaced by one graded sum (M0, 2026-11-12).
5. **Proof gap.** The sufficiency proofs (Maley ch. 6–8), the SURF spoke algorithm (Dai, Kong & Sato 1991) and Kong's
   S-route proof are not available (§2.5). Necessity is safe; sufficiency for our construction rests on the checker
   and the boardlets.
6. **Mixed clearances.** KiCad's max(s_i, s_j) and same-net zero gap are outside Maley's additive model and
   Staepelaere's one spacing per layer. Exact for single-clearance layers; elsewhere `[capacity] mixed_clearance =
   "conservative"` (default, every gap at the cut's largest clearance) or `"pairwise"` (KiCad's rule, more room, no
   longer exact). Conservative costs room near high-clearance nets.
7. **Cut count.** If unshadowed critical cuts reach ~10^5 per layer and get slow, `cut_radius_mm` is the escape; it
   stays an option and is reported (Maley p. 53).
8. **Vias move.** The test needs fixed via points, but the plan moves via intervals. Batch per round works; the
   incremental via-as-feature update needs sheet vertex insert/remove (spade support unverified; shopping list 3.1).
9. **Free Steiner vertices** exist only in the projection (`[search] steiner`); the sheets must not include them, or
   bands would wrap non-features. Built so (`sheet.rs`).
10. **D7 interaction.** A diff pair is one wide stretch with a merged envelope terminal where the pair splits; decided
    by D7's coupling model ([kicad-diff-pairs.md](kicad-diff-pairs.md) section 6).
11. **Unlayerable crossings** (M-B2) make a layer non-planar; the theorem says nothing there. They are priced as
    before and counted as their own compass class; their neighbourhood is outside the "proven routable" claim.
12. **Diagonal / breakpoint cuts.** In the octagonal norm, cuts in the breakpoint directions (22.5° + k·45°) cannot be
    shadowed and are always kept: the analogue of Maley's diagonal cuts for L∞ (p. 55), inferred. Built (`sheet.rs`).
