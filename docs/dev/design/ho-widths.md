# ho-widths (HANDOVER H1): the plan's necks drawn where the bands need them

## What

The joint band commit (`joint.rs::reserve_bands`) forms every band against an index that holds only vias and static
copper. `Drawer::realise` keeps the nominal width whenever that check passes (draw.rs:5605), so a band the plan necked
is drawn full width even where its neighbour band was spaced for the neck. Both bands overlap; the joint check keeps
them as `gap_kept` (bh26: 40 KiCad / 14 drawn items, every wire of every pair has a plan neck).

New step between the commit and the conflict check (one rule, no option):

1. **Pass 1 (as today).** Every band in its *wide* form (today's `realise` / `band_octi` output), all committed.
   Each band is checked once against the index. `C` = the bands with a violation against another band.
2. **Neck on conflict (new).** Every band in `C` whose wire has a plan neck (`Drawer::plan_neck`) is formed again on
   the same points: the plan's neck zones (untrimmed) at the widest width in `[floor, w_wide]` that is clean against
   the pass-1 index (all other bands in their wide forms, the statics); the floor where none is clean. `w_wide` = the
   width of its wide form in the zones (nominal, or the static-fallback neck width). All re-forms are computed against
   the same pass-1 index (lanes, `par::map`), then swapped in, in band order.
3. **Pass 2.** Today's conflict check on the final forms: gap_kept / selector / octi rescue unchanged.

A band with no conflict keeps its wide form: no neighbour band needs the room (TopoR: minimum width only where needed).

## Why this and not the band's ERBS width profile (the handover sketch)

- The ERBS width at a plan neck is the floor by construction: a cut item's width is `pass_w` of the nearest pass
  (`cutflow::Stretch::width_at_idx`), and `cut_tips` only narrows further. Carrying `Erbs::w` on `RunBand` adds no
  information for plan necks.
- `Erbs::w` per segment (min of the end points, as `check_layer` uses) can be narrow-wide-narrow and ignores the
  neck-from-pad zones (user rules 2026-11-07 / 2026-11-26). The plan zones already obey both.
- Drawing every plan neck at the floor would thin wires no neighbour needs: qm draws 76 of 89 plan-necked connections
  full width today with 0 A1 items.
- ERBS-only necks (an over-full cut the plan did not neck) are predicted violations, not H1; counted in the report.

## Literature

- TopoR 6.3 manual p. 56: minimum width "in bottlenecks unless a different path is available" (only where needed).
- Popov & Popov 2012, PDF p. 3 (journal p. 119): the clearance radius includes the widths of the wires between;
  "omitting any factor" gives violations (the drawn width must be the width the spacing assumed).
- Dayan 1997, PDF p. 26: ERBS paths satisfy the spacing iff the class is routable, for the widths the spokes used.

## Invariants

- Order-free: every re-form sees the same pass-1 index; copper is identical for any lane count.
- No new conflict: a final form lies inside its wide form (same points; zones at a width <= `w_wide`, nominal outside
  as before), so a re-form clean against the others' wide forms stays clean against their final forms. Pass 2 still
  checks everything (a residual conflict goes the old way, counted).
- I1 (no cascade) unchanged: a re-form replaces its own band's items (`joint.cur` = its wire while uncommitting).
- Only joint-commit bands. Attempt -1 of a non-reserved band and the sequential ladder already check against the real
  drawn copper; their undrawn neighbours' room is H2 / reserve-planned-room (reported, not changed).

## Tests

- Pattern (harness, PNG to the lead first): two bands through one gap that fits nominal + floor only; each wire alone
  fits nominal against the pads; the plan necks the gap. Base: both full width, gap_kept / violation. Expected: the
  neck in the gap on the plan-necked wire(s) only, 0 violations, no detour.
- Engine test on the pattern's model fixture (fails on base and on mutants: no re-form, re-form at nominal,
  re-form ignoring the conflict set).
- Boards: det s0 rounds=1 qm / esp / bh26 vs main 617dd0db (cached); A1 by `handover-list-runs/attr2.py`.

Order: order-free across lanes; draw-order dependence of the octi form is H2's (octi.rs follow price of the drawn neighbour; lead 2026-12-05, accepted for H1).
