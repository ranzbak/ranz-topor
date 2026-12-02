"""harness/hand_diff.py self-check on two tiny synthetic boards (Python part only; the topology step needs pcbnew + the
engine example and is fed a hand-made topology doc here)."""
from __future__ import annotations

from harness import copper_check as cc
from harness import hand_diff as hd
from tests.test_copper_check import board, fp, seg

PADS = [fp("R1", 0, 0, [("1", 0, 0, 0, 1.0, 1.0, "PWR1")]), fp("R2", 6, 0, [("1", 0, 0, 0, 1.0, 1.0, "PWR1")]),
        fp("R3", 0, 3, [("1", 0, 0, 0, 1.0, 1.0, "PWR2")]), fp("R4", 6, 3, [("1", 0, 0, 0, 1.0, 1.0, "PWR2")])]


def boards(tmp_path):
    (tmp_path / "h").mkdir()
    (tmp_path / "t").mkdir()
    # hand: both nets at 0.6 (wider than the 0.5 class)
    hand, pro = board(tmp_path / "h", PADS + [seg(0, 0, 6, 0, 0.6, "PWR1"), seg(0, 3, 6, 3, 0.6, "PWR2")])
    # topor: PWR1 necked to 0.2 over 4 mm in free space; PWR2 necked between two foreign tracks 0.35 mm apart (no free gap)
    topor, _ = board(tmp_path / "t", PADS + [seg(0, 0, 2, 0, 0.5, "PWR1"), seg(2, 0, 6, 0, 0.2, "PWR1"),
                                             seg(0, 3, 6, 3, 0.2, "PWR2"), seg(0, 3.35, 6, 3.35, 0.2, "OTHER"),
                                             seg(0, 2.65, 6, 2.65, 0.2, "OTHER")])
    return cc.load_board(topor, pro), cc.load_board(hand, pro)


def test_widths_tags_and_paths(tmp_path):
    tb, hb = boards(tmp_path)
    rows = {r["net"]: r for r in hd.compare(tb, hb)}
    p1, p2 = rows["PWR1"], rows["PWR2"]
    assert (p1["a"], p1["b"]) == ("R1.1", "R2.1") and p1["w_class"] == 0.5
    assert p1["hand"]["w_min"] == 0.6 and p1["topor"]["w_min"] == 0.2 and p1["hand"]["layers"] == ["F"]
    assert p1["neck"]["len_mm"] == 4.0 and p1["neck"]["tag"] == "topor neck, room existed"
    assert set(p1["tags"]) == {"hand wider than class", "topor neck, room existed", "hand keeps width"}
    assert p2["neck"]["tag"] == "neck forced" and p2["neck"]["corridor_mm"] < 0.5
    assert {"track OTHER"} == set(p2["neck"]["tight_by"])
    # an engine width below the drawn width: no neck
    assert hd.compare(tb, hb, widths={"PWR1": 0.2})[0]["neck"] is None


def test_topology_merge_and_text(tmp_path):
    tb, hb = boards(tmp_path)
    rows = hd.compare(tb, hb)
    cut = {"kind": "cut", "ends": ["R5.1", "R6.2"], "at": [1, 1], "topor_nets": [["OTHER", 0.2, 0.2]],
           "layers": [{"layer": 0, "room": 1.2, "hand_need": 0.9, "topor_need": None}]}
    topo = {"pairs": [{"net": "PWR1", "a": "R2.1", "b": "R1.1", "same": False, "div": {"hand": cut, "topor": None}},
                      {"net": "PWR2", "a": "R3.1", "b": "R4.1", "same": True}],
            "swap_price_delta": {"PWR1": {"delta": {"length": -3.0, "necking": -45.0}, "conflicts": []}}}
    hd.merge_topology(rows, topo)
    by = {r["net"]: r for r in rows}
    assert by["PWR1"]["topo"]["same"] is False and by["PWR2"]["topo"]["same"] is True
    t = hd.text(rows, topo, "head")
    assert len(t.splitlines()) <= 40
    assert "diff@cut R5.1|R6.2 L0 room 1.20 hand 0.90 topor -" in t
    assert "swap hand->topor PWR1: total -48.0 mm-eq" in t
    assert "topology same 1, different 1" in t
