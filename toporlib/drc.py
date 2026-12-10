"""kicad-cli DRC runner and compact, classified summary (full JSON stays on disk; no pcbnew).

run_drc is O(kicad-cli); classify/split/summarise are O(V + U) in violations + unconnected items."""
from __future__ import annotations

import re

import json
import time
from collections import Counter
from dataclasses import dataclass, field
from pathlib import Path

from toporlib.kicad_cli import kicad_cli, run_cli

ROUTING_TYPES = {
    "clearance",
    "copper_edge_clearance",
    "hole_clearance",
    "hole_to_hole",
    "track_width",
    "track_angle",
    "track_segment_length",
    "tracks_crossing",
    "shorting_items",
    "items_not_allowed",
    "annular_width",
    "via_diameter",
    "drill_out_of_range",
    "connection_width",
}
INCOMPLETE_TYPES = {"track_dangling", "via_dangling"}
SUMMARY_MAX_LINES = 20
SUMMARY_MAX_TYPES = 12


@dataclass
class Violation:
    type: str
    severity: str
    description: str
    items: list[dict] = field(default_factory=list)


@dataclass
class DrcReport:
    path: Path
    exit_code: int
    seconds: float
    violations: list[Violation]
    unconnected: list[dict]
    by_type: dict[str, int]


def drc_cmd(pcb: Path, out_json: Path, *, save_board: bool = False) -> list[str]:
    """The fixed kicad-cli DRC command (JSON, zones refilled, every track error); exit 0 and 5 both mean it ran. O(1)."""
    return [str(kicad_cli()), "pcb", "drc", "--format", "json", "--refill-zones", "--all-track-errors",
            "--exit-code-violations", *(["--save-board"] if save_board else []), "-o", str(out_json), str(pcb)]


def run_drc(pcb: Path, out_json: Path, *, save_board: bool = False, timeout_s: float | None = None,
            on_poll=None, env: dict | None = None) -> DrcReport:
    """Run the fixed kicad-cli DRC command; exit 0 and 5 both count as successful runs. `save_board` adds
    ``--save-board``: the refilled board is written back over `pcb`. `timeout_s` / `on_poll` as in
    :func:`toporlib.kicad_cli.run_cli` (kill + KicadCliTimeout / KicadCliCancelled); both None = blocking wait.
    `env` None = run_cli's default (harness/kicad_env.py: an isolated KiCad home)."""
    pcb = Path(pcb)
    out_json = Path(out_json)
    if not pcb.is_file():
        raise RuntimeError(f"DRC input not found: {pcb}")
    cmd = drc_cmd(pcb, out_json, save_board=save_board)
    t0 = time.monotonic()
    proc = run_cli(cmd, timeout_s=timeout_s, on_poll=on_poll, env=env)
    seconds = time.monotonic() - t0
    if proc.returncode not in (0, 5):
        raise RuntimeError(
            f"kicad-cli drc failed (exit {proc.returncode}) on {pcb}: {proc.stderr.strip()}"
        )
    doc = json.loads(out_json.read_text())
    violations = [
        Violation(
            type=v["type"],
            severity=v.get("severity", ""),
            description=v.get("description", ""),
            items=list(v.get("items", [])),
        )
        for v in doc.get("violations", [])
    ]
    unconnected = list(doc.get("unconnected_items", []))
    by_type = dict(Counter(v.type for v in violations))
    return DrcReport(
        path=out_json,
        exit_code=proc.returncode,
        seconds=seconds,
        violations=violations,
        unconnected=unconnected,
        by_type=by_type,
    )


def _key(v: Violation) -> tuple:
    """Robust identity of a violation: type + sorted item uuids (never the description text,
    which carries measured values)."""
    return (v.type, tuple(sorted(str(i.get("uuid", "")) for i in v.items)))


def _uuids(v: Violation) -> set[str]:
    return {str(i.get("uuid", "")) for i in v.items}


def _is_pre(v: Violation, seen: set, router_uuids) -> bool:
    """Pre-existing iff it matches the ripped-board baseline and names no router-written item."""
    if not seen or _key(v) not in seen:
        return False
    return not (router_uuids and _uuids(v) & set(router_uuids))


def _unconnected_key(u: dict) -> tuple:
    """Identity of an unconnected-items entry: the sorted uuids of its item pair."""
    return tuple(sorted(str(i.get("uuid", "")) for i in u.get("items", [])))


def _unconnected_desc(u: dict) -> list[str]:
    return [str(i.get("description", "")) for i in u.get("items", [])]


def split_unconnected(report: DrcReport, baseline: DrcReport | None) -> tuple[list[dict], list[dict]]:
    """(new, pre-existing) unconnected items. Pre-existing iff the same item pair (sorted uuids)
    is unconnected in the baseline, the ORIGINAL (hand) board: the board's own open ratsnest.
    Everything else is `new` — connections the router left unrouted as well as pairs that lost
    their connection (e.g. a pad cut off from its pour) — so a router failure is never hidden as
    pre-existing (M3 gate review B-3: the ripped board's ratsnest is the router's own work list)."""
    seen = {_unconnected_key(u) for u in baseline.unconnected} if baseline is not None else set()
    new, pre = [], []
    for u in report.unconnected:
        (pre if _unconnected_key(u) in seen else new).append(u)
    return new, pre


def _split(report: DrcReport, baseline: DrcReport | None,
           router_uuids=None, unconnected_baseline: DrcReport | None = None
           ) -> tuple[dict, dict[str, int]]:
    seen = {_key(v) for v in baseline.violations} if baseline is not None else set()
    routing_new = 0
    routing_pre = 0
    other = 0
    by_type_new: Counter[str] = Counter()
    by_type_pre: Counter[str] = Counter()
    incomplete: Counter[str] = Counter({"track_dangling": 0, "via_dangling": 0})
    for v in report.violations:
        if v.type in INCOMPLETE_TYPES:
            incomplete[v.type] += 1
        elif v.type in ROUTING_TYPES:
            if _is_pre(v, seen, router_uuids):
                routing_pre += 1
                by_type_pre[v.type] += 1
            else:
                routing_new += 1
                by_type_new[v.type] += 1
        else:
            other += 1
    unc_new, unc_pre = split_unconnected(report, unconnected_baseline)
    classified = {
        "routing_new": routing_new,
        "routing_preexisting": routing_pre,
        "by_type_preexisting": dict(by_type_pre),
        "incomplete": {
            "track_dangling": incomplete["track_dangling"],
            "via_dangling": incomplete["via_dangling"],
            "unconnected_items": len(report.unconnected),
            "unconnected_new": len(unc_new),
            "unconnected_preexisting": len(unc_pre),
        },
        "unconnected_preexisting_items": [_unconnected_desc(u) for u in unc_pre],
        "other": other,
        "by_type_new": dict(by_type_new),
    }
    return classified, dict(by_type_pre)


def new_routing(report: DrcReport, baseline: DrcReport | None,
                router_uuids=None) -> list[Violation]:
    """Routing violations of `report` that are not pre-existing (same rule as `classify`)."""
    seen = {_key(v) for v in baseline.violations} if baseline is not None else set()
    return [v for v in report.violations
            if v.type in ROUTING_TYPES and not _is_pre(v, seen, router_uuids)]


def classify(report: DrcReport, baseline: DrcReport | None, router_uuids=None,
             unconnected_baseline: DrcReport | None = None) -> dict:
    """Split violations into routing (new / pre-existing), incomplete and other buckets.

    `baseline` is the DRC of the ripped-but-unrouted board; a violation matching it by
    (type, item uuids) is pre-existing unless one of its items is in `router_uuids`
    (uuids of router-written items: router copper always counts). Unconnected items are
    pre-existing only against `unconnected_baseline`, the original (hand) board's DRC; without
    it every unconnected item is new.
    """
    return _split(report, baseline, router_uuids, unconnected_baseline)[0]


def is_clean(classified: dict) -> bool:
    return classified["routing_new"] == 0


def summarise(board: str, report: DrcReport, baseline: DrcReport | None = None,
              extra: dict | None = None, router_uuids=None,
              unconnected_baseline: DrcReport | None = None) -> str:
    c, pre_by_type = _split(report, baseline, router_uuids, unconnected_baseline)
    inc = c["incomplete"]
    dangling = inc["track_dangling"] + inc["via_dangling"]
    lines = [
        f"DRC {board}: routing_new={c['routing_new']} preexisting={c['routing_preexisting']} "
        f"other={c['other']} incomplete={dangling}/{inc['unconnected_items']} "
        f"(unconnected new {inc['unconnected_new']}, preexisting {inc['unconnected_preexisting']}) "
        f"exit={report.exit_code} {report.seconds:.1f}s"
    ]
    types = set(c["by_type_new"]) | set(pre_by_type)
    ranked = sorted(types, key=lambda t: (-c["by_type_new"].get(t, 0), t))
    for t in ranked[:SUMMARY_MAX_TYPES]:
        lines.append(f"  {t}: {c['by_type_new'].get(t, 0)} (+{pre_by_type.get(t, 0)})")
    for k, v in (extra or {}).items():
        lines.append(f"  {k}: {v}")
    return "\n".join(lines[:SUMMARY_MAX_LINES])


# -------------------------------------------------------------- reading KiCad's DRC text (one reader, code-health B3)
_BRACKET = re.compile(r"\[([^\]]*)\]")
_ESC = {"slash": "/", "backslash": "\\", "colon": ":", "dblquote": '"', "quote": "'", "lt": "<", "gt": ">",
        "bar": "|", "tab": "\t", "return": "\n", "space": " ", "brace": "{"}


def net_name(s) -> str:
    """A net name as KiCad SHOWS it in DRC text: the board file, the engine model and result.json keep KiCad's escaped
    form ("D out{slash}in" for "D out/in"). Compare a model / board net with :func:`nets_of` through this. O(len)."""
    return re.sub(r"\{(\w+)\}", lambda m: _ESC.get(m.group(1), m.group(0)), s) if s else (s or "")


def nets_of(desc: str) -> list[str]:
    """The nets a DRC item description names in brackets ("Track [A13] on B.Cu ..."), as KiCad shows them (see
    :func:`net_name`); "<no net>" and empty brackets are left out. O(len)."""
    return [n for n in _BRACKET.findall(desc or "") if n and n != "<no net>"]


def as_dict(v) -> dict:
    """A DRC violation as a dict: a :class:`Violation` or the JSON entry. O(items)."""
    if isinstance(v, dict):
        return v
    return {"type": v.type, "severity": v.severity, "description": v.description, "items": list(v.items)}


def ratsnest_marks(unconnected) -> dict:
    """KiCad DRC ``unconnected_items`` sorted for drawing (K1). A zone item's ``pos`` is the zone outline's anchor
    point, not the place of the break, so a zone end is never drawn there:

    * ``lines``: ``[(x0, y0, x1, y1)]`` mm, two non-zone items that are apart;
    * ``rings``: ``[(x, y, desc)]`` mm, the non-zone end of an item <-> zone pair (a pad, via or track not joined to
      its pour);
    * ``islands``: ``{net: n}``, zone <-> zone pairs: pieces of a pour cut off from the rest (no place to draw);
    * ``unjoined``: ``[desc]`` of the ring items.

    O(U)."""
    out = {"lines": [], "rings": [], "islands": {}, "unjoined": []}
    for u in unconnected or ():
        its = [i for i in u.get("items", []) if "pos" in i]
        zone = [str(i.get("description", "")).startswith("Zone") for i in its]
        if len(its) == 2 and all(zone):
            n = (nets_of(its[0].get("description", "")) or ["?"])[0]
            out["islands"][n] = out["islands"].get(n, 0) + 1
        elif any(zone):
            for i, z in zip(its, zone):
                if not z:
                    out["rings"].append((float(i["pos"]["x"]), float(i["pos"]["y"]), str(i.get("description", ""))))
                    out["unjoined"].append(str(i.get("description", "")))
        elif len(its) == 2:
            a, b = its
            out["lines"].append((float(a["pos"]["x"]), float(a["pos"]["y"]), float(b["pos"]["x"]), float(b["pos"]["y"])))
    return out


def _seg_closest(a, b):
    """(squared distance, p on a, q on b): closest points of two pieces ``(x0, y0, x1, y1)`` (a point when both
    ends are equal)."""
    def on(s, t):
        return (s[0] + (s[2] - s[0]) * t, s[1] + (s[3] - s[1]) * t)

    def proj(s, p):
        dx, dy = s[2] - s[0], s[3] - s[1]
        L = dx * dx + dy * dy
        return 0.0 if L == 0 else min(1.0, max(0.0, ((p[0] - s[0]) * dx + (p[1] - s[1]) * dy) / L))

    cands = [(on(a, proj(a, (b[0], b[1]))), (b[0], b[1])), (on(a, proj(a, (b[2], b[3]))), (b[2], b[3])),
             ((a[0], a[1]), on(b, proj(b, (a[0], a[1])))), ((a[2], a[3]), on(b, proj(b, (a[2], a[3]))))]
    # proper crossing: the closest points coincide at the intersection
    d1x, d1y, d2x, d2y = a[2] - a[0], a[3] - a[1], b[2] - b[0], b[3] - b[1]
    den = d1x * d2y - d1y * d2x
    if den:
        t = ((b[0] - a[0]) * d2y - (b[1] - a[1]) * d2x) / den
        u = ((b[0] - a[0]) * d1y - (b[1] - a[1]) * d1x) / den
        if 0 <= t <= 1 and 0 <= u <= 1:
            cands.append((on(a, t), on(a, t)))
    return min((((p[0] - q[0]) ** 2 + (p[1] - q[1]) ** 2, p, q) for p, q in cands), key=lambda r: r[0])


def violation_marks(violations, tracks: dict | None = None) -> list[tuple[float, float, str]]:
    """One marker ``(x, y, type)`` mm per DRC violation, for drawing (user 2026-11-07: violations in yellow).

    KiCad's JSON gives only each item's anchor (a track's start, a pad's centre, a zone's outline anchor), not the
    place of the violation. With ``tracks`` (``pcbfile.track_lines`` of the checked board: uuid -> pieces) a track /
    arc / via item uses its real geometry, and the marker sits halfway between the closest points of the two items.
    A zone item has no usable place, so the other item alone gives the marker. O(V x pieces per item)."""
    tracks = tracks or {}
    out = []
    for v in violations or ():
        d = v if isinstance(v, dict) else {"items": v.items, "type": v.type}
        its = [i for i in d.get("items", []) if "pos" in i]
        typ = d.get("type", "")
        geo = []
        for i in its:
            if str(i.get("description", "")).startswith("Zone"):
                continue
            x, y = float(i["pos"]["x"]), float(i["pos"]["y"])
            geo.append(tracks.get(i.get("uuid", "")) or [(x, y, x, y)])
        if not geo:
            continue
        if len(geo) == 1:
            s = geo[0][0]
            out.append(((s[0] + s[2]) / 2, (s[1] + s[3]) / 2, typ))
            continue
        _, p, q = min((_seg_closest(a, b) for a in geo[0] for b in geo[1]), key=lambda r: r[0])
        out.append(((p[0] + q[0]) / 2, (p[1] + q[1]) / 2, typ))
    return out


def ratsnest_caption(marks: dict) -> str:
    """Caption tail such as ' · 3 GND pour pieces cut off, 2 not joined to their pour (rings)', or ''. O(nets)."""
    parts = [f"{n} {net} pour piece{'s' if n != 1 else ''} cut off" for net, n in sorted(marks["islands"].items())]
    if marks["rings"]:
        parts.append(f"{len(marks['rings'])} not joined to their pour (rings)")
    return (" · " + ", ".join(parts)) if parts else ""


#: KiCad's own per-type caps (drc_engine.cpp ERROR_LIMIT / EXTENDED_ERROR_LIMIT): a count at one is a cap, not data
KICAD_CAPS = (199, 499)
_SPLIT = (("short", ("shorting_items",)), ("cross", ("tracks_crossing",)), ("clear", ("clearance",)),
          ("hole", ("hole_clearance",)))


def split_new(by_type: dict | None, by_pre: dict | None = None) -> dict:
    """{short, cross, clear, hole, other, caps}: ``by_type_new`` summed into the five numbers every DRC line prints
    (user 2026-12-10: shorts are not clearance are not other errors). KiCad caps the RAW count per type (new +
    pre-existing, ``by_pre`` = by_type_preexisting), so the cap test adds both; a capped key means the number is a
    lower bound: ``caps`` lists the keys. O(types)."""
    by, pre = by_type or {}, by_pre or {}
    raw = lambda t: by.get(t, 0) + pre.get(t, 0)  # noqa: E731
    out = {k: sum(by.get(t, 0) for t in ts) for k, ts in _SPLIT}
    named = {t for _, ts in _SPLIT for t in ts}
    out["other"] = sum(c for t, c in by.items() if t not in named)
    out["caps"] = sorted(k for k, ts in _SPLIT if any(raw(t) in KICAD_CAPS for t in ts))
    if any(raw(t) in KICAD_CAPS for t in set(by) | set(pre) if t not in named):
        out["caps"].append("other")
    return out


def fmt_split(by_type: dict | None, by_pre: dict | None = None, sep: str = " ") -> str:
    """"short 4 cross 2 clear 89 hole 29 other 0", a capped count as ">=199"; "n/a" when the DRC is unknown
    (``by_type`` None). O(types)."""
    if by_type is None:
        return "n/a"
    s = split_new(by_type, by_pre)
    return sep.join(f"{k} {'>=' if k in s['caps'] else ''}{s[k]}" for k in ("short", "cross", "clear", "hole", "other"))
