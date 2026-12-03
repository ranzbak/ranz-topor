"""G0 flat-plane helper: export a board copy as models.

    .venv/bin/python -m harness.g0 export <board|pcb> <out_dir>

`export` copies the project (the source is never written), exports the untouched copy as
`<name>--hand.json` (the hand reference: tracks in `kept`, vias in `vias`) and the copy with every
track and via removed as `<name>--input.json` (the router input).
"""
from __future__ import annotations

import argparse
from pathlib import Path


def export(src: str, out_dir: Path, keep_planes: bool = False) -> tuple[Path, Path]:
    from harness.copy import copy_project
    from harness.model import export_model, load_board, write_model_json
    from harness.paths import BENCH_BOARDS
    from harness.rip import record_widths
    from harness.rules import resolve_rules

    pcb = BENCH_BOARDS[src] if src in BENCH_BOARDS else Path(src)
    name = src if src in BENCH_BOARDS else Path(src).stem
    out_dir.mkdir(parents=True, exist_ok=True)
    cp = copy_project(pcb, out_dir / f"{name}-work")
    b = load_board(cp)
    dru = cp.dru.read_text() if cp.dru is not None else None
    widths = record_widths(b)
    rules = resolve_rules(b, dru_text=dru, widths_before=widths)
    model = export_model(b, rules, name=name, dru_text=dru)
    # The hand reference carries the board's own rules (netclasses, design settings, .kicad_dru): the hand
    # copper was DRC-checked against those. Since 2026-11-12 the router's default is the same authority.
    hand_rules = resolve_rules(b, dru_text=dru, widths_before=widths, fab_profile="board")
    hand_model = export_model(b, hand_rules, name=name, dru_text=dru)
    # A copper layer with a pour and no track is a plane (qmtech In1/In2 are declared "signal"
    # in the pcb): not routable, as the plugin's plane detection decides for the real run
    # (`keep_planes` skips this: eprom-to-kernal's pour-only B.Cu stays a routing layer, as in G0 / R0).
    for mdl in () if keep_planes else (model, hand_model):
        tracked = {k["layer"] for k in mdl["kept"]}
        poured = {l for p in mdl["pours"] for l in p["layers"]}
        for l in mdl["layers"]:
            if l["routable"] and l["id"] in poured and l["id"] not in tracked:
                l["routable"] = False
    hand = write_model_json(hand_model, out_dir / f"{name}--hand.json")
    # The ripped copy: every track and via removed (pcbnew's SWIG objects are unreliable after
    # Remove(), so this is done on the exported model rather than on the board).
    model = {**model, "kept": [], "vias": [], "dangling_ends": []}
    return hand, write_model_json(model, out_dir / f"{name}--input.json")


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    e = sub.add_parser("export")
    e.add_argument("board")
    e.add_argument("out_dir", type=Path)
    e.add_argument("--keep-planes", action="store_true",
                   help="keep every copper layer routable (no pour-only layer is demoted to a plane)")
    a = ap.parse_args(argv)
    for p in export(a.board, a.out_dir, a.keep_planes):
        print(p)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
