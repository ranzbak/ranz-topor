"""Blind-spot counters (root-causes C7 action 2): toporlib.blind reads them from an engine result, the run summary
line shows the open pour pieces beside "Routed N/N"."""
from topor.report import build_report
from toporlib.blind import blind_counters, pour_pieces

OLD = [
    "layers: ... plan vs drawing packer: 17 edge-layers planned to fit but over-full when drawn, 2 planned over-full but fitting when drawn; drawing yield: ...",
    "vias, plan vs drawn: plan 90 wire vias, drawn 90 wire vias (+ 50 plane stub vias decided before the topology); placements: 80 at the planned site, 10 by the drawing's site search (18 of them where the planned site was not free), 4 by force (never drop); 0 out of ...",
    "pour stitching: 41 pour pieces cut off by the routed copper before, 7 after; 0 island vias, 0 pad stubs",
]
ROUTE = {"warnings": OLD, "erbs": {"octi_rescued": 18, "gap_kept": 16, "forced": 6}, "limit": {"optimize_s": 1937.7}}


def test_counters_from_the_report_lines_of_an_older_result():
    c = blind_counters(ROUTE)
    assert (c["plan_vs_draw"], c["octi_rescued"], c["gap_kept"], c["forced_runs"], c["forced_vias"]) == (17, 18, 16, 6, 4)
    assert (c["pour_before"], c["pour_after"], c["optimize_s"]) == (41, 7, 1937.7)
    assert pour_pieces({}) is None and blind_counters({})["plan_vs_draw"] is None


def test_engine_counters_win_over_the_report_lines():
    r = dict(ROUTE, counters={"plan_fits_drawn_over": 3, "plan_over_drawn_fits": 0,
                              "vias": {"total": 90, "planned": 76, "searched": 10, "forced": 4}})
    c = blind_counters(r)
    assert c["plan_vs_draw"] == 3 and c["vias_final"]["total"] == 90 and c["forced_vias"] == 4


def test_summary_shows_the_open_pour_pieces_beside_routed(tmp_path):
    res = {"routed": 100, "connections_total": 100, "nets_total": 5, "warnings": OLD}
    line = build_report(res, None, None, [], None, None, None, dir=tmp_path).summary_lines()[1]
    assert line.startswith("Routed 100/100 connections") and line.endswith("pour pieces open 7"), line
    plain = build_report({"routed": 1, "connections_total": 1}, None, None, [], None, None, None, dir=tmp_path)
    assert "pour pieces" not in plain.summary_lines()[1]


def test_optimize_s_falls_back_to_the_top_level_value():
    r = {"warnings": []}
    assert blind_counters(r)["optimize_s"] is None
    assert blind_counters(r, {"optimize_s": 12.5})["optimize_s"] == 12.5
    assert blind_counters(dict(r, limit={"optimize_s": 3.0}), {"optimize_s": 12.5})["optimize_s"] == 3.0
