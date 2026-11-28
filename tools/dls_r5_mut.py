"""draw-loss-shorts r5 mutants (verifier r1 fix round): the never-drop fallback on kept vias (core.rs), the via
size's shrink price and pi x drill filter (draw.rs), and the verifier's survivors B6/B7 (erbs.rs), E6 (viaopt.rs). Each
mutant is one text replacement in a copy of engine/; the group's targeted release tests run against it; killed = a
test fails. Run on the VM (one tree and target dir per group, mutants one after another: incremental builds).

usage: python3 tools/dls_r5_mut.py OUT_DIR GROUP     (GROUP: d | s | v; results OUT_DIR/mutants-GROUP.json)"""
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
C, D, E, V = "src/topo/core.rs", "src/topo/draw.rs", "src/topo/erbs.rs", "src/topo/viaopt.rs"
FILES = [C, D, E, V]
# group -> (lib test filters, integration test binaries)
TESTS = {
    "d": (["topo::core::tests::kept_vias"], ["topo_via_band_side"]),
    "s": (["shrink_price", "carrying_sizes", "via_size_room_shrinks", "topo::core::tests::shrunk"], []),
    "v": (["erbs_via", "viaopt"], ["topo_via_band_side", "topo_thick_layer"]),
}
MUTANTS = {
    "d": [
        ("K1 kept vias always first", C, "let kept_first = fallback.as_ref().is_some_and(|(_, kv)| kept_vias_win(super::draw::viol_key(kv), fresh_key));",
         "let kept_first = fallback.is_some();"),
        ("K2 kept vias never first", C, "let kept_first = fallback.as_ref().is_some_and(|(_, kv)| kept_vias_win(super::draw::viol_key(kv), fresh_key));",
         "let kept_first = false;"),
        ("K3 shorts not first", C, "Some(f) => kept.0 < f.0 || (kept.0 <= f.0 && kept.1 < f.1),", "Some(f) => kept.1 < f.1,"),
        ("K4 a tie goes to the kept vias", C, "Some(f) => kept.0 < f.0 || (kept.0 <= f.0 && kept.1 < f.1),", "Some(f) => kept.0 < f.0 || (kept.0 <= f.0 && kept.1 <= f.1),"),
        ("K5 kept fallback counted as re-picked", C, "(Some(_), true) => kept_reused += 1,", "(Some(_), true) => kept_repicked += 1,"),
        ("D2 left-over kept vias not released", C, "    for (_, (_, hs)) in std::mem::take(&mut kept_vias) {\n        kept_released += 1;\n        for h in hs {\n            dr.uncommit(h);\n        }\n    }",
         "    for (_, (_, hs)) in std::mem::take(&mut kept_vias) {\n        kept_released += 1;\n        let _ = hs;\n    }"),
        ("D2b left-over kept vias not counted or released", C, "    for (_, (_, hs)) in std::mem::take(&mut kept_vias) {\n        kept_released += 1;\n        for h in hs {\n            dr.uncommit(h);\n        }\n    }", "    let _ = std::mem::take(&mut kept_vias);"),
        ("D3 a failed redraw on kept vias leaves them committed", C,
         "                    for id in ids {\n                        dr.uncommit(id);\n                    }\n                    dr.via_viol.remove(&w);\n                } else {",
         "                    let _ = ids;\n                } else {"),
        ("D4 kept vias not released before the fresh placement", C, "            if let Some((vs, hs)) = kept_vias.remove(&w) {\n                for h in hs {\n                    dr.uncommit(h);\n                }",
         "            if let Some((vs, hs)) = kept_vias.remove(&w) {\n                let _ = hs;"),
        ("T1 vias of wires the limit cuts stay", C, "            for id in via_ids.remove(&w).unwrap_or_default() {\n                dr.uncommit(id);\n            }",
         "            let _ = via_ids.remove(&w);"),
    ],
    "s": [
        ("S1 via_size_room off at the call site", D, "let room_size = self.opts.via_size_room && sizes.len() > 1;", "let room_size = false;"),
        ("S2 no shrink price at the plan's site", D, "let price = pp + if room_size { via_shrink_price(", "let price = pp + if false { via_shrink_price("),
        ("S3 no shrink price in the search", D, "let price = price + if search_room { via_shrink_price(", "let price = price + if false { via_shrink_price("),
        ("S4 no pi x drill filter", D, "let sizes = if self.opts.via_size_room || self.opts.via_search_room { carrying_sizes(", "let sizes = if false { carrying_sizes("),
        ("S5 shrink price linear", D, "    k * room * d_class * (x + x * x)\n", "    k * room * d_class * x\n"),
        ("S6 carrying ignores the drill", D, "i == 0 || std::f64::consts::PI * z.drill as f64 >= w", "i == 0 || w >= 0.0"),
        ("S7 planned reason always room", D, "{ SHRINK_ROOM } else { SHRINK_NO_SITE });", "{ SHRINK_ROOM } else { SHRINK_ROOM });"),
        ("S8 search reason always no site", D, "if search_room && class_best_room { SHRINK_SEARCH_ROOM } else { SHRINK_NO_SITE }", "SHRINK_NO_SITE"),
    ],
    "v": [
        ("B6 the inner cut of a sided via is kept", E, "            if sp.is_some() && c.fp == c.fq {\n                continue;\n            }\n", ""),
        ("B7 sided cut tips keep their detour", E, "            let da = if sp.is_some() { Detour::Auto } else { da };\n", ""),
        ("B7b sided far tips keep their detour", E, "            let db = if sq.is_some() { Detour::Auto } else { db };\n", ""),
        ("E6 graded keeps the maximin gate (body)", V, "    graded || r >= 0.0 || r >= rc\n", "    r >= 0.0 || r >= rc\n"),
        ("E6b graded keeps the maximin gate (call site)", V, "let rule_ok = |r: f64| site_allowed(cx.graded, r, rc);", "let rule_ok = |r: f64| site_allowed(false, r, rc);"),
    ],
}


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
    lib, bins = TESTS[group]
    res = []
    for name, f, old, new in MUTANTS[group]:
        src = (ROOT / "engine" / f).read_text()
        if src.count(old) != 1:
            res.append({"mutant": name, "result": f"NOT APPLIED ({src.count(old)} matches)"})
            print(name, "NOT APPLIED", flush=True)
            continue
        for g in FILES:
            shutil.copy(ROOT / "engine" / g, tree / g)
        (tree / f).write_text(src.replace(old, new))
        for g in FILES:
            os.utime(tree / g)
        t0 = time.time()
        log = ""
        for args in [["--lib", "--", *lib]] + [["--test", t] for t in bins]:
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
