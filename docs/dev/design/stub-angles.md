# Plane stubs on the 45 degree grid (stub-angles)

Root-causes action 11 (2026-12-05) and pour-pads review RCA A2 / action 1 (2026-12-07): the user saw free-angle plane
stubs on boards drawn in the octilinear style. `planes::place` sampled 32 directions (pi/16) and laid every stub as one
straight track from the pad centre to its site, and nothing redrew it later.

## What
- `[drawing] style = "octilinear"` (the default; `SiteCost::octi`): every plane stub is one segment when its end lies on
  the 45 degree grid, or else an elbow of two (`planes::stub_legal`): the axis leg off the pad then the diagonal, or the
  other way round when the first order is not legal. Each leg passes `check_ok` and `stub_own_ok`.
- An elbow with a leg wholly inside a pad of its net (`tidy::track_in_pad`, `planes::leg_in_pad`) is not a legal
  stub, and the site search moves on (r6d, lead 2026-12-07: KiCad's tools are the spec, and a trace ends at its pad
  centre). KiCad's Cleanup deletes such a leg, so the stub's end would sit off the pad centre. This happened on r6b
  to 19 qm and 16 bh26 stub pads (main had 0). r6c only put such an order second, which left 7 per board.
  - A 3-segment S stub does not help. When both orders have a leg inside the pad, the site lies so close to the pad
    that every first leg from the centre stays inside it. The sites stay
  those of all 32 directions, so a site is never lost to the grid; only the stub's shape changes.
- The rule covers every stub rung: own via, share, the resite of a shared via (a resite that does not move keeps its
  placed stub), the track into an own-layer fill (`best_track` / `place_track`), and the join stub to a passive pad
  (`join_pad`, laid from that pad's centre).
- Price = real length (`stub_len`: |dx - dy| + sqrt2 * min(dx, dy) off the grid). This applies to the via, share,
  track and join prices, to `own_nm` / `share_excess`, and to the resite's `member_price`. `stub_nm` (and with it
  `stub_um_*`) is the drawn length. Shortcut: `fanout_price` still samples the straight pad-to-site line.
- The planner's obstacle (`planes::extras`) follows the elbow's legs, so the planner and the drawing agree. The join
  trim applies to the last leg.
- `stub_own_ok` keeps a stub off every other own-net pad whatever `min_connection` is (lead OK 2026-12-07). Before, the
  keepoff was skipped at `min_connection` 0, which is the case on qm, bh26, esp and every pattern board. A stub
  that grazes another pad of its net is an off-centre join, not a stub. The via-lens part (stub vs stub vias) stays
  gated on `min_connection`. This applies to straight stubs too.
  r8 (verifier V0): main's gate back breaks the approved fanout_via_join (U1.5's stub "clean, differs from expected")
  and raises qm drc_new 144 -> 203; kept ungated, so topo_draw_absorb's dvn_crop_q2 band-pass count (needs 3, gets 1)
  waits for a lead/user decision. The stub via keeps off other own-net pads at any `min_connection` (`off_own_pads`;
  fixture `a_stub_via_keeps_off_another_pad_of_its_net_at_min_connection_zero`).
- The resite keeps the stitch rule's own-net pad keepoff (`off_own_pads`, shared with `place`). In fanout_via_join, a
  moved via had landed in C1.1's pad.

## Invariants and tests
- Exact counter `plane_stubs.stub_off_grid` (route counters, every run) and the `plane_stubs` stage count: 0 in the
  octilinear style. `engine/tests/topo_stub_angles.rs`: a strip fill along 22.5 degrees gives smooth 1 off grid and
  octilinear 0. The route counter equals the stage count.
- Exact counter `plane_stubs.stub_off_centre` (`planes::stub_off_centre`): stubs that lose a pad-centre end in
  KiCad's Cleanup. It is 0 by construction. Tests: `topo_stub_angles` `an_elbow_leg_inside_the_pad_loses_to_the_other_order`
  and `a_site_reached_only_by_an_elbow_with_a_leg_inside_the_pad_is_not_taken` (a foreign pad blocks the clean
  order; the r6c fallback fails it).
- `topo_44` three_plane_pads: the shared via stands at the pads' octilinear median (12, 11.45), and at the
  straight-line median in the smooth style.
- `topo_pour_pads` join / fanout_track: the fixtures block the elbow with two foreign pads. Without them, the pin
  escapes by an elbow to an own via site, and own via comes first in the approved order.

## r6b: join competes (user verdict 2026-12-07 on fanout_via_join and _join_close)
The user rejected two r6 answers. In fanout_via_join, an elbow own via was squeezed between the pin tips and C1, and
C1.1 shared it. In fanout_via_join_close, C1.1 took a 0.8 mm via 2.8 mm out instead of the close 0.5 mm via. The
target is fvs-tip's answers, with every stub on the grid. The order changes, with the lead's approval:
- Join competes on price (it is no longer only a fallback). With `[planes] fanout` on, the pads of 2-pad parts are
  placed first, so their vias stand when an IC pin is placed. A fan-out pad then compares:
  - its best `place` option: own stub + whole via + small-via price + squeeze + fan-out terms, or a share, or a track;
  - a join to a same-net 2-pad part's pad that has a via: stub to that pad's centre + fan-out terms + the via price
    divided by the pads the via then serves.
  The cheaper one is taken. The no-site fallback (join, then track, then spokes) is unchanged.
- r6b graded the stub sites' `via_squeeze` by the square of the squeezed share, for fanout_via_join_close (C1.1's
  0.5 mm via 0.31 mm from pin S4's tip paid 1.9 mm linear, 0.75 mm squared, and lost to a 0.8 mm via 2.8 mm out).
  r7 (lead 2026-12-07) went back to the factor's own linear price, as on main: the square moved esp's VBUS pad D6.1
  to the 0.8 mm class via 1.3 mm out, narrowed the USB_D± passage and cut the F.Cu TOP_GND pour into 21 pieces
  (+11 unconnected). Under linear the approved fanout_via row / wide / join keep their answers (drcpat, r7);
  join_close, still unapproved and not pinned, goes back to the r6 answer (C1.1: 0.8 mm via 2.6 mm out, elbow stub).
