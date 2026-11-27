# HANDOFF r4 -> verifier (draw-loss-shorts, 2026-11-27 ~18:15) — START HERE

FINAL (r4d): branch done, no more rounds here (lead). Drawer fixture test via_site_short_prices_drawn_reach_and_planned_room_per_option
(exact.rs) kills the call-site mutants D1b/R5/R7 (hz-runs/dlsr4d). qm pairs + owners: DDCSDA x GND, SDA x MAX_LRCLK ->
via-site-truth; HPD_C x HDMI5V -> follow-up "reach vs undrawn planned paths" (reserve planned room).

Lead OK'd (2026-11-27): E short ramp + via_search_room default true; DDCSDA x GND and SDA x MAX_LRCLK -> via-site-truth
(lead logs them); off-track E parked (patch wt-dls-runs/r3/r3-with-offtrack.patch). r4 = `[drawing] via_reach_short`
(default true, draw.rs via_reach_short_/search_short_room): prices reach overlaps with drawn copper; does NOT fix qm
HPD_C x HDMI5V (reach_short 0 there: HPD_C drawn after the via; hz-runs/dlsr4b/w1258.txt). Next for HPD: reach vs
undrawn wires' planned chords (needs lead OK). VM runs: hz-runs/dlsr3 (r3 sweep), dlsr4 (r4 sweep, rule 14c),
dlsr4b (VIADBG), dlsr4c (after the room -0 fix). Report reports/draw-loss-shorts-20261127-1730.md (+.json).

# HANDOFF r3 -> next (draw-loss-shorts, 2026-11-27 ~17:45) — START HERE

STATUS r3 done (partial): VM dlsr3 a450f131 green (112 binaries, pytest, docs_gen, clippy = main); killing tests for
E2-E4/D1 added after (viaopt `deficit_cost_charges_the_short_on_fixed_deficits_only`, draw `search_site_price`).
esp clean (GUI Cleanup 0). qm 3 new pairs left with RCA in the report: DDCSDA x GND + SDA x MAX_LRCLK ->
VIA-SITE-TRUTH; HPD_C x HDMI5V -> price reach shorts (reach_price path) with the short ramp. Lead decides next.

r3 agent (this section; r3 brief below). Code: E short ramp (viaopt.rs `short_ramp`/`short_price`, in
`deficit_cost_k` as `fixed`), drawing `[drawing] via_search_room` (draw.rs `search_short_price`, `search_settled`,
`search_size_pick`, in `place_vias` 'sizes loop), schema/config docs, design note §7.4. Off-track pockets tried and
dropped (patch wt-dls-runs/r3/r3-with-offtrack.patch). Runs: wt-dls-runs/r3/ (final arm e-*; attribution arms
bS = search off, bO = no off-track (= final copper), bR = no ramp, a/c/d = off-track versions). Pair diff script:
/tmp/claude-1000/.../scratchpad/pairs.py (copy in wt-dls-runs/r3/pairs.py). VM job: tools/dls_r3_job.sh (rel +
crops + mutants tools/dls_r3_mut.py e|d). Report: scratch/agent-wt/reports/draw-loss-shorts-20261127-1730.md.

# HANDOFF r3 (draw-loss-shorts, tip 93249a22, 2026-11-27 ~15:50) — START HERE

r2 agent stopped at a large context (one compaction). Report r2: scratch/agent-wt/reports/draw-loss-shorts-20261127-1600.md (+.json).

## Lead brief r3 (verbatim intent)
(1) New rules OK'd by lead: via_size_room, size-aware E, centre-on-band = through. Nothing to do.
(2) qm new pairs = E's own pricing bug, fix here: E may move a via only if TOTAL cost drops with the target site's
    deficit priced as what the drawing makes of it: a deficit site becomes a forced via = a short -> short price.
    Graded, no refusal. Also look at E moving only along the track (off-track pocket). Consistent with
    via-site-truth's one-site test, but do NOT depend on that branch.
(3) esp USB_D+ corner cut: try in B first (the pair's two wires as one band for the via side); if it needs
    diffpair.rs, park with diff pairs and say so in the report.
Acceptance: qm no new short/crossing pairs vs main 316e86ef (baseline runs hz-runs/vdfa1/tip-*), esp result kept
(0 shorts/crossings, Cleanup 0), targets stay gone (qm vbat, qm BGVDD short, esp IO9_BOOT), U7-PVSS detour explained
(plan side OK: taut/straight 2.0, drc 2->0). Budget: local first, Hetzner <= EUR 0.80 more. Report .md+.json, handback <=15 lines.

## Where things are (r2 facts)
- E code: engine/src/topo/viaopt.rs. relocate loop ~830-895: `rule_ok` (graded: every site), `cost` = `deficit_cost`,
  `better` (lower price wins by 1e-6, tie -> maximin). Samples only along the wire's taut track `tr.at(s)` for
  s in [v.lo, v.hi] (SAMPLES + golden refine) -> along-track only (that is the "off-track pocket" item).
- `deficit_cost` (~500) = cheapest over via sizes of `deficit_cost_k` (~530); `deficit_price(d,c)` (~600) =
  (d/c)^2 + d/c, i.e. ~2 units for one clearance of deficit. A short in the plan/loop is priced at the violation
  weight (1000 mm per violation, see model.rs ~1849 `site_room` doc / pack::Packer::site_room). So today a deficit
  site is cheap: E trades -0.623 for -0.382 (qm DDCSDA) and the drawing then FORCEVIAs a short. Idea per lead:
  price of a site with deficit d>0 = short price S (violation weight, scaled to E's units) * smooth ramp in d
  (e.g. S*(1-exp(-d/eps)) + P(d), eps ~ a few um) — graded, continuous at 0, so current and target deficit sites
  both cost ~S and a move only wins if it reaches 0 deficit or lowers the total (incl. pushed wires' "beyond").
  Check that the price unit of `deficit_cost` matches how `better` compares (a.4).
- Off-track: viaopt candidate sites are 1-D on the taut track. topo_dvn `via_interval_sliver_shifts_into_the_pocket`
  shows it: E moves V (9.600,6.650)->(9.858,6.553), gap -0.300->-0.203, pocket (9.0,7.2) is legal but off-track.
  That test's on-arm now pins via_relocate_cost=maximin (r2 comment) — unpin if E learns off-track candidates.
- qm new pairs vs main at r2 tip (arm e, wt-dls-runs/r2/e-qm), with causes (TOPO_VIADBG=1, TOPO_VIAREL=1):
  ADV_DDCSDA via x C22.1 GND (126.708,74.757): E moved wire 829 via1 (125.845,74.409)->(126.662,74.708), gap
  -0.623->-0.382, VIAMISS, FORCEVIA 0 short-free. SW_OSD x VIN5V (101.242,111.224): drawing search for wire 26 picked
  room -0.004 @0.9 mm, no E move. ADV_SDA x MAX_LRCLK (152.0,68.4): E moved wire 1221 via (152.575,68.125)->
  (152.617,68.493), VIAMISS; ADV_SDA via (wire 811) search pick room -0.67. HPD_C x HDMI5V crossing (139.37,57.40):
  not analysed. Pair diff script: inline python in r2 report session = count (type, net pair) for shorting_items /
  tracks_crossing in <run>/<board>/s0/<board>--drc-routed.json; compare to hz-runs/vdfa1/tip-qm.
- USB_D+ corner (esp D7.2 GND 0.0077 mm + D6-Pad2 neck): from B (arm c-noB clean, c-nowall not). Lead wire 233 is the
  pair planned as one 0.687 mm band; B sides vias for it in erbs.rs `via_side_of`; the D+/D- split (diffpair.rs)
  then cuts D7. Crop: scratch/agent-wt/hz-runs/dlsr2/png/esp-usb-d7.png (+ .json spec; job tools/dls_r2_job.sh).
- E off (maximin) is worse (esp 9 shorts, qm vbat back): keep E on, fix its price.

## How to run (all via scratch/agent-wt/slot.sh)
- Wheel: wt-dls-runs/mkwheel.sh NAME (new name each time; r2e used). Det s0: wt-dls-runs/det.sh SITE OUT BOARD
  (esp = key `esp-rust-board`; qm = path scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb; wiccon/eprom paths in
  wt-dls-runs/r2/chainE.sh — copy that chain). qm det s0 ~4 min, esp ~1 min.
- Diffs: tools/ladder_diff.py BASE TIP --all / --json; wt-dls-runs/cl.py BASE TIP (Cleanup per net).
- GUI Cleanup: cd wt-dls && TOPOR_VENV=/home/paul/work/kicad/plugins/topor/.venv tools/gui_e2e.sh <routed pcb> <outdir>
  --existing --cleanup --name X (r2 final esp: PASS, 0 removed).
- Tests touched in r2: topo_thick_layer, topo_dvn, topo_cm1_room (pins of new keys with measured reasons),
  radii erbs_via_centre_on_the_band_stays_through / erbs_via_chord_wraps_take_the_centre_side, viaopt
  site_price_is_the_cheapest_via_size, draw room_size_prefers_... . Mutant scripts: wt-dls-runs/r2/mut*.sh.
- After 93249a22 the full binary set was not re-run (rule 14c sweep was at 09b9139c: 109 ok). VM job template:
  tools/dls_r2_job.sh (hz.sh job --on <live VM> --hours 1 --budget 2; add + close a hetzner/QUEUE.md line).

---

# HANDOFF: draw-loss-shorts, fix round r2 (2026-11-27 13:50)

Untracked file. Never commit or push it. The previous agent stopped here because its context was too large.

## State
- Branch `draw-loss-shorts`, worktree `scratch/agent-wt/wt-dls`, tip 2f9801ec (main 316e86ef merged).
- B, C, D and E are built and on by default.
- Read first: design note `docs/dev/design/via-band-side.md` §7, and report
  `scratch/agent-wt/reports/draw-loss-shorts-20261127-1343.md`.
- Spend so far: €0, all local. Hetzner budget left: €0.80.

## Lead brief r2 (verbatim intent)
- Keep B+C and E default on. There is no "ship D alone" gate.
- Per connection, with crop PNGs and file:line:
  1. the new esp shorts: IO8_SCL×USB_D± ("no legal geometry"), +3V3×IO7, IO4 — which item (D, B+C or E) causes
     each, using the arms that already exist;
  2. qm SDRAM_A1/A3 crossings;
  3. the Cleanup increase (esp 60→120): which nets, and whether it is these shorts;
  4. E's FPGA_SD_CLK detour and U7-PVSS.
- Fix the causes that sit in our items. Report plan-side causes with numbers. If a short looks site-related, say so;
  via-site-truth lands first and owns IO7 and site_price graded. F: not now.
- d1 on esp is DONE (below).

## Arms
All in `scratch/agent-wt/wt-dls-runs/L/<arm>-<board>/`. Boards: qm, esp, wic, ep. Main baseline:
`scratch/agent-wt/hz-runs/vdfa1/tip-<board>`.

| arm | what it contains |
|---|---|
| d1 | D only (qm, esp) |
| bc1 | D + B + C, first B version: cut tips not sided (qm, esp, wic, ep) |
| e1 | bc1 + E, ungated graded (qm, esp, wic, ep) |
| e2 | E gated by maximin rule_ok (qm, esp) |
| f1 | B cut tips v1: far tips flipped (bug); ERBS 1.71× band (qm, esp, wic, ep) |
| h1 | FINAL code, defaults (qm, esp, wic, ep) |
| h1off | final code with `--set vias.relocate_cost="maximin"` |

Wheel sites for these arms are in `wt-dls-runs/site-<arm>`.

## esp attribution
NEW drc clusters vs main, from `drc_digest --diff --severity error`:
- **IO8_SCL×USB_D± (156.77, 111.53):** only in h1 and h1off, which have the final B cut-tip rule. Not in bc1, e1,
  e2 or f1. So the final B cut-tip rule is the cause (erbs.rs, `via_side_of` plus the cut loop, about lines
  1220-1300), whatever E is set to. **Start here.** Run TOPO_ERBS_SLEEVE on those wires.
- **USB_D+ clearances (149.44, 118.68) and GND/USB_D+:** in e1, e2, f1, h1 and h1off; not in bc1 or d1. The shared
  factor is unclear; possibly E plus B. The pair's drawing reports "no legal geometry".
- **+3V3 / IO7 / IO10_SDA / D9 near (146-148, 96-99):** in d1, bc1, e2, f1 and h1. It is there with D alone, which
  points to the IO7 via site. Report it as site-related (VIA-SITE-TRUTH); do not fix it.
- **IO3/IO4 (140, 90.6):** in e1, f1 and h1; not in e2, h1off or bc1. Cause: E, ungated.
- **IO4/IO5 crossing (145.41, 83.12):** h1 only.
- **IO9_BOOT:**
  - d1: short to the +3V3 via;
  - bc1: clearance;
  - e1 and h1: clean;
  - f1: short. The +3V3 via is at its plan site (no VIAPICK for it, `TOPO_VIADBG` run f1dbg-esp); IO9 is forced,
    0.132 mm below the rule.
  - h1off: clearance.
- **d1 esp:** drc 15→19, IO9 short remains, plus the IO10_SDA/+3V3/IO7 cluster.

## qm
- h1: drc 136, shorts 6.
- SDRAM_A1/A3 × A0/A2 crossings come from forced drawings. They are not attributed: compare with bc1, e1 and h1off
  via `ladder_diff --all`.
- FPGA_SD_CLK detour 1.38→1.75 appears in every E arm (e1, e2, h1) and in no arm without E. Look for the via that E
  moved (FPGA_SD_DATA1 via near (90.0, 132.2)?); turn on the VIARELCOST debug with `TOPO_VIAREL=1`.
- U7-PVSS 1.09→2.23 (also E) replaces main's 2-item violation.
- BGVDD remainder, plan side: the via sits at its plan site (139.088, 71.371) with 0.000 mm slack; MAX_LRCLK is
  forced 0.146 mm below the rule.

## Cleanup
- `wt-dls-runs/cl.py BASE TIP ...` diffs `--cleanup.json` by (rule, net).
- h1 esp, extra deletions vs main:
  - IO4: 18 dangling + 2 via + 1 short;
  - USB_D±: 25 dangling + 2 short;
  - IO8_SCL: 10 dangling + 2 short;
  - +3V3: 9 dangling + 3 short;
  - IO5: 6;
  - IO7: 5.

  These are the nets of the new shorts.

## Tools (in `scratch/agent-wt/wt-dls-runs/`)
| tool | what it does |
|---|---|
| `det.sh SITE OUT BOARD [--set ..]` | det s0 run; run it through `../slot.sh` |
| `mkwheel.sh NAME` | builds `site-NAME`; refuses an existing name |
| `tgt.py RUN BOARD` | target-net DRC items |
| `cl.py` | Cleanup diff |
| `chainN.sh` | example slot job chains |

Also:
- Crops: `../tools/crops.py SPEC.json`; specs are in `crops/e1.json` and `crops/f1.json`.
- Diffs: `../tools/ladder_diff.py BASE TIP --all` and
  `../tools/drc_digest.py A.json B.json --diff --severity error`.
- Debug env: `TOPO_VIADBG=1`, `TOPO_VIAREJAT="x,y"`, `TOPO_VIAREL=1`, `TOPO_ERBS_SLEEVE=1`.
