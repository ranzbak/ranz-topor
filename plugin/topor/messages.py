"""Message catalogue (46 §1.1): every finding code has a default severity, a cause and a fix.

The fix names the KiCad place (``KiCad → ...`` menu path) or a ``topor.toml`` key (``section.key``, see
``schema.SETTINGS``); ``test_every_code_has_cause_and_fix`` enforces that for every code and that every code
emitted anywhere in ``plugin/`` and ``toporlib/`` is catalogued. ``render_troubleshoot`` produces the
per-code sections of ``docs/user/troubleshoot.md`` (``### <CODE>`` + cause + fix), so the guide cannot drift.

Findings built by the code carry a message with the concrete numbers / names; ``Msg.cause`` is the general
explanation and ``Msg.fix`` the general remedy (a finding may carry a more specific ``fix``).

Complexity: constant tables; ``render_troubleshoot`` O(#codes).
"""

from __future__ import annotations

from dataclasses import dataclass


@dataclass(frozen=True)
class Msg:
    severity: str  # default severity: "info" | "warning" | "error"
    cause: str
    fix: str


_CFG = "topor.toml (next to the .kicad_pro)"
#: the start of the engine's progress stage once the first plan exists (engine/src/topo/core.rs PLAN_READY_STAGE;
#: tests/plugin/test_engine_texts.py checks the copy)
PLAN_READY = "first plan ready, Accept will draw it"


#: What the time limit cut when it acted as hard (`hard`, or past run.timeout_overrun_s: one path, user
#: 2026-11-13), by the engine's limit report `cut` (run report time_limit.cut).
CUT_TEXT = {"plan": "the step that ran then was cut and the kept plan was drawn in full",
            "drawing": "the drawing was the step that ran then and was cut (TIME_DRAWING_CUT): the connections it had not drawn stay unrouted, a cut pour stitching leaves its work unfinished",
            "none": "it passed only after the steps it stops had ended: nothing was cut"}

MESSAGES: dict[str, Msg] = {
    # ---------------------------------------------------------------- configuration
    "CFG_CREATED": Msg("info",
        "There was no topor.toml in the project folder, so one was created with every setting at its default and a comment per key.",
        "Edit topor.toml in the project folder to change settings; the key reference is docs/user/configuration.md (e.g. run.timeout_s)."),
    "CFG_WRITE": Msg("warning",
        "topor.toml could not be created (folder not writable); the built-in defaults are used and no choice can be saved.",
        "Make the project folder writable (KiCad → File → Save As to a folder you own) or accept the built-in defaults."),
    "CFG_PARSE": Msg("warning",
        "topor.toml (the project's or the account-wide one, named in the finding) is not valid TOML, so the whole file is ignored and its keys keep the other file's value or the built-in default.",
        "Fix the syntax at the reported line, or delete topor.toml to get a fresh commented one on the next run (run.timeout_s is the first key)."),
    "CFG_VERSION": Msg("warning",
        "topor.toml carries a version this plugin does not read; keys may be misread.",
        "Set version = 1 at the top of topor.toml and check the keys (e.g. run.timeout_s) against docs/user/configuration.md."),
    "CFG_UNKNOWN_KEY": Msg("error",
        "topor.toml contains a section or key topor does not know (usually a typo); the run stops before routing, so a misspelt setting never runs silently with its default. The finding names the closest known key.",
        "Correct the spelling (the finding's 'did you mean'; docs/user/configuration.md lists every key, e.g. run.timeout_s), or remove the entry. A key removed on purpose gives CFG_REMOVED_KEY (a warning) instead."),
    "CFG_REMOVED_KEY": Msg("warning",
        "topor.toml sets a key that was removed (a setting the topological core never read, most of them from the classic router, or a drawing-side stand-in removed in M6, 2026-11-18); it is ignored.",
        "Delete the line from topor.toml; the finding names what takes its place, and docs/user/configuration.md lists the current keys (e.g. optimize.runs)."),
    "CFG_PINNED_OLD_DEFAULT": Msg("warning",
        "topor.toml has an option as an active line with a value that was the default in an older version; the value is kept (never changed silently) but the default has changed since.",
        "In the pre-flight dialog select the finding and tick Use the current default: Route then comments the line out (puts '# ' in front) and the run uses the current default. Or edit topor.toml by hand at the line the finding names (e.g. run.timeout_s); docs/user/configuration.md, section Pinned defaults, lists what changed."),
    "CFG_DEPRECATED_KEY": Msg("warning",
        "topor.toml sets a key that is deprecated; the key is ignored.",
        "In the pre-flight dialog select the finding and tick Use the current default: Route then comments the line out. Or delete the line the finding names by hand. docs/user/configuration.md, section Deprecated keys, says why and which key takes its place (e.g. optimize.stable_patience)."),
    "CFG_DEFAULT_RESTORED": Msg("info",
        "The pre-flight dialog's Use the current default commented a pinned line out of topor.toml; this run and the next ones use the current default.",
        "Nothing to do; to pin a value again, set the line in topor.toml (docs/user/configuration.md, e.g. run.timeout_s)."),
    "CFG_VALUE": Msg("warning",
        "A value in topor.toml has the wrong type or is outside its allowed range; the default is used instead.",
        "Correct the value named in the finding (allowed range is in docs/user/configuration.md, e.g. run.timeout_s) or use a layer role signal|mixed|gnd|pwr|jumper in [layers]."),
    "CFG_NOT_YET_AVAILABLE": Msg("warning",
        "topor.toml sets an option whose engine feature arrives in a later version (e.g. search.dangling_lead_mm, 0.5.0); this version does not pass it to the engine, so the run behaves as if the line were not there.",
        "Comment the line out until the version the finding names (e.g. search.dangling_lead_mm), or install that version; docs/user/configuration.md lists each option's version."),
    "CFG_WEIGHT_CONFLICT": Msg("warning",
        "topor.toml sets both optimize.short_weight and optimize.error_weights.short (one weight under two names) to different values; error_weights.short is used.",
        "Keep one of the two lines: optimize.error_weights.short (short_weight is its older name)."),
    "CFG_VALUE_BACKLOG": Msg("warning",
        "The value is planned but not implemented in this version; the default is used.",
        "Use the default for now, e.g. output.geometry = \"arcs\" or \"segments\"."),
    # ---------------------------------------------------------------- environment / engine
    "ENGINE_VERSION": Msg("error",
        "The routing engine installed in the plugin environment is not the version this plugin was shipped with.",
        "Reinstall the plugin with tools/build.sh (docs/user/install.md) and restart KiCad (File → Quit, then start KiCad again)."),
    "KICAD_CLI_MISSING": Msg("error",
        "kicad-cli, which topor uses for DRC and the preview, was not found.",
        "Install KiCad 10 with its command-line tools (KiCad → Help → About KiCad → Copy Version Info shows the install), or set the KICAD_CLI environment variable."),
    "PCB_FORMAT_OLD": Msg("error",
        "The board file is older than the KiCad 10 format; topor edits the file text and would silently skip items written in the old format.",
        "Open the board in KiCad 10 and save it (KiCad → File → Save), then run topor again."),
    "KICAD_API_CONNECT": Msg("error",
        "topor could not connect to KiCad over its IPC API (the API server is off, KiCad is still starting, or no board is open in the PCB Editor). The board was not changed.",
        "KiCad → Preferences → Plugins → tick Enable KiCad API, restart the PCB Editor with the board open, then press the Topor button again."),
    "REPORT_DIR_UNWRITABLE": Msg("error",
        "The run's report folder could not be created or written (read-only folder, full disk, or a file where the folder should be), so topor stopped before reading the board. The board was not changed.",
        "Point output.report_dir in topor.toml at a folder you can write (e.g. \"topor-reports\" inside the project folder), or fix the permissions / free disk space for the folder named in the message."),
    "RUN_ALREADY_RUNNING": Msg("error",
        "Topor is already running for this project (another KiCad window or an earlier run that has not ended), so this start was cancelled before it touched the board. One run per project avoids two routers writing to the same board.",
        "Finish or cancel the other run first (its progress window shows Accept / Cancel), then press the Topor button again. A crashed run frees the lock by itself. To allow parallel runs set run.single_instance = false in topor.toml."),
    "RUN_LOCK_UNAVAILABLE": Msg("warning",
        "The run lock file in the topor cache folder could not be created or locked (read-only folder or a file system without locks), so this run goes ahead without protection against a second start for the same project.",
        "Make the cache folder named in the message writable (or set TOPOR_REPORT_ROOT to a folder you own), or set run.single_instance = false in topor.toml to stop checking."),
    "KICAD_CLI_TIMEOUT": Msg("error",
        "A kicad-cli call (the DRC with zone refill, or the SVG export of the preview) did not finish within run.kicad_cli_timeout_s and was stopped. On a large board or a busy machine KiCad's own checks can take minutes. The board was not changed.",
        "Raise run.kicad_cli_timeout_s in topor.toml (seconds; 0 = no timeout), close other heavy programs, then run Topor again; if kicad-cli hangs even on a small board, run it by hand on a saved copy (docs/dev/debug.md)."),
    "BOARD_CHANGED_DURING_RUN": Msg("error",
        "The board was edited while Topor ran (items were added, deleted or moved), so the computed routes may no longer fit. Nothing was committed and the board is exactly as you left it.",
        "Undo your edits (KiCad → Edit → Undo) or run Topor again; do not edit the board while Topor runs."),
    "POST_COMMIT_STEP_FAILED": Msg("warning",
        "The routes were committed to the board, then a later step failed (zone refill, a KiCad cleanup / teardrop action, or writing the report); the routes stay on the board.",
        "Ctrl+Z (Edit → Undo) removes the routes; or keep them and do the failed step yourself: refill zones with B (KiCad → Edit → Fill All Zones), run KiCad → Tools → Cleanup Tracks & Vias, or check the report folder (output.report_dir)."),
    "ENGINE_BOARD_UNREADABLE": Msg("error",
        "The routing engine could not read this board: building its map of the board (one triangulation of every pad, via, rule area, copper graphic and the outline, on all layers at once) failed, so every connection would fail. Topor checks this right after reading the board and stopped before the pre-flight DRC and the settings dialog. The board was not changed. The message names the copper where it failed, with its layer, net and place.",
        "Look at the named copper (KiCad → Edit → Find by its footprint reference, or go to the coordinates): copper graphics, vias or rule areas whose outlines lie almost exactly on top of each other on different layers (e.g. a footprint's copper arcs and lines that meet end to end on two layers) are the usual cause. Move one by a few µm or merge the duplicates, save, and press the Topor button again. Please report the board (docs/dev/debug.md, TOPOR_DUMP_ENGINE_INPUT) so the engine can read it as it is."),
    "NOTHING_TO_DRAW": Msg("error",
        f"Accept came before the router had a first plan (before the topological search of any run had placed every connection), so there was nothing to draw: no copper was written and the board was not changed. From the first plan on (the progress dialog then says \"{PLAN_READY}\"), Accept draws the best plan so far, also during the layer assignment and rip-up that follow the search.",
        f"Route again and wait until the progress dialog says \"{PLAN_READY}\" (on a large board the topological search can take a minute or more), then press Accept; or let the time limit end the run (run.timeout_s: with timeout_mode = soft the layer assignment and rip-up stop at run.limit_grace_s past it and the plan so far is drawn)."),
    "ENGINE_FAILED": Msg("error",
        "All or most connections failed with the same routing-engine error (e.g. the board's projection could not be built), so this is not a normal run that happened to route nothing. No copper was written; the board was not changed.",
        "Read the engine message in the details; for a projection error look at the named copper as for ENGINE_BOARD_UNREADABLE (KiCad → Edit → Find by its footprint reference). Run again; if it recurs, file a bug with log.txt and result.json from the report folder (docs/dev/debug.md)."),
    "PROJECT_FILE_UNREADABLE": Msg("error",
        "The board's project file (.kicad_pro: Board Setup, net classes; or .kicad_dru: the custom rules) is there but could not be read or is not valid (truncated, not JSON, wrong encoding, no permission). Topor stopped right after reading the board, before the pre-flight DRC and the settings dialog: routing with fallback rules or without the custom rules would give copper KiCad's DRC rejects. The board was not changed.",
        "Open the board in KiCad and check KiCad → File → Board Setup (and → Design Rules → Custom Rules for the .kicad_dru), then save the board so KiCad writes the file again; or restore the named file from a backup or version control."),
    "COMPASS_FAILED": Msg("warning",
        "The compass (the run's map of where connections failed and DRC errors cluster, result.json \"compass\") could not be built. Routing, DRC and the preview are not affected; only that measurement is missing from the report.",
        "Nothing to change on the board. Please report it with log.txt and result.json from the report folder (docs/dev/debug.md); output.compass_join_mm and output.compass_join_nets set how the compass joins spots."),
    "INTERNAL": Msg("error",
        "An unexpected internal error stopped the run. The board was not changed.",
        "Run again; if it recurs, file a bug with log.txt and result.json from the report folder (Open report folder in the dialog) and a copy of the project folder saved with KiCad → File → Save (docs/dev/debug.md)."),
    # ---------------------------------------------------------------- stackup
    "LAYER_ROLES_NEEDED": Msg("error",
        "The board has a copper-layer count with no default stackup (not 2, 4, 6 or 8) and no role is set for some layer.",
        "Set each layer's role in topor.toml [layers], e.g. In1.Cu = \"gnd\", or set layer types in KiCad → File → Board Setup → Board Editor Layers."),
    "PLANE_NO_ZONE": Msg("warning",
        "A layer whose role is a plane (gnd, pwr, or a KiCad power layer) has no filled zone on a matching net, so plane connections cannot be served by the pour.",
        "Add a zone on that layer with a ground/power net covering the board outline (KiCad → Place → Add Filled Zone), then refill zones (KiCad → Edit → Fill All Zones, B), or change the role in topor.toml [layers]."),
    "LAYER_TYPES": Msg("warning",
        "A layer role set in topor.toml [layers] contradicts the layer type KiCad has for that layer (e.g. KiCad says power, topor.toml says signal); the topor.toml role wins.",
        "Make them agree: change the type in KiCad → File → Board Setup → Board Editor Layers, or the role in topor.toml [layers]."),
    # ---------------------------------------------------------------- vias
    "VIA_NOT_SET_UP": Msg("warning",
        "KiCad has no via sizes set up (no pre-defined via, and every net class via is KiCad's factory 0.8 / 0.4 mm), so every net with that via is routed with vias.fallback_diameter_mm / vias.fallback_drill_mm (0.8 / 0.4 mm by default) and, where space requires, the smaller pre-defined vias of the board (none here, since the board has no pre-defined via).",
        "Set the via size and hole of the net classes in KiCad → File → Board Setup → Design Rules → Net Classes (topor routes each net with its net class via), or set vias.fallback_diameter_mm and vias.fallback_drill_mm. A via in KiCad → File → Board Setup → Design Rules → Pre-defined Sizes → Vias also clears this finding: topor routes with the net class via and uses the smaller pre-defined vias where space requires."),
    "DRILL_OUTSIDE_FILTER": Msg("warning",
        "A via drill that the board uses is not in the fab drill filter, so the router could place a drill your fab filter forbids.",
        "Add the drill to vias.allowed_drills_mm (accepting the finding does it) or change the via sizes in KiCad → File → Board Setup → Design Rules → Pre-defined Sizes → Vias."),
    "VIA_IN_PAD_UNPROTECTED": Msg("warning",
        "vias.via_in_pad is on but KiCad's via protection is not filled and capped, so vias in pads risk solder wicking and voids.",
        "Set filling and capping in KiCad → File → Board Setup → Board Stackup → Board Finish → Via protection, or turn vias.via_in_pad off."),
    # ---------------------------------------------------------------- nets and pads
    "POWER_BY_NAME": Msg("info",
        "Nets still in the Default netclass whose name matches nets.power_pattern are treated as power nets.",
        "Put them in a power netclass (KiCad → File → Board Setup → Design Rules → Net Classes) or adjust nets.power_pattern."),
    "MARKER_IGNORED": Msg("warning",
        "An @N priority marker in a net name could not be used (out of range or on a net that is not routed); it is ignored.",
        "Use @1, @2 or @3 in the net name (KiCad → Schematic → net label) or set nets.priority."),
    "MARKER_CONFLICT": Msg("warning",
        "The @N marker in the net name disagrees with the topor_pN netclass or with nets.priority; the stronger source wins: the @N marker, then the topor_pN netclass, then nets.priority.",
        "Remove one source: edit the net label or KiCad → File → Board Setup → Design Rules → Net Classes, or nets.priority."),
    "MARKER_PAIR": Msg("warning",
        "The two halves of a differential pair carry different @N markers; the lower number is used for both.",
        "Give both nets the same marker (KiCad → Schematic → net label) or set nets.priority."),
    "PAD_OUTSIDE_BOARD": Msg("warning",
        "A pad's centre lies outside the Edge.Cuts outline, so no route can reach it.",
        "Move the footprint inside the outline (KiCad → Edit → Properties), or accept the finding to add the pad to nets.ignore_pads."),
    "DO_NOT_TOUCH": Msg("warning",
        "nets.do_not_touch lists nets whose copper is fixed; or one of its patterns matches no net on this board.",
        "Check the pattern spelling in nets.do_not_touch against the net names (KiCad → View → Panels → Net Inspector lists them)."),
    # ---------------------------------------------------------------- rules
    "TRACK_ANGLE_RULE": Msg("error",
        "A custom rule restricts track angle or segment length; topor routes curved traces and cannot honour it, so the result would violate your rule.",
        "Remove or scope the rule in KiCad → File → Board Setup → Design Rules → Custom Rules, or route that area by hand."),
    "EDGE_CLEARANCE_ZERO": Msg("warning",
        "The board's copper-to-edge clearance is 0 (KiCad: no minimum), which most fabs do not accept. By default ([rules] edge_clearance_zero = \"zone_clearance\") topor keeps the biggest clearance of the board's copper pours from the board edge instead; \"pours\" keeps the distance the filled pours keep, \"board\" uses 0 as KiCad does (copper may reach the Edge.Cuts line's centre: KiCad's DRC ignores the line width). The finding names the value used. KiCad's DRC still checks 0.",
        "Set the value your fab needs in KiCad → File → Board Setup → Design Rules → Constraints → Copper to edge clearance (or with a custom edge_clearance rule) and save the board."),
    "RULE_FALLBACK": Msg("warning",
        "A design rule the router needs is not set in the board's KiCad configuration (a key missing from the .kicad_pro, e.g. a project written by an older KiCad or by a script, or no .kicad_pro at all; or a net class Default without a track width / via size), so topor used a fallback: the JLCPCB 1 oz value, raised to KiCad's own value for the missing setting where that is stricter. A value outside the range KiCad accepts on load (e.g. Maximum allowed deviation 0) is replaced, as KiCad itself replaces it when it opens the board, by KiCad's built-in default, which its DRC then uses; it is listed here too. Values the board does set inside that range are always used as they are, a 0 included.",
        "Set each named value in KiCad → File → Board Setup → Design Rules → Constraints (or → Net Classes → Default) and save the board; KiCad then writes it to the .kicad_pro and the finding goes away. The fallback table is in docs/user/operate.md, Design rules."),
    "CUSTOM_RULES": Msg("info",
        "The board's custom design rules (.kicad_dru) were read: each rule that restricts routing is applied as a per-net value, a board-wide edge / hole clearance, a clearance region (courtyard / rule area) or a pad clearance; the line names each rule and how it is used. Rules for silkscreen, courtyards, mask, zone fills and rules with severity ignore do not change the routing.",
        "Nothing to do; to change a rule edit it in KiCad → File → Board Setup → Design Rules → Custom Rules (docs/user/operate.md, Custom design rules)."),
    "CUSTOM_RULE_LIMITED": Msg("warning",
        "A custom rule could not be used exactly: its condition depends on the other item or uses a function topor does not evaluate (its value is then applied only where it is stricter, never where it is looser), its values differ per layer where topor has one width / clearance per net, a value below the fab profile's minimum was raised to it (a note starting with \"floor:\", only with the opt-in [rules] fab_profile = \"jlcpcb_1oz\"; the default \"board\" uses custom values as given), or the constraint is not honoured at all (e.g. length, via_count).",
        "Check the named rules after routing with KiCad → Inspect → Design Rules Checker; simplify the condition (A.NetClass, A.NetName, A.intersectsCourtyard('REF'), A.intersectsArea('name'), A.Pad_Type) or route that part by hand. See docs/user/operate.md, Custom design rules."),
    "LOCKED_COPPER": Msg("info",
        "Locked tracks or vias exist; with run.respect_locked on they are fixed obstacles, with it off topor may rip or smooth them.",
        "Set run.respect_locked, or unlock items in KiCad → Edit → Unlock Selected."),
    "DANGLING_ENDS": Msg("info",
        "Existing tracks end at nothing (dead ends); topor continues them along their direction, keeps them as fixed points or drops them (search.dangling_ends).",
        "Set search.dangling_ends to continue, fixed or drop, or tidy them first in KiCad → Inspect → Design Rules Checker."),
    "PREEXISTING_DRC": Msg("info",
        "KiCad DRC already reports violations or unconnected items on the board before routing; they are listed as pre-existing.",
        "Nothing to do, or fix them first (KiCad → Inspect → Design Rules Checker); run.fail_on_preexisting = true turns this into an error."),
    "SCOPE_EMPTY": Msg("warning",
        "There is no connection to route in the chosen scope.",
        "Select other footprints in the PCB editor, change run.scope_mode, or check that nets are assigned (KiCad → Tools → Update PCB from Schematic)."),
    "NON_DEFAULTS": Msg("info",
        "Some topor.toml settings differ from the defaults; listed so a result can be reproduced.",
        "Nothing to do; revert a key in topor.toml (e.g. run.timeout_s) to its default to remove it from this list."),
    "DEFAULTS_USED": Msg("info",
        "Some values were not set in KiCad, so topor's built-in defaults were used (e.g. the default track width for nets without a netclass, existing copper or setting).",
        "Set the values in KiCad → File → Board Setup → Design Rules → Net Classes / Pre-defined Sizes."),
    "GROUPS_UNAVAILABLE": Msg("info",
        "The board contains groups; the KiCad API does not expose group membership, so grouped items are treated one by one and new tracks are not grouped.",
        "Select the footprints themselves, or ungroup first (KiCad → Edit → Ungroup)."),
    # ---------------------------------------------------------------- run
    "NOTHING_TO_ROUTE": Msg("info",
        "Every connection in scope is already made (pads, tracks, vias and the pours' fill, as KiCad's connectivity has them), so there is nothing to route: on a whole-board run the board is fully connected; when a selection was routed, the connections of the selection are (the rest of the board was not checked). Topor stopped right after reading the board, before building its map of the board and before any routing; no copper was written and the board was not changed.",
        "Nothing to do. To route the board again from scratch, choose Rip up and re-route in the Options (run.existing_copper = \"rip\") or select the footprints whose connections to re-route; to check the connectivity, run KiCad's DRC (KiCad → Inspect → Design Rules Checker: no unconnected items)."),
    "NOTHING_ROUTED": Msg("warning",
        "The router produced no copper.",
        "See the connection reasons in the report; relax a setting (run.timeout_s, optimize.rounds) or route by hand."),
    "PREVIEW_FAILED": Msg("warning",
        "The preview image could not be rendered; the DRC numbers in the summary are still valid.",
        "Check kicad-cli in KiCad → Help → About KiCad and the log in the report folder."),
    # ---------------------------------------------------------------- after routing (postrun.py) and pre-flight
    "DIFF_PAIRS_SKIPPED": Msg("warning",
        "Differential pairs (two nets whose names end in +/- or P/N, KiCad's rule) are not routed because diff-pair routing is switched off ([diffpair] enabled = false), or their pair connection could not be routed; their connections stay unrouted.",
        "Set [diffpair] enabled = true in topor.toml to route them as coupled pairs, or route them by hand with KiCad's differential-pair router (KiCad → Route → Differential Pair, hotkey 6). To keep topor off them completely, list them in nets.do_not_touch."),
    "DIFF_PAIRS": Msg("info",
        "Differential pairs were routed as coupled pairs: two tracks at the pair gap from a fan-out stub at each pad pair. Each line gives one pair connection: the lengths of P and N, their skew, the share coupled at the gap, the uncoupled length at each end and the vias. KiCad's DRC checks pairs only against custom rules (diff_pair_gap, diff_pair_uncoupled, skew); without them these numbers are information.",
        "Check the pairs in the preview. To make KiCad's DRC hold them to limits, add custom rules in KiCad → File → Board Setup → Design Rules → Custom Rules (diff_pair_uncoupled, skew within_diff_pairs); topor then prices uncoupled length and skew more steeply past those limits. Tune skew by hand with KiCad's skew tuner (topor does not meander yet)."),
    "UNROUTED": Msg("warning",
        "Some connections could not be finished; the report's Connections table names each one with its reason (no room for a via, no room at the clearance when the trace was drawn, ...). The open connections are drawn blue in preview.png.",
        "Route the remaining connections by hand (KiCad → Inspect → Design Rules Checker lists them as unconnected items), or make room: smaller vias in KiCad → File → Board Setup → Design Rules → Net Classes, fewer obstacles, or another layer; then run topor again with run.existing_copper = \"fixed\" to keep the result."),
    "CONNECTION_WIDTH": Msg("warning",
        "A trace would run so close past a pad or via of its own net that the copper between them gets thinner than KiCad's minimum connection width, so the trace was not drawn.",
        "Route these connections by hand, or check the minimum in KiCad → File → Board Setup → Design Rules → Constraints → Minimum connection width."),
    "POUR_ISLANDS": Msg("warning",
        "The new copper cuts pieces of a copper pour off from the rest of the pour, and topor found no place for a stitching via, pad stub or dog-bone to join them back (a pour pad whose thermal spokes are all cut is named with the nets around it); after a zone refill KiCad either removes those pieces or lists them as unconnected.",
        "Refill the zones (KiCad → Edit → Fill All Zones, B), look at the listed places and add a via by hand (KiCad → Place → Via) or move a trace; planes.stitch_islands controls topor's own stitching."),
    "POUR_UNJOINED": Msg("warning",
        "KiCad's DRC of the routed copy, after a zone refill, reports pieces of a copper pour cut off from the rest of the pour, or pads / vias that the pour no longer reaches. In preview.png such a pad has a blue ring; a cut-off piece is only counted in the legend (KiCad gives no position for it).",
        "Refill the zones (KiCad → Edit → Fill All Zones, B), run KiCad → Inspect → Design Rules Checker to see each one, then add a stitching via (KiCad → Place → Via) or move the trace that cuts the pour; planes.stitch_islands lets topor stitch what it can."),
    "POUR_STITCHED": Msg("info",
        "The new copper cut pieces off a copper pour; topor joined them back with stitching vias inside the pieces, short stubs from their pads, or dog-bones (a stub along the pad's axis to a via) for pour pads whose thermal spokes were all cut (each one is listed).",
        "Nothing to do; check them after a zone refill (KiCad → Edit → Fill All Zones, B). planes.stitch_islands = false only reports the pieces."),
    "STITCH_VIAS": Msg("info",
        "topor added stitching vias between the copper pours of a net on two layers, before the zone refill: in islands KiCad would otherwise remove (planes.stitch_dropped), in parts of a pour joined to the rest only by a thin neck (planes.stitch_thin_mm), and with planes.stitch_area on a regular grid (planes.stitch_pitch_x_mm / stitch_pitch_y_mm from the board's grid origin). Each piece and its vias are listed.",
        "Nothing to do; check them after a zone refill (KiCad → Edit → Fill All Zones, B). Set the spacing with planes.stitch_pitch_x_mm / stitch_pitch_y_mm and the pattern with planes.stitch_lattice (straight or staggered) and the grid origin with KiCad → Place → Grid Origin; the vias stand on your KiCad via grid (View → Grid Properties; planes.stitch_on_grid = false = off the grid); planes.stitch_dropped = false and planes.stitch_thin_mm = 0 switch the stitching off."),
    "STITCH_OFF_GRID": Msg("warning",
        "A stitching connection via (a pad stub, a dog-bone of a pour pad whose thermal spokes are all cut, or the first via of a pour piece the new copper cut off: its only connection) stands off your KiCad via grid, because no legal point of the grid fits there. Connection copper may leave the grid, as in KiCad; extra stitching vias never do.",
        "Nothing to do if the place is fine; otherwise move the via by hand (KiCad → Edit → Properties) or use a finer via grid (KiCad → View → Grid Properties); planes.stitch_on_grid = false switches the grid off for the stitching vias."),
    "STITCH_VIAS_SHORT": Msg("warning",
        "A pour piece got fewer stitching vias than wanted (planes.stitch_min_vias, and one per stitch_pitch_x_mm x stitch_pitch_y_mm of area), for the reason named on its line: too few legal lattice or via-grid points, or no room without breaking a clearance.",
        "Check the piece after a zone refill (KiCad → Edit → Fill All Zones, B) and add a via by hand (KiCad → Place → Via) if it needs one; planes.stitch_min_vias, planes.stitch_nudge_mm (move a blocked lattice point along the grid) and a finer via grid (KiCad → View → Grid Properties) give it more."),
    "PLANE_PAD_SIGNAL": Msg("info",
        "A pad of a plane net (a net whose pour is on a plane layer) had no room for a short stub and via into its pour, so it is joined by an ordinary trace instead: to its net's connected pour fill where its path first reaches it (planes.terminals, the default), or to another pad of its net where the pour has no filled copper to end on.",
        "Nothing to do if the trace is acceptable; otherwise make room next to the pad or allow vias in pads (vias.via_in_pad)."),
    "PLANE_VIA_OUTSIDE_POUR": Msg("warning",
        "A via that should drop a pad onto its plane ended outside the filled copper of that plane, so it does not connect there.",
        "Refill the zones (KiCad → Edit → Fill All Zones, B) and check the via; move it into the pour by hand or enlarge the zone (KiCad → zone properties)."),
    "VIA_SQUEEZE": Msg("warning",
        "Some vias stand in a narrow pass: less room than half a via diameter is left next to them (the via_squeeze social factor). They pass KiCad's DRC but leave little room for later edits.",
        "Accept them, or raise the price of narrow passes with factors.weight via_squeeze (topor.toml [factors] weight = { via_squeeze = 10 }) and route again; factors.report via_squeeze = \"off\" hides the list."),
    "NECKED": Msg("info",
        "Some traces leave their pad narrower than the net's track width (necking) because the full width does not fit out of the pad; the rest of the trace keeps its width. A trace that needs the neck at both ends is necked along its whole length (it never gets wider again after a neck); on a supply-width net that limits its current to the neck's.",
        "Accept them, or forbid it with search.neck_to_pad = false; the narrowest allowed width is KiCad → File → Board Setup → Design Rules → Constraints → Minimum track width."),
    "IGNORED_RULE": Msg("warning",
        "Some copper breaks a KiCad check whose severity is set to ignore; topor prices such places (the ignored_rule social factor) instead of forbidding them, as KiCad's own DRC would not complain.",
        "Set the check's severity in KiCad → File → Board Setup → Design Rules → Violation Severity to error to make topor keep away from it, or raise factors.weight ignored_rule."),
    "VIOLATIONS": Msg("warning",
        "Never drop: some connections had no legal geometry when drawn (a gap too narrow, no free site for a via, a crossing that cannot be layered, a branch meeting its trace on another layer); topor kept them and wrote them on their best geometry, so the copper breaks a rule there. Each violation is listed with its place, type (clearance, short, hole_clearance, edge_clearance, connection_width) and cause; KiCad's DRC shows the same places. The summary groups them by origin: at a pad exit (a neighbour pin of the connection's own part: the trace does not get out of its pad at full width; pad exits and necking are planned in a later version), from a via without a legal site, at a crossing with another net, against other routed copper in a narrow passage, or against other pads, holes or the board edge.",
        "Fix each listed place by hand (move the trace or via, or a part), or give the router more room or time (run.timeout_s, [optimize] runs) and route again. [optimize] allow_violations = false writes legal copper only (those connections stay unrouted)."),
    "TIME_BUDGET_HIT": Msg("warning",
        "A time bound stopped the topological core before its routes were stable ([optimize] loop_stable_window / stable_gain_pct); the result is the best so far and may differ between runs and machines. The time limit counts optimizing time only (the initial routing and the TopoR loop of every run; run.timeout_scope = optimizing, the default): the final drawing after it is not counted, so the router time is the limit plus that drawing (the summary prints both). The stop reason says which bound: timeout_wall (the optimizing time limit on the wall clock), timeout_cpu (the optimizing time limit in CPU seconds summed over all threads, run.timeout_clock = cpu), or loop_time_share (the time limit was NOT reached: [optimize] loop_time_share, set below its default 1.0, ended the TopoR loop at that share of the time left when it began).",
        "Raise run.timeout_s (0 = no limit; Accept and Cancel always work; run.timeout_clock chooses wall or cpu seconds) and route again, or add time while the router runs (progress dialog: +5 min / +15 min or a new Time limit; the loop's share follows the new limit), or lower [optimize] runs (best of N runs share the threads); with stop reason loop_time_share raise [optimize] loop_time_share (1.0, the default, = the loop runs to the limit)."),
    "ERBS_FALLBACK": Msg("warning",
        "[drawing] realise = \"erbs\" (the default) did not draw every trace from its extended rubber band. All bands are checked together: a band that breaks a rule against a pad, via, hole, the board edge or existing copper is rejected (static); where two bands conflict, one is kept by [drawing] erbs_conflict_keep (tier = the higher priority tier first, then the most bands) and the other is rejected (predicted: an over-full place of the plan; gap: a model gap of the bands). A band can also be missing (no path to its end, the time limit, a branch ending on its trunk). Those traces were drawn the sequential way instead, around the kept bands, so one rejected band never pushes another one out. The finding counts them per reason and names the first wires; the result is valid, but those traces do not have the band's shape.",
        "Accept the result, or route again with drawing.realise = \"sequential\" (topor.toml [drawing] realise) for one drawing method throughout; try drawing.erbs_conflict_keep = \"count\" to keep the most bands regardless of priority; report the board and the listed wires if many are rejected."),
    "ERBS_LONG": Msg("warning",
        "[drawing] realise = \"erbs\": some extended rubber bands were longer than their band by more than [drawing] erbs_margin. Such a band is priced by its length factor (length x (1 + erbs_length_weight x (length / band - 1)^2), graded, no cutoff) and a sequential run of the trace was drawn to compare: the cheaper one was drawn (the sequential run's length counts erbs_margin more, for the room the band keeps for the others). The finding counts both outcomes and names the longest bands with their factor; a band many times its band's length means a wrong topology class in the band (report the board).",
        "Accept the result, or route again with drawing.realise = \"sequential\"; raise [drawing] erbs_length_weight to replace long bands sooner, lower it (0 = no length price) to keep them."),
    "ERBS_TIMEOUT": Msg("warning",
        "[drawing] realise = \"erbs\" ran out of time: before every trace had its extended rubber band the run's time limit passed (timeout_mode = hard), or with the soft limit run.drawing_grace_s past it (default 300 s) or the overrun cap run.timeout_overrun_s, or you pressed Accept; the rest were drawn the sequential way. The bands cost time on large boards (several seconds to minutes per layer).",
        "Raise run.drawing_grace_s (soft limit; negative = no bound) or run.timeout_s and route again, or use drawing.realise = \"sequential\" (topor.toml [drawing] realise) on large boards."),
    "TIME_LIMIT_WAIT": Msg("warning",
        "The time limit (run.timeout_s) was reached during a step, and the finding says how long that step ran past it and why. The step is the whole step the limit lets finish, not one progress stage: the initial routing (plane stubs, projection, topological search, layer assignment and rip-up), the TopoR loop, or, with run.timeout_scope = all (the default counts optimizing time only, the final drawing is off the clock), the drawing (the traces, the pour stitching). With timeout_mode = soft (the default) the run waited for it: the TopoR loop is bounded by run.limit_grace_s (default 30 s; when it ran out the loop stopped at its next check, between rerouted connections, layer re-optimisations, label moves or crossing passes, the cycle it was in was dropped and the best variant kept so far was drawn), the drawing's optional passes by run.drawing_grace_s (default 300 s; the straightening, the fuse, the octilinear polish and, with ERBS, the rubber bands stop, every wire is still drawn and the pour stitching finishes), the initial routing runs to its end. With timeout_mode = hard (or the soft limit past its overrun cap run.timeout_overrun_s) the finding says the step was cut at its next check (TIME_DRAWING_CUT when it was the drawing), or that it had no stop check left. When the step finished within its bound, nothing was lost.",
        "Raise run.limit_grace_s to let a longer TopoR loop cycle finish, or run.drawing_grace_s to let the drawing's optional passes (ERBS) finish (any negative value = no bound), or run.timeout_s so the limit falls after the step; lower them for a shorter wait (0 = stop at the next check); in the KiCad dialog Cancel stops at once."),
    "TIME_OVERRUN_CAP": Msg("warning",
        "The soft time limit (run.timeout_mode = soft) let the step that ran go on past run.timeout_s, until the overrun cap run.timeout_overrun_s (on the same clock); then the run acted as with the hard limit: the step that ran was cut and the kept plan (the best variant so far, or the initial plan) was drawn in full; when the drawing itself was the step that ran, the drawing was cut there (TIME_DRAWING_CUT). A cut initial routing or drawing leaves connections unrouted, a cut TopoR loop cycle is not kept; a cap that passed only after those steps had ended cut nothing. The warning says which. By default the cap is equal to run.timeout_s in headless runs (harness, MCP, scripts and direct engine calls: about twice the limit plus the drawing of one plan, plus the time a step takes to see the stop, measurements outside the limit and more drawings with runs > 1; operate.md) and off in the KiCad dialog, where Accept stops a run.",
        "Raise run.timeout_overrun_s (seconds past the limit; 0 or \"none\" = no cap) or run.timeout_s and route again, or lower [optimize] runs; in the KiCad dialog leave the cap off (auto) and press Accept when the overrun is too long."),
    "TIME_DRAWING_CUT": Msg("warning",
        "The time limit acted as hard (run.timeout_mode = hard, or the soft limit past its overrun cap run.timeout_overrun_s) while a drawing it counts ran: the final drawing with run.timeout_scope = all (the default, optimizing, keeps the final drawing off the clock: it is never cut). The drawing had begun before the limit and ran past it, so the limit cut it there. The board is drawn only in part: the connections the drawing had not reached stay unrouted (reason \"time limit reached before this connection was drawn\"), a cut pour stitching leaves pour pieces apart (open in KiCad's DRC). The warning says how many connections were drawn. A limit that acted as hard before the drawing began never cuts it (the kept plan is drawn in full). With [optimize] loop = \"topor\" and timeout_scope = all the loop may use loop_time_share of the time left, so on a large board the drawing can start before the limit and still run past it.",
        "For a complete board use run.timeout_scope = optimizing (the default: the final drawing is not counted and never cut) or run.timeout_mode = soft (the drawing runs to its end) or a longer run.timeout_s (or run.timeout_overrun_s past the soft limit); then route again."),
    "DRAW_BOUND": Msg("warning",
        "The final drawing (which the time limit does not count, run.timeout_scope = optimizing) ran past run.timeout_s + run.drawing_grace_s (timeout_mode = soft), measured from the start of the run. From then on its optional passes were skipped: the straightening, ERBS (the wires not yet banded are drawn the sequential way), the fuse and the octilinear polish. Every wire is still drawn and the pour stitching always finishes (never drop), so the board is complete and legal, but it has more bends and less fusing than a longer bound gives.",
        "Raise run.drawing_grace_s (default 300 s; a negative value = no bound) and route again, or accept the result as it is; a faster machine or fewer connections need no change."),
    "DRC_NEW_VIOLATIONS": Msg("warning",
        "KiCad's DRC of the routed copy finds rule violations in the new copper that the board did not have before (clearance, short, hole clearance, edge clearance, ...). The finding counts them by type and names the first places with their nets and position. The result can still be accepted: the violations then stay on the board until you fix them.",
        "After Accept, run KiCad → Inspect → Design Rules Checker to see each one; fix them by hand or route again (Reject, then give the router more room or time: run.timeout_s, [optimize] runs)."),
    "RULES_MISMATCH": Msg("error",
        "Self-check after routing: KiCad's DRC requires a larger clearance between two nets than the clearance topor gave the router for them. topor read the design rules wrong, so the whole result was routed to the wrong rule; nothing is applied to the board. The finding names the nets and both values.",
        "Please report this at https://github.com/ranzbak/ranz-topor/issues with the report folder (report.md, drc.json, log.txt); meanwhile check the net classes and custom rules in KiCad → File → Board Setup → Design Rules."),
    "DRC_WITHOUT_PROJECT": Msg("error",
        "Self-check after routing: the copy of the routed board that KiCad's DRC checked did not carry the board's project file (.kicad_pro / .kicad_dru), so KiCad judged it with its built-in default rules and the DRC numbers cannot be used. This is not a problem of the design rules (it is not RULES_MISMATCH); nothing is applied to the board. Usual cause: the temporary folder of the run was deleted or written to by another process while the run was going.",
        "Route again (KiCad → File → Save keeps the project file next to the board). If it repeats, check that nothing deletes or fills the folder named in the report's log.txt (the run's temporary folder) and that the disk is not full; then report it at https://github.com/ranzbak/ranz-topor/issues with the report folder."),
    "KEEPOUT_PAD": Msg("warning",
        "A pad of a net that needs routing lies inside a rule area that forbids tracks on every copper layer of the pad, so no trace can reach it.",
        "Move the pad's footprint or change the rule area in KiCad (select the rule area → Properties: untick Tracks), or route that connection by hand."),
    "ZONE_FILLS_SKIPPED": Msg("warning",
        "Accept could not write the zone fills that KiCad's filler made for the routed result (run.commit_fills): the refilled copy is missing, it was judged for other items than the ones committed, or a zone of the copy is not on the board. The routes are on the board, but the pours in the zones are the ones from before the run, so the pours (and KiCad's DRC / unconnected counts, with 'Refill all zones before performing DRC' off) do not show the new copper yet.",
        "Refill the zones: KiCad → Edit → Fill All Zones (B). The report folder's log.txt names which case it was."),
    "CLEANUP_SKIPPED_PARTIAL": Msg("info",
        "KiCad cleanup / teardrops were skipped because the result has partial routes.",
        "Finish the partial connections by hand, then run KiCad → Tools → Cleanup Tracks & Vias yourself (run.kicad_cleanup)."),
}


#: pour-pad-join r2: NOTHING_TO_ROUTE's subject per scope mode (``ScopePlan.mode``): a whole-board run may say the board
#: is fully connected, a selection only that its own connections are
_NTR_SCOPE = {
    "whole": "The board is already fully connected: every connection is made",
    "between": "Every connection of the selection (scope mode 'between': between the selected footprints) is already made",
    "touching": "Every connection of the selection (scope mode 'touching': of the selected footprints' pads) is already "
                "made",
}
_NTR_HOW = " (pads, tracks, vias and the pours' fill, as KiCad's connectivity has them), so there is nothing to route"


def nothing_to_route_cause(mode: str) -> str:
    """NOTHING_TO_ROUTE's cause for the run's scope mode (whole | between | touching; any other value reads as a
    selection of that mode). O(1)."""
    head = _NTR_SCOPE.get(mode) or f"Every connection of the selection (scope mode '{mode}') is already made"
    rest = "" if mode == "whole" else "; the rest of the board was not checked"
    tail = MESSAGES["NOTHING_TO_ROUTE"].cause.split(" Topor stopped", 1)[1]
    return f"{head}{_NTR_HOW}{rest}. Topor stopped{tail}"


def fix_for(code: str) -> str:
    """Catalogue fix of `code`, or "" when unknown. O(1)."""
    m = MESSAGES.get(code)
    return m.fix if m else ""


def render_troubleshoot() -> str:
    """The per-code part of docs/user/troubleshoot.md: ``### CODE``, severity, cause, fix. O(#codes)."""
    out = []
    for code in sorted(MESSAGES):
        m = MESSAGES[code]
        out.append(f"### {code}\n\n*Severity: {m.severity}.*\n\n**Cause.** {m.cause}\n\n**Fix.** {m.fix}\n")
    return "\n".join(out)
