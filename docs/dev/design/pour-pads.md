# pour-pads: every pour pad gets its own fan-out stub + via (root-causes action 10, cause C1)

Branch pour-pads off main 86ca588e. Inputs: `reports/root-causes-20261205.md` row 10, `reports/gnd-via-research-20261205.md`
(option C via A, sections 4-6), `reports/pour-cuts-measure-20261205.md` (pricing cuts alone does not help).
User decisions 2026-12-05: (1) `[planes] fanout = never | at_risk | all`, default `all`; (2) a pad joined to its
own-layer pour by a spoke counts as connected: a via with no room = priced cost + warning, not a violation; (3) today's
rules stay (share_vias = outside_bga, via_in_pad opt-in, 2-layer via lands in the main pour, smallest Board Setup via
only between diff pairs, never block signal fan-out). User guidance: the via sits as near the pad as the rules allow
(not on it), short wide stub.

**What / why.** Today a pad the input fill already joins gets no plan connection (`decompose.rs:423-469`, the pour
label loop unions it into the pour's cluster), so the plan may cut its spokes for free and only the stitching after the
drawing can repair it, which cannot move a trace. On qm 156 F.Cu + 15 B.Cu SMD GND pads are such pads (37 THT GND pads
reach every layer themselves); only 11 GND pads get a stub. 3V3, whose pads all get stubs (In2-only pour), has 0 open
items in the user's run; GND has 40 of 41 open pieces. Literature: TopoR places "vias ... near plane pads in a net"
(TopoR 5.0 help, Plane Nets, `eremex-topor50-help.txt:133`), fan-outs for plane nets only (6.3 manual p. 65); one via
per decoupling pad (Xilinx UG483 p. 30).

**Model.** A pour pad = an SMD pad of a net with a pour, where the net's pours fill a layer the pad has no copper on.
- `decompose`: with `fanout = all` a pour pad is not unioned into the pour; it becomes its own cluster, so the existing
  "pour completion" (`:569-590`) gives it a Pad→Pour connection. `at_risk`: the same only for a pour pad with a
  foreign-net pad of its footprint closer than one via diameter + 2 clearances to its edge (pin rows, tight passive
  pairs; a classification for an option value, not a price). `never` = today. THT pads, pads with copper on every
  pour layer, diff-pair nets (`fixed.rs:210`): unchanged.
- The plane stage (`plane_stage.rs`, `planes::place`) sites stub + via for these requests exactly as for 3V3 today:
  via / share / track rungs, resite of shared vias, BGA last resort, far terminal. The stubs are copper of the
  projection (`planes::extras`), so the planner routes round them and the drawing draws them first.
- Where in the loop: **before the topology, fixed for the run** (= the research's C-step 1, "A graded"). The loop does
  not move these vias in this step. A plan via the loop moves is C-step 2; it belongs on action 9 ("the plan owns the
  via point"), which builds exactly that for signal vias; doing it here first would build it twice. **Lead decision D1.**

**Pricing (existing `planes::place`, unchanged terms).** Site price = stub length × `length` price (shortest stub =
cheapest, graded with distance: the via as near the pad as clearance / hole rules allow) + `via_squeeze` of the room
left + `via` price; a share pays length + `load_price`, a ball share `bga_share_cost`. Via outside the pad unless
`via_in_pad`; net-class via first, predefined smaller ones as fallback (`vias::sizes_for`; the Board Setup minimum stays
diff-pair-only, `vias.rs:164`); 2-layer: `via_ok_at` with the live main component. Stub width = net width.
New, for (3) "never block fan-out": the stage commits the signal pads' exit rectangles (`board::exit_stub`, the same
geometry `[search] pad_exit_stubs` uses, built for the stage only) as foreign copper before siting, so no stub via
takes a neighbour pin's escape; removed after the stage. Today only the squeeze price guards this; with ~3x the vias
next to pin rows that is too weak. **Lead decision D2** (keep-out vs price only).

**Reading of (1) + (2).** Rungs for a fill-joined pour pad: own via → shared via → track into its own-layer fill (the
existing `best_track` fallback = a reserved spoke: an obstacle the plan cannot cut, the pad stays joined) → none. The
track rung and "none" are "via found no room": one warning per pad (`POUR_PAD_NO_VIA`, pad + reason), a counter, and the
pad stays served by its pour (rung "none": unioned again as today, no far terminal / signal connection: it is
connected). Not a violation. The price of the missing via is constant across loop variants (the stage is outside the
loop), so it is reported, not a loop criterion. A pad not fill-joined keeps today's path (far terminal / signal
connection). If the drawing later cuts a spoke-only pad off, it is the existing POUR_CUTOFF finding (listed), with
stitching as backstop.

**Stitching shrinks by itself.** A pad with its own via reaches In1/B.Cu GND, so the pour check counts it joined even
when its F.Cu piece is cut; class 1 (pad stubs, dog-bones) is left with spoke-only pads, island vias with pad-less
islands. No stitch.rs change.

**Expected on qm (estimate, to be measured).** ~160 new GND requests; at today's 3V3 ratio (50 own / 33 shared of 83)
~95-110 new own vias, minus most of the ~39 stitching vias/stubs (26 island, 8 pad stub, 5 dog-bone): board vias 254 →
~310-330. The hand board has 429 GND vias. Stage time grows with requests (resite rounds O(vias²) worst case):
`TOPO_TIMES` line.

**Invariants.** No pour pad with fanout ≠ never is silently pour-served: each has a stub via, a share, a track rung with
warning, or a "none" warning. No stub via inside a signal pad's exit rectangle. Same copper for any thread count.
`fanout = never` = main's copper (hash).

**Tests.** Engine (each with a mutant): decompose gives a fill-joined SMD pad a Pad→Pour connection under all, none
under never, THT none; at_risk classification; the stage sites the via nearest the pad; exit keep-out; no-room pad gets
the warning and no signal connection. Fixture (`harness/fixtures.py`): a 0.5 mm pin row, GND pin between signal pins
whose routes cut its spokes on main (base must fail: open GND pad), expected = stub + via. Option documented in schema
+ README. Acceptance: qm det s0 Accept-ended, single-pad pieces with every spoke cut → 0 open or listed; counters: pour
pieces open (blind), plane rungs (own / shared / track / none) in `route.counters`.
