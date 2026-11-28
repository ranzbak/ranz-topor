"""draw-loss-shorts: list the copper (segments, vias, pads) of a routed board within R mm of a point.
usage: python tools/dls_near.py <pcb> X Y [R]"""
import math
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import harness  # noqa: E402,F401  (KiCad's location variables before the in-process pcbnew)
import pcbnew  # noqa: E402

MM = 1e6


def dseg(p, a, b):
    ax, ay, bx, by = a[0], a[1], b[0], b[1]
    dx, dy = bx - ax, by - ay
    L = dx * dx + dy * dy
    t = 0 if L == 0 else max(0, min(1, ((p[0] - ax) * dx + (p[1] - ay) * dy) / L))
    return math.hypot(ax + t * dx - p[0], ay + t * dy - p[1])


def main():
    b = pcbnew.LoadBoard(sys.argv[1])
    p = (float(sys.argv[2]), float(sys.argv[3]))
    r = float(sys.argv[4]) if len(sys.argv) > 4 else 1.0
    rows = []
    for t in b.GetTracks():
        if t.GetClass() == "PCB_VIA":
            c = (t.GetPosition().x / MM, t.GetPosition().y / MM)
            d = math.hypot(c[0] - p[0], c[1] - p[1])
            if d <= r:
                rows.append((d, f"via  {t.GetNetname():14s} at ({c[0]:.4f},{c[1]:.4f}) d={t.GetWidth(pcbnew.F_Cu)/MM:.3f} drill={t.GetDrillValue()/MM:.3f} uuid={t.m_Uuid.AsString()[:8]}"))
        else:
            a = (t.GetStart().x / MM, t.GetStart().y / MM)
            z = (t.GetEnd().x / MM, t.GetEnd().y / MM)
            d = dseg(p, a, z)
            if d <= r:
                rows.append((d, f"seg  {t.GetNetname():14s} {b.GetLayerName(t.GetLayer())} ({a[0]:.4f},{a[1]:.4f})-({z[0]:.4f},{z[1]:.4f}) w={t.GetWidth()/MM:.4f} dist={d:.3f}"))
    for fp in b.GetFootprints():
        for pd in fp.Pads():
            c = (pd.GetPosition().x / MM, pd.GetPosition().y / MM)
            d = math.hypot(c[0] - p[0], c[1] - p[1])
            if d <= r + 1:
                rows.append((d, f"pad  {pd.GetNetname():14s} {fp.GetReference()}.{pd.GetNumber()} at ({c[0]:.4f},{c[1]:.4f}) size {pd.GetSize(pcbnew.F_Cu).x/MM:.3f}x{pd.GetSize(pcbnew.F_Cu).y/MM:.3f} layers {'F' if pd.IsOnLayer(pcbnew.F_Cu) else ''}{'B' if pd.IsOnLayer(pcbnew.B_Cu) else ''}"))
    for d, s in sorted(rows):
        print(f"{d:6.3f} {s}")


if __name__ == "__main__":
    main()
