#!/usr/bin/env python3
"""What made this copper? Look up a written track or via in a run's copper trace (docs/dev/design/copper-trace.md).

    python3 tools/trace.py <report folder> <uuid | x,y[,layer]> [--radius MM] [--json]

<report folder> holds trace.json.gz (every run), result.json and, with [output] plan_report, plan.json.gz. The item is
the one with that KiCad uuid, or the copper nearest to (x, y) mm (KiCad frame; inside a track or via = distance 0;
`layer` = F.Cu / B.Cu / In1.Cu ... or the KiCad layer id). Printed in this order:
  1. what is there (kind, layer, net, width, ends);
  2. its origin: connection, wire, run or via, how it came about (erbs / sequential / forced, the via rung), the pass
     that last changed it; a stitching item: the stitch step's report line; a diff pair: coupled or two singles, and
     the prices compared;
  3. the wire's history, newest first: one event per drawing pass that created, changed or removed it, with the
     size of the change and its trigger (violations and what they hit, necks and their zone centre, the fuse trunk);
  4. the plan intent (plan.json.gz) and the gap to what was drawn: planned vias and sites vs drawn ones, width, necks;
  5. the decisions: how each via was placed (planned site, why it was refused, the price and the best rejected
     site), each neck the drawing decided (plan neck / forced run neck / monotone profile, how its width was chosen),
     a plane stub's options with their prices and resites;
  6. the rule violations (result.json, with their provenance) within --radius of the item.
"""
from __future__ import annotations

import argparse
import gzip
import json
import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

TRACE_FILE = "trace.json.gz"
#: KiCad copper layer ids (KiCad 9/10: F.Cu 0, B.Cu 2, In<n>.Cu 2n + 2)
def layer_id(name: str) -> int:
    n = name.strip()
    if n.lstrip("-").isdigit():
        return int(n)
    if n == "F.Cu":
        return 0
    if n == "B.Cu":
        return 2
    if n.startswith("In") and n.endswith(".Cu"):
        return 2 * int(n[2:-3]) + 2
    raise ValueError(f"unknown layer {name!r}")


def layer_name(i) -> str:
    if i is None:
        return "all layers (via)"
    return {0: "F.Cu", 2: "B.Cu"}.get(i, f"In{(i - 2) // 2}.Cu" if i >= 4 and i % 2 == 0 else f"layer {i}")


def _load_json(p: Path):
    if not p.is_file():
        return None
    raw = p.read_bytes()
    return json.loads(gzip.decompress(raw) if raw[:2] == b"\x1f\x8b" else raw)


def load(folder: Path) -> tuple:
    """(trace, result, plan) of a report folder (result / plan None when absent). Raises FileNotFoundError."""
    t = _load_json(folder / TRACE_FILE)
    if t is None:
        raise FileNotFoundError(f"{folder / TRACE_FILE} not found (an older run, or the engine wrote no trace)")
    return t, _load_json(folder / "result.json"), _load_json(folder / "plan.json.gz")


def _seg_dist(p, a, b) -> float:
    ex, ey = b[0] - a[0], b[1] - a[1]
    L = ex * ex + ey * ey
    t = 0.0 if L == 0 else max(0.0, min(1.0, ((p[0] - a[0]) * ex + (p[1] - a[1]) * ey) / L))
    return math.hypot(p[0] - a[0] - t * ex, p[1] - a[1] - t * ey)


def dist(row, p) -> float:
    """Distance (nm) from `p` to the copper of an ``out`` row (0 inside it)."""
    _, _, kind, _, _, w, pts = row
    if kind == "via":
        return max(0.0, math.dist(p, pts[0]) - w / 2)
    d = min(_seg_dist(p, a, b) for a, b in zip(pts, pts[1:]))
    return max(0.0, d - (w or 0) / 2)


def find(trace: dict, key: str) -> tuple:
    """(out row index, distance nm) of the item with uuid `key`, or the nearest to ``x,y[,layer]`` (mm)."""
    rows = trace.get("out") or []
    if "," not in key:
        for i, r in enumerate(rows):
            if r[1] == key:
                return i, 0.0
        raise LookupError(f"no written item has uuid {key} (trace.json.gz gets the uuids after Accept)")
    parts = key.split(",")
    p = (float(parts[0]) * 1e6, float(parts[1]) * 1e6)
    lay = layer_id(parts[2]) if len(parts) > 2 else None
    best = None
    for i, r in enumerate(rows):
        if lay is not None and r[2] != "via" and r[3] != lay:
            continue
        d = dist(r, p)
        # a via wins a tie with the tracks that end in it (all hold the point)
        if best is None or (d, r[2] != "via") < (best[1], rows[best[0]][2] != "via"):
            best = (i, d)
    if best is None:
        raise LookupError("no written copper on that layer")
    return best


def _mm(v) -> str:
    return f"({v[0] / 1e6:.3f}, {v[1] / 1e6:.3f})"


def explain(trace: dict, result: dict | None, plan: dict | None, ri: int, d_nm: float, radius_mm: float) -> list:
    """The lines of the lookup (module doc order)."""
    row = trace["out"][ri]
    eidx, uuid, kind, lay, net, w, pts = row
    conns = {c["id"]: c for c in ((result or {}).get("route") or {}).get("connections") or []}
    o = trace["items"][eidx] if 0 <= eidx < len(trace.get("items") or []) else {"source": "unknown"}
    c = conns.get(o.get("conn"))
    net_name = c["name"] if c else str(net)
    L = [f"1. what is there: {kind} on {layer_name(lay)}, net {net_name}, "
         + (f"diameter {w / 1e6:.3f} mm at {_mm(pts[0])}" if kind == "via" else
            f"width {w / 1e6:.3f} mm, {_mm(pts[0])} -> {_mm(pts[-1])}")
         + (f" (nearest copper, {d_nm / 1e6:.3f} mm away)" if d_nm > 0 else "") + (f", uuid {uuid}" if uuid else "")]
    h = o.get("how")
    how = o.get("run_src") or (h if isinstance(h, str) else (h or {}).get("rung")) or ""
    L.append(f"2. origin: {o.get('source')}" + (f", connection {o['conn']}" if o.get("conn") is not None else "")
             + (f" ({c['from']} -> {c['to']})" if c else "") + (f", wire {o['wire']}" if "wire" in o else "")
             + (f", run {o['run']}" if "run" in o else "") + (f", via {o['via']}" if "via" in o else "")
             + (f": {how}" if how else "") + (f"; last changed by pass {o['pass']}" if o.get("pass") else "")
             + (f" (the plan's band of the pair, {o['band_w_mm']:.3f} mm wide, last changed by pass {o['band_pass']})"
                if o.get("band_pass") else "")
             + ("; NECKED: narrower than the wire's width "
                f"{o['nominal_w_mm']:.3f} mm" if o.get("necked") else "")
             + (f"; {o['tidy']}" if o.get("tidy") else "") + (f"; {o['edge_trim']}" if o.get("edge_trim") else ""))
    if o.get("replaced_kept"):
        L.append(f"   replaces the hand track {o['replaced_kept']} (the tidy merged it into this item, KiCad's cleanup would)")
    if o.get("why"):
        L.append(f"   placed by: {o['why']}")
    if o.get("pair"):
        L.append(f"   diff pair decision: {o['pair']}")
    wire = (trace.get("wires") or {}).get(str(o.get("wire"))) if "wire" in o else None
    L.append("3. history (newest first):")
    for e in reversed((wire or {}).get("history") or []):
        extra = {k: v for k, v in e.items() if k not in ("pass", "what")}
        L.append(f"   - {e['pass']}: {e['what']} {json.dumps(extra, separators=(',', ':'))}")
    if not wire:
        L.append("   (no drawn wire: " + {"plane stub": "placed before the topology, see the decision below",
                                          "pour stitching": "added after the drawing by the pour stitching (see the "
                                                            "report's pour stitching lines)",
                                          "diff pair": "redrawn as two coupled tracks by the pairs' realisation"}
                 .get(o.get("source"), "no history") + ")")
    L.append("4. plan intent vs drawn:")
    if plan is not None and o.get("conn") is not None:
        from toporlib import plandump  # noqa: PLC0415
        pw = plandump.select(plan, conns=[o["conn"]])
        for w_ in pw:
            L.extend("   " + x for x in plandump.wire_lines(plan, w_))
        if wire:
            planned = [v for w_ in pw if w_["wire"] == o.get("wire") for v in w_.get("vias") or []]
            drawn = wire.get("vias") or []
            L.append(f"   drawn: {len(drawn)} vias (planned {len(planned)}), width {wire['w_mm']:.3f} mm")
            for i, v in enumerate(drawn):
                h = v.get("how") or {}
                L.append(f"   via {i} drawn at {v['at']} by rung {h.get('rung')}; planned site {h.get('planned_site')}"
                         + (f", {h['off_planned_mm']:.3f} mm off it" if h.get("off_planned_mm") is not None else "")
                         + (f"; planned site refused: {h['planned_refused']}" if h.get("planned_refused") else "")
                         + (f"; forced onto {len(h['forced_viol'])} violation(s)" if h.get("forced_viol") else ""))
    else:
        L.append("   (no plan.json.gz in the folder, or no connection)")
    L.append("5. decisions:")
    if isinstance(o.get("how"), dict):
        L.append(f"   this via: {json.dumps(o['how'], separators=(',', ':'))}")
    if o.get("decision") is not None:
        L.append(f"   plane stub: {json.dumps(o['decision'], separators=(',', ':'))}")
    for n in (wire or {}).get("necks") or []:
        L.append(f"   neck decided: {json.dumps(n, separators=(',', ':'))}")
    if wire and wire.get("trigger"):
        L.append(f"   wire trigger at the end: {json.dumps(wire['trigger'], separators=(',', ':'))}")
    L.append(f"6. violations within {radius_mm} mm:")
    p = pts[0] if kind == "via" else pts[len(pts) // 2]
    for v in ((result or {}).get("route") or {}).get("violations") or []:
        if math.dist(v["at"], p) <= radius_mm * 1e6 + (math.dist(pts[0], pts[-1]) / 2 if kind != "via" else 0):
            L.append(f"   - {v['kind']} {v['layer']} at {_mm(v['at'])} depth {v['depth_nm'] / 1e6:.3f} mm against "
                     f"{v['against']} (conn {v['conn']}): {v['cause']}; prov {json.dumps(v.get('prov'), separators=(',', ':'))}")
    return L


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("folder", type=Path)
    ap.add_argument("key", help="KiCad uuid, or x,y[,layer] in mm (KiCad frame)")
    ap.add_argument("--radius", type=float, default=0.5, help="violations within this distance (mm)")
    ap.add_argument("--json", action="store_true", help="print the item's origin record and wire as JSON")
    a = ap.parse_args(argv)
    try:
        trace, result, plan = load(a.folder)
        ri, d = find(trace, a.key)
    except (FileNotFoundError, LookupError, ValueError) as e:
        print(f"trace: {e}", file=sys.stderr)
        return 2
    if a.json:
        row = trace["out"][ri]
        o = trace["items"][row[0]]
        print(json.dumps({"out": row, "origin": o, "wire": (trace.get("wires") or {}).get(str(o.get("wire")))}, indent=1))
        return 0
    print("\n".join(explain(trace, result, plan, ri, d, a.radius)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
