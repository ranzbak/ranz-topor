"""draw-loss-shorts r3 mutants (E short ramp, drawing via_search_room): each mutant is one text
replacement in a copy of engine/; the targeted release tests run against it (lib tests of viaopt/draw + the
integration binaries that route through E and the drawing's via search); killed = a test fails. Run on the VM (one
tree, one target dir per group, mutants one after another so the build is incremental).

usage: python3 tools/dls_r3_mut.py OUT_DIR GROUP     (GROUP: e | d | r | r4 | cs; results OUT_DIR/mutants-GROUP.json)"""
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TESTS = ["topo_dvn", "topo_cm1_room", "topo_vias54", "topo_thick_layer", "topo_via_band_side"]
LIB = ["viaopt", "draw::", "via_reach", "via_site_short"]
V, D = "src/topo/viaopt.rs", "src/topo/draw.rs"
MUTANTS = {
    "e": [
        ("E1 no short ramp", V, "        short * (1.0 - (-d / SHORT_RAMP_NM).exp())\n", "        let _ = short;\n        0.0 * d\n"),
        ("E2 obstacle deficit not fixed", V, "        let d = req - dist_poly(p, &ob.poly);\n        fixed = fixed.max(d);\n", "        let d = req - dist_poly(p, &ob.poly);\n"),
        ("E3 via deficit not fixed", V, "        let d = need - (p - s2.p).len();\n        fixed = fixed.max(d);\n", "        let d = need - (p - s2.p).len();\n"),
        ("E4 beyond not fixed", V, "        fixed = fixed.max(-room);\n", ""),
        ("E5 short price = one clearance", V, "    deficit_price(2.0 * rv + c, c)\n", "    deficit_price(c + 0.0 * rv, c)\n"),
    ],
    "d": [
        ("D1 no search short price", D, "    if on {\n        price + search_short_price(", "    if false {\n        price + search_short_price("),
        ("D1b call site ignores the option", D, "search_site_price(room_on || reach_on, price,", "search_site_price(reach_on, price,"),
        ("D3 first size decides", D, "Some(x) if x.1 < 0.0 && !last => (None, Some(x)),", "Some(x) if false && !last => (None, Some(x)),"),
        ("D4 carried site never preferred", D, "(Some(o), Some(b)) => Some(if o.0 <= b.0 { o } else { b }),", "(Some(_), Some(b)) => Some(b),"),
        ("D5 short price without ramp size", D, "    let x = 2.0 + c / dv.max(1.0);\n", "    let x = 0.0 * c / dv.max(1.0);\n"),
    ],
}
# r4 (`[drawing] via_reach_short`): the reach short depth and its price in the via search.
MUTANTS["r4"] = [
    ("R1 reach short not recorded", D, "                        short = short.max(-(v.gap as f64));\n", ""),
    ("R2 reach short only out of class", D, "                    if n2 != net && v.gap <= 0 {\n                        short", "                    if n2 != net && v.gap <= 0 && !crossed.contains(&(k, n2, -1)) {\n                        short"),
    ("R3 short room ignores the reach", D, "    let b = if reach_on && reach_short > 0.0 { -reach_short }", "    let b = if false && reach_short > 0.0 { -reach_short }"),
    ("R6 no reach short reads as room 0", D, "    let b = if reach_on && reach_short > 0.0 { -reach_short }", "    let b = if reach_on { -reach_short }"),
    ("R4 short room sums nothing (max)", D, "    a.min(b)\n", "    a.max(b)\n"),
    ("R5 call site: reach short unpriced", D, "search_site_price(room_on || reach_on, price,", "search_site_price(room_on, price,"),
    ("R7 carry ignores the reach short", D, "        let carry = if reach_on && room_on { room_s } else { room };", "        let carry = room;"),
]
# r3 fix round: the survivors of the VM run (dlsr3) against the new killing tests; the killing
# tests are lib tests, so `MUT_LIB_ONLY=1` runs only those.
MUTANTS["r"] = [m for m in MUTANTS["e"] + MUTANTS["d"] if m[0].split()[0] in ("E2", "E3", "E4", "D1", "D1b")]
# lead 2026-11-27: the call-site mutants against the Drawer fixture test (via_site_short).
MUTANTS["cs"] = [m for m in MUTANTS["d"] + MUTANTS["r4"] if m[0].split()[0] in ("D1b", "R5", "R7")]


def main():
    out = Path(sys.argv[1])
    group = sys.argv[2]
    out.mkdir(parents=True, exist_ok=True)
    tree = out / f"mut-tree-{group}"
    target = out / f"mut-target-{group}"
    if tree.exists():
        shutil.rmtree(tree)
    shutil.copytree(ROOT / "engine", tree, ignore=shutil.ignore_patterns("target"))
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_BUILD_JOBS=os.environ.get("RAYON_NUM_THREADS", "4"), RUST_TEST_THREADS="4")
    res = []
    for name, f, old, new in MUTANTS[group]:
        src = (ROOT / "engine" / f).read_text()
        if src.count(old) != 1:
            res.append({"mutant": name, "result": f"NOT APPLIED ({src.count(old)} matches)"})
            print(name, "NOT APPLIED", flush=True)
            continue
        for g in (V, D):
            shutil.copy(ROOT / "engine" / g, tree / g)
        (tree / f).write_text(src.replace(old, new))
        for g in (V, D):
            os.utime(tree / g)
        t0 = time.time()
        log = ""
        for args in [["--lib", "--", *LIB]] + ([] if os.environ.get("MUT_LIB_ONLY") else [["--test", t] for t in TESTS]):
            cmd = ["cargo", "test", "--release", "--no-fail-fast", "--manifest-path", str(tree / "Cargo.toml"), *args]
            p = subprocess.run(cmd, env=env, capture_output=True, text=True)
            log += p.stdout + p.stderr
        failed = sorted({ln.split()[1] for ln in log.splitlines() if ln.startswith("test ") and ln.rstrip().endswith("FAILED")})
        built = "test result:" in log
        verdict = "BUILD FAILED" if not built else ("killed" if failed else "survived")
        res.append({"mutant": name, "result": verdict, "failed": failed, "s": round(time.time() - t0)})
        (out / f"mut-{name.split()[0]}.log").write_text(log[-20000:])
        print(name, verdict, failed, flush=True)
    (out / f"mutants-{group}.json").write_text(json.dumps(res, indent=1))


if __name__ == "__main__":
    main()
