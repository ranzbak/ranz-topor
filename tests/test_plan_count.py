"""harness.plan_count: plan problems by type from a synthetic plan, and the DRC attribution by net, layer and radius."""
from harness import plan_count as pc


def _wire(wid, net, conn, crossings, vias=()):
    return {"wire": wid, "net": net, "net_name": f"N{net}", "conn": conn, "a": [0, 0], "b": [4, 0],
            "passes": [{"at": [2, 0]}], "crossings": crossings, "vias": list(vias)}


def _plan():
    x = lambda o, la, lb, net: {"k": 1, "other": o, "other_k": 0, "other_net": net, "layers": la, "other_layers": lb}  # noqa: E731
    ws = [_wire(0, 1, 10, [x(1, [0], [0], 2), x(2, [0, 1], [0], 3), x(3, [0], [1], 4), x(4, [0], [0], 1)],
                [{"at": [1, 0], "site": False, "deficit": 0.1}, {"at": [3, 0], "site": True, "deficit": 0.02},
                 {"at": [3.5, 0], "site": True, "deficit": 0.0}]),
          _wire(1, 2, 11, [{"k": 0, "other": 0, "other_k": 1, "other_net": 1, "layers": [0], "other_layers": [0]}]),
          _wire(2, 3, 12, []), _wire(3, 4, 13, []), _wire(4, 1, 14, [])]
    plan = {"layers": ["F.Cu", "B.Cu"], "wires": ws}
    plan["wires_by_id"] = {w["wire"]: w for w in ws}
    route = {"connections": [{"id": i, "name": f"N{n}", "status": "routed"} for i, n in ((10, 1), (11, 2), (12, 3),
                                                                                         (13, 4), (14, 1))]
             + [{"id": 15, "name": "N5", "status": "failed", "from": {"at": [0, 0]}, "to": {"at": [10**6, 0]}},
                {"id": 16, "name": "N1N", "status": "routed"}],
             "diff_pairs": [{"conn_p": 10, "conn_n": 16}],
             "compass": {"items": [{"class": "planner_overfull", "layers": ["B.Cu"], "conns": [11],
                                    "segs": [[[0, 5_000_000], [1_000_000, 5_000_000]]], "members": 1}]}}
    return plan, route


def test_kinds_counted_once_each():
    plan, route = _plan()
    probs, _ = pc.plan_problems(plan, route)
    kinds = sorted(p["kind"] for p in probs)
    # same single layer = c_same (once, not per wire); a via triangle = c_via; different layers and own net = none
    assert kinds == ["a_edge", "b_nosite", "b_overlap", "c_same", "c_via", "d_open"]
    cs = next(p for p in probs if p["kind"] == "c_same")
    assert cs["nets"] == ["N1", "N1N", "N2"], "a diff pair's N net counts as its P wire's"


def test_attribution_needs_net_layer_and_radius():
    plan, route = _plan()
    probs, _ = pc.plan_problems(plan, route)
    edge = [p for p in probs if p["kind"] == "a_edge"]
    mk = lambda at, nets, layers: {"type": "clear", "at": at, "nets": nets, "layers": layers, "stub": False}  # noqa: E731
    items = [mk((0.5, 5.3), ["N2", "GND"], ["B.Cu"]),   # at it
             mk((0.5, 5.3), ["N3", "GND"], ["B.Cu"]),   # wrong net
             mk((0.5, 5.3), ["N2"], ["F.Cu"]),          # wrong layer
             mk((0.5, 6.0), ["N2"], ["B.Cu"])]          # too far for 0.5 mm
    pc.attribute(items, edge, [], 0.5)
    assert [bool(i["plan"]) for i in items] == [True, False, False, False]
    pc.attribute(items, edge, [], 1.0)
    assert items[3]["plan"] == ["a_edge"]
    t = pc.tables(items, edge)
    assert t["drawn"]["clear"]["at_plan"] == 2 and t["plan"]["a_edge"]["with_drc"] == 1
