"""Plan or drawing? Count the plan's own problems by type and attribute every KiCad DRC item of the same run to them.

    .venv/bin/python -m harness.plan_count <route_board run dir> [--report DIR] [--radius 0.5] [--json OUT]
        [--png OUT.png]

Plan problems (read from the plan the drawing got: result.json ``route.compass`` + ``plan.json.gz``), by type:
  a_edge   per-edge packer over-full edge-layer (compass ``planner_overfull`` with a layer; the planner's capacity
           authority: planned widths incl. necks + full clearance, plane stubs as obstacles)
  a_cut    per-layer cut test over-full where the per-edge packer fits (compass ``model_gap``)
  b_nosite planned via without a site by the build's test (``vias[].site`` false: copper clearance, hole_clearance)
  b_overlap planned via with a site whose disc overlaps another net's planned via or misses static room
           (``vias[].deficit`` > 0: clearance or hole_to_hole, the plan report's read-only test)
  b_viacut planned via with an over-full gap / via-to-via cut (compass ``planner_overfull`` without a layer)
  c_same   crossing of two nets with both wires on one and the same single layer at it (no via between)
  c_via    crossing of two nets in a triangle where one of them changes layer (separated only by its via's place)
  d_open   connection the plan leaves without a wire (route ``connections`` status not routed)
Located as segments (edges, cuts, the two wires' triangle chords) or points (vias), with the nets of their connections.

KiCad DRC: the routing items (clearance, hole_clearance, shorting_items, tracks_crossing) with at least one routed
item (track / via / arc), plus every unconnected item; placed at the nearest points of their two items' shapes in the
routed board (``harness.copper_check.load_board``; KiCad reports a track at its start point). An item sits at a plan
problem when one of its nets is a net of the problem, a layer matches (problems without a layer match any) and the
problem's geometry is within ``--radius`` mm. Otherwise it is plan-clean; tags ``neck`` (a planned neck of its net within
the radius: legal in the plan) and ``stub`` (a plane-stub via, placed before the topology, is one of its items).
Complexity: O(DRC items x problems + board items).
"""
from __future__ import annotations

import argparse
import glob
import json
import math
import re
from collections import Counter, defaultdict
from pathlib import Path

from toporlib import plandump
from toporlib.drc import net_name, nets_of

# Priority of attribution: the definite plan problems first, `c_via` (separated only by a via's place: at risk) last.
KINDS = ("a_edge", "a_cut", "b_nosite", "b_overlap", "b_viacut", "c_same", "d_open", "c_via")
DRC_TYPES = {"shorting_items": "short", "tracks_crossing": "cross", "clearance": "clear", "hole_clearance": "hole",
             "unconnected_items": "unconnected"}
NM = 1e6
_LAYER = re.compile(r"\b([A-Za-z0-9_]+\.Cu)\b")


def seg_dist(p, a, b) -> float:
    dx, dy = b[0] - a[0], b[1] - a[1]
    l2 = dx * dx + dy * dy
    t = 0.0 if l2 <= 0 else max(0.0, min(1.0, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2))
    return math.hypot(p[0] - (a[0] + t * dx), p[1] - (a[1] + t * dy))


def chord(w: dict, k: int) -> tuple:
    """The chord of wire `w`'s traversal `k` (triangle k lies between pass k-1 and pass k; ends at a / b)."""
    ps = [w["a"]] + [p["at"] for p in w["passes"]] + [w["b"]]
    return tuple(ps[k]), tuple(ps[k + 1])


def plan_problems(plan: dict, route: dict) -> tuple[list, list]:
    """(problems, necks): located plan problems by KINDS and the planned necks (shrinkage items), mm."""
    cname = {c["id"]: net_name(c.get("name") or "") for c in route.get("connections") or []}
    # a diff pair is one plan wire (its P connection); its N copper follows it, so the N net counts as the P wire's
    partner = {cname.get(d["conn_p"]): cname.get(d["conn_n"]) for d in route.get("diff_pairs") or []}
    out, necks = [], []

    def add(kind, segs, layers, conns=(), nets=(), info=""):
        ns = {cname.get(c, "") for c in conns} | set(nets)
        ns |= {partner[n] for n in ns if n in partner}
        out.append({"kind": kind, "segs": segs, "layers": sorted(layers), "conns": sorted(set(conns)),
                    "nets": sorted(n for n in ns if n), "info": info})

    for it in (route.get("compass") or {}).get("items") or []:
        segs = [(tuple(x / NM for x in s[0]), tuple(x / NM for x in s[1])) for s in it.get("segs") or []]
        cls, ls = it["class"], it.get("layers") or []
        if cls == "planner_overfull":
            add("a_edge" if ls else "b_viacut", segs, ls, it.get("conns") or [], info=f"members {it.get('members')}")
        elif cls == "model_gap":
            add("a_cut", segs, ls, it.get("conns") or [], info=f"over {it.get('over_nm', 0) / 1e3:.0f} um")
        elif cls == "shrinkage":
            nn = {cname.get(c, "") for c in it.get("conns") or []}
            necks.append({"segs": segs, "layers": ls, "nets": nn | {partner[n] for n in nn if n in partner}})
    layers = plan.get("layers") or []
    seen = set()
    for w in plan["wires"]:
        nn = net_name(w.get("net_name") or "")
        for v in w.get("vias") or []:
            p = tuple(v["at"])
            if not v["site"]:
                add("b_nosite", [(p, p)], [], [w["conn"]], [nn], f"deficit {v['deficit']:.3f} mm")
            elif v["deficit"] > 0:
                add("b_overlap", [(p, p)], [], [w["conn"]], [nn], f"deficit {v['deficit']:.3f} mm")
        for x in w["crossings"]:
            if x["other_net"] == w["net"]:
                continue
            key = frozenset([(w["wire"], x["k"]), (x["other"], x["other_k"])])
            if key in seen:
                continue
            seen.add(key)
            la, lb = set(x["layers"]), set(x["other_layers"])
            if not la & lb:
                continue
            o = plan["wires_by_id"][x["other"]]
            kind = "c_same" if len(la) == 1 and la == lb else "c_via"
            add(kind, [chord(w, x["k"]), chord(o, x["other_k"])], [layers[i] for i in la & lb],
                [w["conn"], o["conn"]], [nn, net_name(o.get("net_name") or "")])
    for c in route.get("connections") or []:
        if c.get("status") not in ("routed", "ignored"):
            ends = [tuple(x / NM for x in (c.get(e) or {}).get("at") or (0, 0)) for e in ("from", "to")]
            add("d_open", [tuple(ends)], [], [c["id"]])
    return out, necks


def _shape(b, it: dict):
    """The shapely shape of one DRC item in the routed board (track / arc / via by uuid, pad by ref+number), or None."""
    from shapely.geometry import LineString, Point  # noqa: PLC0415
    d, u = it.get("description") or "", it.get("uuid")
    if d.startswith(("Track", "Arc")):
        ss = [s for s in b.segs if s.uuid == u]
        return LineString([ss[0].a, ss[-1].b]).buffer(ss[0].w / 2) if ss else None
    if d.startswith("Via"):
        vv = [v for v in b.vias if v.uuid == u]
        return Point(vv[0].x, vv[0].y).buffer(vv[0].size / 2) if vv else None
    m = re.match(r"Pad (\S+) .*? of (\S+)", d)
    if m:
        ps = [p for p in b.pads if p.ref == m.group(2) and str(p.num) == m.group(1)]
        return ps[0].poly if ps else None
    return None


def drc_items(drc: dict, b, stubs: set) -> list:
    """New routing DRC items + unconnected items: type, nets, layers, place (mm), stub tag."""
    from shapely.geometry import Point  # noqa: PLC0415
    from shapely.ops import nearest_points  # noqa: PLC0415
    out = []
    src = [(v, v["type"]) for v in drc.get("violations") or [] if v["type"] in DRC_TYPES]
    src += [(v, "unconnected_items") for v in drc.get("unconnected_items") or []]
    for v, t in src:
        its = v.get("items") or []
        if t != "unconnected_items" and not any((i.get("description") or "").startswith(("Track", "Via", "Arc"))
                                                for i in its):
            continue  # pre-existing: no routed item in it
        shapes = [_shape(b, i) or Point(i["pos"]["x"], i["pos"]["y"]) for i in its]
        if len(shapes) >= 2:
            p, q = nearest_points(shapes[0], shapes[1])
            at = ((p.x + q.x) / 2, (p.y + q.y) / 2)
        else:
            at = (its[0]["pos"]["x"], its[0]["pos"]["y"])
        nets, layers = set(), set()
        for i in its:
            nets.update(nets_of(i.get("description") or ""))
            layers.update(_LAYER.findall(i.get("description") or ""))
        stub = any((i.get("description") or "").startswith("Via") and
                   (round(i["pos"]["x"], 3), round(i["pos"]["y"], 3)) in stubs for i in its)
        out.append({"type": DRC_TYPES[t], "at": (round(at[0], 3), round(at[1], 3)), "nets": sorted(nets),
                    "layers": sorted(layers), "desc": v.get("description", ""), "stub": stub,
                    "items": [i.get("description", "")[:60] for i in its]})
    return out


def _hit(seg_items, at, nets, layers, r) -> float:
    """Distance of `at` to a located thing with a shared net and layer, or inf."""
    if nets and not set(nets) & set(seg_items["nets"]):
        return math.inf
    pl = seg_items["layers"]
    if pl and layers and not set(pl) & set(layers):
        return math.inf
    d = min((seg_dist(at, s[0], s[1]) for s in seg_items["segs"]), default=math.inf)
    return d if d <= r else math.inf


def attribute(items: list, probs: list, necks: list, r: float) -> None:
    """Per DRC item: `plan` = kinds of the plan problems it sits at (KINDS order), `neck` tag. In place."""
    for it in items:
        hits = sorted((KINDS.index(p["kind"]), d, i) for i, p in enumerate(probs)
                      if (d := _hit(p, it["at"], it["nets"], it["layers"], r)) < math.inf)
        it["plan"] = list(dict.fromkeys(KINDS[k] for k, _, _ in hits))
        it["plan_ids"] = [i for _, _, i in hits]
        it["neck"] = any(_hit({**n, "nets": sorted(n["nets"])}, it["at"], it["nets"], it["layers"], r) < math.inf
                         for n in necks)


def tables(items: list, probs: list) -> dict:
    """Per drawn DRC type: total, at a plan problem (by first kind), plan-clean (tags); per plan kind: count, with a
    DRC item / drawn clean."""
    drawn = {}
    for t in DRC_TYPES.values():
        xs = [i for i in items if i["type"] == t]
        at = [i for i in xs if i["plan"]]
        clean = [i for i in xs if not i["plan"]]
        drawn[t] = {"total": len(xs), "at_plan": len(at), "by_kind": dict(Counter(i["plan"][0] for i in at)),
                    "clean": len(clean), "clean_neck": sum(i["neck"] for i in clean),
                    "clean_stub": sum(i["stub"] for i in clean)}
    used = Counter(i for it in items for i in set(it["plan_ids"]))
    plan = {k: {"count": sum(p["kind"] == k for p in probs),
                "with_drc": sum(1 for i, p in enumerate(probs) if p["kind"] == k and used[i]),
                "conns": len({c for p in probs if p["kind"] == k for c in p["conns"]})} for k in KINDS}
    return {"drawn": drawn, "plan": plan}


def clusters(items: list, link: float = 1.0) -> list:
    """Single-linkage clusters of DRC items (mm), largest first: lists of indices."""
    up = list(range(len(items)))

    def f(i):
        while up[i] != i:
            up[i] = up[up[i]]
            i = up[i]
        return i
    for i in range(len(items)):
        for j in range(i):
            if math.dist(items[i]["at"], items[j]["at"]) <= link:
                up[f(i)] = f(j)
    g = defaultdict(list)
    for i in range(len(items)):
        g[f(i)].append(i)
    return sorted(g.values(), key=len, reverse=True)


def render(png: Path, plan: dict, b, items: list, probs: list, idx: list, margin: float = 1.5) -> list:
    """3 columns of one window: plan (stretches, planned vias, problems red) / drawn copper / drawn + DRC marks."""
    import matplotlib  # noqa: PLC0415
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt  # noqa: PLC0415
    xs = [items[i]["at"][0] for i in idx]
    ys = [items[i]["at"][1] for i in idx]
    win = [min(xs) - margin, min(ys) - margin, max(xs) + margin, max(ys) + margin]
    inside = lambda p: win[0] - 1 <= p[0] <= win[2] + 1 and win[1] - 1 <= p[1] <= win[3] + 1  # noqa: E731
    col = {"F.Cu": "#c83434", "B.Cu": "#3060c8"}
    fig, axs = plt.subplots(1, 3, figsize=(18, 6.6))
    pt = 5.6 * 72 / max(win[2] - win[0], win[3] - win[1])  # points per mm: copper drawn at its real width
    for ax, title in zip(axs, ("plan (stretches, planned vias; red = plan problem)", "drawn copper",
                                "drawn + KiCad DRC places (yellow = at a plan problem, magenta = plan-clean)")):
        for p in b.pads:
            if inside((p.x, p.y)):
                ax.fill(*p.poly.exterior.xy, color="#999999", alpha=0.6, lw=0)
        ax.set_title(title, fontsize=9)
    for w in plan["wires"]:
        for li, pts in w["stretches"]:
            if any(inside(q) for q in pts):
                axs[0].plot([q[0] for q in pts], [q[1] for q in pts], color=col.get(plan["layers"][li], "k"),
                            lw=w["w"] * pt, alpha=0.55, solid_capstyle="round", solid_joinstyle="round")
        for v in w.get("vias") or []:
            if inside(v["at"]):
                axs[0].add_patch(plt.Circle(v["at"], 0.3, fill=False, ec="k" if v["site"] else "red", lw=1.5))
    for p in probs:
        for s in p["segs"]:
            if inside(s[0]) or inside(s[1]):
                axs[0].plot([s[0][0], s[1][0]], [s[0][1], s[1][1]], color="red", lw=1.5, alpha=0.9)
                axs[0].annotate(p["kind"], ((s[0][0] + s[1][0]) / 2, (s[0][1] + s[1][1]) / 2), fontsize=7,
                                color="darkred")
    for ax, al in ((axs[1], 0.7), (axs[2], 0.3)):
        for s in b.segs:
            if inside(s.a) or inside(s.b):
                ax.plot([s.a[0], s.b[0]], [s.a[1], s.b[1]], color=col.get(s.layer, "#40a040"), lw=s.w * pt,
                        solid_capstyle="round", alpha=al)
        for v in b.vias:
            if inside((v.x, v.y)):
                ax.add_patch(plt.Circle((v.x, v.y), v.size / 2, color="#444444", alpha=al))
    for it in items:
        if inside(it["at"]):
            axs[2].add_patch(plt.Circle(it["at"], 0.07, fill=False, lw=2,
                                        ec="#e0c000" if it["plan"] else "magenta"))
    for ax in axs:
        ax.set_xlim(win[0], win[2])
        ax.set_ylim(win[3], win[1])
        ax.set_aspect("equal")
        ax.tick_params(labelsize=7)
    fig.tight_layout()
    fig.savefig(png, dpi=110)
    return win


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("run", type=Path, help="route_board run dir (<out>/<board>/s<k>)")
    ap.add_argument("--report", type=Path, help="report folder with result.json + plan.json.gz (default: found)")
    ap.add_argument("--radius", type=float, default=0.5, help="mm (default 0.5 = the compass join radius)")
    ap.add_argument("--json", type=Path)
    ap.add_argument("--png", type=Path)
    a = ap.parse_args(argv)
    from harness.copper_check import load_board  # noqa: PLC0415
    rep = a.report or Path(sorted(glob.glob(f"{a.run}/reports/**/result.json", recursive=True)
                                  or glob.glob(f"{a.run}-rep/*/result.json") or [""])[-1]).parent
    route = json.loads((rep / "result.json").read_text())["route"]
    plan = plandump.load(rep)
    plan["wires_by_id"] = {w["wire"]: w for w in plan["wires"]}
    pcb = sorted(a.run.glob("*-topor/*.kicad_pcb"))[0]
    drc = json.loads(sorted(a.run.glob("*--drc-routed.json"))[0].read_text())
    b = load_board(pcb)
    plan_ids = {w["conn"] for w in plan["wires"]}
    stubs = {(round(s[0] / NM, 3), round(s[1] / NM, 3)) for c in route["connections"]
             if c["id"] not in plan_ids and (c.get("to") or {}).get("kind") == "pour" for s in c.get("via_sites") or []}
    probs, necks = plan_problems(plan, route)
    items = drc_items(drc, b, stubs)
    out = {"run": str(a.run), "report": str(rep), "pcb": str(pcb), "radius_mm": a.radius}
    for r in sorted({a.radius, 2 * a.radius}):
        attribute(items, probs, necks, r)
        out[f"r{r:g}"] = tables(items, probs)
    attribute(items, probs, necks, a.radius)
    out["problems"] = probs
    out["drc"] = items
    cl = clusters(items)
    out["clusters"] = [{"n": len(c), "types": dict(Counter(items[i]["type"] for i in c)),
                        "at_plan": sum(bool(items[i]["plan"]) for i in c),
                        "at": [round(sum(items[i]["at"][k] for i in c) / len(c), 3) for k in (0, 1)],
                        "nets": sorted({n for i in c for n in items[i]["nets"]})[:8]} for c in cl[:10]]
    if a.png and cl:
        out["png"] = str(a.png)
        out["png_window"] = render(a.png, plan, b, items, probs, cl[0])
    del plan["wires_by_id"]
    txt = json.dumps(out, indent=1, default=list)
    (a.json.write_text(txt) if a.json else print(json.dumps({k: out[k] for k in out if k.startswith("r")}, indent=1)))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
