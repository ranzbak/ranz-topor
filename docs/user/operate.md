# Operating topor 0.4.0 in KiCad

topor routes the connections of a KiCad 10 board as smooth curved traces (straight segments joined by
tangent arcs). It never changes your board until you press **Accept** in its preview, and an accepted
result is undone with Edit → Undo (the routes are one undo step; the zone refill after Accept is a second one). Install it first: [install.md](install.md).

Contents: [Quick start](#quick-start) · [Where the settings come from](#where-the-settings-come-from) ·
[First run](#first-run) · [Pre-flight findings](#pre-flight-findings) · [Options](#options) ·
[Scope by selection](#scope-by-selection) · [Progress and Cancel](#progress-and-cancel) ·
[Findings after routing](#findings-after-routing) ·
[Preview](#preview) · [Accept, Reject and undo](#accept-reject-and-undo) · [Report folder](#report-folder) ·
[Net priorities](#net-priorities) · [Keyboard](#keyboard) · [Limitations](#limitations) ·
[License and warranty](#license-and-warranty)

## Quick start

1. Save your work and try topor on a **copy** of the project first.
2. Set the design rules in KiCad (clearances, track widths, via sizes, net classes — see the table below).
3. Click **Topor: route** in the PCB Editor toolbar (or **Tools → External Plugins → Topor: route**).
4. Read the findings, set the [Options](#options) (on a board that is already routed choose
   *Existing copper: Rip up and re-route*, otherwise there is nothing to route), press **Route**.
5. Watch the progress. The dialog has two buttons for the whole run (and **Pause** / **Resume** to free the CPU for a
   while, see [Routes stable and Accept](#routes-stable-and-accept)): **Accept** stops the run and takes the best result so far
   (KiCad's DRC and the preview follow, see the next step; once the dialog says *first plan ready, Accept will
   draw it* there always is one; before that, during the topological search, there is none yet:
   [`NOTHING_TO_DRAW`](troubleshoot.md#nothing_to_draw)); **Cancel** (or Esc) stops at once and takes nothing: the board stays
   exactly as it was.
6. Compare *Current board* and *Result* in the preview, then **Accept** (applied to the board; Edit → Undo reverts it) or
   **Reject** (nothing changes).
7. Run KiCad's own DRC (**Inspect → Design Rules Checker**) — KiCad is the judge, not topor.

## Where the settings come from

Three sources, in this order (46 §1): **KiCad's board setup** for everything KiCad already knows
(rules, widths, via sizes, net classes, layer types, locks) → **`topor.toml`** next to the `.kicad_pro`
for topor's own choices → topor's built-in defaults. Every finding names the place to change. The design rules
are your board's own ([Design rules and via sizes](#design-rules-and-via-sizes)); a value the board does not set
takes a reported fallback.

### Settings topor reads from KiCad

| What | Where in KiCad |
|---|---|
| Clearance; minimum via, hole and annular ring | KiCad → File → Board Setup → Design Rules → Constraints (used as set; a missing value takes a reported [fallback](#design-rules-and-via-sizes)) |
| Copper-to-edge clearance | KiCad → File → Board Setup → Design Rules → Constraints → Copper to edge clearance |
| Track widths | KiCad → File → Board Setup → Design Rules → Pre-defined Sizes → Track Widths and netclass track width |
| Via sizes | KiCad → File → Board Setup → Design Rules → Net Classes (via size / hole): each net routes with its net class via, plus the smaller [pre-defined vias](#design-rules-and-via-sizes) (KiCad → File → Board Setup → Design Rules → Pre-defined Sizes → Vias) where space requires; with none of them set up [`VIA_NOT_SET_UP`](troubleshoot.md#via_not_set_up) uses `[vias] fallback_diameter_mm` / `fallback_drill_mm` |
| Net classes and net assignments; power net classes; `topor_p1`..`topor_p3` priority classes | KiCad → File → Board Setup → Design Rules → Net Classes |
| Custom rules (`.kicad_dru`): clearance, edge / hole clearance, track width, via size; `disallow track/via` areas become keepouts, track-angle rules are refused ([Custom design rules](#custom-design-rules)) | KiCad → File → Board Setup → Design Rules → Custom Rules |
| Layer types (signal / power / mixed / jumper) → plane or routed layer | KiCad → File → Board Setup → Board Editor Layers |
| Via protection (filled + capped), needed for vias in pads | KiCad → File → Board Setup → Board Stackup → Board Finish → Via protection |
| Locked tracks and vias | KiCad → item Properties → Locked |
| What to route (scope) | KiCad → select footprints in the PCB editor before you click the button ([Scope by selection](#scope-by-selection)) |
| Origin of the stitching-via lattice (`[planes] stitch_pitch_x_mm`, `stitch_pitch_y_mm`, `stitch_lattice`) and the grid the stitching vias stand on (`stitch_on_grid`) | KiCad → Place → Grid Origin; KiCad → View → Grid Properties (grid, via grid override) |
| Priority marker `@1`..`@3` in a net name | the net label in the schematic (Eeschema), then Tools → Update PCB from Schematic |
| Zones and their fill | Place → Add Filled Zone; Edit → Fill All Zones (B) |
| Grid for the drawn copper (`[drawing] grid_snap`, `grid_mm`): grid sizes and the per-item track / via grid overrides; the grid origin | View → Grid Properties; Place → Grid Origin ([grid snap](#grid-snap-the-drawn-copper-on-your-kicad-grid)) |

Everything is read from a copy of the board as it is in the editor **right now**, including unsaved
edits (topor saves that copy itself; your file on disk is not touched).

### Design rules and via sizes

**Your board's KiCad configuration is the authority** (`toporlib/rules.py`, default `[rules] fab_profile =
"board"`): Board Setup → Design Rules → Constraints, the net classes, the pre-defined vias and track widths and
the custom rules (`.kicad_dru`) are used exactly as KiCad's DRC uses them. A value the board sets is never
raised: a minimum of 0 means no minimum (as in KiCad), and a custom rule's clearance or width is used as given,
also below the Board Setup minimum and inside a courtyard / rule area (KiCad: the matching custom rule wins over
the board minimum). KiCad writes every Board Setup value into the `.kicad_pro` when you save, so on a board saved
by KiCad 7 or later nothing below applies.

**Rule fallbacks.** Only a value the board does not provide at all — a key missing from the `.kicad_pro`
(a project written by an older KiCad or by a script, or no `.kicad_pro`), or a net class Default without a track
width / via size — takes a fallback: the JLCPCB 1 oz value, raised to KiCad's own value for the missing setting
where that is stricter (KiCad's DRC judges the result with its own value). Every fallback used is a
[`RULE_FALLBACK`](troubleshoot.md#rule_fallback) finding and a line in **report.md → Settings → Rule fallbacks**
naming the value used and the KiCad setting to fill in; set it there and save, and the fallback is gone.
A value outside the range KiCad accepts on load (for example *Maximum allowed deviation* 0; range 0.0001 to 1 mm)
is what KiCad itself replaces by its built-in default when it opens the board, and its DRC then uses that
default: topor uses the same value and lists it the same way (`... is outside KiCad's range ... -> ... mm used`).

| Missing setting (`.kicad_pro` key) | JLCPCB 1 oz | KiCad's own value | fallback used | set it in KiCad → File → Board Setup → Design Rules → |
|---|---|---|---|---|
| Minimum clearance (`min_clearance`) | 0.15 mm | 0 (none) | 0.15 mm | Constraints → Minimum clearance |
| Minimum track width (`min_track_width`) | 0.2 mm | 0.2 mm | 0.2 mm | Constraints → Minimum track width |
| Minimum via diameter (`min_via_diameter`) | 0.45 mm | 0.5 mm | 0.5 mm | Constraints → Minimum via diameter |
| Minimum through hole (`min_through_hole_diameter`) | 0.25 mm | 0.3 mm | 0.3 mm | Constraints → Minimum through hole |
| Minimum annular width (`min_via_annular_width`) | 0.1 mm | 0.1 mm | 0.1 mm | Constraints → Minimum annular width |
| Hole clearance (`min_hole_clearance`) | 0.35 mm (component holes), 0.2 mm (vias) | 0.25 mm | 0.35 mm, 0.25 mm for the router's vias | Constraints → Hole clearance |
| Hole to hole (`min_hole_to_hole`) | 0.25 mm | 0.25 mm | 0.25 mm | Constraints → Hole to hole clearance |
| Copper to edge (`min_copper_edge_clearance`) | 0.2 mm | 0.5 mm | 0.5 mm | Constraints → Copper to edge clearance |
| Minimum connection width (`min_connection`) | — | 0 (none) | 0 (none) | Constraints → Minimum connection width |
| Arc approximation (`max_error`) | — | 0.005 mm | 0.005 mm | Constraints → Maximum allowed deviation |
| Net class Default clearance | 0.15 mm | 0.2 mm | 0.2 mm | Net Classes → Default → Clearance |
| Net class Default track width (missing or 0) | 0.2 mm | 0.2 mm | 0.2 mm | Net Classes → Default → Track Width |
| Net class Default via size / hole (missing or 0) | 0.6 / 0.3 mm | 0.6 / 0.3 mm | 0.6 / 0.3 mm | Net Classes → Default → Via Size / Via Hole |

"KiCad's own value" is what KiCad itself uses when the key is missing (the Board Setup built-ins of the
`BOARD_DESIGN_SETTINGS` constructor, `board_design_settings.cpp:151-165` with the `DEFAULT_*` values of
`include/board_design_settings_defaults.h:69-79`; the net class built-ins of `netclass.cpp:36-41`). A net class other than Default that
leaves a value empty takes it from the next class of the net, then from Default, as KiCad composes net
classes — that is not a fallback.

**Opt-in floor mode**, `[rules] fab_profile = "jlcpcb_1oz"` (off by default): the same rules, but every value
below the JLCPCB 1 oz manufacturing minimum is raised to it — minimum clearance 0.15 mm, track width 0.2 mm,
via diameter 0.45 mm, via drill 0.25 mm, annular width 0.1 mm (2 copper layers) / 0.075 mm (4 or more), hole
clearance 0.35 mm (0.2 mm for the router's vias), hole to hole 0.25 mm, copper to edge 0.2 mm, also a custom
rule's width or clearance (named in [`CUSTOM_RULE_LIMITED`](troubleshoot.md#custom_rule_limited)). The raised
values are in **report.md → Settings → Fab floors raised** (`name design → floor mm`). Use it only when your
Board Setup is looser than what you will order; KiCad's DRC still judges the result with your board's rules.

- Copper to edge (Board Setup *Copper to edge clearance* or a custom `edge_clearance`) is measured as KiCad's
  DRC measures it: from the centre line of the Edge.Cuts line, its width ignored (KiCad 10 sets the width
  to 0 for this check). A clearance of 0 (Board Setup 0, no custom rule raising it) is replaced for the router by
  `[rules] edge_clearance_zero`: by default (`"zone_clearance"`) the biggest clearance of the board's copper pours,
  one value for all layers; `"pours"` = the distance the filled pours keep from the edge; `"board"` = 0 as KiCad
  (copper may reach the line's centre). A non-zero board or custom value always wins. Every mode warns
  ([`EDGE_CLEARANCE_ZERO`](troubleshoot.md#edge_clearance_zero) in report.md and the run log, naming the value).
- Per net, the clearance and the track width are the net class values (at least the Board Setup minimums), and
  the net's via is its net class *Via Size* / *Via Hole* (a class without them: the next class, then Default),
  at least the minimum via diameter / drill.
- **Via sizes the router uses** (`engine/src/vias.rs`, `via_sizes`): KiCad's **pre-defined vias** (KiCad →
  File → Board Setup → Design Rules → Pre-defined Sizes → Vias, `via_dimensions` in the `.kicad_pro`) **are
  used** for routing: with `[vias] size = "net_class"` the net's class via comes first, then every pre-defined
  via that is smaller than it and meets the minimums, largest first (`sizes_for`). There is no other via list.
  A via size that is not one of the board's own vias comes only from a rule you can see and switch: a
  **diff pair** via is the smallest via the board allows (built from the Board Setup minimums, see
  [Differential pairs](#differential-pairs); `[diffpair] via = "net_class"` uses the class via instead),
  `[vias] size = "board_min"` builds each net's via from the Board Setup minimums, and the via fallback below
  applies when the board sets up no via at all. A custom rule's via minimum (`via_diameter` / `hole_size`
  `min`) on a net raises every one of these, and a pre-defined via below it is no alternative for that net.
  The pre-defined vias also decide whether
  [`VIA_NOT_SET_UP`](troubleshoot.md#via_not_set_up) fires: no pre-defined via and only KiCad's factory
  0.8 / 0.4 mm net class via → the nets with that via get `[vias] fallback_diameter_mm` /
  `fallback_drill_mm` (0.8 / 0.4 mm by default) as their own via.
- **Where a via goes when the plan's site is taken.** The drawing then searches nearby sites, but only sites in
  the plan's topological class: the trace must reach the site on each of the via's layers without running over a
  trace of another net that the plan does not cross at that spot (same layer, same place along the trace). A site on
  the far side of such a trace is used only when no site in the class exists (counted in the run report's
  "vias, plan vs drawn" line, "out of the plan's class"). `[vias] reach_price = true` additionally prefers the site the
  trace reaches with the fewest clearance grazes (graded price); it is off by default because, measured on the test
  boards, it moves vias that were fine and costs more violations than it saves until the planner's own via-site room
  check is improved.

### topor.toml

`topor.toml` holds topor's own choices, one section per topic; every key has a comment and a safe default.
The full reference, generated from the code, is **[configuration.md](configuration.md)** — every key with
type, default, unit, range and the KiCad place that influences it.

| Section | What it controls |
|---|---|
| `[run]` | time limit, threads, partial routes, existing-copper policy, locked items, selection mode, unrouted-only, pre-existing DRC, KiCad cleanup / teardrops after Accept |
| `[nets]` | do-not-touch nets, power / ground name patterns, priorities, pads to ignore |
| `[rules]` | design-rule authority: exactly the board's own KiCad rules (default, `fab_profile = "board"`) or, opt-in, with the JLCPCB 1 oz minimums as floors (`fab_profile = "jlcpcb_1oz"`) |
| `[vias]` | via cost and count, via reduction, fallback via size |
| `[layers]` | the role of each copper layer (`F.Cu = "signal"`, `In1.Cu = "gnd"`, …) |
| `[planes]` | whether signal copper may run on plane layers (gnd / pwr roles) and at what price |
| `[search]` | detour factor, safety margin, zero-slack retry |
| `[ripup]` | rip-up escalation |
| `[iterations]` | when the optimiser stops (cap, patience, minimum gain) |
| `[optimize]` | topological core: how a run iterates (`loop`: TopoR's loop on the topology by default, `"cycles"` = the whole-route cycles before M0; `initial`; fluctuation schedule, *Routes stable*, best of N `runs`), the safety and work caps that make a run reproducible (`rounds`, `max_ripped`, `max_expansions`, `max_moves`), the P4 moves, the board objective (`objective` = `length_vias` or `area`, `mm_per_via`) and how many result variants are kept (`variants`) |
| `[capacity]` | topological core: the per-layer cut test (`mixed_clearance`, `cut_radius_mm`) and its debug report (`cut_report`: a folder that gets the cut test of every routing cycle, for `harness/cutclass.py`); by default (`model = "edges"`) the per-edge room is the capacity price, its over-full edge-layers priced (`edges_test = "price"`) or refused as before M0 (`"refuse"`); `model = "cuts"` makes the cut test the price of the layer assignment and of the rip-up rounds (with `overflow_softness`, `cut_vias`), for now an option: too slow for a large board within the time limit |
| `[factors]` | topological core: weight, scope and report level of each social factor (via, crossing, squeeze, blocks_pad, reroute, …; see the factor table in configuration.md) |
| `[output]` | arcs or straight segments; report folder |
| `[expert]` | router constants — leave them alone unless you know the router |

Keys marked *since 0.5.0* in the reference are written commented-out: they are accepted, but the engine
feature behind them arrives in 0.5.0. Unknown keys give [`CFG_UNKNOWN_KEY`](troubleshoot.md#cfg_unknown_key);
a wrong value gives [`CFG_VALUE`](troubleshoot.md#cfg_value) and the default is used. The file is read on
every run; edit it with any text editor (comments are kept when topor writes to it).

### Custom design rules

KiCad 10 keeps custom rules in `<board>.kicad_dru` (KiCad → File → Board Setup → Design Rules → Custom
Rules). Neither the IPC API of KiCad 10 nor its Python module can evaluate them for the plugin, so topor
reads the file itself (`toporlib/druexpr.py`, `toporlib/custom_rules.py`) and follows KiCad's own resolution:
rules are tried in file order, a condition is tried for (A, B) and (B, A), and the **last matching rule wins**,
also when its value is smaller than the net class's. The test suite checks this against KiCad's DRC engine
(`tests/test_custom_rules.py`).

Honoured constraints and how the router uses them:

| Constraint | Used as |
|---|---|
| `clearance` | per-net clearance (net / net class / layer conditions); a **clearance region** for `A.intersectsCourtyard('REF')`, `A.insideCourtyard('REF')`, `A.intersectsArea('name')`, `A.insideArea('name')`, `A.enclosedByArea('name')` (inside, the rule's value replaces both nets' clearances); a **pad clearance** for pad conditions (`A.Pad_Type == 'SMD'`, `A.memberOfFootprint('REF')`, `A.Type == 'Pad'`, `A.isPlated()`) |
| `edge_clearance`, `hole_clearance` | board-wide copper-to-edge / hole clearance (the largest value any routed net gets; the copper-to-edge distance is measured, as KiCad's DRC does, from the outer side of the Edge.Cuts line, i.e. half its line width out from the centre line, so an edge clearance of 0 keeps copper off the drawn line and adds nothing more); a track into a pad that itself lies within the edge clearance ends inside that pad off its centre, where the track keeps the clearance (the pad's own violation is pre-existing) |
| `track_width` | per-net width: `opt` is the target, `min` / `max` bound it (`min` is also the floor a necked pad exit may not go below) |
| `via_diameter`, `hole_size` | per-net via size (`opt`, raised to `min`) |
| `disallow track` / `via` with `A.insideArea('name')` | keepout (the opt-in [fab floors](#design-rules-and-via-sizes) do not apply) |
| `diff_pair_gap`, `diff_pair_uncoupled`, `skew` | [Differential pairs](#differential-pairs) |

Conditions topor evaluates: `A.NetClass` / `A.NetName` (`==`, `!=`, wildcards, case-insensitive, composite
classes), `A.hasNetclass()`, `A.Type`, `A.Pad_Type`, `A.Layer`, `A.memberOfFootprint()`, `A.inDiffPair()`,
`A.isPlated()`, the courtyard and area tests above, `B.` versions of all of them, `&&`, `||`, `!` and `(layer
outer | inner | <name>)`.

Where topor's model is coarser than the rule, it errs on the safe side and says so in the pre-flight finding
[`CUSTOM_RULE_LIMITED`](troubleshoot.md#custom_rule_limited), naming the rule:

- a condition that depends on the other item (`A.NetClass == 'x' && B.NetClass == 'y'`) or that topor cannot
  read (`A.getField()`, `A.Position_X`, `A.fromTo()`, ...): a **stricter** value is applied to every net it may
  concern, a **looser** one is not used;
- one clearance and one track width per net: a value that differs per layer (`(layer inner)`) or between
  tracks and vias is applied as the largest clearance; the width is the one most layers share, clamped into
  every layer's min / max (a board with layer-specific impedance widths gets a warning per rule);
- a pad clearance can only add clearance: a looser rule for some pads is not used;
- a courtyard / area rule whose value inside depends on the net is not a region (handled as above);
- `length`, `via_count`, `track_angle`, `physical_clearance` and other constraints are not honoured (named
  warning; KiCad's DRC still checks them).

Rules with `(severity ignore)` are skipped: KiCad does not check them, so topor keeps the net class values.
Rules for silkscreen, courtyards, mask, paste and zone fills (`B.Type == 'Zone'`) do not change the routing.
A custom value is used as given, also below the Board Setup minimum; only the opt-in
[fab floors](#design-rules-and-via-sizes) raise it (a 0.1 mm rule below the JLCPCB 0.15 mm floor, the finding says so). [`CUSTOM_RULES`](troubleshoot.md#custom_rules) lists
which rule is used how.

## First run

When the project has no `topor.toml`, topor creates one with every key at its default and shows
**Topor — Settings file created** with the path. **Open file** opens it in your editor (the dialog stays
open), **Continue** goes on. If the folder is not writable you get
[`CFG_WRITE`](troubleshoot.md#cfg_write) and the built-in defaults are used.

## Pre-flight findings

Before anything is routed, topor saves a copy of the live board, reads it, lets the engine build its map of
the board (a few seconds, no routing), runs KiCad's DRC on the copy (progress: *Checking the board (KiCad
DRC)*) and opens **Topor — Route &lt;board&gt;**:

- If the engine cannot read the board, topor stops right there, before the DRC and this dialog, with the
  [`ENGINE_BOARD_UNREADABLE`](troubleshoot.md#engine_board_unreadable) error: it names the copper where the
  engine failed (footprint, layer, net, coordinates) and what to do. The board is not changed.

- The first line counts the connections in scope, the nets, the copper layers and the engine version.
- **Findings** lists everything topor is about to assume about your board, sorted Error → Warn → Note; each row
  carries its severity's icon, word and colour (error red, warning amber, note grey), and the list is as tall as its
  rows. Without errors and warnings the heading reads *No problems found*. Select a row: **Cause** says what topor found, **Fix** says where to change it (a KiCad menu path or a
  `topor.toml` key). Every code has a section in [troubleshoot.md](troubleshoot.md).
- **Error** findings block the run: **Route** is disabled and the line next to the buttons says
  *Cannot route: n error(s) — see Fix above.* Warnings and notes never block.
- Two findings can be accepted right here with the **Accept** checkbox under the Fix text:
  [`PAD_OUTSIDE_BOARD`](troubleshoot.md#pad_outside_board) (skip those pads, saved to
  `[nets] ignore_pads`) and [`DRILL_OUTSIDE_FILTER`](troubleshoot.md#drill_outside_filter) (add the drills
  to `[vias] allowed_drills_mm`). Accepted choices are written to `topor.toml` when you press **Route**.
- [`PREEXISTING_DRC`](troubleshoot.md#preexisting_drc) lists what KiCad's DRC already reports before
  routing; those are not blamed on topor. `[run] fail_on_preexisting = true` makes it an error.

**Route** (Enter, the bold button on the right) starts the run; **Cancel** (or Esc) closes the dialog; nothing is
written, not even accepted findings. **Help** (left) opens this guide.

## Options

The lower half of the same dialog. The values start from `topor.toml`; what you change applies to this run.
Tick **Save these options to topor.toml** to keep them (only these `[run]` keys are written).

| Control | Values | `topor.toml` key |
|---|---|---|
| Scope | Whole board · Between selected footprints · Touching selected footprints | `[run] scope_mode` (between / touching); see [Scope by selection](#scope-by-selection) |
| Existing copper | Keep as obstacles · Keep and smooth · Rip up and re-route | `[run] existing_copper` = `fixed` / `smooth` / `rip` |
| Respect locked tracks and vias | on: locked copper is never ripped | `[run] respect_locked` |
| Trace shape | *45° (octilinear)* (default: straight and 45° segments, 90° bends only where needed) or *Any angle (smooth)* | `[drawing] style` |
| Snap to KiCad grid | Ticked = prefer, unticked = off (default); half-ticked = topor.toml has `"fallback"` (kept unless you click). A grey line below shows the grid the run will use: size in mm and where it comes from (KiCad settings or `grid_mm`), the origin from the board, or "no grid found". The stitching vias use this grid whatever the tick says (`[planes] stitch_on_grid`, on by default); the tick only moves the drawn tracks | `[drawing] grid_snap` |
| Time limit | seconds of optimizing time, default 600 (an emergency stop: the topological core ends at *Routes stable* or your Accept / Cancel); `0` = no limit; the final drawing after it, KiCad's DRC, the refill and the preview export are not counted | `[run] timeout_s` |
| Time limit clock | *wall* (default, seconds on the clock: what you wait) or *cpu* (CPU seconds of router work summed over all threads; comparable across machine load and thread count) | `[run] timeout_clock` |

*Existing copper* decides what happens to tracks and vias that are already on the board:
**Keep as obstacles** (default) routes only what is not connected yet and treats existing copper as fixed;
**Rip up and re-route** removes the tracks and vias of the nets in scope first — except locked ones (with
*Respect locked*), nets listed in `[nets] do_not_touch`, vias KiCad marks as free, and stitching vias that no
track of their net touches (`[run] keep_unconnected_vias`). `[run] rip_free_vias = true` removes those
free and stitching vias too, when they block routes (locked vias and `do_not_touch` nets stay). On a fully hand-routed
board *Keep as obstacles* finds nothing to route. **Keep and smooth** is accepted but in 0.4.0 behaves like
*Keep as obstacles* (see [Limitations](#limitations)).

Every other `topor.toml` key (`unrouted_only`, `[vias]`, `[iterations]`, …) is file-only: edit the file.
**Help** opens this guide (`operate.md` of the installed plugin) in the program your desktop uses for `.md`
files (a browser or a text editor), at the top of the file. **Route** (Enter) starts routing.

## Scope by selection

Select footprints (or pads) in the PCB Editor **before** clicking **Topor: route**; the two selection
radios are enabled only then (otherwise they are greyed with *(nothing selected in KiCad)*).

- **Between selected footprints** — only the connections whose pads are all on the selection: for each
  net with at least two selected pads, those pads are connected among themselves.
- **Touching selected footprints** — every connection that has at least one selected pad (it may run to an
  unselected part).
- **Whole board** — ignore the selection.
- Selected tracks or vias add their whole net; a selected rule area or graphic polygon (together with a
  footprint selection) adds the pads inside it.

The header count follows the radio you pick. Everything outside the scope stays as it is and is an obstacle.
A selection that yields nothing gives [`SCOPE_EMPTY`](troubleshoot.md#scope_empty). Grouped items: see
[`GROUPS_UNAVAILABLE`](troubleshoot.md#groups_unavailable).

## Progress and Cancel

**Topor — Routing &lt;board&gt;** shows what runs now: *Preparing geometry* (topor reads the board), *Checking the
board (KiCad DRC)*, then *Routing — &lt;stage&gt;* with the stage the topological core is in (*plane stubs*, *projection
of the board*, *topological search*, *layer assignment, rip-up and reroute*, *drawing the traces*, *via reduction and
fuse*, *pour stitching*), then *Verifying with KiCad DRC* and *Rendering the preview*. Below it: **Round** — the
whole-route round (cycle) now running; **Gain** — how much the best result improved over the last
`[optimize] stable_window` rounds; **Runs** — how many of the `[optimize] runs` seeded runs are stable; routed/total;
vias; **Optimizing** time and, next to it, its **CPU time** (all threads summed), against the time limit (on the clock you chose); **Optimizing ends** (the clock time the optimizing ends at the limit; *limit reached* while the step that runs finishes; *ended* once the final drawing runs); **Drawing** (the seconds of the final drawing, not counted); **Total time** since you pressed Route (the drawing, KiCad's DRC and the preview
included); and the **score** of the **Last round** and of the **Best so far**.

The score rows show run, round, **Errors** (connections open or drawn with rule violations), **Open** (connections
without copper), **Vias** and **Length** — the order in which topor judges results (`[optimize] pick`, default
`best`: fewest errors, then fewest connections with a short, then the least length + 25 mm per via + necking, then fewest
shrinkages; `[optimize] pick_shorts`). Necking is how much of the drawn copper is narrower than its net class width:
`[optimize] neck_mm_per_mm2` per mm2 of (class width - drawn width) x length, plus `neck_via_mm` per via smaller than the
class via (both defaults are guesses; 0 switches the term off). The Round line and the dialog name it as `necking` when it
turns a comparison. A short (copper over another net's copper) is one of the
errors and, at the same error count, worse than an open connection: KiCad's DRC fails the board on it and Cleanup
removes the track. Errors come in kinds, worst first: short, hole (hole clearance), clearance, edge (board edge
clearance), width (connection width); each connection counts once, under its worst kind. `[optimize] error_weights`
(a weight per kind, default 1 each; `short_weight` is the short's) grades this: the ranked count is the sum of weight x
count over the kinds plus the errors of no kind at 1 (open connections, pour islands the stitching could not join), the shorts a tie-break after it. The progress dialog's score table
shows every key the pick compares (ranked errors, a column per kind, shorts, open, vias, length, necking, area, the
score, shrinkages, plus violations and penalty), scrolling sideways; a plan cannot predict hole, edge and width
("–"). When the ranked errors decide, the verdict line names the kind ("errors +1 (short)"). The round lines in log.txt name the connections with a short. The same order decides when the
best result improved (the stable meter: reheats and the stable stop), so `pick_shorts` changes which rounds a run makes,
not only the final pick among equal error counts.
*Last round* is the round any run finished last; *Best so far* is the best result over all runs, exactly the board Accept
keeps; until the first round ends their place reads *Waiting for round 1…*. The line below says how the
last round compares, on the first criterion that differs: *Last round is worse than the best: errors +2.* (amber; more
errors decide before fewer vias), *Last round is the new best: length -0.030 m.* (green), or *… scores the same as the
best; the earlier result stays.* The numbers change in place: nothing in the dialog moves or widens while it runs.
Hover *Accept keeps the best result so far. Cancel takes nothing.* for what the two buttons do exactly. When *Best so far* stays at an early round, the
later rounds were worse on that criterion — log.txt in the report folder has one `round ended:` line per round with
its score and the verdict, e.g. `round ended: run 3, round 2: errors 5, open 0, vias 168, length 7.412 m, shrinkages
4; rule violations 5, routed 426 of 426: worse than the best (run 1, round 1): errors +2`.

The board image beside the scores (*Show: Last round / Last run / Best so far*) carries yellow dots where the errors
are. On drawn copper a dot marks each rule violation the engine reports. While the TopoR loop runs the image is often
a plan (*predicted plan, not drawn copper*): its dots are smaller (0.6 of the size) and mark the plan's own predicted
errors, the ones its Errors count holds: an over-full passage between two pieces of copper (at its middle), a planned
via without room, a via whose gap other nets' traces also need (at the via), a crossing no layer separates (at the
crossing), a trace through another net's copper (where it runs through it). The line under the image names the dots
and how many there are; a connection placed without any legal path is counted but has no dot (the line then says
*n of m*).

### Routes stable and Accept

The topological core iterates like TopoR: there is no fixed number of rounds. Every round routes the whole board
again — with the passages the drawing found too small lowered, and with its factor weights shaken by a seeded
*fluctuation* that starts wide, narrows every round and widens again when the run is stuck (no better result for
`fluctuation_stuck` rounds while connections are still open) — and offers its result to the variant table. Several
independent runs (`[optimize] runs`, default 5, each with its own seed) go on at once on the CPU's threads; the best
result over all of them is the one you get. When fewer runs compute than the CPU has threads (fewer runs than
threads, or runs that wait for the others at the end of their loop), the spare threads help the runs that still
compute: their layer refinement tries its candidate moves on several lanes at once (`[optimize] refine_lanes`, default
*auto*). The lanes keep the same moves in the same order as one lane, so the result does not depend on the thread
count or the lane setting, only the time does.

When the best result has gained less than `[optimize] stable_gain_pct` (0.5 %) over the last `stable_window` (4)
rounds in every run, the dialog says **Routes stable** (also in its window title). The two buttons never change (they are **Accept** and
**Cancel** for the whole run; since 2026-11-22 there is no OK): **Accept** stops the run and keeps the best result so far
— exactly the board shown under *Best so far*, which then goes to KiCad's DRC and the preview — and **Cancel** stops
at once and takes nothing. By default the run does not stop at *Routes stable* by itself
(user 2026-11-16: "don't stop on stable"): it keeps going for marginal gains until Accept, Cancel, the safety cap
`[optimize] rounds` or the time limit (the TopoR way). Nothing else ends a dialog run at *Routes
stable*: the old keys `[optimize] finish_when_stable` and `finish_patience` are deprecated and ignored (warning
`CFG_DEPRECATED_KEY` with their line; the pre-flight dialog offers *Use the current default* to comment the line
out). *Routes stable* appears the moment every run's TopoR loop
has recorded it and there is a pick to keep, while the loops still run (user 2026-11-17), so Accept there really ends the
run before the cap; *Routes stable* itself never stops anything, it only tells you that Accept is a good moment. The loops judge their
variants on the topology and draw only the one picked, so until that drawing *Best so far* shows the loops' predicted
pick (its connections, vias and length as planned); the drawn board then replaces it. With fewer engine threads
than runs (a small CPU, or `RAYON_NUM_THREADS` set), a run whose loop is stable gives its thread to a run that has
not begun yet and goes on when a thread is free again, so *Routes stable* still comes while the loops run (log.txt:
*TopoR loop: stable after cycle …, it gave its compute slot to a run not yet begun*). Pressing Accept
at *Routes stable* is not a cancel: the summary says *Stopped: stable*, and the rest of the run (drawing the picked
variant, the pour stitching) runs to its end exactly as when a run ends at stable by itself; only the time limit can
still cut it. When it does (the hard limit, or the soft one past its overrun cap, cuts the drawing of the stable
plan), the board is drawn only in part and the summary says *Stopped: timeout_wall* or *Stopped: timeout_cpu* (by
`[run] timeout_clock`), not *Stopped: stable*; the time budget line then says *OK came at Routes stable, but the time
limit then cut the drawing of the stable plan* (the line keeps its wording from before the Accept button). An Accept pressed
before *Routes stable* (e.g. at *Runs* 1 of 5 stable) stays a plain stop whatever the runs do after it: the summary says
*Stopped: cancel* (the engine's name for a stop that keeps the best) and the pour stitching ends after the pass in
progress. Whether the routes were stable at the press decides, and the Accept button is disabled after the first press.
An Accept that comes only after the engine already ended at the cap leaves *Stopped: round cap*. Headless runs (harness, MCP) stop at *Routes stable* by themselves (plus `stable_patience`
rounds). The first round of the first run always uses the plain weights, and every run is reproducible: the same
board and settings give the same result.

How long a run takes with the default best of 5 runs (measured headless with 4 threads and two boards at once; the
router time is most of the total): eprom-to-kernal 2 s, wiccon-2023 about 25 s, a 2-layer badge (a few hundred connections)
about 450 s of router time (320–710 s over six seeds), qmtech (426 connections, 4 layers) about 1000 s (680–1300 s).
That is 5–8 times the fixed four rounds of earlier versions; in exchange that badge connects 80.5 % instead of
77.6 % and qmtech 81.5 % instead of 79.6 % (KiCad DRC). `[optimize] runs = 1` takes roughly a quarter to a half of the
time for a smaller gain; *Routes stable* and Accept let you stop as soon as the result is good enough.
`[run] timeout_s` (default 600 s of optimizing time) is only an emergency stop: when it fires before the routes are
stable the result is the best so far, may differ between runs, and the findings say so
([`TIME_BUDGET_HIT`](troubleshoot.md#time_budget_hit)). Runs on large boards (that badge, qmtech with the default
best of 5 runs) may hit it and keep the best result so far. `0` = no limit.

**The limit is soft** (`[run] timeout_mode = "soft"`, the default since 2026-11-13). When it is reached, the
progress dialog says *Time limit reached, waiting for the current step to finish (<step>); press Accept to stop
now and keep the best*. The step that runs finishes and its plan is kept as a variant: the topological search of the initial routing (the
first plan), the layer assignment and rip-up after it and the TopoR loop cycle that runs (both at most
`limit_grace_s` past the limit, below), or (with `[optimize] loop = "cycles"`) the whole-route cycle that runs (its layer
assignment, rip-up and moves are cut at limit + `limit_grace_s` too, and its plan so far is drawn). No new step
begins, and the best kept variant is drawn to its end, so a limit never leaves half-drawn copper. **Accept** stops
at once and draws the best variant kept so far (**Cancel** stops at once and takes nothing); when none is kept yet (Accept before the topological search of
any run placed every connection) the run ends with the error [`NOTHING_TO_DRAW`](troubleshoot.md#nothing_to_draw) and writes no copper. How far
the run went past the limit, and in which step it was reached, is in log.txt, report.md (*Time limit* line) and
`result.json` (`time_limit.reached`, `step`, `overrun_s` on the run's clock; measurements outside the limit, such as
`[capacity] compass_cut_check`, are left out as they are left out of the limit; the engine's own report line gives
the overrun on the wall clock). With several runs each run finishes its own step; the steps named are those of the
runs still computing when the limit was reached (a run waiting for the others' picks computes nothing). On a large board a
TopoR loop cycle plus the drawing can take minutes (qmtech, 2026-11-13: about 4 minutes on the clock past the limit);
press Accept to stop at once and keep the best, or Cancel to drop the run.

**The wait for the TopoR loop is bounded** (`[run] limit_grace_s`, default 30 s): the loop checks its stop
between rerouted connections, layer re-optimisations, label moves and crossing passes, not only between cycles.
The layer assignment, rip-up and moves of the initial plan (after the topological search placed every connection)
are bounded the same way (limit-p3p4, 2026-11-23: on a large board from scratch one capacity refinement took minutes
and the limit was not kept): past the grace they stop at their next check (the refinement checks between label
moves) and the plan so far, with its layering as far as the refinement got, is the variant that is drawn. Accept
there draws that plan too. TopoR does the same: its first variant is saved after the first optimisation cycle or 20 s
after the start (TopoR 6.3 manual p. 73). After the
limit the step that runs may go on for at most `limit_grace_s` seconds (`0` = stop at the next check, any negative
value = no bound); then it stops at the next check, the cycle it was in is dropped (a cycle cut short is never kept) and
the best variant kept so far is drawn. This holds in the KiCad dialog too, where the overrun cap is off.

**A drawing's optional passes are bounded too** (`[run] drawing_grace_s`, default 300 s). On a drawing the limit counts
(a whole-route cycle's with `loop = "cycles"`, or the final drawing with `[run] timeout_scope = "all"`) the bound counts
from the later of the limit and the drawing's start. The final drawing off the clock (the default scope) still has
its optional passes (via reduction, straightening, fuse, octilinear polish, ERBS) stop at the run's start + `timeout_s`
+ `drawing_grace_s` (user 2026-12-02; the warning *drawing bound:* says so). Every wire is always drawn and the pour stitching always finishes (never drop), but
past the bound the via reduction, straightening, fuse and octilinear polish stop (what they did so far stays) and, with `[drawing] realise = "erbs"`, the
stretches not yet banded are drawn the sequential way (counted in the report). `0` = they stop at their first check
past the limit, any negative value = no bound. Measured: qmtech draws its wires in about 50 s and reduces vias in
about 5 s; a bornhack via reduction that runs to its end took 110-760 s. The initial routing is never cut by either bound.

[`TIME_LIMIT_WAIT`](troubleshoot.md#time_limit_wait) names the step the limit fell in (the stage, and the whole step it
belongs to: the initial routing, the TopoR loop, the drawing; with `loop = "cycles"` the whole-route cycle), the seconds
that step ran past the limit and why, in soft and in hard mode (log.txt, the findings, report.md, `result.json`
`time_limit.wait_s`, `cycle_dropped`, `grace_hit`, `draw_grace_hit`, `draw_grace_erbs`). Runs that do not reach the
limit are not affected.

**The overrun has a cap** (`[run] timeout_overrun_s`): seconds past `timeout_s`, on the same clock, that the step
running at the limit may still take. Past it the run acts as with `hard` (below): the step that runs is cut and the
kept plan (the best variant so far, or the initial plan) is drawn in full; when the drawing itself is the step that
runs when the cap fires, the drawing is cut there and the connections it had not drawn stay unrouted
([`TIME_DRAWING_CUT`](troubleshoot.md#time_drawing_cut), as with `hard` below). The warning
[`TIME_OVERRUN_CAP`](troubleshoot.md#time_overrun_cap) says which in log.txt, the findings, report.md (*Time limit*
line) and `result.json` (`time_limit.cap_s`, `time_limit.cap_hit`, and `time_limit.cut`: `plan`, `drawing`
or `none` when the cap passed only after the steps it stops had ended; `harness/score_runs.py` prints a WARNING
line and lists the run in `limits.json` `overrun_cap_hit`). The default `auto` is equal to `timeout_s` in headless
runs (harness, MCP, scripts, and direct calls of the engine's `route` / `route_async`, whose own default
`timeout_overrun_s` is `"auto"`), so such a run takes about twice its limit plus the final drawing, which is not counted (plus what
the bound of a hard run below names), and no
cap in the KiCad dialog, where Accept stops a run at once. A number sets the cap; `0` or `"none"` = no cap. The cap
never changes `timeout_s` itself, and has no effect with `timeout_mode = "hard"` or without a limit.

`hard` cuts the step that runs at the limit and draws the kept plan (the best variant so far, or the initial plan)
in full, the same path as past the overrun cap (TopoR judges its variants before any copper and draws the chosen
one, 6.3 manual pp. 72-73, p. 237); the progress dialog says *Time limit reached (hard): the current step stops now
(<step>)*. An initial routing the limit cut leaves the connections it had not reached unrouted, its rip-up rounds
stop and their plan so far is kept, and a TopoR loop cycle the limit cut is thrown away. A limit that acted as hard
before the drawing began never cuts the drawing of the kept plan.

**A hard limit cuts a drawing only where the limit counts it.** With `[run] timeout_scope = "optimizing"` (the
default) the final drawing is off the clock and never cut (see *Optimizing time* below). With `timeout_scope = "all"`,
or a whole-route cycle's drawing with `loop = "cycles"`, a limit reached while the drawing runs (its via reduction and
pour stitching included) cuts the drawing there: the drawing began before the limit and ran past it, so the board is drawn only
in part. The connections it had not drawn stay unrouted (reason *time limit reached before this connection was
drawn*), a cut via reduction keeps the vias it had not removed yet, and the pour stitching after a cut drawing is
cut too (pour pieces it had not joined stay apart: open in KiCad's DRC). The warning
[`TIME_DRAWING_CUT`](troubleshoot.md#time_drawing_cut) says *the drawing was cut by the hard time limit: N of M
connections drawn* and what to change; `result.json` has `time_limit.cut = "drawing"` and `time_limit.cut_steps`
(`drawing`, `via_reduction`, `stitching`; `plan` and `plane_stubs` for the planning steps). For a complete board keep `timeout_scope = "optimizing"` (the
default), or use `soft` (the drawing always runs to its end) or a longer `timeout_s`. This is the behaviour as decided on 2026-11-13; whether a hard limit should
spare a drawing that has begun is an open question.

**How long a hard run takes.** About the limit plus the drawing of one plan, plus:

- the time the step that runs takes to see the stop: its next stop check (within a move in the rip-up rounds and
  the TopoR loop, one connection in the drawing); a round (the initial routing, or a whole-route cycle) gets at
  least 1 s from its start, also past the limit;
- measurements outside the limit: `[capacity] compass_cut_check` moves the limit later by the time it took (it is
  not optimizing time, and the overrun leaves it out);
- more drawings: with `[optimize] loop = "cycles"` every whole-route cycle draws its own plan (a cycle the limit
  cut in its planning still draws its plan in full, and is then kept only when no other cycle is); with
  `[optimize] runs` > 1 every run that draws (`loop = "cycles"`: each run; `loop = "topor"`: `[drawing]
  candidates` of them) draws at the same time, sharing the threads, so each drawing takes longer.

With `timeout_clock = "cpu"` the plugin reaches the engine's limit when the CPU seconds pass it (polled every
0.25 s); with `hard` it then acts as above, the same path as on the wall clock (not a Cancel). What 2026-11-13
changed holds in both modes (with limit-p3p4, 2026-11-23): Accept during the topological search keeps no
plan ([`NOTHING_TO_DRAW`](troubleshoot.md#nothing_to_draw)), during the layer assignment and rip-up after it the plan
so far is drawn (Cancel draws nothing, anywhere), and only the picked variant is drawn (below).

**Only the picked variant is drawn** (`[drawing] candidates = 1`, the default since 2026-11-13, with `[optimize]
loop = "topor"`). Every run judges its plans on the topology, by their predicted violations, vias, length and
shrinkages; only the best pick over all runs is drawn (TopoR judges its variants before any copper, 6.3 manual
pp. 72-73, and computes the exact geometry once, Polubasov 2010). The other runs draw nothing; the report's
*best of N runs* line names whose pick was drawn. A higher `candidates` draws more of the runs' picks and keeps
the best drawn one (more drawing time); `[optimize] runs` or more is the behaviour before (every run draws its pick).

**Wall or CPU time.** `[run] timeout_clock` (also a choice next to the limit in the pre-flight dialog) says what
`timeout_s` counts. `wall` (the default) is seconds on the clock, what you wait for. `cpu` is CPU seconds of router
work summed over all threads of the run (`time.process_time` over the engine jobs): a 4-thread run uses it up about 4
times as fast, so the limit means the same amount of work on a busy machine as on an idle one and with any thread
count, and more threads do not buy a better result. Use `cpu` to compare settings or versions (the benchmark runner
`harness/score_runs.py` uses `cpu` with 2400 s, the old 600 s wall x 4 threads). One caveat: on a laptop with two
hardware threads per core and turbo clocks, a CPU-second under heavy load still does somewhat less work than on an
idle machine. When the limit fires, the best result so far is kept either way and the summary says which clock:
*Stopped: timeout_wall* or *Stopped: timeout_cpu*. The progress dialog, the report summary (*CPU ... s*), `result.json`
(`router_cpu_s`) and the preview summary show the CPU time in both modes.

**Optimizing time: the one clock the limit counts** (user 2026-11-22: *3600 s = 3600 s optimizing, the drawing
afterwards is constant for a board so doesn't count*). `timeout_s` counts optimizing time: the initial routing and the
TopoR loop of every run (best of N runs), up to the moment all runs have ended their loop; drawing rounds inside the run
count. The final drawing of the picked variants that follows (copper, via reduction, pour stitching) is not counted
(`[run] timeout_scope = "optimizing"`, the default): its clock stops, the limit neither cuts nor bounds it, and a run so
takes the limit plus that drawing. The progress dialog shows **Optimizing** *x / limit*, **Optimizing ends** (the clock
time: simply the limit, now plus what is left of it; with the CPU clock at the CPU rate so far) and **Drawing** on its
own row; the limit row and +5 / +15 min change the optimizing limit and are off once the drawing runs. The summary's
*Stopped:* line says why the run stopped in words (*timeout_wall (the optimizing time limit was reached)* versus
*stable*, *Accept / Cancel*, the rounds cap or *loop_time_share*) and prints *optimizing x s*, *drawing y s (after the
limit, not counted)* and *router time* (both, the wall seconds of the engine jobs from each job's start to its result);
`result.json` has `optimize_s`, `optimize_cpu_s`, `draw_s` and `router_s`, and `time_limit.scope`. The rest is not
counted either, and each part is shown on its own line: the dialog's **Total time** and the summary's *whole run ... s
to the result* cover the pre-flight (DRC of the untouched copy, the pre-flight dialog), KiCad's DRC rounds and the
preview exports. Measurements outside the limit (`[capacity] compass_cut_check`) appear as *(+x s measurements, not
counted)*. The time the preview dialog waits for your Accept is counted nowhere. The summary also names the cycles of
the picked run (*after N cycles*: TopoR loop cycles) and the engine's thread pool (*N threads*).
`timeout_scope = "all"` counts the final drawing too, as before 2026-11-22 (then the hard limit, the overrun cap and
`drawing_grace_s` act on it; off the clock only `drawing_grace_s` bounds its optional passes). With `[optimize] loop = "cycles"` every cycle draws its own plan, so all of it counts.
Scripts and wrappers with a hard kill of their own (a `timeout` around a headless run, `harness/score_runs.py`) must
leave room for the drawing after the limit: qmtech draws in about 50-360 s.

**The TopoR loop's own time share.** `[optimize] loop_time_share` (default 1.0) is the share of the time left when the
TopoR loop begins that it may use. At 1.0 there is no extra stop: the loop runs to the limit, as the drawing after it
is not counted. Before 2026-11-22 the default was 0.5, keeping half of the limit for the drawing: in a 3600 s qmtech run
the loops ended at about 1940-2000 s, the drawing took about 360 s and the run ended at 2357 s with the limit never
reached. Below 1.0 the share ends the loop earlier; the limit itself is then *not* reached, the summary says *Stopped:
loop_time_share ... · limit 3600 s wall, not reached (N s left)*, and the time budget warning
([`TIME_BUDGET_HIT`](troubleshoot.md#time_budget_hit)) names the share. The share follows a limit you change while the
router runs. It acts on the wall clock only: with `timeout_clock = "cpu"` the engine has no wall deadline, so the loop
runs to the CPU limit.

**Changing the time limit while the router runs.** A run that takes longer than you planned need not lose its
progress: the progress dialog has a **Time limit** row with the limit in force (seconds on the run's clock, *s wall
time* or *s CPU time*). **+5 min** and **+15 min** add to it; or type a new value and press **Set limit** (or Enter
in the field). You can raise it, lower it down to the optimizing time already spent (a value below that becomes the time
spent: the run stops at its next check and keeps the best result so far, exactly as when the limit fires — not a
Cancel), or set `0` for no limit (then only Accept / Cancel end the run, and the + buttons are off: there is nothing to add
to). The row works while the router runs; it is off after Accept / Cancel, once the limit is reached, while the final drawing runs, and during the
DRC and the preview (the limit counts optimizing time only). The change applies to this run only: `topor.toml` keeps
`[run] timeout_s`. The log says *time limit extended by the user …* (or lowered / set / removed), and the report and
`result.json` (`time_limit`: clock, start, every change with the optimizing time it was made at, final) record it; the
summary's *Stopped* line names the final limit (e.g. *limit 900 s wall (raised during the run from 600 s, 1 change)*),
and so does the time-budget warning. Headless runs (harness, MCP) have no such control, so their limit stays fixed.

**Accept** and **Cancel** work at any time (user 2026-11-22; Esc = Cancel). Enter never presses either button: in the
time-limit field it sets the limit, on a limit button it presses that button, anywhere else it does nothing, so a stray Enter
cannot take a result or drop the run (Alt+A and Alt+C are the mnemonics; Space or a click presses the focused one; the dialog starts with the focus in the
time-limit field, never on Cancel).

- **Accept** stops the run and takes the best result so far. The label changes to *Accept pressed: finishing the current
  stage…* (with the seconds since the press); the engine finishes the stage it is in and returns its best result so far:
  normally within a second or two, on a large board sometimes longer. That result then goes on to KiCad DRC and the preview, where
  you still choose *Accept* or *Reject*; topor waits for the engine and never drops the result it is finishing. If nothing was
  routed yet the run ends with *Cancelled — nothing was changed on the board.* (or the error `NOTHING_TO_DRAW` before the first
  plan, during the topological search). topor polls the running `kicad-cli` every 0.25 s, so Accept also works during the pre-flight DRC (the run then ends
  with nothing changed) and the DRC rounds / preview export (the DRC and the preview of the best result still finish).
- **Cancel** stops at once and takes no result: the board stays exactly as it was (no tracks, vias or zone changes, no preview, no
  error window). The engine is told to stop and is not waited for: the dialog closes within one poll (about 0.25 s) even in the middle of a stage, and whatever the
  engine still returns is thrown away, never judged or written. The engine itself (`RouteJob.discard`, 2026-11-23) stops
  every step at its next check, the drawing included, draws nothing and frees its threads within seconds. It also works after an Accept (before the run has ended) and during the pre-flight and DRC
  rounds (the running `kicad-cli` is killed). The report and log say *cancelled by the user (Cancel)*; the run's outcome is
  *cancelled*. A Cancel pressed after the commit has nothing left to undo (use Edit → Undo).
- **Pause** (next to Cancel, Alt+P; user 2026-11-26) frees the computer for other work in the middle of a run: the router
  stops within about a second and uses no CPU, and the button reads **Resume** (Alt+R) until you press it again. The phase
  line says *Paused m:ss: no CPU used, the time limit stands still*. Paused time counts toward nothing: not the time limit,
  not `[run] limit_grace_s` or `drawing_grace_s`, not the *Optimizing* figure (*Total time* keeps the clock time). Resume goes
  on with the same run and gives the same result as a run without the pause. **Accept** and **Cancel** work while paused
  (Accept draws the best so far, Cancel drops the run within seconds). During the pre-flight DRC, the DRC rounds and the
  preview export Pause stops the running `kicad-cli` (its `kicad_cli_timeout_s` stands still too); between steps the button
  is greyed out. The log has one line per Pause and Resume. Headless runs (harness, MCP) have no Pause.

A `kicad-cli` call that runs longer than `[run] kicad_cli_timeout_s` (default 120 s, `0` = no
limit) is stopped and the run ends with [KICAD_CLI_TIMEOUT](troubleshoot.md#kicad_cli_timeout) (board unchanged).
Before the routing starts the progress dialog already shows *Preparing geometry* while topor reads the board.

**One run per project.** Topor cannot be started twice for the same KiCad project: a second start shows
[RUN_ALREADY_RUNNING](troubleshoot.md#run_already_running) ("Topor is already running for this project (started
20:31, process 12345). Finish or cancel that run first.") and ends at pre-flight without touching the board; its
report folder says so. Other projects are not affected. The lock is an operating-system file lock on
`run-<hash>.lock` in `~/.cache/kicad/10.0/topor/<project>/` (not in your project folder); it is released when the
run ends (OK, Cancel, error) and by the system when topor crashes, so it never goes stale. `[run] single_instance =
false` turns it off.

After routing, the result is written into the board copy and checked with KiCad's DRC (`kicad-cli`), once: the
topological core takes no DRC feedback (a second route would give the same result), and the rule violations it
writes on purpose are its own report's (see *Never drop* below).

### Never drop: violations instead of open connections

Like TopoR, the topological core does not drop a connection whose drawing finds no legal geometry — a gap that is
too narrow when drawn, a via without a free site, a crossing that cannot be put on two layers, a branch that meets
its trace on another layer. The connection stays in the router and is drawn anyway on its best geometry: the
drawing tries its normal attempts, the exact path with the clearance relaxed by the least amount that gives one,
and the funnel through the passages, and keeps the one whose violations cost least. Every rule it breaks is priced
very high by the `violation` factor (1000 mm per violation plus 1000 mm per 0.01 mm² of depth × length, `[factors]
weight violation`), so the next rounds work to remove it; the best result counts errors first (errors =
connections with violations plus connections without copper; "a design-rule violation cannot be compensated by any reduction of
wire length", Polubasov 2010), then fewest connections with a short (`[optimize] pick_shorts`), then fewest vias, then the shortest length (`[optimize] pick`). A complete route with a violation can still be fixed by hand or
improved; a dropped one connects nothing.

The violating copper is written to the board. The findings list every violation
([`VIOLATIONS`](troubleshoot.md#violations)) with the connection, its type (`clearance`, `short` = copper overlap,
`hole_clearance`, `edge_clearance`, `connection_width`), the place, how deep and how long it is, what it is too
close to and the cause; KiCad's DRC shows the same places, and the progress dialog shows the violations of the best
result under *Best so far*. `[optimize] allow_violations = false` writes legal copper only: such connections are
reported unrouted and nothing of them is written (the behaviour before).

**The method by default (M0).** A run follows TopoR's method (Polubasov 2010): the initial routing once
(`[optimize] initial = "once"`), lengths priced as the shortest path that keeps the clearances (`[search] length
= "taut"`), the per-edge room as the capacity price (`[capacity] model = "edges"`, `edges_test = "price"`; the
per-layer cut test, `model = "cuts"`, is an option for now: too slow for a large board within the time limit), then TopoR's loop on the
topology only (`[optimize] loop = "topor"`), and the picked variant drawn once, without drawing feedback
(`[search] drawing_feedback` only acts with `loop = "cycles"`; set with the TopoR loop it is ignored with a
warning, M6 2026-11-18). Every judgement is one price (the sum of weight × amount over the
factors): an over-full passage, a crossing on one layer or a trace through foreign copper is costly, never a
refusal. The whole-route cycles below are the method before M0, still available with `loop = "cycles"`
(`initial = "per_cycle"`, `length = "even"`, `[capacity] model = "edges"`, `edges_test = "refuse"` and
`drawing_feedback = "on"` give exactly the routing before M0).

**How the cycles remove violations (M-B2, `loop = "cycles"`).** Each cycle feeds what went wrong back to the next one *locally*:
the history (a price) goes only on the stretch of the trace where its copper broke a rule, weighted by the
distance to the place, and on the passages that were over-full; a passage the drawing found too narrow gets a
lowered room (a cut). Old findings fade every cycle (`[optimize] history_fade`, default 0.5), and when a cycle
comes out worse than the best so far the cuts turn into a price instead of a hard limit (`[optimize]
soft_cuts`). Before the drawing, the planner applies the crossing rules (`[optimize] crossing_rules`): a trace of
another net that wraps around a connection's terminal pad (so the connection has to cross it or go around it), two
traces crossing twice, and a crossing that cannot be put on two layers are re-planned, the two traces routed again
in the other order, and kept when the plan gets better. The `VIOLATIONS` finding groups what is left by origin;
violations *at a pad exit* (a neighbour pin of the connection's own part) are not crossings: the trace does not get
out of its pad at full width, which a later version plans (pad exits and necking in the planner).

**Widths, pad exits and via room in the plan (M-C).** The planner decides the width of every stretch while it still
untangles the traces in one plane: where a trace's net width does not fit a passage (a bottleneck, or the way out
of a fine-pitch pad), it plans the trace at the minimum width (KiCad → Board Setup → Design Rules → Constraints →
Minimum track width, or the net's custom-rule minimum) from the nearest pad of the connection up to that passage
(`[search] neck_from_pad`), and pays the *necking* factor once per narrowed stretch, more the deeper it narrows.
A trace leaving its own pad needs half its width plus the clearance to the next pin, so the planner no longer plans
exits through the gap between two fine-pitch pins. The drawing step draws the planned widths: the full width where
it fits, the minimum only inside the planned stretches; it no longer narrows a trace on its own
(the option that brought that back, `[search] neck_in_drawing`, was removed in M6, 2026-11-18). Every narrowed stretch is a warning in the report with its
width and length. A via the plan puts at a layer change takes its spot: another net's via planned in the same
small spot is moved or its trace rerouted before the drawing (`[vias] reserve_sites`). The via room the plan and
the via relocation read is the one KiCad's DRC checks (Board Setup → Constraints: clearance, hole clearance,
hole to hole to every drill of any net, copper to edge; custom clearance areas, also layer-bound ones), and two
planned vias of other nets keep their clearance and hole to hole even with nothing between them.

**Octilinear drawing (M-45).** By default the traces are drawn with straight and 45 degree segments, as most
boards are routed by hand (`[drawing] style = "octilinear"`; `"smooth"` keeps the shortest any-angle path). Every
trace is first found as the shortest path its topology allows, then redrawn with 0/45/90 degree segments inside its
own lane (the room the plan gave it in each passage, so it takes no room planned for a trace drawn later): few
bends (`[drawing] bend_mm` per 45 degrees of bend, a short piece between two bends pays more,
`bend_spacing_mm`), 90 degrees only where needed, an elongated pad left along its long axis until past its tip. A
trace that passes a pad or another trace runs parallel to it at the clearance, and it follows a trace drawn beside
it (`[drawing] bundle_pull`), so a bundle keeps its pitch through its bends; each such bend makes the outer trace
0.83 x pitch longer (the report's *bundles* line). The layer assignment and rip-up count the room an octilinear
trace takes (`[drawing] octilinear_room`). Where 45 degrees does not fit (a passage at another angle, just wide
enough), that stretch keeps its angle: it costs the *any_angle* factor and is a warning with its place and angle, so
you can review it (`[drawing] any_angle = "forbidden"` sends such a trace back to the router instead); a bend
sharper than 90 degrees costs *acute_bend* and is a warning too (`[drawing] acute`). The style never leaves a
connection open or adds a violation: a trace drawn by force (never drop) keeps its least violating shape, which is
usually not octilinear.

#### Grid snap: the drawn copper on your KiCad grid

`[drawing] grid_snap = "prefer"` (opt-in; default `"off"`) moves bends and vias onto your KiCad grid where that
costs little, so the copper is easier to edit by hand with grid snap on; `"fallback"` uses the grid only where the
45 degree drawing would otherwise leave a stretch at any angle. The pad snap wins, as in KiCad: a trace still ends
at the pad centre, and it leaves the grid wherever clearance, the room planned for other traces, the 45 degree form
or a packed bundle needs it (the *off_grid* factor, a price, never a rule). The run log names the grid and where it
came from.

**Known costs: leave it `"off"` unless you need the grid.** Measured with deterministic runs (seed 0) on the
current engine: on dense boards `"prefer"` adds DRC violations and forced runs (esp-rust-board 42 -> 50 new
violations; qmtech-minimig 113 -> 118, shorts 3 -> 5), can cut pour pieces (islands to stitch), and costs up to about
twice the drawing CPU; simple boards (eprom-to-kernal, wiccon) are close to unchanged. `"fallback"` has the same
kind of cost on a smaller scale (a worse form, e.g. a hole clearance on esp-rust-board). The grid never takes room
the plan keeps for another trace, but moving bends and vias still moves copper. With `"off"` the copper is
unchanged.

- **Grid size:** `[drawing] grid_mm` (a number), else (`"auto"`) KiCad's grid from View → Grid Properties: the
  current grid, or with the per-item grid overrides on, the track and via overrides.
- **Grid origin:** Place → Grid Origin, read from the board (as it is in the editor now).
- **Limit: the grid size is KiCad's last *saved* setting.** The KiCad API gives the grid origin but not the
  grid size, so topor reads KiCad's own settings file `pcbnew.json` (read only, never written). KiCad writes it
  when it saves its settings: on exit, or OK in Preferences. A grid you picked in the running session is seen
  only after that; every run that reads it warns about this. To be sure, set `[drawing] grid_mm`, or close and
  reopen KiCad after changing the grid.
- **Where KiCad keeps it** (KiCad's own rule): `$KICAD_CONFIG_HOME/<version>/` when that variable is set, else
  `~/.config/kicad/<version>/` on Linux (`$XDG_CONFIG_HOME/kicad/<version>/` when set),
  `~/Library/Preferences/kicad/<version>/` on macOS and `%APPDATA%\kicad\<version>\` on Windows; `<version>` is
  KiCad's major.minor (`9.0`, `10.0`, a nightly `9.99`).
- No grid found, or a grid above 0.5 mm: a warning (no grid = the copper is drawn without it).

## Findings after routing

After the routing, the engine's own report is turned into findings with a code, the numbers, the places and a fix;
the preview summary names the warnings (*After routing, check: …*), report.md lists each with its places
(*Findings*), and every code has a section in [troubleshoot.md](troubleshoot.md):

| Code | What it means |
|---|---|
| [`DIFF_PAIRS`](troubleshoot.md#diff_pairs) | (info) differential pairs routed coupled: one line per pair connection with lengths, skew, coupled share, uncoupled ends and vias |
| [`DIFF_PAIRS_SKIPPED`](troubleshoot.md#diff_pairs_skipped) | differential pairs left unrouted because `[diffpair] enabled = false` (also announced in the pre-flight); see [Differential pairs](#differential-pairs) |
| [`UNROUTED`](troubleshoot.md#unrouted) | connections that could not be finished, counted by reason (no room for a via, no room at the clearance when drawn, …) |
| [`CONNECTION_WIDTH`](troubleshoot.md#connection_width) | traces not drawn because they would graze their own pad or via (KiCad's minimum connection width) |
| [`POUR_ISLANDS`](troubleshoot.md#pour_islands) / [`POUR_STITCHED`](troubleshoot.md#pour_stitched) / [`STITCH_VIAS`](troubleshoot.md#stitch_vias) | pour pieces the new copper cut off: left over / joined again by stitching vias or pad stubs; stitching vias in islands KiCad would drop, behind thin necks or on the area grid |
| [`POUR_UNJOINED`](troubleshoot.md#pour_unjoined) | KiCad's own DRC after the zone refill: pour pieces cut off (counted in the preview legend) and pads not joined to their pour (blue ring in the preview) |
| [`STITCH_OFF_GRID`](troubleshoot.md#stitch_off_grid) / [`STITCH_VIAS_SHORT`](troubleshoot.md#stitch_vias_short) | (warning) a stitching connection via off your KiCad via grid because no grid point fits / a pour piece with fewer stitching vias than wanted, with the reason |
| [`PLANE_PAD_SIGNAL`](troubleshoot.md#plane_pad_signal) / [`PLANE_VIA_OUTSIDE_POUR`](troubleshoot.md#plane_via_outside_pour) | plane pads joined by a trace instead of a via into their pour / a plane via outside the fill |
| [`VIA_SQUEEZE`](troubleshoot.md#via_squeeze) | vias in a narrow pass (the via_squeeze social factor) |
| [`NECKED`](troubleshoot.md#necked) | traces narrower than their net width where they leave a pad |
| [`IGNORED_RULE`](troubleshoot.md#ignored_rule) | copper that breaks a KiCad check set to *ignore* (priced, not forbidden) |
| [`VIOLATIONS`](troubleshoot.md#violations) | never drop: copper written although it breaks a rule (no legal geometry was found); each violation with place, type and cause |
| [`TIME_BUDGET_HIT`](troubleshoot.md#time_budget_hit) | the time limit stopped the run before its work caps |
| [`DRC_NEW_VIOLATIONS`](troubleshoot.md#drc_new_violations) | KiCad's DRC of the routed copy finds new violations: counted by type, the first places with nets and position (mm); a warning only — Accept still works (costly, not failed), then fix them in KiCad → Inspect → Design Rules Checker |
| [`RULES_MISMATCH`](troubleshoot.md#rules_mismatch) | error, self-check: KiCad's DRC required a larger clearance between two nets than topor gave the router (topor read the design rules wrong); the run stops before the preview with an error dialog naming the nets and both values, nothing is applied — please report it |
| [`DRC_WITHOUT_PROJECT`](troubleshoot.md#drc_without_project) | error, self-check: KiCad's DRC of the routed copy did not see the board's project file and judged with its built-in defaults, so its numbers are void (not a rules problem); the run stops before the preview, nothing is applied — route again |
| [`ENGINE_FAILED`](troubleshoot.md#engine_failed) | error: all or most connections failed with the same engine error (e.g. the board's projection could not be built); with nothing routed the run ends in an error dialog naming the cause, never as a normal run that routed nothing |

The pre-flight also warns about pads inside a track keepout on all their layers
([`KEEPOUT_PAD`](troubleshoot.md#keepout_pad)).

## Preview

**Topor — Preview: &lt;board&gt;** shows *Current board* (left) and *Result* (right) as KiCad renders them
(F.Cu, B.Cu, outline), each as its own image under its own heading, scaled to fill its pane; the two panes scroll
together. New copper is drawn with a highlight halo, and the
open connections (KiCad's DRC *unconnected items* after the zone refill, before and after routing) are drawn as
blue lines between the items that are still apart; the legend swatches sit top right. **Zoom**: Fit, 100 %, 200 %
(Ctrl + mouse wheel steps it). The **Summary** pane is the top of the run report, the facts to decide on first and
bold — routed/total, *DRC new / pre-existing / unconnected*, vias (vs. current board), length outside pads — and
the rest smaller below: partial/failed, detours, why the router stopped, scope and policy, settings and findings.
The *DRC new* number comes from KiCad's DRC of the routed copy — it is the number to decide on: when it is above 0
the Summary starts with a red line *⚠ DRC new N (types) — see findings*, and the findings list below the images
(the pre-flight's list, now with the findings after routing) has
[`DRC_NEW_VIOLATIONS`](troubleshoot.md#drc_new_violations) with the first places (nets, position in mm). New
violations never block **Accept** (costly, not failed): accept and fix them by hand in KiCad → Inspect → Design
Rules Checker, or Reject and route again. The report folder is the field under the findings. If the image could not
be rendered you get [`PREVIEW_FAILED`](troubleshoot.md#preview_failed); the numbers are still valid and Accept still
works.

If KiCad's DRC requires a larger clearance between two nets than topor gave the router, topor read the design rules
wrong: the run stops before the preview with the error [`RULES_MISMATCH`](troubleshoot.md#rules_mismatch), naming
the nets and both values, and nothing is applied. Please report it. The check only runs when the DRC provably used the
board's own project file; an item without a net counts with the Default net class clearance (KiCad takes the larger of
the two items' clearances). If the DRC copy lacked the project file you get
[`DRC_WITHOUT_PROJECT`](troubleshoot.md#drc_without_project) instead.

## Accept, Reject and undo

- **Accept** (Enter) applies the result as **one** KiCad commit: the ripped tracks/vias are removed and the
  new ones created. The routes are **one undo step**: one **Edit → Undo** (Ctrl+Z) reverts all of them (with the default zone refill see below: two steps). New tracks
  are put in a group `topor` (`topor-partial` for partial routes) when KiCad allows it.
- **Zones come back filled for the new copper.** Two settings, both on by default:
  `[run] commit_fills = true`: the fill that KiCad's own filler made for the routed result (kicad-cli, on the copy
  the preview's DRC judged) is written into the zones in the **same** commit, so the one undo step reverts copper
  and fills together. `[run] refill_after_accept = true`: right after the commit Topor also asks KiCad to refill
  all zones live, so the pours and KiCad's DRC / unconnected counts are right without pressing **B**; that refill is
  a **second** undo step (the first Ctrl+Z reverts the refill, the next one the routes). With
  `refill_after_accept = false` Accept is exactly one undo step; the zones keep the fills of `commit_fills`. With
  both off the zones keep the fill they had before the run: press **B** (KiCad → Edit → Fill All Zones) yourself
  (the preview summary and the report say so). When the fills could not be written (the refilled copy is missing,
  or judged for other items) an error dialog and the report say so ([`ZONE_FILLS_SKIPPED`](troubleshoot.md#zone_fills_skipped)). A `topor.toml`
  generated by an older Topor lists `refill_after_accept = false` explicitly and keeps it: delete the line (or set
  it to true) to get the new default.
- After Accept, `[run] kicad_cleanup = true` / `kicad_teardrops = true` open KiCad's own *Cleanup Tracks
  and Vias* / teardrop dialogs (you confirm them there); each is a **separate** undo step after the
  routes. They are skipped when the result has partial routes
  ([`CLEANUP_SKIPPED_PARTIAL`](troubleshoot.md#cleanup_skipped_partial)).
- If one of these later steps fails (refill, cleanup / teardrops, writing the report), the routes stay on
  the board and the run still counts as accepted, with the warning
  [`POST_COMMIT_STEP_FAILED`](troubleshoot.md#post_commit_step_failed); Ctrl+Z removes the routes.
- **Reject** (Esc) writes nothing; the board is exactly as before and Undo has nothing new.
- **topor's copper survives Cleanup Tracks & Vias.** KiCad → Edit → Cleanup Tracks & Vias, with every option
  on, removes and changes nothing of what topor wrote ([below](#topors-copper-survives-cleanup-tracks--vias)).
- There is no "finished" window after Accept or Reject: the preview already showed the result (with the report
  folder and **Open report folder**), and the progress dialog the log. `report.md` *Outcome* says whether the
  zones were refilled (press B when not). A step that failed after the commit (zone refill, cleanup, writing the
  report) opens an error dialog; the routes stay on the board. A run that produced no copper although there were
  connections to route ends in an error dialog ([`NOTHING_ROUTED`](troubleshoot.md#nothing_routed)); Cancel
  before any copper is silent.
- Then run **Inspect → Design Rules Checker** in KiCad.

### topor's copper survives Cleanup Tracks & Vias

KiCad's **Edit → Cleanup Tracks & Vias** is the yardstick for the copper topor writes (`[output] cleanup_safe =
true`, the default): with every option on, it finds nothing to remove or merge in topor's traces and vias. What
topor does for that (each item is a rule of KiCad's cleaner, `pcbnew/tracks_cleaner.cpp` in KiCad 10):

| Cleanup option | What KiCad removes or changes | What topor writes instead |
|---|---|---|
| Merge co-linear tracks | null segments, duplicate segments, two same-width segments on one line whose joint touches nothing else | no null or duplicate segments; such segments are already one; a new segment that continues an existing (unlocked, straight) track straight on, e.g. the lead of a continued dangling end, replaces that track by one segment over both in the same undo step |
| Delete tracks fully inside pads | a segment with both ends inside one pad and nothing outside it | no such segment, and the trace still starts at the pad centre: its first segment runs from the centre out past the pad's edge before it bends (KiCad's interactive router joins a track to a pad only at the pad's centre; an end elsewhere in the pad is connected for DRC but loose when you drag the track or move the footprint). Where no legal centred start exists the trace starts inside the pad off its centre, and the run report's line `pad ends off centre: N ...` counts every such end |
| Delete tracks unconnected at one end | a track end that is not on connected copper; a short segment whose both ends are reached by the same neighbour counts as connected at one end only | every junction is an exact shared vertex: a branch (T) that joins a trace in its middle splits that trace there |
| Delete vias connected on only one layer | a via whose other layers reach nothing, e.g. a plane via in a zone whose fill is out of date | the zones come back filled for the new copper (`[run] commit_fills`, above) |
| Delete tracks connecting different nets | a track that touches copper of another net | nothing to add here: this is a DRC short (the report lists it as a violation; [Never drop](#never-drop-violations-instead-of-open-connections)) |
| Delete redundant vias | two vias at one place, a via on a through-hole pad | not produced |

The run report has one line `cleanup-safe output (...)` with what was dropped, split or merged. A trace topor
writes **with a rule violation** (never drop) is the one exception: when it shorts another net, the cleanup's
"Delete tracks connecting different nets" removes it (and "Delete tracks fully inside pads" a piece lying inside the
other net's pad), and the rest of that trace then counts as unconnected at one end and goes too. Fix such violations
first (Inspect → Design Rules Checker), then run the cleanup. With "Refill zones before and after cleanup" checked,
KiCad may still ask "Zone fills are out-of-date. Refill?" on large boards (qmtech: two of five zones differed by a
few of 39 000 outline points from a live refill); refilling changes nothing the cleanup does.

## Report folder

Every run writes a folder (also when you reject or cancel), shown in the preview and
the error dialog, with **Open report folder**:

| File | Content |
|---|---|
| `report.md` | the summary block, connections, vias, lengths, DRC, findings, settings, files, versions, the compass (below) |
| `preview.png` | the before/after image of the preview (composite, with caption and legend) |
| `preview-before.png`, `preview-after.png`, `preview-legend.json` | the two boards as separate images and the legend entries, which the preview dialog shows |
| `result.json` | machine-readable result: status, routed/total, stop reason, DRC classification, findings |
| `drc.json` | KiCad's DRC report of the routed copy |
| `log.txt` | every step with timings; the first thing to attach to a bug report |

### The compass: what the plan predicted, what was drawn, what KiCad finds

`report.md → Compass` (and `result.json → compass`, the summary line *Compass (predicted/drawn/KiCad)*) is one table
per run. Topor first plans every connection topologically (which side of every pad, which layer, where the vias go),
judges that plan by what it predicts (like TopoR's variant table, TopoR 6.3 manual pp. 72-73) and then draws the copper
once from it; KiCad's DRC judges the written board (p. 183). The table puts the three side by side per kind of problem:

| Row | Meaning |
|---|---|
| planner: over-full | a passage the plan knows is too narrow for the traces it sends through (over-full cut / edge); "[n bottlenecks]" = the cuts of one channel (its two ends) counted once |
| planner: over-full nearby | a violation next to another trace's over-full passage that this trace does not cross (a plan error, not a drawing fault) |
| planner: shrinkage | a passage that fits only with traces necked below their net-class width (not a violation) |
| planner: at a planned neck | a violation where the plan necked the trace (the neck width or its drawing) |
| planner: via site | a via the plan needs where no via fits |
| planner: unlayerable crossing | two traces that must cross and cannot be put on different layers |
| planner: foreign copper | a trace the plan runs through copper of another net (a short if not moved) |
| planner: forced path | a connection the plan placed without any legal path |
| pad exit | a violation at the exit from the trace's own fine-pitch pad; "not predicted" = this version does not plan pad exits yet |
| model gap (per-edge fits, cut test over-full) | a passage the per-edge measure (the drawing's, and the plan's with `[capacity] model = "edges"`) finds fitting but the per-layer cut test finds too narrow; with model = "edges" measured by a read-only cut test after the drawing, outside the time limit (`[capacity] compass_cut_check`, off by default: "not measured (compass_cut_check off)"; `harness.score_runs` turns it on) |
| per-edge over-predicted (cut test fits) | the reverse: the per-edge measure finds a passage too narrow that the cut test finds fitting |
| drawing loss | the plan said it fits, the drawing still broke a rule there (a drawing fault) |
| open (no copper) | connections without copper; KiCad column = its new unconnected items |
| KiCad only | KiCad DRC items near no violation topor reported (topor's own check missed them) |

Columns: **predicted** (the plan's count; connections in brackets), **predicted, drawn clean** (predicted problems
with no drawn violation within reach), **drawn** (rule violations of the written copper, connections in brackets),
**KiCad DRC** (KiCad's new routing violations, each counted in the row of the nearest topor violation within
`[output] compass_join_mm` (0.5 mm) of a net and layer the KiCad item names, `compass_join_nets`). KiCad counts are not
1:1 with drawn counts: one drawn stretch below a rule can be several KiCad items, several drawn violations one.
Below the table: the connections with a detour above 1.5 x their reference length, drawn much longer than planned,
with a different via count than planned, or with violations. How to read it: a problem in a "planner" row is
predicted, so the fix is in the plan or your rules (more room, another layer, a via site); a "drawing loss" or
"KiCad only" is a topor bug worth reporting with the report folder.

Default location: `~/.cache/kicad/10.0/topor/<board file name>/<YYYYmmdd-HHMMSS>/`
(`$TOPOR_REPORT_ROOT`, else `$XDG_CACHE_HOME/kicad/10.0/topor`). `[output] report_dir` in `topor.toml`
redirects it: a relative path is inside the project folder (`<project>/<report_dir>/<timestamp>/`), an
absolute path is used as is. Fatal errors of the plugin process go to `~/.cache/kicad/10.0/topor/topor-crash.log`.

## Differential pairs

Topor routes differential pairs as coupled pairs (`[diffpair] enabled = true`, the default; see
[configuration.md](configuration.md)).

- **Which nets.** KiCad's own rule, on the full net name: trailing digits and `_` are skipped, then the name must
  end in `+`/`-` or upper-case `P`/`N`, and the net with that character swapped must exist (`CLK_N1` pairs with
  `CLK_P1`, `USB+` with `USB-`, `USB+` with `USB_N` does not). Extra pairs: `[diffpair] pairs`. The pairs, with
  their width and gap and where those came from, are listed in the run log.
- **Sizes.** Width = the net class's DP width (KiCad → File → Board Setup → Design Rules → Net Classes), gap = its
  DP gap or a custom rule `diff_pair_gap (opt ..)`, both raised to the board minimums (see Design rules and via sizes). Between the two tracks of a pair the gap is the clearance, as in KiCad. Via pairs:
  two vias side by side, edge gap = the net class's DP Via Gap (else the pair gap) raised to the hole-to-hole and
  copper-to-hole rules. Via size (`[diffpair] via = "smallest"`, the default): the smallest via the board allows
  for the pair width, because a via's pad is wider than the track and every via disturbs the pair's impedance: the
  Board Setup minimum via (smallest drill with pi x drill >= the DP width, diameter = drill + 2 x minimum annular
  ring or the minimum via diameter, whichever is larger; KiCad → File → Board Setup → Design Rules → Constraints),
  a smaller pre-defined via (KiCad → File → Board Setup → Design Rules → Pre-defined Sizes → Vias) or the net class
  via, whichever is smallest. `via = "net_class"` uses the net class via (KiCad → File → Board Setup → Design Rules
  → Net Classes → Via Size / Via Hole) instead. The run log names the via of every pair and where it came from.
- **How.** A pair connection is planned as one wire as wide as both tracks and the gap: it is placed early (by its
  width), crosses other wires once and changes layer with one via pair, whose site is checked as the disc around
  both vias. It is drawn as two tracks at the gap about that wire's centre line, 45 degree corners in the
  octilinear style, and joined to the pads by short fan-out stubs: each stub leaves square to the line through
  its two pads (KiCad's pad "gateways") or turns into the pair at 45 degrees, and the two tracks meet at the
  nearest point where every clearance holds (`[diffpair] zip_max_mm`). Where nothing legal fits, the least
  violating fan-out is drawn and reported (never drop).
- **Polarity.** P and N never cross in a coupled pair. A connection whose pads swap sides between its ends (the A
  and B rows of a USB-C connector, or a part placed mirrored) is routed as two single tracks at the pair width,
  and the run log says so; such a pair needs a via on one track, as in KiCad.
- **Pin between the + and - pads.** Where another net's pin sits between the two pads of a pair end (HDMI
  connectors and flow-through ESD chips: P - GND - N), each track leaves its own pad along the pad's axis past the
  pin tips before the two converge; the pin is never bridged. When the fan-out this needs (KiCad's 1.5 x the pad's
  long side at such an end, plus the 45 degree convergence) leaves less coupled length than the convergence costs
  (the `dp_uncoupled` price of both choices), the connection is routed as two single tracks from each own pad,
  and the run log says so.
- **Report.** One line per pair connection in the engine notes (report.md and result.json `diff_pairs`): length of
  P and N, skew (and the 45 degree bend estimate, 0.83 x pitch per bend; opposite bends cancel), the coupled share
  at the gap, the uncoupled length at each end, vias. KiCad's own violation texts ("Differential uncoupled length
  too long", "Skew between tracks out of range", "Differential pair gap out of range") appear only when a custom
  rule sets that limit; without rules KiCad's DRC checks nothing about pairs, and topor prices uncoupled length
  and skew with graded factors (`dp_uncoupled`, `dp_skew`, ..., [docs/dev/factors.md](../dev/factors.md)).
- **Where KiCad sets them:** KiCad → File → Board Setup → Design Rules → Custom Rules diff_pair_uncoupled; KiCad → File → Board Setup → Design Rules → Custom Rules skew; KiCad → File → Board Setup → Design Rules → Net Classes → DP Gap, Custom Rules diff_pair_gap; KiCad → File → Board Setup → Design Rules → Net Classes → DP Via Gap; KiCad → File → Board Setup → Design Rules → Net Classes → DP Width; KiCad → File → Board Setup → Net Classes; KiCad → net names ending in +/- or P/N.
- **Not yet.** Length and skew tuning (meanders) and pair-to-pair length matching; splitting a pair around an
  obstacle; a P/N swap with a via pair. `[diffpair] enabled = false` leaves pairs unrouted
  ([`DIFF_PAIRS_SKIPPED`](troubleshoot.md#diff_pairs_skipped)).

## Net priorities

A priority 1..3 (1 = routed first) comes from, strongest first:

1. an **`@N` marker** in the net name (`CLK@1`, `USB_D@1+` / `USB_D@1-`, `DQ@1_3`) — `@` followed by 1, 2 or
   3 and then a non-digit or the end; `DQ@13` is not a marker ([`MARKER_IGNORED`](troubleshoot.md#marker_ignored));
2. a **net class named `topor_p1`, `topor_p2` or `topor_p3`** (KiCad → File → Board Setup → Design Rules → Net Classes);
3. **`[nets] priority`** in `topor.toml` (`"CLK" = 1`, `"DQ*" = 2`; an exact name wins over a glob).

Nets in a power net class (or, while still in *Default*, matching `[nets] power_pattern`) get priority 2
when nothing else sets one ([`POWER_BY_NAME`](troubleshoot.md#power_by_name)). Both halves of a
differential pair get the higher priority ([`MARKER_PAIR`](troubleshoot.md#marker_pair)); sources that
disagree give [`MARKER_CONFLICT`](troubleshoot.md#marker_conflict). The engine routes priority 1 first and
gives it the cheapest search weight (and the highest via cost); nets without a priority are tier 3.

## Keyboard

Every dialog: **Enter** = the default button (Route / Accept / Continue / Close), **Esc** = Cancel / Reject /
Close, **Tab** follows the reading order. Mnemonics (Alt + letter): pre-flight **R**oute, **A**ccept,
**W**hole board, **B**etween, **T**ouching, respect **L**ocked, **K**eep partial, **S**ave, **H**elp,
**C**ancel; progress Set **l**imit, +**5** min, +**1**5 min, **C**ancel (Enter in the time-limit field = Set limit);
preview **A**ccept, **R**eject, **O**pen report folder; error Copy **d**etails, **O**pen report folder, **C**lose.

## Limitations

What 0.4.0 does not do, or does approximately. Approximations are always on the safe side: an obstacle is
never smaller than in KiCad, a connection is never assumed that KiCad would not make, a via topor is
unsure about is kept. KiCad's DRC of the result stays the judge.

### Topological core (the engine of this version)

- **Differential pairs** are routed coupled but not tuned: no meanders for length or skew, no pair-to-pair length
  matching, no P/N swap with vias (a connection whose pads swap sides is routed as two single tracks); the
  fan-out at pads can leave a skew of up to about a millimetre ([Differential pairs](#differential-pairs)).
- Two or more signal layers are needed; through vias only.
- Not every connection finishes legally on dense boards. Never drop draws them anyway (the 2-layer badge 222/n
  connections drawn, about 35 of them with violations; qmtech 400/426, about 50 with violations; measured headless,
  cut at 600 s): every violation is listed ([`VIOLATIONS`](troubleshoot.md#violations)) and needs a fix by hand,
  and there are many on these boards (hundreds, about half of them copper over a foreign pad or trace).
  `[optimize] allow_violations = false` leaves those connections open instead
  ([`UNROUTED`](troubleshoot.md#unrouted), drawn blue in the preview). Small changes elsewhere on the board can
  move the result by a few connections.
- Pour islands that the new copper cuts off are stitched afterwards (stitching vias, pad stubs, dog-bones for pour pads
  whose thermal spokes are all cut: `[planes] stitch_dogbone`), not prevented; a pad no dog-bone fits is warned by name.
- The settings of the classic router (`[iterations]`, `[ripup]`, the via cost keys, `[run] threads`, …) were removed
  in the CL cleanup (2026-11-09; list in [configuration.md](configuration.md#removed-keys)): an old `topor.toml`
  that still sets one gets [`CFG_REMOVED_KEY`](troubleshoot.md#cfg_removed_key) and the key is ignored. The
  `[factors]` weights, the `[optimize]` stable test and work caps take their place.

### Platform and board

- **Linux only** (x86_64, Ubuntu 24.04 tested); KiCad 10.0 only (older board files are refused with
  [`PCB_FORMAT_OLD`](troubleshoot.md#pcb_format_old)).
- **Layers.** The engine routes every copper layer whose role is `signal` or `mixed` and uses through vias
  only (no blind, buried or micro vias). Plane layers (`gnd` / `pwr` roles, defaults by copper count in
  [configuration.md](configuration.md#layers)) are not routed; through-hole pads reach them through their
  zone, and an SMD pad of a plane net gets a through via onto the plane at the cheapest free via site near
  the pad, inside the pad when `[vias] via_in_pad` is on (`[vias] plane_vias`, since 0.4.2). A pad with no site that close fails with *no via site within … of the
  terminal (plane pour)*. In the topological core a pour is a terminal of its net like a pad (`[planes]
  terminals`, default on): a pad too far for a stub is wired to its net's fill, ending where its path first
  reaches the fill (routing over a connected pour has no length), instead of to another pad of the net. Only
  fill connected to the rest of the net before the run counts; a cut-off island is never a stub or trace end. Plane pads near each other may share one plane via (sited where their stubs
  are shortest together) or end on an existing through via standing in the fill. A ball of a ball-grid
  footprint (BGA/PGA) shares only as a last resort, where no via of its own fits (`[planes] share_vias =
  "outside_bga"`, the default; the price is `bga_share_cost`, and each such via gets a warning); parts under
  a BGA share among themselves; `"never"` = one via per plane pad everywhere, `"always"` = balls share at
  the plain price too. The router finds the ball grids itself (a connected grid of at least 16 copper SMD
  pads of one footprint, pitch at most 1.5 mm) and notes each one in the run report ("BGA area REF: …");
  `[planes] bga_refs` corrects it by KiCad → footprint reference: `"U3"` makes U3 a BGA, `"-U4"` never. Only two-layer boards are benchmarked (eprom-to-kernal 27/27,
  wiccon-2023 62/62); 4+ layer boards route their signal layers but inner-layer quality is not tuned yet. Copper counts
  other than 2, 4, 6, 8 need roles in `[layers]` ([`LAYER_ROLES_NEEDED`](troubleshoot.md#layer_roles_needed)).
- **Groups.** The KiCad API does not expose group membership: grouped items are treated one by one, and
  selecting a group may not select its footprints for the scope (UNVERIFIED) — select the footprints
  themselves ([`GROUPS_UNAVAILABLE`](troubleshoot.md#groups_unavailable)).
  Grouping the new tracks into `topor` / `topor-partial` is attempted (UNVERIFIED on a live KiCad); if it
  fails the tracks are created ungrouped and the report says so.
- **Curved traces only.** Custom rules restricting track angle or segment length are refused
  ([`TRACK_ANGLE_RULE`](troubleshoot.md#track_angle_rule)); `[output] geometry = "segments"` approximates
  the arcs by straight segments. A 45° mode is planned (backlog).

### Settings not applied by the engine yet (0.5.0)

- **Net priorities** (`@N`, `topor_pN`, `[nets] priority`), **`[nets] do_not_touch`**, **`[nets] ignore_pads`**
  and **`[nets] pour_served`** are applied by the engine (0.5.0): priorities set the routing order and weight;
  do-not-touch nets are never routed and their copper stays a fixed obstacle (status `excluded` in the net
  table); ignored pads are neither terminals nor obstacles and their connections are listed as `ignored: pad
  outside board` (they are not counted in the connection total); `pour_served = true` makes the net's
  connections only pour connections, `false` routes it pad to pad although it has a pour.
- **Existing copper `smooth`**: the engine treats it as `fixed` and says so in the report.
- **Detour ratio**: the report's detour ratio is the routed length over the connection's topological ghost path
  (`toporlib/detour.py`). For a net with three or more pads (a tree) the report adds a second figure next to it,
  "tree nets (tree / MST of pads)": the net's whole drawn copper over the shortest spanning tree of its pads (a
  Steiner tree can be up to 13 % shorter, so about 0.87 is the best possible). A connection of a tree may end at
  another pad or branch of its net than the one it is named after, so its own ratio can look large while the tree is
  fine; the per-connection list still shows it, so a branch that really wanders stays visible. The DRC-feasible reference search (`[run] detour_reference`) and the pad exit stubs
  (`[search] exit_stubs`, `pad_bridge_max_mm`) of the classic router were removed in the CL cleanup; necking at
  pads is `[search] neck_to_pad` / `neck_max_mm` of the topological core (never below KiCad's minimum track width,
  KiCad → File → Board Setup → Design Rules → Constraints → Minimum track width, or a custom-rule `track_width`
  minimum).
- Keys marked *since 0.5.0* in [configuration.md](configuration.md) are written commented-out.

### While topor runs

- Cancel reacts within about a second in every phase (see [Progress and Cancel](#progress-and-cancel)).
- Do not edit the board while topor runs; Accept commits the result computed from the board as it was when you
  pressed Route (precisely: when you clicked **Topor: route**, when topor saved its copy of the board).
  This is checked, always (no setting): topor takes a fingerprint of the board (counts, track / via ids and
  positions, footprint references, positions and orientations) at the start and again right before it
  commits. If they differ nothing is committed and the run ends with
  [BOARD_CHANGED_DURING_RUN](troubleshoot.md#board_changed_during_run); undo your edits or run Topor again.

### Reading the board over the KiCad API (IPC): approximations and their safe direction

Measured on six snapshot boards (offline tests against KiCad's own polygons); the few corners that are
*not* on the safe side are marked and none of them occurs on those boards.

- **Copper graphics** (lines, arcs, circles, rectangles incl. corner radius, polygons) are polygonised by
  topor outward: the obstacle contains KiCad's shape and is at most 0.5 µm larger (holes of a filled polygon
  are ignored, i.e. filled). **Copper beziers** are grown by the board's max error on their concave side;
  if KiCad's DRC flattens beziers more coarsely than that, the difference is not covered (*not safe*,
  UNVERIFIED).
- **Hatched graphic fills** (KiCad 10): the API reports only filled / unfilled, so a hatched shape may
  arrive as its outline only (*not safe*, UNVERIFIED).
- **Copper text** becomes its bounding box grown by half the text size on every side (KiCad's own box
  misses descenders and accents by up to a third of the size): larger than the glyphs, never smaller.
  Footprint **fields** (reference / value) placed on a copper layer are not read (*not safe*; move them to
  silkscreen).
- **Zone fills** are taken exactly as KiCad filled them (the copy is refilled first). A zone that has no
  fill uses its outline as an obstacle and connects nothing.
- **Pour reach** (which pads and vias a filled zone connects) is decided by probe points strictly inside each
  pad and by the via centre. Where unsure it says "not reached" and routes a trace that KiCad might not
  need; KiCad's DRC (unconnected items) is the judge. Custom, trapezoid and chamfered pads are taken as their
  convex hull, so on a strongly concave pad a probe could lie outside the copper (possible over-reach, never
  seen on the test boards).
- **Pour pieces cut off by the new copper** (topological core, `[planes] stitch_islands`): after routing,
  topor estimates the refill (the copy's fill minus the new copper of other nets grown by the clearance,
  minus features thinner than the zone's minimum width, islands dropped or kept as KiCad → zone properties →
  Remove islands says). A piece of a pour net that is no longer joined to the rest of its pour gets
  stitching vias inside it (or a short stub from the pad), into the pour on another layer. The placement
  is deliberate: one straight or staggered (`stitch_lattice`) lattice of `stitch_pitch_x_mm` x
  `stitch_pitch_y_mm` for the whole board, from KiCad → Place → Grid Origin, on your KiCad via grid
  (`stitch_on_grid`: the pitch becomes the nearest multiple of the grid, named in the run log), so rows
  and columns line up across pieces. A piece that holds at least `[planes] stitch_min_vias` legal lattice
  points gets its vias on lattice points only (at most one per lattice cell of its area); a lattice point
  without room is left out, or with `stitch_nudge_mm` > 0 moved along the via grid by at most that much.
  A smaller piece gets `stitch_min_vias` at its extremities: its corners, the two ends of a strip, on the
  via grid. An extra stitching via never stands off the via grid: a piece whose only room lies between grid
  points gets fewer vias, and the report warns, naming the piece and the grid (a finer KiCad via grid, or
  more room in the pour, fixes it). Only a connection via (a pad stub, or the first via of a cut-off piece:
  its only connection) goes off the grid where no grid point fits, named in the report, as KiCad lets
  connection copper leave the grid. With `stitch_min_vias` = 1 a one-via
  piece gets its via near its pad, as before stitching vias. After the run's result is picked, islands KiCad
  would drop (`stitch_dropped`), pour parts behind necks thinner than `stitch_thin_mm` and, as an option, the
  whole pour area (`stitch_area`: vias on every legal lattice point of the board's pours, a pitch away from
  the vias and through-hole pads already there) get vias by the same rule, only where the pour is solid on another layer of the
  net and never under a BGA (`STITCH_VIAS`). The report lists each piece and each stitch, and the pieces it
  could not join. A kept island that holds no pad
  (KiCad: isolated copper, e.g. Remove islands = never) and that no stitching via reaches is joined to the
  nearest connected pad of its net by a short track (`[planes] join_islands`, default on). KiCad's DRC is the
  judge.
- **Pads** are exact; custom, trapezoid, chamfered and offset pads become the convex hull of KiCad's
  polygon (larger, never smaller).
- **Free vias**: KiCad's `free` flag is read from the saved board copy; a via whose flag cannot be read is
  treated as free, i.e. kept as a fixed obstacle and never ripped (unless `[run] rip_free_vias = true`).
- **Stitching vias** that no track end of their net touches are kept even when ripping
  (`[run] keep_unconnected_vias`, default true); a via a track only passes over is also kept. KiCad's own
  flag is set per via in KiCad → via Properties → Free (exact dialog wording UNVERIFIED, see the GUI checklist).
- **Net codes**: the API has none, so nets are numbered by their sorted names (only inside topor; your
  board keeps KiCad's numbering).
- **Keepouts** (rule areas) are applied on copper layers only; their arc edges are flattened outward.
- **Board outline**: segments, arcs and rectangles are exact; circles, beziers and polygons are flattened
  with their points on the curve, so a circular cut-out inside the board is up to the max error smaller
  (*not safe* by at most a few µm, far below any edge clearance).
- **Pad rotation** is taken from the pad's padstack angle (absolute, as KiCad's API reports it) —
  UNVERIFIED on a live KiCad until the GUI checklist ran.
- **Via sizes**: when KiCad has no via sizes set up ([`VIA_NOT_SET_UP`](troubleshoot.md#via_not_set_up)),
  topor uses `[vias] fallback_diameter_mm` / `[vias] fallback_drill_mm` (0.8 / 0.4 mm) for every net whose
  via size is KiCad's factory default. Smaller KiCad pre-defined vias are used where the class via does not
  fit ([Design rules and via sizes](#design-rules-and-via-sizes)); no other via size is placed.

**Not yet**: same-net T-junctions, via relaxation and per-layer costs
(0.5.0); free via placement and the 45° mode (backlog). Plugin calls that need a running KiCad are listed
as UNVERIFIED in [gui-test-checklist.md](gui-test-checklist.md) until that checklist has been run.

## License and warranty

topor is free software under the GNU General Public License, version 3 only
([LICENSE](../../LICENSE)). It is distributed in the hope that it will be useful, but **WITHOUT ANY
WARRANTY**; without even the implied warranty of **MERCHANTABILITY** or **FITNESS FOR A PARTICULAR PURPOSE**
(sections 15 and 16 of the license). The copper topor draws is not guaranteed to be correct, complete or
manufacturable: run KiCad's DRC and review the board yourself before you order it.
