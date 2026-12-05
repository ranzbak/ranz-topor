"""The engine's debug files of a report folder (docs/dev/design/copper-trace.md, stage-snapshots.md).

* ``trace.json.gz`` (every run): the engine's copper trace (``route.trace``: per engine item its origin, per wire its
  history) plus ``out``: one row per written item ``[engine item index, uuid or None, kind, layer, net, width, points]``
  (KiCad frame, nm; a via: its centre and diameter), so ``tools/trace.py`` finds an item by KiCad uuid or position.
* ``stages/NN-<stage>.svg`` + ``.json`` (``[debug] stage_snapshots``): one picture per engine stage of every run
  (``route.stages``), all in one board frame and scale (the progress dialog's renderer, :func:`preview.live_svg`),
  and ``stages/index.json`` (stage list, counts, the drawn run).

Measurement only: nothing here changes the copper. A file that cannot be written is reported by the caller's log,
never a failed run."""
from __future__ import annotations

import gzip
import json
import re
from pathlib import Path

TRACE_FILE = "trace.json.gz"
STAGES_DIR = "stages"
#: long side of a stage picture in px (its SVG keeps vector detail for zooming)
STAGE_PX = 2400


def out_rows(items: list, index: list, uuids: list | None = None) -> list:
    """The ``out`` rows of the written `items` (``index``: the engine item each came from; ``uuids``: the committed
    KiCad uuids, same order, or None). O(items)."""
    rows = []
    for i, it in enumerate(items):
        u = uuids[i] if uuids and i < len(uuids) else None
        if it.get("kind") == "via":
            rows.append([index[i], u, "via", None, it.get("net"), it.get("d"), [list(it["at"])]])
            continue
        p = it.get("prim") or {}
        pts = [p["start"], p["mid"], p["end"]] if p.get("kind") == "arc" else [p.get("a"), p.get("b")]
        rows.append([index[i], u, "arc" if p.get("kind") == "arc" else "seg", it.get("layer"), it.get("net"),
                     it.get("width"), [list(q) for q in pts]])
    return rows


def write_trace(dir: Path, trace: str, rows: list) -> Path:
    """``<dir>/trace.json.gz``: the engine trace text with ``out`` (:func:`out_rows`) spliced in. O(size)."""
    text = trace.rstrip()
    if not text.endswith("}"):
        raise ValueError("engine trace is not a JSON object")
    text = text[:-1] + ',"out":' + json.dumps(rows, separators=(",", ":")) + "}"
    path = Path(dir) / TRACE_FILE
    with gzip.open(path, "wt", encoding="utf-8", compresslevel=6) as f:
        f.write(text)
    return path


def _slug(s: str) -> str:
    return re.sub(r"[^a-z0-9_]+", "_", s.lower()).strip("_") or "stage"


def write_stages(dir: Path, stages: str | list, model: dict) -> int:
    """``<dir>/stages/``: per stage snapshot an SVG (board frame of `model`'s outline, the stage's copper or plan and
    its error dots) and a JSON (stage, run, counts), named ``r<run>-NN-<stage>`` in the order taken, plus
    ``index.json``. Returns the number of stages written (0 without an outline). O(items of all stages)."""
    from . import preview  # noqa: PLC0415 - wx-free part of the preview module

    snaps = json.loads(stages) if isinstance(stages, str) else stages
    base = preview.live_base(model)
    if base is None or not snaps:
        return 0
    d = Path(dir) / STAGES_DIR
    d.mkdir(parents=True, exist_ok=True)
    w, h = base["size"]
    scale = STAGE_PX / max(w, h, 1e-6)
    drawn = sorted({s["sketch"]["run"] for s in snaps if s["stage"] in ("draw_main", "finish")})
    index, per_run = [], {}
    for s in snaps:
        sk, run = s["sketch"], s["sketch"]["run"]
        n = per_run[run] = per_run.get(run, 0) + 1
        name = f"r{run}-{n:02d}-{_slug(s['stage'])}"
        plan = not any(k in s["counts"] for k in ("wires_drawn", "items", "connections_placed"))
        svg = preview.live_svg(base, sk.get("items") or [], sk.get("errors_at") or [], plan=plan)
        # pixel size instead of mm, so the gallery's image frame has a useful resolution
        svg = re.sub(r'width="[0-9.]+mm" height="[0-9.]+mm"',
                     f'width="{(w + 1) * scale:.0f}" height="{(h + 1) * scale:.0f}"', svg, count=1)
        (d / f"{name}.svg").write_text(svg)
        meta = {"stage": s["stage"], "run": run, "step": n, "at_s": round(sk.get("at_s", 0.0), 3),
                "counts": s["counts"], "drawn_run": run in drawn, "plan": plan}
        (d / f"{name}.json").write_text(json.dumps(meta, indent=1))
        index.append({"file": f"{name}.svg", **meta})
    (d / "index.json").write_text(json.dumps({"drawn_runs": drawn, "stages": index}, indent=1))
    return len(index)
