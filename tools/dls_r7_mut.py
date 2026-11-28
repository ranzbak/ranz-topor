"""draw-loss-shorts r7 mutants: kept vias stepping aside (core.rs draw_beside_kept), the forced via's terminal
sites and the shorting class site giving way (draw.rs). Each mutant is one text replacement in a copy of engine/;
the targeted release tests run against it; killed = a test fails.

usage: python3 tools/dls_r7_mut.py OUT_DIR r7|r8|r9     (results OUT_DIR/mutants-<group>.json)"""
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
C, D, V = "src/topo/core.rs", "src/topo/draw.rs", "src/topo/viaopt.rs"
FILES = [C, D, V]
TESTS = {"r7": (["topo::core::tests::kept_vias", "a_shorting_class_via", "force_sites", "force_via"], ["topo_via_band_side"]),
         "r8": (["topo::core::tests::kept_vias", "a_shorting_class_via", "force_sites", "force_via", "force_site_key", "carry_price", "deficit_cost"], ["topo_via_band_side"]),
         "r9": (["topo::core::tests", "a_shorting_class_via", "way_cross_short", "chord_room_of_undrawn", "a_forced_class_via_takes", "kept_vias_beside", "force_via", "the_way_to_a_site"], ["topo_via_band_side", "topo_d2", "topo_draw_absorb"])}
MUTANTS = {
    "r7": [
        ("A1 no step aside", C, "        if !wo.ok && !kept_vias.is_empty() {\n            wo = draw_beside_kept(", "        if false {\n            wo = draw_beside_kept("),
        ("A2 kept sets never yield", C, "if viols.iter().any(|v| draw::against_item(&v.against).is_some_and(|i| mine.contains(&i))) {", "if false {"),
        ("A3 kept sets always yield", C, "if viols.iter().any(|v| draw::against_item(&v.against).is_some_and(|i| mine.contains(&i))) {", "if true {"),
        ("A4 kept sets not committed again", C, "        dr.commit_vias(f, &plans[&f], &vs, Vec::new(), &mut hs);\n", ""),
        ("A5 yield not counted", C, "            kept.remove(&f);\n            *yielded += 1;", "            kept.remove(&f);"),
        ("F1 no terminal sites", D, "        sites.extend([(ka == 0).then(|| (0, pr.pos[wi.a])), (kb >= wi.passes.len()).then(|| (kb, pr.pos[wi.b]))].into_iter().flatten());\n", ""),
        ("F2 only the start terminal", D, "(kb >= wi.passes.len()).then(|| (kb, pr.pos[wi.b]))", "None"),
        ("G1 class site never gives way (body)", D, "    in_class[0] > 0.0 && any.is_some_and(|a| a[0] <= 0.0)", "    false"),
        ("G2 gives way without a short", D, "    in_class[0] > 0.0 && any.is_some_and(|a| a[0] <= 0.0)", "    any.is_some_and(|a| a[0] <= 0.0)"),
        ("G4 gives way to a smaller short", D, "    in_class[0] > 0.0 && any.is_some_and(|a| a[0] <= 0.0)", "    in_class[0] > 0.0 && any.is_some_and(|a| force_via_better(a, in_class))"),
        ("G3 shorting class site kept (call site)", D, "let (forced_in, short_in) = if forced_in.as_ref().is_some_and(|f| viol_key(&f.3).0 > 0.0) {", "let (forced_in, short_in) = if false {"),
    ],
    # r8 (usage: python3 tools/dls_r7_mut.py OUT_DIR r8): forced vias' planned room and carry price, E's pair margin,
    # never drop's priced drawing on both via sets; A4/G3 again
    "r8": [
        ("H1 forced key ignores planned room", D, "        key[0] += super::core::room_short(r, dv);\n", ""),
        ("H2 planned room counts drawn wires", D, "|| (undrawn && self.drawn_once[o])", ""),
        ("H3 no carry price", D, "    let x = ((w - std::f64::consts::PI * drill) / w).max(0.0);\n    x + x * x", "    0.0"),
        ("H4 forced search keeps the carrying sizes only", D, "self.force_via(w, plan, i, ka, kb.max(ka), &all_sizes, Some(&crossed))", "self.force_via(w, plan, i, ka, kb.max(ka), &sizes, Some(&crossed))"),
        ("H5 no pair margin", V, "let soft = if (cx.pair_net)(wu.net) { cu } else { 0.0 };", "let soft = 0.0;"),
        ("H6 no drawing probe", C, "if let (Some((kvs, kv, _)), Some((Ok(fvs), _))) = (fallback.as_ref(), fresh.as_ref()) {", "if let (Some((kvs, kv, _)), Some((Ok(fvs), _)), true) = (fallback.as_ref(), fresh.as_ref(), false) {"),
        ("H7 probe ties flip the order", C, "                    if k != f {\n", "                    if true {\n"),
        ("A4 kept sets not committed again", C, "        dr.commit_vias(f, &plans[&f], &vs, Vec::new(), &mut hs);\n", ""),
        ("G3 shorting class site kept (call site)", D, "let (forced_in, short_in) = if forced_in.as_ref().is_some_and(|f| f.4[0] > 0.0) {", "let (forced_in, short_in) = if false {"),
    ],
    # r9 (usage: python3 tools/dls_r7_mut.py OUT_DIR r9): the trace's way out of the class priced, the probe's joint
    # restored, co-located own-net vias shared in the result; the r8 survivors A4/G3/H2/H4/H7 again
    "r9": [
        ("W1 any site: way not priced", D, "                    key[0] += way_cross_short(self.way_depth(w, k, p, plan.layers[i], plan.layers[i + 1], anchors.0, anchors.1), wi.w);\n", ""),
        ("W5 way = chord reach only (r10)", D, "        let a = reach(la).min(self.run_cross_depth(w, la, &[prev, p]));", "        let a = reach(la);"),
        ("W2 out-of-class legal site always wins", D, "forced_in.is_none() && oob.as_ref().is_some_and(oob_wins)", "forced_in.is_none() && oob.is_some()"),
        ("W3 gives way only to a short-free site", D, "    in_class[0] > 0.0 && any.is_some_and(|a| force_via_better(a, in_class))", "    in_class[0] > 0.0 && any.is_some_and(|a| a[0] <= 0.0)"),
        ("W4 way weight 1", D, "WAY_CROSS_WEIGHT * super::factors::violation_amount(depth, w)", "super::factors::violation_amount(depth, w)"),
        ("J1 probe leaves the joint counts", C, "                dr.joint = joint0;\n", ""),
        ("S1 co-located vias not shared", C, "    if let Item::Via(v) = it {\n        match seen.entry(", "    if let (Item::Via(v), true) = (it, false) {\n        match seen.entry("),
        ("S2 shared via keeps the first size", C, "                    if v.d > u.d {", "                    if false {"),
        ("A4 kept sets not committed again", C, "        dr.commit_vias(f, &plans[&f], &vs, Vec::new(), &mut hs);\n", ""),
        ("G3 shorting class site kept (call site)", D, "let (forced_in, short_in) = if forced_in.as_ref().is_some_and(|f| f.4[0] > 0.0) {", "let (forced_in, short_in) = if false {"),
        ("H2 planned room counts drawn wires", D, "|| (undrawn && self.drawn_once[o])", ""),
        ("H4 forced search keeps the carrying sizes only", D, "self.force_via(w, plan, i, ka, kb.max(ka), &all_sizes, &crossed, true)", "self.force_via(w, plan, i, ka, kb.max(ka), &sizes, &crossed, true)"),
        ("H7 probe ties flip the order", C, "                    if k != f {\n", "                    if true {\n"),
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
    only = os.environ.get("MUT_ONLY", "").split(",")
    for name, f, old, new in MUTANTS[group]:
        if only != [""] and name.split()[0] not in only:
            continue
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
