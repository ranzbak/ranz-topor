"""copper-trace and stage-snapshots (docs/dev/design/copper-trace.md, stage-snapshots.md), Python side: the trace
file of a report folder (``trace.json.gz``: the engine trace plus one row per written item with its uuid) and its
lookup (``tools/trace.py``: by uuid, by position and layer), the stage pictures (``stages/``), the schema key."""
import gzip
import importlib.util
import json
from pathlib import Path

from topor import debugout, schema
from topor.config import Config

ROOT = Path(__file__).resolve().parents[2]
_spec = importlib.util.spec_from_file_location("trace_tool", ROOT / "tools" / "trace.py")
trace_tool = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(trace_tool)

ITEMS = [
    {"kind": "via", "net": 3, "at": [5_000_000, 2_000_000], "d": 600_000, "drill": 300_000, "layers": [0, 2]},
    {"net": 3, "layer": 0, "width": 250_000, "prim": {"kind": "seg", "a": [0, 2_000_000], "b": [5_000_000, 2_000_000]}},
    {"net": 4, "layer": 2, "width": 200_000, "prim": {"kind": "seg", "a": [0, 0], "b": [0, 4_000_000]}},
]
TRACE = {
    "format": "topor-trace", "version": 1, "row": {"round": 1, "seed": 0}, "passes": ["place_vias", "draw_main"],
    "unknown": [],
    "items": [
        {"source": "wire via", "conn": 7, "wire": 2, "via": 0, "pass": "place_vias",
         "how": {"rung": "searched", "planned_site": [4.0, -2.0], "off_planned_mm": 1.0,
                 "planned_refused": "clearance: pad:U3:19 at gap 0.100 mm < 0.200 mm",
                 "best_rejected": {"price_mm": 0.9, "at": [4.5, -2.0]}}},
        {"source": "wire run", "conn": 7, "wire": 2, "run": 0, "run_src": "erbs octilinear", "pass": "draw_main",
         "w_mm": 0.25, "nominal_w_mm": 0.25, "pair": "TX+: two singles, a pin between the partners (prices)"},
        {"source": "plane stub", "conn": 9, "pass": "plane_stubs",
         "decision": {"chosen": "own_via", "track": None, "own_via": {"option": "own via", "price_mm": 1.2}}},
    ],
    "wires": {"2": {"conn": 7, "net": 3, "w_mm": 0.25, "runs": [], "trigger": {},
                    "necks": [{"kind": "forced run neck", "zone_centre": [0.0, -2.0], "w_mm": 0.1, "len_mm": 0.5,
                               "how": "forced run with violations"}],
                    "vias": [{"at": [5.0, 2.0], "d_mm": 0.6, "how": {"rung": "searched", "planned_site": [4.0, -2.0],
                                                                        "off_planned_mm": 1.0}}],
                    "history": [{"pass": "place_vias", "what": "created"},
                                {"pass": "draw_main", "what": "changed", "runs": [0], "len_mm": 0.3}]}},
    "stubs": {},
}
RESULT = {"route": {"connections": [{"id": 7, "net": 3, "name": "SDA", "from": "U1.4", "to": "U3.19"},
                                    {"id": 9, "net": 4, "name": "GND", "from": "C1.2", "to": "GND"}],
                    "violations": [{"kind": "clearance", "layer": "F.Cu", "at": [4_900_000, 2_000_000], "depth_nm": 50_000,
                                    "against": "pad:U3:19", "conn": 7, "cause": "", "prov": {"mech": "forced_via"}}]}}


def _folder(tmp_path, uuids=None):
    index = [0, 1, 2]
    debugout.write_trace(tmp_path, json.dumps(TRACE), debugout.out_rows(ITEMS, index, uuids))
    (tmp_path / "result.json").write_text(json.dumps(RESULT))
    return tmp_path


def test_trace_file_keeps_the_engine_trace_and_one_row_per_written_item(tmp_path):
    _folder(tmp_path, ["u-via", "u-seg", "u-gnd"])
    with gzip.open(tmp_path / debugout.TRACE_FILE, "rt") as f:
        t = json.loads(f.read())
    assert t["items"] == TRACE["items"]
    assert [r[0] for r in t["out"]] == [0, 1, 2] and [r[1] for r in t["out"]] == ["u-via", "u-seg", "u-gnd"]
    assert t["out"][0][2] == "via" and t["out"][1][2:6] == ["seg", 0, 3, 250_000]


def test_lookup_by_uuid_names_origin_history_plan_gap_decision_and_violation(tmp_path):
    trace, result, plan = trace_tool.load(_folder(tmp_path, ["u-via", "u-seg", "u-gnd"]))
    ri, d = trace_tool.find(trace, "u-via")
    text = "\n".join(trace_tool.explain(trace, result, plan, ri, d, 0.5))
    assert "via on all layers (via), net SDA" in text
    assert "origin: wire via, connection 7 (U1.4 -> U3.19), wire 2, via 0: searched; last changed by pass place_vias" in text
    assert text.index("draw_main: changed") < text.index("place_vias: created")  # newest first
    assert "planned_refused" in text and "pad:U3:19" in text and "best_rejected" in text
    assert 'neck decided: {"kind":"forced run neck"' in text
    assert "clearance F.Cu" in text and "forced_via" in text
    ri, _ = trace_tool.find(trace, "u-seg")
    assert "diff pair decision: TX+: two singles" in "\n".join(trace_tool.explain(trace, result, plan, ri, 0.0, 0.5))


def test_lookup_names_a_wire_lead_and_the_hand_track_it_replaced(tmp_path):
    trace, result, plan = trace_tool.load(_folder(tmp_path))
    trace["items"][1] = {"source": "wire lead", "conn": 7, "wire": 2, "pass": "draw_main", "w_mm": 0.25,
                         "how": "the lead of a continued dangling end (exist-term)", "tidy": "changed by the tidy",
                         "replaced_kept": "t1"}
    text = "\n".join(trace_tool.explain(trace, result, plan, 1, 0.0, 0.5))
    assert "origin: wire lead, connection 7" in text and "the lead of a continued dangling end" in text
    assert "replaces the hand track t1" in text and "this via:" not in text


def test_lookup_names_the_stitch_step_and_prefers_the_via_a_track_ends_in(tmp_path):
    trace, result, plan = trace_tool.load(_folder(tmp_path))
    ri, d = trace_tool.find(trace, "5,2")  # the via and the track ending in it both hold the point
    assert trace["out"][ri][2] == "via" and d == 0.0
    trace["items"][0] = {"source": "pour stitching", "pass": "stitch", "kind": "via",
                         "why": "stitch (dropped island): GND on F.Cu 12.13 mm2: 2 of 2 via(s)"}
    text = "\n".join(trace_tool.explain(trace, result, plan, ri, 0.0, 0.5))
    assert "origin: pour stitching" in text and "placed by: stitch (dropped island)" in text


def test_lookup_by_position_takes_the_nearest_copper_on_the_layer(tmp_path):
    trace, result, plan = trace_tool.load(_folder(tmp_path))
    ri, d = trace_tool.find(trace, "2.5,2.05,F.Cu")
    assert trace["out"][ri][0] == 1 and d == 0.0  # inside the 0.25 mm F.Cu track
    ri, _ = trace_tool.find(trace, "0.3,1,B.Cu")
    assert trace["out"][ri][0] == 2
    text = "\n".join(trace_tool.explain(trace, result, plan, ri, 0.0, 0.5))
    assert "plane stub" in text and "own_via" in text
    assert trace_tool.main([str(tmp_path), "nonexistent-uuid"]) == 2


def test_stage_pictures_share_one_frame_and_carry_their_counts(tmp_path):
    model = {"outline": [{"kind": "seg", "a": [0, 0], "b": [10_000_000, 0]}, {"kind": "seg", "a": [10_000_000, 0], "b": [10_000_000, 5_000_000]},
                         {"kind": "seg", "a": [10_000_000, 5_000_000], "b": [0, 5_000_000]}, {"kind": "seg", "a": [0, 5_000_000], "b": [0, 0]}],
             "pads": [], "kept": [], "vias": []}
    snaps = [{"stage": "p2_search", "counts": {"wires_placed": 2.0}, "sketch": {"run": 1, "items": ITEMS[1:], "errors_at": [[1, 2]]}},
             {"stage": "draw_main", "counts": {"wires_drawn": 2.0}, "sketch": {"run": 1, "items": ITEMS, "errors_at": []}},
             {"stage": "finish", "counts": {"items": 3.0}, "sketch": {"run": 1, "items": ITEMS, "errors_at": []}}]
    assert debugout.write_stages(tmp_path, json.dumps(snaps), model) == 3
    d = tmp_path / "stages"
    svgs = sorted(p.name for p in d.glob("*.svg"))
    assert svgs == ["r1-01-p2_search.svg", "r1-02-draw_main.svg", "r1-03-finish.svg"]
    heads = {p.read_text().split("\n", 1)[0] for p in d.glob("*.svg")}
    assert len(heads) == 1  # one frame and scale for every stage
    meta = json.loads((d / "r1-01-p2_search.json").read_text())
    assert meta["counts"] == {"wires_placed": 2.0} and meta["plan"] is True and meta["drawn_run"] is True
    assert json.loads((d / "r1-02-draw_main.json").read_text())["plan"] is False
    assert [s["stage"] for s in json.loads((d / "index.json").read_text())["stages"]] == ["p2_search", "draw_main", "finish"]
    assert debugout.write_stages(tmp_path / "none", "[]", model) == 0


def test_stage_snapshots_key_is_off_by_default_and_maps_to_the_engine():
    s = next(x for x in schema.SETTINGS if (x.section, x.key) == ("debug", "stage_snapshots"))
    assert s.default is False and s.engine_field == "stage_snapshots" and "debug" in schema.SECTIONS
    assert Config.defaults().get("debug", "stage_snapshots") is False
