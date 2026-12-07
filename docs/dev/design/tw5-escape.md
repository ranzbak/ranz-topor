# tw5-escape: TW5 ESCAPE (removed)

**Removed (FF-1c, 2026-12-03, user decision D2 "clean slate").** Stage TW5 of the topor-way plan (2026-11-19) added
escapes from the TopoR loop's local minima. All were opt-in and none was promoted to a default, so the code is deleted;
the old `topor.toml` keys (`oscillation`, `osc_amp_min/max`, `escape`, `escape_walk`, `escape_share`, `escape_kappa`,
`escape_budget`, `escape_take`, `relay_count_fade`, `loop_history`, `loop_history_fade`, `float_wire`, `preloop_p4`,
`loop_p4`, `escape_offer`, `free_wire_cross`) get a "removed" message (`plugin/topor/schema.py`). The loop runs what
it ran before TW5: the cooling fluctuation, one layer re-optimisation with random ties per cycle and the pre-loop P4
rip-up rounds. Nothing of TW5 is left in the engine.

What it was (one line each, with what was measured):
- (a) Bounded per-wire oscillation without cooling (Polubasov 2010 «Перекладка проводников»: per-wire coefficients
  from the quality of its path, oscillating within limits).
- (b) Layering as a radical escape: a seeded plateau walk over the via-optimal layerings (Polubasov 2010 «Оптимизация
  расслоения» figs. 8-10; domain graph Polubasov 2001 pp. 3-9), throttled by a deterministic work budget. Escapes took
  16-26 % of loop time, and 41-68 % of the sweep once the TW4 r2 options were on.
- (c) Loop history on cuts that stay over-full (McMurchie & Ebeling 1995 p. 113 eq. 1; not in docs/literature, page not
  checked): on the synthetic inner_layer_room board 4/10 -> 8/10 seeds reached the answer.
- (d) Floating up per wire (Polubasov 2010 «Процедура всплытия» fig. 12).
- (e) Pre-loop P4 rounds folded into the loop: without the pre-loop rounds qmtech DRC rose 363 -> 610 (before via_cuts).
- (f) One P4 rip-up round inside the loop: taken always, its rough placings destroyed better states faster than the
  restarts recovered them; kept only when not worse, every round was undone (the gain came from its history).
- Escape states offered mid-cycle to the variant table: went with (b) and (f).

Finding kept: the generated `inner_layer_room` board is no valid routing test as generated (its KiCad layer types are
all "signal", so the 4-layer default roles make In1.Cu a plane, while the expected answer needs In1 routed; runs need
`--declared-layers`). The D8 pattern proposals (Polubasov 2010 figs. 8-11) were never added to
the suite (their generator was removed 2026-12-07, in git history).
