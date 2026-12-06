# pour-pads: every pour pad gets its own fan-out stub + via (root-causes action 10, cause C1)

Branch pour-pads off main 86ca588e. Inputs: `reports/root-causes-20261205.md` row 10, `reports/gnd-via-research-20261205.md`
(option C via A, sections 4-6), `reports/pour-cuts-measure-20261205.md` (pricing cuts alone does not help).
User decisions 2026-12-05: (1) `[planes] fanout = never | at_risk | all`, default `all`; (2) a pad joined to its
own-layer pour by a spoke counts as connected: a via with no room = priced cost + warning, not a violation; (3) today's
rules stay (share_vias = outside_bga, via_in_pad opt-in, 2-layer via lands in the main pour, smallest Board Setup via
only between diff pairs, never block signal fan-out). User guidance: the via sits as near the pad as the rules allow
(not on it), short wide stub; on 2-pad parts off the pad's long side; fan-out vias never block other pins' fan-out.
Lead go 2026-12-05: D1 = C-step 1 (below); D2 = price, not keep-out; D3 = at_risk definition OK as an option mode.

**What / why.** Today a pad the input fill already joins gets no plan connection (`decompose.rs:423-469`, the pour
label loop unions it into the pour's cluster), so the plan may cut its spokes for free and only the stitching after the
drawing can repair it, which cannot move a trace. On qm 156 F.Cu + 15 B.Cu SMD GND pads are such pads (37 THT GND pads
reach every layer themselves); only 11 GND pads get a stub. 3V3, whose pads all get stubs (In2-only pour), has 0 open
items in the user's run; GND has 40 of 41 open pieces. Literature: TopoR places "vias ... near plane pads in a net"
(TopoR 5.0 help, Plane Nets, `eremex-topor50-help.txt:133`), fan-outs for plane nets only (6.3 manual p. 65); one via
per decoupling pad (Xilinx UG483 p. 30).

**Model.** A *fan-out pad* = a pad of a pour net with a fill of a same-net pour **below it**: on a layer the pad has
no copper on, covering the pad's centre (`planes::in_fill_on`), so the via lands in it (user 2026-12-05). Pads with no
same-net pour below (THT pads, 1V8's F.Cu-only pour on qm, pads beside but not over a plane) keep today's behaviour.
- `decompose`: with `fanout = all` a fan-out pad the fill joins is not unioned into the pour; it becomes its own
  cluster, so the existing "pour completion" (`:569-590`) gives it a Pad→Pour connection. `at_risk`: only fan-out pads
  with a foreign-net pad of their footprint closer than one via diameter + 2 clearances to their edge (pin rows, tight
  passive pairs). `never` = today. Diff-pair nets (`fixed.rs:210`): unchanged.
- **Diff-pair flank (lead 2026-12-05, after qm f9da2934):** a pour pad flanked by the P and N pins of one diff pair
  (both of its footprint, within the `at_risk` reach, on opposite sides) gets no fan-out: today's spokes, an open one
  listed and counted. Why: on qm U3 (HDMI ESD, TMDS pairs straddling GND pins) the GND pins of both rows shared a via in the
  channel middle, on the pairs' straight course: drc_new 79 → 622, 432 of them at U3. Follow-up (b), not built: the
  user's 2026-11-11 rule, an own smallest Board Setup via at the pad's inner tip, no share across the channel.
- The plane stage (`plane_stage.rs`, `planes::place`) sites stub + via exactly as for 3V3 today (via / share / track
  rungs, resite of shared vias, BGA last resort); for a fan-out request the via must stand in live fill on a layer the
  pad lacks. The stubs are copper of the projection (`planes::extras`): the planner routes round them, the drawing
  draws them first.
- Where in the loop: **before the topology, fixed for the run** (the research's C-step 1). The loop does not move these
  vias. C-step 2 (a plan via the loop moves, shares or drops) belongs to action 9 ("the plan owns the via point"), which
  builds that for signal vias; here it would be built twice.

**Pricing (`planes::place`).** Site price = stub length × `length` price (shortest stub = cheapest, graded with
distance: the via as near the pad as clearance / hole rules allow, not on it) + `via_squeeze` of the room left + `via`
price; a share pays length + `load_price`, a ball share `bga_share_cost`. Via in pad only with `via_in_pad`; net-class
via first, predefined smaller ones as fallback (`vias::sizes_for`; the Board Setup minimum stays diff-pair-only); 2-layer:
`via_ok_at` with the live main component. Stub width = net width. Two new graded terms:
- **Exit rectangles** ("never block fan-out"): the signal connections' pad exits (`fixed::exit_requests` →
  `board.exit_stubs`, the geometry `[search] pad_exit_stubs` uses) of a board built for them alone; the stage's own
  board stays as on main (in it they would be copper, a keep-out: f9da2934 had that bug, exit intrusions 0 on qm).
  A via or stub of another net reaching into one pays `[planes] fanout_exit_cost` (default 100) × `via` price × depth
  fraction (intrusion depth incl. clearance / (via diameter + 2 clearances), 0..1). Survivors: one warning each + counter.
  Limit (measured on the pin-row test): the exits are short (0.45 mm on a 0.55 mm row) and in line with their pads,
  and a via keeps 0.75 mm off any pad anyway, so the price rarely binds; the via then lands just past the exits, on the
  pins' straight course. Hence the course term (r3, below).
- **Fan-out courses** (lead 2026-12-05 r3; user: "close to the pad, but not blocking other traces fanning out"): each
  other-net pad end of a signal connection has a straight course from its pad centre toward the connection's other
  end, the first `COURSE_REACH` = 2 mm of it (fixed: before the topology the first bend is unknown; 2 mm is where a
  0.5 mm row's routes have spread out), width = wire + clearance. A via or stub on it pays `[planes]
  fanout_course_cost` (default 0 since r4, below) × `via` price × depth (1 = a via centred on it) × (1 − distance along / 2 mm),
  summed over the courses it touches. Survivors: one warning each + counter `course_intrusions`. qm f9da2934 /
  1025dc3e ADV7511.27: its 1.8 mm stub ran across pin 30's course to U3 (20 new DRC items).
- **Long side of 2-pad parts** (R/C/L: 2 copper pads in the footprint; fan-out pads only since r6, so `never` keeps main's copper): a via site pays `[planes] fanout_side_mm`
  (default 0.5) × `length` price × (1 − |cos θ|) × e, θ = angle between the stub direction and the normal of the pad's
  long edge, e = elongation of the pad (0 square .. 1 long, from the pad polygon's second moments). No cutoff. The
  inner long edge faces the other pad and rarely fits, so in practice the via goes off the outer long edge.
- **Share stub length** (lead 2026-12-05, after qm f9da2934: 11 new DRC items at 4 shares whose vias the resite moved
  to the Weber point, 2-2.5 mm stubs): a fan-out pad's stub to a shared via pays `[planes] fanout_share_excess`
  (default 1) × `via` price per mm beyond the stub to its own via site (0 when it has none), in the share choice and in
  every member's term of the resite price. In the share choice the length is the one the pad keeps once the resite
  moves the via to the Weber point of its members plus this pad (else the first pad's own site, where the via stands
  at that moment, would stop every share: plane_via_3r, 3 pads 1.5 mm round a centre, still shares one via).
  Graded, no cutoff: a share up to ~1 mm further out than the own site still wins.

**Reading of (1) + (2).** Rungs for a fill-joined fan-out pad: own via → shared via → track into its own-layer fill
(the existing `best_track` fallback = a reserved spoke the plan cannot cut) → none. Track and none = "via found no
room": one warning per pad (`POUR_PAD_NO_VIA`, pad + rung), a counter, no violation; rung none: the pad is unioned into
its pour again as today, no far terminal / signal connection (it is connected). The missing-via price is constant across
loop variants (the stage is outside the loop): reported, not a loop criterion. A pad the fill does not reach keeps
today's path. If the drawing later cuts a spoke-only pad off, it is the existing POUR_CUTOFF finding, stitching backstop.

**Stitching shrinks by itself.** A pad with its own via reaches In1/B.Cu GND, so the pour check counts it joined even
when its F.Cu piece is cut; class 1 (pad stubs, dog-bones) is left with spoke-only pads, island vias with pad-less
islands. No stitch.rs change.

**Expected on qm (estimate, to be measured).** ~160 new GND requests; at today's 3V3 ratio (50 own / 33 shared of 83)
~95-110 new own vias, minus most of the ~39 stitching vias/stubs: board vias 254 → ~310-330. The hand board has 429 GND
vias. Stage time grows with requests: `TOPO_TIMES` line.

**Invariants.** No fan-out pad (fanout ≠ never) is silently pour-served: each has a stub via, a share, a track rung or a
none warning. Every exit-rectangle intrusion is counted and warned. Same copper for any thread count. `fanout = never`
= main's copper (hash).

**Tests.** Engine (each with a mutant): decompose gives a fill-joined fan-out pad a Pad→Pour connection under all,
none under never, none without a pour below; at_risk classification; via nearest the pad; long-side price; exit price;
no-room pad gets the warning and no signal connection. Fixtures (`harness/fixtures.py`, expected pictures to the user
before they count as acceptance): a 0.5 mm pin row, GND pin between signal pins whose routes cut its spokes on main
(base fails: open GND pad), expected stub + via clear of the neighbours' exits; a 0805 cap with a GND pad, expected via
off the outer long edge. Acceptance: qm det s0 Accept-ended, single-pad pieces with every spoke cut → 0 open or listed;
counters (`route.counters.plane`): own / shared / track / none rungs, exit intrusions; pour pieces open (blind); vias vs
the 310-330 estimate.

**Tree re-lay bug (r3, engine-wide, exposed here).** qm r1 (JS1_1) and r2 (ADV_DVDD ADV7511.19) each lost one pad's only
wire: the plan held two wires with the same two pad ends (no other of 153 cached plans has one). Mechanism: with
`net_tree = free` a wire ends where the multi-source search picked, not at its planned pads. Planned A-B, B-C: B-C laid,
A-B ends at C; B-C laid again ends at A; A-B laid again finds A and B joined, and `insert_conn` fell back to a direct
A-B wire, so C stayed apart. Fix: `tree::apart` gives the destination components (the planned one, or, when the planned
pads are joined, every other component of the net's connection pads); test `a_wire_laid_again_joins_the_part_still_apart`
(mutant: always the planned component, fails). P4's `try_reroute` / `try_attach` (moves.rs) still use the planned pads
(no applied attachment/reroute on qm): follow-up.

**r4: course price off by default (lead 2026-12-05, option (c)).** qm d31cac79: the course price moved ADV7511.31's
stub from HPD's outward course into the pocket between the top pin row and C18/C19 (inner caps' AVDD / DDCSDA / PD
routes, which are not pin courses): drc_new 129 → 255 (identical copper with tree::apart, d014177b). Courses now run both
ways (the pocket behind a row is exit room too), but in a 0.5 mm row any site prices ~0.01 via, so that does not fix
it. `[planes] fanout_course_cost` stays as an option, default 0. **Action 9 decides** whether it goes on by default
(with planner-aware via room) or is deleted: off-by-default code does not stay.

**r5: `fanout = auto`, at_risk = its documented meaning (user + lead 2026-12-06).** esp (2 layers) went drc_new 4 → 130
with `all`: the B.Cu fan-out vias took the bottom layer's signal room. User: every pour pad gets its own via on boards
with 4+ copper layers, on 2-layer boards only pads at risk. `auto` (default) = `all` when the model has 4+ copper
layers, else `at_risk`. The first `at_risk` counted a 2-pad part's own other pad as a foreign pad, so every 0402/0603
GND pad was "at risk" (esp: 39 fan-out pads, drc_new 90). Lead (a): at risk = a pin row (a footprint of 3+ pads with a
foreign-net pad of it within via diameter + 2 clearances) or foreign-net pads of other parts within that reach on
opposite sides; a part's own other pad never counts.
- **Tie at reach (open, action 9).** `gap <= reach` is a cutoff (graded-factors rule), kept with a `shortcut:` comment.
  Proposal for action 9's fan-out pricing: risk r = smoothstep over gap ∈ [reach − clr, reach + clr]; a pad with r > 0
  gets a request carrying r; its site pays (1 − r) × `via` price extra; a request whose best site costs more than
  `fanout_exit_cost` × `via` drops back to spokes like a pad with no site (warning, no violation).
- **pour_pad_row = action 9's acceptance (not pinned).** With the via decided before the topology, U1.2's via lands
  between the fans below the test pads (y 8.43 instead of 6.85) and S1 / S2 jog round it (detour 1.061): against the
  user's rule that a fan-out via must not block other pads' fan-outs. The fix is the neighbour fan-out price (the course
  price, off until action 9); the pattern stays PROPOSED, unpinned, until then.
- **Side term on fan-out pads only (r6), follow-up.** The long-side price was applied to every 2-pad plane stub and
  broke `never = main` (esp never arm: drc_new 4 → 26). It is gated on fan-out pads now. The user's rule covers every
  via close to a 2-pad part: after action 9, the side term goes on for all plane stubs (lead backlog 2026-12-06).
- **tree::apart and pour joins (r6).** esp `never` lost +3V3 U2.8: C2.1 and U2.8 were one plan component only through
  the pour terminal both are wired to (far terminals), so `apart` sent the re-laid C2.1-U2.8 wire to another part.
  Planned pads joined only through pour terminals (`tree::pour_joined_only`) get the pad-to-pad wire again, as before
  r3. r7 (vfy F10): two pads wired to one live pour terminal ARE joined through its fill; the carve-out does not claim
  otherwise, it only restores main's direct wire (conservative, `never` = main copper). In that sub-case a part still
  apart is not searched for, so r3's open can come back there: follow-up with action 9 / `moves.rs` try_reroute.
  The decision lives in `tree::search_ends` (core and tests share it). Tests
  `a_join_through_a_pour_terminal_alone_does_not_count`, `a_connection_joined_only_through_a_pour_terminal_goes_pad_to_pad`.

**r7: `auto` = `never` on 2 layers (user 2026-12-06, vfy F6/F7).** wiccon-2023 (2 layers, DRC-free on main) went 0 → 4
clearance + 1 mask bridge under `auto` = `at_risk` (3 fan-out vias, all knock-on), esp 8 → 59 with a new VBUS open. User:
no fan-out vias on 2 copper layers until action 9 prices fan-out blocking; `at_risk` stays an explicit mode
(`decompose::fanout_mode`). The esp VBUS open under an explicit 2-layer fan-out mode is a known item owned by action 9.
