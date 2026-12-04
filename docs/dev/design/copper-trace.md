# Copper trace: every track and via knows where it came from

Status: approved by the user 2026-12-04 (user: "if the trace is cheap and it helps you debug quickly, we should have it generated
with all tests"). Scheduled with STAGE-SNAPSHOTS: after the CODE-HEALTH cleanup, before the debugging stage.

## Intent

Most important (user 2026-12-04): **the trace must be useful in debugging unwanted behaviour.** Strange copper should
lead, without re-running and without reading code, to the decision that caused it and why that decision won.

What "useful" means is taken from the 15 root causes of the 44 user review marks of 2026-12-03
(reports/review-rca-20261203-1013.json, review-rca2-20261203-1955.json). Each needed one of four answers:

| answer the trace must give | review root causes that needed it |
|---|---|
| A. plan intent vs drawn result | plan kept a via with NO SITE; planned via gap 0.377 vs 0.95 needed; plan path through a pad tip |
| B. the decision, its price, and the best rejected alternative with its price | resite priced length+squeeze only (Weber midpoint in a pair lane); forced stub via with no via-less option priced; singles vs coupled pair; shared via free within pi*drill |
| C. every pass that changed the item, with the size of the change | drawing moved a via 0.72 mm into a short; neck 0.153 trim grew to 4.73 mm; forced pull dropped an octi corner (163.1 deg) |
| D. the trigger: the obstacle, rule or zone that made the pass act | neck zone centred at the segment midpoint; own-pad points in the via candidate set; crowd applied on a layer without pour |

## Goals / non-goals / anti-goals

- Goal: every output track and via carries an origin; every run writes it (plugin runs, harness runs, copper_guard,
  pattern boards, cargo tests that route).
- Goal: a lookup by KiCad uuid or by board position (x, y, layer) answers "what made this".
- Non-goal (for now): a KiCad "explain selection" action and a gallery click; added once the lookup has proven itself.
- Anti-goal: any copper change (copper_guard equal) or a noticeable slowdown (target < 2 %, checked on det runs).
- Anti-goal: a trace that only says *which* stage, not *why*: that is a label, not a debugging aid.

## Approaches considered

1. **Origin tag + short history per item and plan/decisions per connection, written every run (picked).** Origin
   alone is ~100-150 B per item (qmtech 2072 items ~300 KB plain); with history and decisions estimated ~1-2 MB plain /
   ~150-300 KB gzip for qmtech. Recording is a copy per change; target < 1-2 % runtime, measured.
2. Tag only in debug mode: rejected by the user; a timed-out run may not reproduce when re-run.
3. Rebuild origins afterwards from the plan and the stage snapshots: guesswork once fuse/polish merged segments.

## Design

- **Per connection (A, B)**: the plan as handed to drawing (layers, via intervals with their site or "no site", planned
  width and necks, planned clearance deficits) and each priced decision on it (via site, resite, layer, coupled/single,
  share via, cut class): chosen option + price terms, best rejected option + price terms + why it lost.
- **Per item (C, D)**: `origin` = connection id(s), wire id, source (`RunSrc`: ERBS octi/any-angle, replaced, cut
  class, forced), width source (net class, neck, rule), plus a short history: one event per pass that created, moved,
  necked, split, merged or re-angled it (draw_main, never_drop, join_junctions, straighten, fuse, polish, pour
  stitching, tidy merge), each with the change size (moved d mm, width a -> b over L mm, angle) and its trigger (the
  hit item/rule/zone, as `ViolProv.hit*` does for violations). Merges keep the union of connections and histories.
- **Invariant test**: every output item has an origin (debug assert + a test over the pattern boards). Copper that
  appears from nowhere fails it.
- **Plugin / harness**: `trace.json.gz` in the run folder, keyed by the KiCad uuid the commit returned (fake board:
  its generated uuid).
- **Lookup**: `tools/trace.py <run folder> <uuid | x,y[,layer]>` prints, in this order: what is there, its history
  (newest first), the plan intent and the gap to what was drawn, the decisions with their rejected alternatives, and
  any ViolProv at that spot. The DRC checker/RCA tools use it for each violation.
- **Usefulness test (acceptance)**: the review marks that still reproduce on the build are looked up with `trace.py`
  only; for each, the output must name the root cause the RCA found (stage + mechanism + trigger). A mark it cannot
  explain = a missing trace field, fixed before the trace is called done.
- **Stage snapshots link**: the origin's stage names the snapshot layer to open when debug mode was on.

## Constraints

- Copper identical with and without the change (copper_guard qm+esp+bh26).
- Private boards: trace files stay in local run folders like the rest of the run.

## Left to the builder

Field names and the compact encoding, the exact stage list (shared with STAGE-SNAPSHOTS), the nearest-item rule for
position lookups.
