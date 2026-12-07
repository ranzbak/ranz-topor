"""Result preview (M4-R6, 31 wireframe section 4): ``kicad-cli pcb export svg`` of the current board and of the
routed copy, rendered with ``wx.svg`` and composed side by side with caption lines in a ``wx.MemoryDC``; the
new copper is drawn on top of the routed export with a halo (the one hard-coded colour,
``PREVIEW_HIGHLIGHT_RGB``).

SVG command (kicad-cli 10.0.8, verified with ``kicad-cli pcb export svg --help``)::

    kicad-cli pcb export svg --layers F.Cu,B.Cu,Edge.Cuts --exclude-drawing-sheet --page-size-mode 2
                             --mode-single -o <out.svg> <board.kicad_pcb>

``--page-size-mode 2`` = board area only: the viewBox is in mm with its origin at the minimum corner of the
Edge.Cuts centre lines (checked on eprom: pad at 187.5/71.0 mm, outline min 184/62 mm -> svg 3.5/9.0 mm), which is
what lets the overlay place the routed items without a second export. The overlay is skipped (with a note) when
the SVG size disagrees with the model outline by more than 0.3 mm.

Highlight: new tracks and vias are appended to the routed SVG as a translucent halo (3 x width, tint) with the
copper drawn over it in the layer's default KiCad colour. Existing copper is not dimmed (it would need a
re-styled export); recorded in the report notes.

Pure functions ``arcs_to_segments`` / ``contrast`` / ``overlay_svg`` need no wx; ``render`` needs a ``wx.App``
(the caller's; never creates a window). Complexity: ``arcs_to_segments`` O(items + output segments);
``overlay_svg`` O(items); ``render`` is dominated by three kicad-cli runs (two exports) and the rasterisation,
O(pixels).
"""

from __future__ import annotations

import json
import re
from pathlib import Path

from toporlib import geom
from toporlib.kicad_cli import kicad_cli, run_cli
from toporlib.units import MM

PREVIEW_HIGHLIGHT_RGB = (0, 139, 139)
#: open connections (KiCad DRC unconnected items after the zone refill), as the harness PNGs draw them
RATSNEST_RGB = (0, 80, 255)
#: engine-reported errors (rule violations of the written copper, ``RouteResult::violations[].at``): a yellow dot with a
#: dark outline, readable on both copper colours, the board ground and the highlight (contrast(): see the tests)
ERROR_DOT_RGB = (255, 221, 0)
ERROR_DOT_EDGE_RGB = (24, 24, 24)
ERROR_DOT_R_MM = 0.55
#: plan-dots (user 2026-11-21: "the yellow markers a bit smaller on the route finder preview as well"): the dots of a
#: plan sketch (the plan's own predicted errors, ``Sketch.errors_at`` of a ``"plan"`` sketch) are this share of the
#: copper dots' radius, same yellow, so predicted and drawn errors read apart
PLAN_DOT_SCALE = 0.6
PLAN_DOT_R_MM = ERROR_DOT_R_MM * PLAN_DOT_SCALE
PREVIEW_HIGHLIGHT_FALLBACK_RGB = (208, 64, 208)
MIN_CONTRAST = 3.0  # WCAG graphics

#: KiCad default theme colours of the copper layers (engine layer id -> RGB), for the overlay core only.
_LAYER_RGB = {0: (200, 52, 52), 2: (77, 127, 196)}
_INNER_RGB = (127, 200, 127)

SVG_LAYERS = ("F.Cu", "B.Cu", "Edge.Cuts")


# ---------------------------------------------------------------- geometry (pure)
def arcs_to_segments(items: list, max_error: int) -> list:
    """Replace every arc item by straight segment items (chord error <= `max_error` nm), keeping all other
    fields (net, layer, width, group, wire, ...); segments and vias pass through unchanged, order kept.
    O(items + output segments)."""
    out: list = []
    for it in items:
        p = it.get("prim")
        if not p or p.get("kind") != "arc":
            out.append(it)
            continue
        pts = geom.flatten_arc(p["start"], p["mid"], p["end"], max(1, int(max_error)))
        for a, b in zip(pts, pts[1:]):
            if a == b:
                continue
            out.append({**it, "prim": {"kind": "seg", "a": list(a), "b": list(b)}})
    return out


def _lin(c: float) -> float:
    c /= 255.0
    return c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4


def luminance(rgb) -> float:
    r, g, b = (_lin(c) for c in rgb)
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast(a, b) -> float:
    """WCAG contrast ratio of two RGB triples. O(1)."""
    la, lb = luminance(a), luminance(b)
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


def pick_tint(background) -> tuple:
    """The highlight colour: primary unless it is below 3:1 against `background`, then the fallback."""
    if contrast(PREVIEW_HIGHLIGHT_RGB, background) >= MIN_CONTRAST:
        return PREVIEW_HIGHLIGHT_RGB
    return PREVIEW_HIGHLIGHT_FALLBACK_RGB


def outline_origin(outline: list) -> tuple | None:
    """(xmin, ymin, xmax, ymax) nm of the Edge.Cuts prims of the model (arcs flattened), or None. O(prims)."""
    xs, ys = [], []
    for p in outline or []:
        if p.get("kind") == "arc":
            pts = geom.flatten_arc(p["start"], p["mid"], p["end"], 1000)
        elif p.get("kind") == "seg":
            pts = [p["a"], p["b"]]
        else:
            continue
        xs += [q[0] for q in pts]
        ys += [q[1] for q in pts]
    return (min(xs), min(ys), max(xs), max(ys)) if xs else None


def _hex(rgb) -> str:
    return "#%02X%02X%02X" % tuple(rgb)


def overlay_svg(svg_text: str, items: list, origin_nm: tuple, tint, *, layer_rgb: dict | None = None) -> str:
    """Append the new copper to `svg_text` (the board-area export): halo + layer-coloured core per item,
    coordinates ``(nm - origin) / MM`` mm. O(items)."""
    ox, oy = origin_nm
    col = {**_LAYER_RGB, **(layer_rgb or {})}

    def mm(p):
        return f"{(p[0] - ox) / MM:.4f},{(p[1] - oy) / MM:.4f}"

    halo, core = [], []
    for it in items:
        if it.get("kind") == "via":
            x, y = (it["at"][0] - ox) / MM, (it["at"][1] - oy) / MM
            r = it["d"] / 2.0 / MM
            halo.append(f'<circle cx="{x:.4f}" cy="{y:.4f}" r="{r * 1.8:.4f}" />')
            core.append(f'<circle cx="{x:.4f}" cy="{y:.4f}" r="{r:.4f}" fill="#E0E0E0" />')
            continue
        p = it["prim"]
        pts = (geom.flatten_arc(p["start"], p["mid"], p["end"], 2000) if p["kind"] == "arc" else [p["a"], p["b"]])
        d = " ".join(mm(q) for q in pts)
        w = it["width"] / MM
        rgb = col.get(int(it["layer"]), _INNER_RGB)
        halo.append(f'<polyline points="{d}" stroke-width="{3 * w:.4f}" />')
        core.append(f'<polyline points="{d}" stroke="{_hex(rgb)}" stroke-width="{w:.4f}" />')
    t = _hex(tint)
    extra = (f'<g fill="none" stroke="{t}" stroke-opacity="0.55" stroke-linecap="round" stroke-linejoin="round" '
             f'style="fill:{t};fill-opacity:0.55">' + "".join(halo) + "</g>\n"
             '<g fill="none" stroke-opacity="1" stroke-linecap="round" stroke-linejoin="round">' + "".join(core)
             + "</g>\n")
    i = svg_text.rfind("</svg>")
    return svg_text[:i] + extra + svg_text[i:] if i >= 0 else svg_text


def ratsnest_svg(svg_text: str, unconnected: list, origin_nm: tuple, *, width_mm: float = 0.25) -> str:
    """Append KiCad's DRC ``unconnected_items`` (each: two item anchors ``items[i].pos`` in mm, KiCad frame) as
    blue lines with a dot at each end, the open ratsnest after the zone refill (K1: the report's preview shows
    what is still open, as the harness compare PNGs do). The anchors are KiCad's item positions (pad centre,
    track start), so a line says which items are apart, not the exact gap. O(U)."""
    from toporlib.drc import ratsnest_marks  # noqa: PLC0415

    ox, oy = origin_nm[0] / MM, origin_nm[1] / MM
    mk = ratsnest_marks(unconnected)
    parts = []
    for x0, y0, x1, y1 in mk["lines"]:
        a, b = (x0 - ox, y0 - oy), (x1 - ox, y1 - oy)
        parts.append(f'<line x1="{a[0]:.4f}" y1="{a[1]:.4f}" x2="{b[0]:.4f}" y2="{b[1]:.4f}" />')
        parts += [f'<circle cx="{x:.4f}" cy="{y:.4f}" r="{1.6 * width_mm:.4f}" style="fill:{_hex(RATSNEST_RGB)}" />'
                  for x, y in (a, b)]
    # a zone's pos is its outline anchor, not the break: the other end gets a ring ("not joined to its pour"); a
    # zone <-> zone pair (a pour piece cut off) is only counted in the legend
    parts += [f'<circle cx="{x - ox:.4f}" cy="{y - oy:.4f}" r="{4 * width_mm:.4f}" />' for x, y, _ in mk["rings"]]
    if not parts:
        return svg_text
    extra = (f'<g fill="none" stroke="{_hex(RATSNEST_RGB)}" stroke-width="{width_mm:.4f}" stroke-linecap="round">'
             + "".join(parts) + "</g>\n")
    i = svg_text.rfind("</svg>")
    return svg_text[:i] + extra + svg_text[i:] if i >= 0 else svg_text


def error_points(errors) -> list:
    """The ``(x, y)`` nm positions of engine-reported errors: items with ``at`` ([x, y] nm, KiCad frame; the result's
    ``violations``) or bare pairs; entries without a usable position are dropped. O(errors)."""
    pts = []
    for e in errors or []:
        at = e.get("at") if isinstance(e, dict) else e
        try:
            pts.append((float(at[0]), float(at[1])))
        except (TypeError, IndexError, KeyError, ValueError):
            continue
    return pts


def error_dot_radius(board_mm: float, per_board: float = 120.0) -> float:
    """Dot radius (mm) readable at preview scale: at least ERROR_DOT_R_MM, else the board's longer side / `per_board`
    (120: about 6 px in the 700 px result panel; 60: the same in the progress dialog's smaller box). O(1)."""
    return max(ERROR_DOT_R_MM, board_mm / per_board)


def error_dots(points: list, origin_nm: tuple, *, r_mm: float = ERROR_DOT_R_MM) -> str:
    """SVG elements: one filled yellow dot with a dark outline per point (nm, KiCad frame), at
    ``(nm - origin) / MM`` mm. O(points)."""
    if not points:
        return ""
    ox, oy = origin_nm
    dots = "".join(f'<circle cx="{(x - ox) / MM:.4f}" cy="{(y - oy) / MM:.4f}" r="{r_mm:.4f}" />' for x, y in points)
    return (f'<g class="topor-errors" fill="{_hex(ERROR_DOT_RGB)}" stroke="{_hex(ERROR_DOT_EDGE_RGB)}" '
            f'stroke-width="{r_mm * 0.3:.4f}">' + dots + "</g>\n")


def errors_svg(svg_text: str, errors, origin_nm: tuple, *, r_mm: float = ERROR_DOT_R_MM) -> str:
    """Append :func:`error_dots` of `errors` (:func:`error_points`) on top of `svg_text` (the last layer drawn).
    O(errors)."""
    extra = error_dots(error_points(errors), origin_nm, r_mm=r_mm)
    i = svg_text.rfind("</svg>")
    return svg_text[:i] + extra + svg_text[i:] if extra and i >= 0 else svg_text


# ---------------------------------------------------------------- kicad-cli
def export_svg(pcb: Path, out_svg: Path, layers=SVG_LAYERS, *, timeout_s: float | None = None,
               on_poll=None) -> Path:
    """Board-area SVG of `pcb` (command in the module doc). Raises RuntimeError on failure; `timeout_s` / `on_poll` as in
    :func:`toporlib.kicad_cli.run_cli` (KicadCliTimeout / KicadCliCancelled). O(kicad-cli)."""
    cli = kicad_cli()
    if not Path(cli).is_file():
        raise RuntimeError(f"kicad-cli not found: {cli}")
    out_svg = Path(out_svg)
    out_svg.parent.mkdir(parents=True, exist_ok=True)
    cmd = [str(cli), "pcb", "export", "svg", "--layers", ",".join(layers), "--exclude-drawing-sheet",
           "--page-size-mode", "2", "--mode-single", "-o", str(out_svg), str(pcb)]
    proc = run_cli(cmd, timeout_s=timeout_s, on_poll=on_poll)
    if proc.returncode != 0 or not out_svg.is_file():
        raise RuntimeError(f"kicad-cli svg export failed (exit {proc.returncode}) on {pcb}: {proc.stderr.strip()}")
    return out_svg


_FILL_GROUP = re.compile(r'<g style="fill:#([0-9A-Fa-f]{6}); fill-opacity:1\.0000; stroke:none;">')


def layer_colours(svg_text: str, copper_ids=(0, 2)) -> dict:
    """Copper layer colours of the export (theme-independent): the distinct opaque fill groups appear in the
    order of the exported layers, so the first is F.Cu, the second B.Cu (white = drill holes). {} when the
    export has fewer groups. O(len(svg))."""
    seen: list = []
    for m in _FILL_GROUP.finditer(svg_text):
        c = tuple(int(m.group(1)[i:i + 2], 16) for i in (0, 2, 4))
        if c != (255, 255, 255) and c not in seen:
            seen.append(c)
    return {lid: c for lid, c in zip(copper_ids, seen)}


_SVG_SIZE = re.compile(r'width="([0-9.]+)mm"\s+height="([0-9.]+)mm"')


def _svg_mm(text: str) -> tuple | None:
    m = _SVG_SIZE.search(text)
    return (float(m.group(1)), float(m.group(2))) if m else None


# ---------------------------------------------------------------- render
#: the separate board images are rasterised at this multiple of the composite's scale (sharp up to 200 % zoom)
PANEL_HIRES = 2


def panel_paths(out_png) -> dict:
    """``{"before": <stem>-before.png, "after": <stem>-after.png}`` next to the composite preview PNG: the two boards
    as separate images (the preview dialog shows one pane each). O(1)."""
    p = Path(out_png)
    return {k: p.with_name(f"{p.stem}-{k}.png") for k in ("before", "after")}


def legend_path(out_png) -> Path:
    """``<stem>-legend.json`` next to the composite: ``[{"label", "rgb"}]`` of the legend drawn under it, for the
    dialog's own legend row (the separate images carry none). O(1)."""
    p = Path(out_png)
    return p.with_name(f"{p.stem}-legend.json")


def _rasterise(svg: Path, scale: float):
    import wx.svg

    img = wx.svg.SVGimage.CreateFromFile(str(svg))
    w, h = max(1, int(round(img.width * scale))), max(1, int(round(img.height * scale)))
    return img.ConvertToBitmap(scale=scale, width=w, height=h), img


def render(before_pcb: Path, after_pcb: Path, out_png: Path, caption, *, new_items: list | None = None,
           outline: list | None = None, layer_names: list | None = None, panel_px: tuple = (700, 760),
           timeout_s: float | None = None, on_poll=None) -> Path:
    """Compose the preview PNG; see :func:`render_ex` (this returns only the path)."""
    return render_ex(before_pcb, after_pcb, out_png, caption, new_items=new_items, outline=outline,
                     layer_names=layer_names, panel_px=panel_px, timeout_s=timeout_s, on_poll=on_poll)[0]


def render_ex(before_pcb: Path, after_pcb: Path, out_png: Path, caption, *, new_items: list | None = None,
              outline: list | None = None, layer_names: list | None = None,
              panel_px: tuple = (700, 760), timeout_s: float | None = None, on_poll=None,
              unconnected_before: list | None = None, unconnected_after: list | None = None,
              errors: list | None = None) -> tuple:
    """Export both boards, draw them side by side with `caption` (str or list of lines) above, the panel titles
    ``Current board`` / ``Result`` and a legend below; write `out_png`. Returns ``(out_png, notes)``; `notes`
    are report lines about what the render could not do (e.g. highlight skipped). `unconnected_before` /
    `unconnected_after`: KiCad DRC unconnected items of the two boards, drawn blue (:func:`ratsnest_svg`). `errors`:
    the engine-reported errors of the result (``violations``, each with ``at`` nm), a yellow dot each in the Result
    panel on top of everything (:func:`errors_svg`). Needs a
    ``wx.App``."""
    import wx
    import wx.svg

    if wx.GetApp() is None:
        raise RuntimeError("preview.render needs a wx.App (the caller creates it; no window is shown)")
    out_png = Path(out_png)
    work = out_png.parent / "preview-work"
    work.mkdir(parents=True, exist_ok=True)
    layers = tuple(layer_names or ()) + ("Edge.Cuts",) if layer_names else SVG_LAYERS
    notes: list = []
    svg_b = export_svg(before_pcb, work / "before.svg", layers, timeout_s=timeout_s, on_poll=on_poll)
    svg_a = export_svg(after_pcb, work / "after.svg", layers, timeout_s=timeout_s, on_poll=on_poll)

    bg = wx.SystemSettings.GetColour(wx.SYS_COLOUR_WINDOW)
    fg = wx.SystemSettings.GetColour(wx.SYS_COLOUR_WINDOWTEXT)
    tint = pick_tint((bg.Red(), bg.Green(), bg.Blue()))
    svg_a_draw = svg_a
    text = svg_a.read_text()
    lay_rgb = layer_colours(text)
    if new_items:
        org, size = outline_origin(outline), _svg_mm(text)
        if org is None or size is None:
            notes.append("highlight skipped: no board outline / SVG size")
        elif abs(size[0] - (org[2] - org[0]) / MM) > 0.3 or abs(size[1] - (org[3] - org[1]) / MM) > 0.3:
            notes.append("highlight skipped: SVG size does not match the model outline")
        else:
            svg_a_draw = work / "after-highlight.svg"
            svg_a_draw.write_text(overlay_svg(text, new_items, (org[0], org[1]), tint, layer_rgb=lay_rgb))
    notes.append("existing copper is not dimmed in the Result panel (needs a re-styled export)")
    org = outline_origin(outline)
    if org is not None and (unconnected_before or unconnected_after):
        for name, unc in (("before", unconnected_before), ("after", unconnected_after)):
            if not unc:
                continue
            src = svg_b if name == "before" else svg_a_draw
            dst = work / f"{name}-ratsnest.svg"
            dst.write_text(ratsnest_svg(Path(src).read_text(), unc, (org[0], org[1])))
            if name == "before":
                svg_b = dst
            else:
                svg_a_draw = dst

    n_err = len(error_points(errors))
    if n_err:
        if org is None:
            notes.append("error dots skipped: no board outline")
        else:
            dst = work / "after-errors.svg"
            # readable at preview scale: at least ERROR_DOT_R_MM, about 6 px at the 700 px panel on a large board
            big = max((org[2] - org[0]), (org[3] - org[1])) / MM
            dst.write_text(errors_svg(Path(svg_a_draw).read_text(), errors, (org[0], org[1]),
                                      r_mm=error_dot_radius(big)))
            svg_a_draw = dst

    probe = wx.svg.SVGimage.CreateFromFile(str(svg_b))
    pw, ph = float(probe.width) or 1.0, float(probe.height) or 1.0
    scale = min(panel_px[0] / pw, panel_px[1] / ph)
    scale = max(0.5, scale)
    bmp_b, _ = _rasterise(svg_b, scale)
    bmp_a, _ = _rasterise(svg_a_draw, scale)
    # the two boards as separate images for the preview dialog (one pane each, scaled to its pane), rasterised at
    # PANEL_HIRES x the composite's scale so a large pane stays sharp
    for key, dst in panel_paths(out_png).items():
        hi, _ = _rasterise(svg_b if key == "before" else svg_a_draw, scale * PANEL_HIRES)
        if not hi.SaveFile(str(dst), wx.BITMAP_TYPE_PNG):
            raise RuntimeError(f"could not write {dst}")

    lines = [caption] if isinstance(caption, str) else list(caption)
    m, gap, lh = 16, 16, 20
    pw_px, ph_px = bmp_b.GetWidth(), bmp_b.GetHeight()
    head_h = lh * (len(lines) + 1) + 4
    total_w = max(2 * pw_px + gap + 2 * m, 480)
    total_h = m + head_h + ph_px + lh * 2 + m
    canvas = wx.Bitmap(total_w, total_h)
    dc = wx.MemoryDC(canvas)
    dc.SetBackground(wx.Brush(bg))
    dc.Clear()
    font = wx.Font(wx.FontInfo(10).Family(wx.FONTFAMILY_SWISS))
    bold = wx.Font(wx.FontInfo(10).Family(wx.FONTFAMILY_SWISS).Bold())
    dc.SetTextForeground(fg)
    dc.SetFont(font)
    y = m
    for ln in lines:
        dc.DrawText(str(ln), m, y)
        y += lh
    y += 4
    x0 = m + (total_w - 2 * m - (2 * pw_px + gap)) // 2
    dc.SetFont(bold)
    dc.DrawText("Current board", x0, y)
    dc.DrawText("Result (best so far, what Accept writes)", x0 + pw_px + gap, y)
    y += lh
    for i, bmp in enumerate((bmp_b, bmp_a)):
        px = x0 + i * (pw_px + gap)
        dc.DrawBitmap(bmp, px, y, True)
        dc.SetPen(wx.Pen(wx.SystemSettings.GetColour(wx.SYS_COLOUR_GRAYTEXT), 1))
        dc.SetBrush(wx.TRANSPARENT_BRUSH)
        dc.DrawRectangle(px - 1, y - 1, pw_px + 2, ph_px + 2)
    y += ph_px + 6
    dc.SetFont(font)
    dc.SetTextForeground(fg)
    x = m
    dc.DrawText("Legend:", x, y)
    x += dc.GetTextExtent("Legend:")[0] + 10
    legend = [("F.Cu", lay_rgb.get(0)), ("B.Cu", lay_rgb.get(2)), ("new copper (highlighted)", tint)]
    if unconnected_before or unconnected_after:
        from toporlib.drc import ratsnest_caption, ratsnest_marks  # noqa: PLC0415
        legend.append((f"open connection (KiCad DRC unconnected: {len(unconnected_before or [])} before, "
                       f"{len(unconnected_after or [])} after"
                       f"{ratsnest_caption(ratsnest_marks(unconnected_after))})", RATSNEST_RGB))
    if n_err and org is not None:
        legend.append((f"yellow dot = engine-reported rule violation, {n_err}", ERROR_DOT_RGB))
    legend_path(out_png).write_text(json.dumps(
        [{"label": label, "rgb": list(rgb) if rgb is not None else None} for label, rgb in legend]))
    for label, rgb in legend:
        if rgb is not None:
            dc.SetBrush(wx.Brush(wx.Colour(*rgb)))
            dc.SetPen(wx.Pen(wx.SystemSettings.GetColour(wx.SYS_COLOUR_GRAYTEXT), 1))
            dc.DrawRectangle(x, y + 3, 12, 12)
            x += 18
        dc.DrawText(label, x, y)
        x += dc.GetTextExtent(label)[0] + 16
    dc.SelectObject(wx.NullBitmap)
    if not canvas.SaveFile(str(out_png), wx.BITMAP_TYPE_PNG):
        raise RuntimeError(f"could not write {out_png}")
    return out_png, notes


# ---------------------------------------------------------------- live board image (progress dialog, last-preview)
#: the live image's board ground and outline (KiCad's default board colours, as the post-run preview's export)
LIVE_BOARD_RGB = (0, 16, 35)
LIVE_EDGE_RGB = (208, 210, 205)
#: existing copper (pads, kept tracks, vias) is drawn at this opacity under the result's copper
LIVE_BASE_OPACITY = 0.45


def _pt(p) -> tuple:
    if isinstance(p, dict):
        return (p["x"], p["y"])
    return (p[0], p[1])


def live_base(model: dict) -> dict | None:
    """The fixed part of the progress dialog's board image (last-preview), from the engine model the plugin built
    (KiCad frame, nm): ``{"origin": (x, y) nm, "size": (w, h) mm, "svg": <elements>}`` with the board outline, the
    pads (rotated rect / oval / round-rect / circle / polygon, per their first copper layer's colour) and the existing
    tracks and vias, dimmed. None without an outline. Built once per run; no kicad-cli. O(pads + kept + vias)."""
    box = outline_origin([{**p, **{k: list(_pt(p[k])) for k in ("a", "b", "start", "mid", "end") if k in p}}
                          for p in model.get("outline") or []])
    if box is None:
        return None
    ox, oy = box[0], box[1]

    def mm(v) -> str:
        return f"{v / MM:.4f}"

    def xy(p) -> tuple:
        x, y = _pt(p)
        return (x - ox) / MM, (y - oy) / MM

    def col(layers) -> str:
        lay = [int(x) for x in layers or []]
        if 0 in lay:
            return _hex(_LAYER_RGB[0])
        if 2 in lay:
            return _hex(_LAYER_RGB[2])
        return _hex(_INNER_RGB)

    parts = []
    for p in model.get("outline") or []:
        if p.get("kind") == "arc":
            pts = geom.flatten_arc(tuple(_pt(p["start"])), tuple(_pt(p["mid"])), tuple(_pt(p["end"])), 5000)
        else:
            pts = [_pt(p["a"]), _pt(p["b"])]
        d = " ".join(f"{(q[0] - ox) / MM:.4f},{(q[1] - oy) / MM:.4f}" for q in pts)
        parts.append(f'<polyline points="{d}" fill="none" stroke="{_hex(LIVE_EDGE_RGB)}" stroke-width="0.15" />')
    for it in model.get("kept") or []:
        prim = it.get("prim") or {}
        if prim.get("kind") == "arc":
            pts = geom.flatten_arc(tuple(_pt(prim["start"])), tuple(_pt(prim["mid"])), tuple(_pt(prim["end"])), 5000)
        elif prim.get("kind") == "seg":
            pts = [_pt(prim["a"]), _pt(prim["b"])]
        else:
            continue
        d = " ".join(f"{(q[0] - ox) / MM:.4f},{(q[1] - oy) / MM:.4f}" for q in pts)
        parts.append(f'<polyline points="{d}" fill="none" stroke="{col([it.get("layer")])}" '
                     f'stroke-width="{mm(it.get("width", 0))}" stroke-linecap="round" />')
    for v in model.get("vias") or []:
        x, y = xy(v["at"])
        parts.append(f'<circle cx="{x:.4f}" cy="{y:.4f}" r="{v.get("d", 0) / 2 / MM:.4f}" fill="#C8C8C8" />')
    for pad in model.get("pads") or []:
        shapes = pad.get("shapes") or {}
        if not shapes:
            continue
        key = sorted(shapes, key=lambda k: int(k))[0]
        sh, fill = shapes[key], col(pad.get("layers") or [int(key)])
        cx, cy = xy(pad["center"])
        rot = -float(pad.get("rotation_deg") or 0.0)
        kind = sh.get("kind")
        if kind == "circle":
            parts.append(f'<circle cx="{cx:.4f}" cy="{cy:.4f}" r="{sh["d"] / 2 / MM:.4f}" fill="{fill}" />')
        elif kind in ("rect", "roundrect", "oval"):
            w, h = sh["w"] / MM, sh["h"] / MM
            r = min(w, h) / 2 if kind == "oval" else (sh.get("rc", 0) / MM if kind == "roundrect" else 0.0)
            parts.append(f'<rect x="{-w / 2:.4f}" y="{-h / 2:.4f}" width="{w:.4f}" height="{h:.4f}" rx="{r:.4f}" '
                         f'fill="{fill}" transform="translate({cx:.4f},{cy:.4f}) rotate({rot:.3f})" />')
        elif kind == "poly" and sh.get("pts"):
            d = " ".join("{:.4f},{:.4f}".format(*xy(q)) for q in sh["pts"])
            parts.append(f'<polygon points="{d}" fill="{fill}" />')
        drill = pad.get("drill")
        if drill:
            parts.append(f'<circle cx="{cx:.4f}" cy="{cy:.4f}" r="{min(drill["w"], drill["h"]) / 2 / MM:.4f}" '
                         f'fill="{_hex(LIVE_BOARD_RGB)}" />')
    size = ((box[2] - box[0]) / MM, (box[3] - box[1]) / MM)
    return {"origin": (ox, oy), "size": size,
            "svg": f'<g opacity="{LIVE_BASE_OPACITY}">' + "".join(parts) + "</g>\n"}


def live_svg(base: dict, items: list, errors=None, *, plan: bool = False) -> str:
    """The progress dialog's board image as SVG text (mm units, origin at the outline's minimum corner): the board
    ground, `base` (:func:`live_base`) and `items` (a sketch's tracks and vias, KiCad frame) in their layers'
    default colours on top, then `errors` (yellow dots, :func:`error_dots`; positions only when the engine
    exports them). `plan`: the sketch is a plan, its dots are its predicted errors, drawn at
    :data:`PLAN_DOT_SCALE` of the copper dots' radius. O(items)."""
    ox, oy = base["origin"]
    w, h = base["size"]
    m = 0.5  # mm of margin around the outline
    core = []
    for it in items or []:
        if it.get("kind") == "via":
            x, y = (it["at"][0] - ox) / MM, (it["at"][1] - oy) / MM
            core.append(f'<circle cx="{x:.4f}" cy="{y:.4f}" r="{it["d"] / 2 / MM:.4f}" fill="#E0E0E0" />')
            continue
        p = it.get("prim") or {}
        if p.get("kind") == "arc":
            pts = geom.flatten_arc(tuple(p["start"]), tuple(p["mid"]), tuple(p["end"]), 2000)
        elif p.get("kind") == "seg":
            pts = [p["a"], p["b"]]
        else:
            continue
        d = " ".join(f"{(q[0] - ox) / MM:.4f},{(q[1] - oy) / MM:.4f}" for q in pts)
        rgb = _LAYER_RGB.get(int(it.get("layer", -1)), _INNER_RGB)
        core.append(f'<polyline points="{d}" fill="none" stroke="{_hex(rgb)}" stroke-width="{it["width"] / MM:.4f}" '
                    f'stroke-linecap="round" stroke-linejoin="round" />')
    big = max(w, h)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w + 2 * m:.4f}mm" height="{h + 2 * m:.4f}mm" '
            f'viewBox="{-m:.4f} {-m:.4f} {w + 2 * m:.4f} {h + 2 * m:.4f}">\n'
            f'<rect x="{-m:.4f}" y="{-m:.4f}" width="{w + 2 * m:.4f}" height="{h + 2 * m:.4f}" '
            f'fill="{_hex(LIVE_BOARD_RGB)}" />\n' + base["svg"] + "<g>" + "".join(core) + "</g>\n"
            + error_dots(error_points(errors), (ox, oy), r_mm=live_dot_radius(big, plan)) + "</svg>\n")


def live_dot_radius(board_mm: float, plan: bool) -> float:
    """The progress dialog's dot radius (mm): :func:`error_dot_radius` for the dialog's box (about 6 px), a plan
    sketch's dots :data:`PLAN_DOT_SCALE` of it. O(1)."""
    r = error_dot_radius(board_mm, 60.0)
    return r * PLAN_DOT_SCALE if plan else r
