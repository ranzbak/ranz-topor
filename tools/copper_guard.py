#!/usr/bin/env python3
"""Prove a refactor copper-identical: copper_guard.sh <base-rev> <tip-rev> [qm] [esp] [bh26] [--threads N] [--fresh]

For each board (default qm and esp) and each of the two revs: build the engine wheel of that commit (once per rev,
cached), run one det seed-0 route (optimize.rounds=1, runs=1, harness.score_runs, clean env) in the ONE local slot
(scratch/agent-wt/slot.sh, <= 6 threads) and hash the routed copper (scratch/agent-wt/tools/copper_hash.py, input
boards included). Prints `<board>: equal|differs` and exits 0 only when every board is equal.
Cache: scratch/agent-wt/copper-guard-cache/hashes.tsv (rev12 board hash); a base already in it is not re-run.
Seeding from an existing run: copper_guard.py seed <rev> <board> <run-dir/<board>/s0>.
--fresh: do not read or write the cache for the tip (re-route it, e.g. at another thread count).
The hash does not depend on threads or seed 0 order (checked 4 vs 6, report copper-guard); --threads only sets the pool.
Revs are committed revs (git rev-parse); an uncommitted tree is not hashed, commit first. Complexity: 2 routes per board.
"""
import os, subprocess, sys, shutil

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = subprocess.check_output(["git", "-C", HERE, "rev-parse", "--show-toplevel"], text=True).strip()
AGENT = "/home/paul/work/kicad/plugins/topor/scratch/agent-wt"  # shared tools, slot.sh and cache
MAIN = "/home/paul/work/kicad/plugins/topor"
CACHE = f"{AGENT}/copper-guard-cache"
sys.path.insert(0, f"{AGENT}/tools")
import copper_hash  # noqa: E402

BOARDS = {"qm": ("qmtech-minimig", "scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb"),
          "esp": ("esp-rust-board", "scratch/boards/esp-rust-board/4907cec7fec3/esp-rust-board.kicad_pcb"),
          # bh26 = the qmtech-minimig PCB under BornHack-2026 rules; only when named
          "bh26": ("qmtech-bh26", "scratch/boards/qmtech-bh26/qmtech-bh26.kicad_pcb")}


def rev12(r):
    return subprocess.check_output(["git", "-C", REPO, "rev-parse", "--short=12", f"{r}^{{commit}}"], text=True).strip()


def cached(rev, board):
    try:
        for ln in open(f"{CACHE}/hashes.tsv"):
            f = ln.split()
            if f[:2] == [rev, board]:
                return f[2]
    except FileNotFoundError:
        pass
    return None


def store(rev, board, h):
    os.makedirs(CACHE, exist_ok=True)
    open(f"{CACHE}/hashes.tsv", "a").write(f"{rev} {board} {h}\n")


def run_hash(s0dir):
    """copper hash + input hash of a harness run dir, or None."""
    p = copper_hash.routed_pcb(s0dir)
    i = copper_hash.input_hash(s0dir)
    if not p or i is None:
        return None
    return f"{copper_hash.hash_file(p)[:16]}:{i[:16]}"


def sh(cmd, **kw):
    r = subprocess.run(cmd, **kw)
    if r.returncode:
        sys.exit(f"copper_guard: failed ({r.returncode}): {' '.join(cmd)[:200]}")


def build(rev):
    """Source tree and engine wheel of <rev> under the cache; -> (tree, site)."""
    tree, site = f"{CACHE}/src-{rev}", f"{CACHE}/site-{rev}"
    # build into <dir>.tmp and rename, so a failed build is never reused as a finished one
    if not os.path.isdir(tree):
        tmp = tree + ".tmp"
        shutil.rmtree(tmp, ignore_errors=True)
        os.makedirs(tmp)
        # -m: extract with fresh mtimes; git-archive mtimes = commit time, so an older rev built after a newer one
        # into the shared CARGO_TARGET_DIR looked up to date to cargo and routed with the newer engine (FF-2 2026-12-04)
        sh(f"git -C {REPO} archive {rev} | tar -x -m -C {tmp}", shell=True)
        os.makedirs(f"{tmp}/scratch", exist_ok=True)
        os.symlink(f"{MAIN}/scratch/boards", f"{tmp}/scratch/boards")
        os.rename(tmp, tree)
    if not os.path.isdir(site):
        env = dict(os.environ, CARGO_TARGET_DIR=f"{CACHE}/target", RUSTC_WRAPPER=os.path.expanduser("~/.cargo/bin/sccache"))
        v = f"{MAIN}/.venv"
        wh, tmp = f"{CACHE}/wheels-{rev}", site + ".tmp"
        shutil.rmtree(wh, ignore_errors=True)
        shutil.rmtree(tmp, ignore_errors=True)
        # touch the sources inside the slot, right before the build: a tree extracted while another guard waited for or
        # held the slot is older than that build's artifacts, and cargo (same relative paths in the shared target dir)
        # took the other rev's engine as up to date (2026-12-04: ca4807af/e30ac71b and b34b71a9/4eebb3a4 got one .so)
        sh([f"{AGENT}/slot.sh", "bash", "-c", 'find "$1/engine" -type f -exec touch {} + && shift && exec "$@"', "_", tree,
            f"{v}/bin/maturin", "build", "--release", "--manifest-path", f"{tree}/engine/Cargo.toml",
            "--features", "python", "--out", wh], env=env)
        sh([f"{v}/bin/python", "-m", "pip", "install", "-q", "--no-deps", "--target", tmp] + [f"{wh}/{w}" for w in os.listdir(wh)])
        os.rename(tmp, site)
    return tree, site


def route(rev, key, threads):
    name, pcb = BOARDS[key]
    tree, site = build(rev)
    out = f"{CACHE}/run-{rev}-{key}-t{threads}"
    shutil.rmtree(out, ignore_errors=True)
    env = dict(os.environ, TOPOR_ENGINE_SITE=site, TOPOR_VENV=f"{MAIN}/.venv", TOPOR_UNRELEASED_SETTINGS="1")
    sh([f"{AGENT}/slot.sh", f"{MAIN}/.venv/bin/python", "-m", "harness.score_runs", out, pcb, "--only", "0", "--no-png",
        "--threads", str(threads), "--set", "optimize.rounds=1", "--set", "optimize.runs=1",
        "--set", f"output.report_dir={out}-rep"], cwd=tree, env=env)
    h = run_hash(f"{out}/{name}/s0")
    if h is None:
        sys.exit(f"copper_guard: no routed board in {out}/{name}/s0 (route failed?)")
    return h


def main(a):
    if a[:1] == ["seed"] and len(a) == 4:
        h = run_hash(a[3])
        if h is None:
            sys.exit("copper_guard seed: no routed board / input dir there")
        store(rev12(a[1]), a[2], h)
        print(f"seeded {rev12(a[1])} {a[2]} {h}")
        return 0
    threads, args, fresh = 6, [], False
    it = iter(a)
    for x in it:
        if x == "--fresh":
            fresh = True
        elif x == "--threads":
            threads = min(int(next(it)), 6)
        else:
            args.append(x)
    boards = [x for x in args if x in BOARDS] or ["qm", "esp"]
    revs = [x for x in args if x not in BOARDS]
    if len(revs) != 2:
        sys.exit(__doc__)
    base, tip = rev12(revs[0]), rev12(revs[1])
    ok = True
    for k in boards:
        name = BOARDS[k][0]
        hb = cached(base, name)
        if hb is None:
            hb = route(base, k, threads)
            store(base, name, hb)
        ht = None if fresh else cached(tip, name)
        if ht is None:
            ht = route(tip, k, threads)
            fresh or store(tip, name, ht)
        eq = hb == ht
        ok &= eq
        print(f"{k}: {'equal' if eq else 'DIFFERS'}  base {base} {hb}  tip {tip} {ht}")
    print("copper = base on all boards" if ok else "copper DIFFERS")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
