"""B4 (code-health 2026-12-07): the plugin's route + DRC is one route and one DRC round (toporlib.drcloop.route_once);
the engine reads no DRC feedback, so nothing is re-routed."""
from pathlib import Path

from toporlib.drc import DrcReport
from toporlib.drcloop import DrcJudgement, route_once

EMPTY = DrcReport(Path("x"), 0, 0.0, [], [], {})


def test_route_once_routes_once_and_judges_once():
    for rem in (["k1", "k2"], []):
        routes, judged = [], []

        def route_fn(m, o):
            routes.append(o)
            return {"items": [{"kind": "seg"}], "remove_uuids": rem, "report": {"routed": 1}}

        def drc_fn(items, **kw):
            judged.append((items, kw))
            return DrcJudgement(EMPTY, {"u": items[0]})

        r = route_once({"nets": []}, {"wall_clock_s": 5.0}, route_fn=route_fn, drc_fn=drc_fn)
        assert routes == [{"wall_clock_s": 5.0}] and len(judged) == 1
        assert judged[0][1] == ({"remove_uuids": rem} if rem else {})  # hand copper replaced in the same DRC copy
        assert (r.router_report, r.items, r.remove_uuids, r.routed_drc, r.created) == (
            {"routed": 1}, [{"kind": "seg"}], rem, EMPTY, {"u": {"kind": "seg"}})
        assert r.router_s >= 0.0
