# Fan-out via size and distance as one price (fanout-via-size)

Root-causes RCA 2026-12-07 (pour-pads review), causes A1 and A3, action points 2 and 3; user rules 2026-12-07.

## What and why

`planes::place` (planes.rs) picks a plane stub's via. Today it tries the net class via first and stops at the
first size that has any site (A3). In a 0.5 mm pin row a 0.8 / 0.4 mm class via only fits beyond the pad tips,
2.1-2.6 mm out, where the hand layout uses a 0.56 / 0.3 mm via about 1.7 mm out (review marks 03.2, 09.4).
The site ring also starts at the pad's circumradius plus a quarter via, so on a long, narrow pad no site
beside the pad's narrow side is tried at all.

## Price (the model change)

Per allowed size, the best site is found as today (stub length + `via_squeeze` + the fan-out exit/side/course
terms, the crowd disc and `via_hole_ok` unchanged). The sizes then compete on one price:

    price(size) = best site price(size) + via price + small_via_mm x (class via d - size d) / 1 mm

- Allowed sizes: `via_sizes` (the net class via first, then the smaller Board Setup pre-defined vias that pass
  the Board Setup and custom-rule minimums, as today), filtered by the user's rule pi x drill >= the pad's
  narrow side (`vias::carrying_sizes`, the drawing's existing filter). The class via is always allowed and is
  the largest. Pad narrow side = 2 x the shortest distance from the pad centre to its outline (the served
  pad, i.e. the IC pin; user clarification (a)).
- New option `[planes] small_via_mm` (float >= 0, default 2): mm of stub a via pays per mm of diameter below
  the class via. Why 2: in open space a smaller via's centre gets only (D - d) / 2 closer to the pad, so the
  class via wins there with a 4x margin (0.24 mm smaller = 0.48 mm vs 0.12 mm gained, sites on a 0.1 mm
  step); where the class via fits only past the pin row (1 mm or more further out) the smaller via wins.
  Graded, no cutoff. Ties go to the class via.
- Applies to every plane stub (fan-out pads and the old plane stubs): mark 09.4 (USB1 GND, a flanked pad) is
  an old plane stub. On 2-layer boards under `auto` (= never) plane stubs exist too, so esp / wiccon copper
  can change; checked by copper hash.
- Ring start: per direction at the pad edge (the ring starts at the pad's inradius; sites inside the pad are
  skipped as today), so the first site of every direction is within one 0.1 mm step of the edge.

## Action point 2 (A1)

A fan-out pad gets no track rung into its own-layer fill beside the vias (its spokes already join that fill). With
no via site it tries the new fallback below, then the track into its own-layer fill (`planes::place_track`, counter
`plane_stubs.fanout_track`; lead 2026-12-07, never drop: on qm the routes cut every spoke of ADV7511.18, which the
spokes-only path left unconnected), then the existing `pour_kept` path (spokes only). Deeper cause, follow-up for
action 9 (plan-side room): routes may cut every spoke of a pad that relies on its spokes.

## User clarification (b): join a nearby passive pad's via (model change beyond `place`)

Fallback for a fan-out pad whose every size and site failed: a stub on the pad's layer to the centre of a
same-net pad of a 2-pad part (decoupling cap GND) within the same reach (3 mm past the pad) whose own plane
stub reached the plane through a via (own or shared). The stub ends at that pad's centre (traces end at pad
centre), priced by length + fan-out terms; the cheapest wins.
- plane_stage: a fan-out pad with no site is no longer sent to `pour_kept` at once; after all requests of
  the pass are placed (so the passive's via exists whatever the order), `planes::join_pad` is tried; only
  if it finds nothing does the pad go to `pour_kept` (spokes only, as today).
- `Out` gets `joined: Option<usize>` (the joined pad); `extras` trims the stub at both pad outlines; counter
  `plane_stubs.pad_join`; a note per joined pad.
- The stub check is the existing `check_ok` + `stub_own_ok` with the track laid from the passive's centre
  (`stub_own_ok` counts the pad a stub starts in as its own copper), so it still keeps off every other
  own-net pad and the stub vias.

## Via off the net's pads; the hole floor (lead/user 2026-12-07)

- With the ring at the pad edge a via could dip into its own pad (fanout_via_wide: a 0.8 mm via half over the
  3 x 2 mm pad) or land in a same-net pad of another part (fanout_via_join: U1.5's via in C1.1's pad, on main
  too). `place` now keeps every site's via off the pads of its net as stitching does (`stitch.rs` `own_pad_ok`:
  clear by `max_error`, or centred inside one only with `[vias] via_in_pad`).
- The Board Setup minimum through hole (`min_via_drill`; JLCPCB fallback only when the board has none) is the
  floor of every size: `Rules::via_min_of` took a custom rule's drill minimum instead of it, so a rule allowing
  0.2 mm could let a 0.2 mm pre-defined via in below a 0.3 mm board minimum; now the larger of the two. The class
  via and the sizes built from the minimums (`rule_size`, `pair_floor`) were already floored.

## Invariants

- Largest via = net class via; every size meets the Board Setup minimums (drill >= the minimum through hole, a
  custom rule cannot lower it) and pi x drill >= pad narrow side.
- A stub via stays off every pad of its net (unless `via_in_pad`).
- Crowd disc and hole rules unchanged; a fan-out pad gets a track-only stub only after every via size, share and join failed.
- A joined stub ends at a pad centre that reaches the plane through a via.

## Tests

- Unit: the size price (class via wins in open space, a smaller via wins in a 0.5 mm pin row), the pi x drill
  filter, the ring start (via beside a 0.3 x 1.2 mm pad's narrow side).
- Counters (exact): `plane_stubs.via_sizes` (count per size), `plane_stubs.stub_um_max` / `stub_um_sum`
  (own vias, pad centre to via centre), `plane_stubs.pad_join`.
- Patterns (harness/fixtures.py, 4 layers, PROPOSED until the user approves): narrow-pitch pad row (smaller
  via near the pad), wide power pad (class via), IC GND pin with no room joining its decoupling cap's via.
- Boards: qm, bh26 det s0 vs main 98f26fe4; esp copper hash.
