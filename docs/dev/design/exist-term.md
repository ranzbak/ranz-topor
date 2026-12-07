# exist-term: existing copper as terminals of the topological core

**What.** A connection whose end is existing copper (an existing via, a track end inside a pad or via, a T end on a
track, a free / dangling track end) is routed by the topological core; before, it failed as "terminal is an existing
via, track end or stub: not supported". Existing tracks of every net are obstacles of the projection, not only of the
drawing.

**Why.** A half-routed board (user 2026-11-17, a private 2-layer board, `dangling_ends = "continue"`) left almost all
its opens for this reason. Own-net copper is a terminal like a pad (memories planes-are-terminals,
through-own-pad-routing, qmtech "existing-copper terminals").

**Literature.** TopoR keeps fixed wires and vias in every mode except placement and grows new wires from them ("When
you move a via or component that is incident to a fixed wire, an unfixed wire is created between the object you are
moving and the fixed wire"; "The fixed state of wires and vias is taken into account in all modes except Placement
mode": TopoR 6.3 user manual pp. 110-111, "Working with Fixed Wires and Vias"; same in `eremex-topor50-help.txt`
6/wires_fix.htm). Fixed nets keep their topology while the rest is routed ("flexible fixing", ibid. p. 76).

**Model (decided in the projection; the drawing only realises).**
1. *Terminal resolution* (core, one function for both ends). `Via(i)` = the via's projection obstacle. A kept-track end
   on layer L inside an own-net pad or via obstacle on L = that pad / via (the wire ends at its centre). Any other kept
   end: the whole kept copper of its cluster is the terminal (lead 2026-11-17): *kept-end terminals* (net obstacles on
   L, a disc of radius 0.4 w inside the track's copper, centre vertex) every `2 (w + s)` along each kept track of the
   cluster, the ends included, none inside own pads / vias; the planned end is always one. The cluster's terminals,
   pads and vias are one component before any wire (`State::pre_join`, net trees), so the plan joins where it is
   cheapest (a free T on the track).
2. *Continued dangling end* (`[search] dangling_ends = "continue"`, end with a direction d). The terminal is a *lead*:
   the stadium `q -> q + d·L` at the track's width, centre vertex at its far end; the plan starts the wire there and the
   drawing prepends q, so new copper leaves the end along d. L = the longest length up to one pitch (`[search]
   dangling_lead_mm`, 0 = one pitch) whose stadium keeps clearance to every foreign obstacle and the outline.
   - **Via end** (`[search] dangling_lead_via`, default on; lead 2026-11-18): the longest `t <= L` where a via centred
     at `q + d·t` keeps clearance to foreign copper on every layer, its drill the hole clearance and its disc the edge
     clearance (`board::lead_len`, exact per item edge). Net class via first; smaller Board Setup sizes, tightest last,
     only where the class via fits nowhere on the lead and `π x drill >= trace width` (`vias::lead_via_sizes`, power
     via rules). Used only when the plan puts a layer change at the lead end (first via with its pass interval starting
     at the terminal, or last reaching the end): the drawing places the via there if every check holds
     (`Drawer::lead_via_site`), draws the lead up to it and no run on the lead's layer. A via the plan puts after a pass
     stays in its interval. Leads that need no via keep their full length L (rejected r3: cutting every lead to the via
     end; the shorter lead plus a far via folded the trace back over it).
   - Cause of the via end: a via the plan forced at the lead end sat 23 µm inside a foreign hole clearance (private
     board).
   - **No fold-back**: a run starting or ending at a lead end continues the hand track, so the octilinear drawing prices
     its first (last) leg's turn against the lead's direction (`octi` `lead_in` / `lead_out`); a full reversal is never
     drawn.
   - The angle after the lead is the graded factor `dangling_turn` (`1 - cos`), weight 0 unless `[search]
     dangling_lead_choice` is on (default 4 then). With that option the plan may also start at the hand end or at 1/3
     or 2/3 of the lead, whichever is cheapest.
   - No room ahead (L below 10 µm) = the plain end disc plus a report note (costly, not failed).
   - *Root (A14)*: the cluster's MST edge takes the nearest port pair (`decompose.rs` `closest`); the connection is
     rooted at the dangling end only when that port is the end. When another port of the cluster (its pad, a via) is
     nearer the goal, the edge is pad-pad and the hand stub stays dangling: known gap, decision D2.
3. *Kept tracks as obstacles* (`BuildOpts::kept_tracks`, on for the route): every kept track on a projection layer
   (arcs as chords, sagitta 0.02 mm) = a stadium polygon of its net, no centre. Foreign wires keep clearance to it in P2
   (fixed copper is an obstacle, p. 110). Overlaps with pads / other tracks are left to the triangulation's crossing
   split (noded fallback). The drawing keeps its exact segment entities and skips these polygons. Same-net wires pass
   own copper freely.
4. *Pour ends with a via or kept terminal* (`(Via|Kept, Pour)`): not supported; a precise reason ("... joined to a
   pour: not supported by the topological core yet") replaces the old S2a text.

**Known limits.** The plan's via-site test knows the lead's via end only under `[vias] site_price = "graded"` (part C,
[via-sites.md](via-sites.md#c-lead-via-end)); otherwise a via drawn there counts as "via without a site". Own-net
drilled items are not in the via-end check (KiCad hole_to_hole; the drawing's checker refuses such a via, which then
goes to its planned site).

**Invariants.** A board without kept tracks builds the identical projection (same obstacles and ids): public ladder
copper unchanged. Every kept-end terminal lies on its own copper on its layer; a lead keeps the clearance; kept
obstacles come after pads / vias / keepouts / shapes / plane extras.

**Tests** (`engine/tests/topo_exist_term.rs` unless noted): lone existing via as terminal; dangling end with
`continue` (first segment along d within 1°) and with `fixed`; a stub into a T; an own-net via whose pad is on the far
layer; a foreign kept track across the direct line (wire goes round); no kept copper -> same items;
`a_via_at_a_cut_lead_keeps_its_clearance`, `a_lead_ends_at_the_net_class_via_first_and_the_smaller_one_as_fallback`,
`a_lead_via_stays_in_the_plans_pass_interval`, `a_wire_leaving_a_lead_does_not_fold_back_along_it`,
`known_gap_a_nearer_cluster_pad_takes_the_root`; board.rs fuzz
`lead_len_via_end_matches_an_exact_reference_on_random_boards` (20000 boards). Private board: opens from
existing-copper terminals 47 -> <= 2 was the acceptance.
