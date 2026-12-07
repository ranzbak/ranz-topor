"""Hand vs topor per connection, as numbers (no pictures): topology, widths, length, vias, layer order, cut loads.

    .venv/bin/python -m harness.hand_diff <topor.kicad_pcb> <hand.kicad_pcb> --out <dir>
        [--result <run>/result.json] [--plan <run>/plan.json.gz] [--nets A,B] [--no-topo]

Per topor connection (copper_check's pad-pair tree of the routed board; the run's result.json names it and gives the
engine's net width, else the class width): the hand's path between the same two pads (copper_check graph of the hand
board), class / engine / hand / topor widths, length, vias and layer order on both sides, and one width tag:
  hand wider than class   the hand path is wider than the class width everywhere
  topor neck, room existed / room for more / neck forced
                          topor is narrower than the engine width over >= 0.15 mm; copper_check's corridor
                          (free copper edge to foreign copper at class clearance, every 0.4 mm) fits the full width /
                          more than drawn / nothing more at the tightest piece of the neck
Topology (unless --no-topo): engine/examples/hand_diff.rs maps both routings into ONE projection (R0 witness walk,
witness::Words letters) and reports per pad pair same / different and the first divergent letter: the cut edge (its two
obstacles) with hand load, topor load and room per layer, and the nets on it; for the focus nets (--nets, default: the
nets with a topor neck where the hand path keeps the width) the board price of swapping the hand's copper in, per
factor (default weights). Needs `harness.g0 export` (pcbnew in an isolated KiCad home, cached under --out) and the
release example binary (built on demand, CARGO_TARGET_DIR respected).
Writes <out>/hand-diff.json and <out>/hand-diff.txt (at most 40 lines). Reuses harness/copper_check.py for parsing,
net graphs, connections, widths and the room model. O(copper_check + export + ~1 s topology).
"""
from __future__ import annotations

import argparse
import gzip
import json
import os
import subprocess
import sys
from pathlib import Path

from harness import copper_check as cc

ROOT = Path(__file__).resolve().parents[1]
TOL = cc.NECK_TOL
NECK_MIN = 0.15  # mm: shorter necks are not reported (copper_check's rule)


def path_summary(g: cc.NetGraph, nodes: list, edges: list) -> dict:
    """Length, vias, width range and layer order of a path of `g`."""
    real = [g.edges[e] for e in edges if not g.edges[e]["link"]]
    layers: list[str] = []
    for e in real:
        if not layers or layers[-1] != e["layer"]:
            layers.append(e["layer"])
    ws = [e["w"] for e in real]
    return {"len_mm": round(sum(e["len"] for e in real), 3), "vias": sum(1 for n in nodes if g.nodes[n]["kind"] == "via"),
            "w_min": round(min(ws), 4) if ws else None, "w_max": round(max(ws), 4) if ws else None,
            "layers": [l.replace(".Cu", "") for l in layers]}


def pad_path(g: cc.NetGraph, a, b):
    """Nodes and edges of the shortest path pad a -> pad b (not through a third pad if possible), else None."""
    if a not in g.pad_nodes or b not in g.pad_nodes:
        return None
    for through in (False, True):
        dist, prev = g.dijkstra(g.pad_nodes[a], through_pads=through)
        if g.pad_nodes[b] in dist:
            return g.path(prev, g.pad_nodes[b])
    return None


def neck_of(cx: cc.Ctx, g: cc.NetGraph, edges: list, w_net: float) -> dict | None:
    """The necked part of a topor path: length, narrowest width, and copper_check's corridor at its tightest piece."""
    nk = [e for e in edges if not g.edges[e]["link"] and g.edges[e]["w"] < w_net - TOL]
    length = sum(g.edges[e]["len"] for e in nk)
    if length < NECK_MIN:
        return None
    fit, at, who = 9.0, None, ("", "")
    for e in nk:
        for mid, gl, gr, nl, nr, _ in cx.room_edge(g.net, g, e):
            f = g.edges[e]["w"] + max(gl, 0.0) + max(gr, 0.0)
            if f < fit:
                fit, at, who = f, mid, (nl, nr)
    wmin = min(g.edges[e]["w"] for e in nk)
    tag = "topor neck, room existed" if fit >= w_net - TOL else "topor neck, room for more" if fit >= wmin + 0.02 else "neck forced"
    return {"len_mm": round(length, 3), "w": round(wmin, 4), "corridor_mm": round(min(fit, 9.0), 4), "tag": tag,
            "tight_at": [round(at[0], 2), round(at[1], 2)] if at else None, "tight_by": list(who)}


def compare(topor: cc.Board, hand: cc.Board, widths: dict | None = None, ids: dict | None = None) -> list[dict]:
    """One row per topor connection (see module doc). `widths`: net -> engine width (mm); `ids`: (net, a, b) -> conn id."""
    cx = cc.Ctx(topor)
    rows = []
    for net, g in cx.graphs.items():
        conns = cx.conns.get(net) or []
        if not conns:
            continue
        hg = cc.NetGraph(hand, net)
        cls = cc.expected_width(topor, net)
        w_net = (widths or {}).get(net) or cls
        for c in conns:
            a, b = f"{c.a[0]}.{c.a[1]}", f"{c.b[0]}.{c.b[1]}"
            t = path_summary(g, c.nodes, c.edges)
            hp = pad_path(hg, c.a, c.b)
            h = path_summary(hg, *hp) if hp else None
            tags = []
            if h and h["w_min"] is not None and h["w_min"] > cls + TOL:
                tags.append("hand wider than class")
            nk = neck_of(cx, g, c.edges, w_net)
            if nk:
                tags.append(nk["tag"])
                if h and h["w_min"] is not None and h["w_min"] >= w_net - TOL:
                    tags.append("hand keeps width")
            rows.append({"net": net, "a": a, "b": b, "conn": (ids or {}).get((net, a, b), (ids or {}).get((net, b, a))),
                         "w_class": cls, "w_engine": w_net, "topor": t, "hand": h, "neck": nk, "tags": tags})
    return rows


def export(pcb: Path, out: Path) -> Path:
    """`harness.g0 export` of `pcb` into `out` (cached: reused while newer than the board), in an isolated KiCad home."""
    from harness.kicad_env import isolated_env
    js = out / f"{pcb.stem}--hand.json"
    if js.is_file() and js.stat().st_mtime > pcb.stat().st_mtime:
        return js
    r = subprocess.run([sys.executable, "-m", "harness.g0", "export", str(pcb), str(out)], env=isolated_env(), cwd=ROOT,
                       capture_output=True, text=True)
    if r.returncode != 0 or not js.is_file():
        raise SystemExit(f"hand-diff: export of {pcb} failed: {r.stderr[-800:]}")
    return js


def topology(tj: Path, hj: Path, out: Path, nets: list[str], widths: dict) -> dict:
    """Run engine/examples/hand_diff.rs (built on demand) on the two exports."""
    tgt = Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target")
    exe = tgt / "release/examples/hand_diff"
    if not exe.is_file():
        subprocess.run(["cargo", "build", "--release", "--example", "hand_diff"], cwd=ROOT / "engine", check=True)
    wf = out / "widths.json"
    wf.write_text(json.dumps({n: round(w * 1e6) for n, w in widths.items()}))
    of = out / "topology.json"
    cmd = [str(exe), str(hj), str(tj), "--out", str(of), "--widths", str(wf)] + (["--nets", ",".join(nets)] if nets else [])
    subprocess.run(cmd, check=True, capture_output=True, text=True)
    return json.loads(of.read_text())


def merge_topology(rows: list[dict], topo: dict) -> None:
    by = {(p["net"], frozenset((p["a"], p["b"]))): p for p in topo.get("pairs", [])}
    for r in rows:
        p = by.get((r["net"], frozenset((r["a"], r["b"]))))
        if p is None:
            r["topo"] = None
            continue
        r["topo"] = {"same": p.get("same"), "note": p.get("note"), "div": p.get("div"), "word_len": p.get("word_len")}


def cut_text(x: dict | None) -> str:
    """'cut A|B L0 room 1.34 hand 0.55 topor 0.55 [nets]' for a divergence letter."""
    if not x:
        return "-"
    if x["kind"] != "cut":
        return f"island ray @{x['at']}"
    ls = [l for l in x["layers"] if l["room"] is not None or l["hand_need"] or l["topor_need"]]
    f = lambda v: "-" if v is None else f"{v:.2f}"
    lay = " ".join(f"L{l['layer']} room {f(l['room'])} hand {f(l['hand_need'])} topor {f(l['topor_need'])}" for l in ls[:2])
    on = ",".join(f"{n[0]}:{n[1]:.2f}" for n in x.get("topor_nets", [])[:3])
    return f"cut {x['ends'][0]}|{x['ends'][1]} {lay}" + (f" [{on}]" if on else "")


def text(rows: list[dict], topo: dict | None, head: str, top: int = 22) -> str:
    n = len(rows)
    same = sum(1 for r in rows if (r.get("topo") or {}).get("same") is True)
    diff = sum(1 for r in rows if (r.get("topo") or {}).get("same") is False)
    tags: dict[str, int] = {}
    for r in rows:
        for t in r["tags"]:
            tags[t] = tags.get(t, 0) + 1
    L = [head, f"{n} connections; topology same {same}, different {diff}, not compared {n - same - diff}; "
         + "; ".join(f"{k} {v}" for k, v in sorted(tags.items()))]
    L.append("net a->b | W class/eng hand topor | len H/T | vias H/T | layers H/T | tag | topo")
    key = lambda r: (-(r["neck"] or {}).get("len_mm", 0.0) * (2 if "hand keeps width" in r["tags"] else 1), r["net"])
    for r in sorted([r for r in rows if r["neck"] or (r.get("topo") or {}).get("same") is False], key=key)[:top]:
        h, t = r["hand"] or {}, r["topor"]
        nk = r["neck"]
        tw = f"{nk['w']:.3f}x{nk['len_mm']:.1f}" if nk else f"{t['w_min']:.3f}"
        tp = r.get("topo") or {}
        dv = tp.get("div") or {}
        tt = "same" if tp.get("same") else ("diff@" + (cut_text(dv["hand"]) if dv.get("hand") else "topor " + cut_text(dv.get("topor")))) if tp.get("same") is False else "-"
        if tp.get("note") and tp.get("same") is not None:
            tt += " (hand via another pad)"
        hw = f"{h['w_min']:.3f}" if h.get("w_min") is not None else "-"
        L.append(f"{r['net'][:18]} {r['a']}->{r['b']} | {r['w_class']:.3f}/{r['w_engine']:.3f} {hw} {tw} | "
                 f"{h.get('len_mm', 0):.1f}/{t['len_mm']:.1f} | {h.get('vias', '-')}/{t['vias']} | {''.join(x[0] for x in h.get('layers', []))}/"
                 f"{''.join(x[0] for x in t['layers'])} | {nk['tag'] if nk else ''}{' (hand keeps width)' if 'hand keeps width' in r['tags'] else ''} | {tt}"[:220])
    sw = (topo or {}).get("swap_price_delta") or {}
    for net, s in list(sw.items())[: max(0, 39 - len(L))]:
        d = s["delta"]
        L.append(f"swap hand->topor {net[:18]}: total {sum(d.values()):+.1f} mm-eq (" + ", ".join(f"{k} {v:+.1f}" for k, v in d.items()) + ")")
    return "\n".join(L[:40]) + "\n"


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("topor", type=Path)
    ap.add_argument("hand", type=Path)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--pro", type=Path, help="net classes (default: the .kicad_pro next to the topor board)")
    ap.add_argument("--result", type=Path, help="the run's result.json: connection ids and engine widths")
    ap.add_argument("--plan", type=Path, help="the run's plan.json(.gz): whether the plan necked a connection")
    ap.add_argument("--nets", help="focus nets (comma list) for the swap price and the full words")
    ap.add_argument("--no-topo", action="store_true", help="skip the export and the topology (Python only)")
    a = ap.parse_args(argv)
    a.out.mkdir(parents=True, exist_ok=True)
    pro = a.pro or next((p for p in (a.topor.with_suffix(".kicad_pro"), *sorted(a.topor.parent.glob("*.kicad_pro"))) if p.is_file()), None)
    if pro is None:
        raise SystemExit("hand-diff: no .kicad_pro next to the topor board; pass --pro")
    tb, hb = cc.load_board(a.topor, pro), cc.load_board(a.hand, pro)
    widths, ids, plan_necks = {}, {}, {}
    if a.result:
        for c in json.loads(a.result.read_text())["route"]["connections"]:
            widths[c["name"]] = max(widths.get(c["name"], 0.0), c["width"] / 1e6)
            ids[(c["name"], c["from"]["label"], c["to"]["label"])] = c["id"]
    if a.plan:
        op = gzip.open if a.plan.suffix == ".gz" else open
        with op(a.plan, "rt") as f:
            plan_necks = {int(k): v.get("necks", 0) for k, v in json.load(f)["conns"].items()}
    rows = compare(tb, hb, widths, ids)
    for r in rows:
        if r["conn"] is not None and plan_necks:
            r["plan_necks"] = plan_necks.get(r["conn"])
    topo = None
    if not a.no_topo:
        nets = a.nets.split(",") if a.nets else sorted({r["net"] for r in rows if "hand keeps width" in r["tags"]})[:16]
        exp = a.out / "export"
        topo = topology(export(a.topor, exp / "topor"), export(a.hand, exp / "hand"), a.out, nets,
                        {r["net"]: r["w_engine"] for r in rows})
        merge_topology(rows, topo)
    head = f"hand-diff: topor {a.topor} vs hand {a.hand}"
    (a.out / "hand-diff.json").write_text(json.dumps({"topor": str(a.topor), "hand": str(a.hand), "connections": rows,
                                                      "swap_price_delta": (topo or {}).get("swap_price_delta")}, indent=1))
    txt = text(rows, topo, head)
    (a.out / "hand-diff.txt").write_text(txt)
    print(txt, end="")
    return 0


if __name__ == "__main__":
    sys.exit(main())
