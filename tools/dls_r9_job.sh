#!/usr/bin/env bash
# draw-loss-shorts r9 (bulk ccx43): 3 hzq units on one rev (the r9 tip).
#   det: det s0 C1 qm/esp/bh26 (runs=1 rounds=1, 2 threads each, side by side), then mutants W*/J1 (own tree,
#        tools/dls_r7_mut.py r9);
#   rel: clippy + full release suite + docs_gen;
#   dbg: the debug binaries the verifier r2 did not finish (tw2_metric, vf_lw4, via_rules, wires_extract) + doc tests,
#        then the other mutants (S*, the r8 survivors).
set -u
OUT=${HZ_RUN_DIR:?}; TAG=${HZ_TAG:-dlsr9}; W=/root/$TAG-work; mkdir -p $W
C1="--set optimize.runs=1 --set optimize.rounds=1 --set capacity.compass_cut_check=true"
BH=scratch/boards/qmtech-bh26/qmtech-bh26.kicad_pcb; QM=scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb
ESP=scratch/boards/esp-rust-board/4907cec7fec3/esp-rust-board.kicad_pcb
b() { local n=$1 p=$2; shift 2; TOPOR_UNRELEASED_SETTINGS=1 python -m harness.score_runs "$OUT/tip-$n" "$p" --only 0 --no-png --threads 2 "$@" > "$OUT/tip-$n.log" 2>&1 9>&-; echo "tip-$n rc $?" >> "$OUT/rc.txt"; }
det() { b qm $QM $C1 & b esp $ESP $C1 & b bh26 $BH $C1 & wait; mut a W1,W2,W3,W4,J1; }
rel() {
  rustup component add clippy > /dev/null 2>&1
  (cd engine; CARGO_BUILD_JOBS=4 cargo clippy --release --all-targets > $OUT/clippy.log 2>&1 9>&-; echo "clippy rc $?" >> $OUT/rc.txt)
  (cd engine; RUST_TEST_THREADS=4 cargo test --release --no-fail-fast > $OUT/rel.log 2>&1 9>&-; echo "rel rc $?" >> $OUT/rc.txt)
  (cd plugin && python -m topor.docs_gen --check > $OUT/docs_gen.log 2>&1; echo "docs_gen rc $?" >> $OUT/rc.txt)
}
# r9 mutants in two halves (one per unit), own tree + target each
mut() { MUT_ONLY=$2 RAYON_NUM_THREADS=4 python3 tools/dls_r7_mut.py $W/mut-$1 r9 > $OUT/mut-$1.log 2>&1 9>&-; echo "mut-$1 rc $?" >> $OUT/rc.txt; cp $W/mut-$1/mutants-r9.json $OUT/mutants-r9-$1.json 2>/dev/null; }
dbg() {
  (cd engine; RUST_TEST_THREADS=4 CARGO_TARGET_DIR=$W/tgt-dbg cargo test --no-fail-fast --test tw2_metric --test vf_lw4 --test via_rules --test wires_extract 9>&- > $OUT/dbg-bins.log 2>&1; echo "dbg-bins rc $?" >> $OUT/rc.txt)
  (cd engine; CARGO_TARGET_DIR=$W/tgt-dbg cargo test --doc 9>&- > $OUT/dbg-doc.log 2>&1; echo "dbg-doc rc $?" >> $OUT/rc.txt)
  rm -rf $W/tgt-dbg
  mut b S1,S2,A4,G3,H2,H4,H7
}
export -f b det rel dbg mut; export OUT W C1 BH QM ESP
git rev-parse HEAD > $OUT/rev.txt 2>/dev/null || cat REV > $OUT/rev.txt 2>/dev/null
hzq run --threads 6 --name $TAG-det --pin -- bash -c 'det' 9>&- &
sleep 3
hzq run --threads 4 --name $TAG-rel --pin -- bash -c 'rel' 9>&- &
sleep 3
hzq run --threads 4 --name $TAG-dbg --pin -- bash -c 'dbg' 9>&- &
wait
rm -rf $W
echo "all done" >> $OUT/rc.txt
