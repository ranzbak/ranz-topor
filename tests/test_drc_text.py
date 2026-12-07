"""B3 (code-health 2026-12-07): one reader for KiCad's DRC text. KiCad shows a net unescaped in its DRC text
("[D out/in]") while the board file, the engine model and result.json keep the escaped form ("D out{slash}in");
"[<no net>]" names no net. The plugin's self-check (postrun), the compass and the MCP server read it alike.
B2: a DRC position in nm is rounded the same way everywhere (toporlib.units.mm_to_nm)."""
import sys
from pathlib import Path

from toporlib import compass, drc, units

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "plugin"))
from topor import postrun  # noqa: E402

ESC, SHOWN = "D out{slash}in", "D out/in"


def test_nets_of_reads_shown_names_and_skips_no_net():
    assert drc.nets_of(f"Track [{SHOWN}] on F.Cu, length 1 mm") == [SHOWN]
    assert drc.nets_of("Pad 15 [<no net>] of U2") == [] and drc.nets_of("Zone [] on F.Cu") == [] and drc.nets_of(None) == []
    assert drc.net_name(ESC) == SHOWN and drc.net_name("A{unknown}") == "A{unknown}" and drc.net_name(None) == ""


def _clearance(other="Pad 15 [<no net>] of U2"):
    return [{"description": "Clearance violation (netclass 'X' clearance 0,3000 mm; actual 0,2000 mm)", "type": "clearance",
             "severity": "error", "items": [{"description": f"Track [{SHOWN}] on F.Cu", "pos": {"x": 1.0, "y": 2.0}, "uuid": "a"},
                                            {"description": other, "pos": {"x": 1.0, "y": 2.0}, "uuid": "b"}]}]


def test_postrun_rules_mismatch_finds_the_escaped_net_rule():
    """Was: the engine's per-net clearance of "D out{slash}in" was never found under KiCad's "D out/in", so the
    default (0.2 mm) was compared with KiCad's 0.3 mm: a false RULES_MISMATCH error."""
    model = {"nets": [{"code": 1, "name": ESC}], "pads": [], "pours": [],
             "rules": {"default": {"clearance": 200_000}, "per_net": {"1": {"clearance": 300_000}}}}
    assert postrun.rules_mismatch(_clearance(), model) is None
    assert postrun.item_net({"description": "Pad 15 [<no net>] of U2"}) is None
    assert postrun.item_net({"description": f"Via [{SHOWN}] on F.Cu - B.Cu"}) == SHOWN


def test_compass_joins_kicad_items_of_an_escaped_net():
    """Was: a drawn violation of "D out{slash}in" never matched KiCad's "[D out/in]" item (always "KiCad only")."""
    v = {"conn": 0, "name": ESC, "from": "a", "to": "b", "layer": "F.Cu", "at": [units.MM, 2 * units.MM],
         "kind": "clearance", "class": "foreign_copper"}
    c = {"id": 0, "name": ESC, "status": "routed", "width": 250_000, "vias": 0, "length_nm": 10 * units.MM,
         "ghost_len_nm": 8 * units.MM, "from": {"label": "J1.1"}, "to": {"label": "J2.1"}}
    route = {"connections": [c], "violations": [v],
             "compass": {"model": "cuts", "round": 1, "predicted": {"planner_overfull": 0}, "predicted_violations": 0,
                         "loop_predicted": None, "drawn_shrinkages": 0, "items": [], "notes": [],
                         "conns": [{"conn": 0, "vias": 0, "taut_nm": 9 * units.MM, "necks": 0}]}}
    assert compass.build(route, _clearance(), 0)["kicad_only_by_type"] == {}
    assert compass._drc_nets_layers(_clearance()[0])[0] == {SHOWN}  # "<no net>" is no net


def test_mcp_server_reads_drc_text_with_the_same_functions():
    from mcp_server import drc as mcp_drc

    assert mcp_drc.nets_of is drc.nets_of and mcp_drc.net_name is drc.net_name
    cmd = drc.drc_cmd(Path("b.kicad_pcb"), Path("o.json"))
    assert cmd[1:3] == ["pcb", "drc"] and "--refill-zones" in cmd and "--save-board" not in cmd and cmd[-1] == "b.kicad_pcb"


def test_drc_positions_round_to_whole_nm():
    """B2: a DRC position is a whole nm (was a float in compass, rounded in drcloop: an exact match could miss)."""
    pts = compass._drc_points({"items": [{"pos": {"x": 0.1234567, "y": -1.0000004}}]})
    assert pts == [(123_457, -1_000_000)] and all(isinstance(c, int) for p in pts for c in p)
    assert units.mm_to_nm("0.25") == 250_000 and units.mm_to_nm(0.1) == 100_000
