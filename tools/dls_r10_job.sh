#!/usr/bin/env bash
# draw-loss-shorts r10 (bulk ccx43): one hzq unit on the r10 rev: det s0 C1 qm/esp/bh26 (runs=1 rounds=1, 2 threads
# each, side by side) and det qm with TOPO_VIADBG (VIAWAY lines: the out-of-class site's chord reach vs its way from
# the anchors; debug arm, never hashed against the default arm), then mutants W1/W2/W5 (tools/dls_r7_mut.py r9).
set -u
OUT=${HZ_RUN_DIR:?}; TAG=${HZ_TAG:-dlsr10}
C1="--set optimize.runs=1 --set optimize.rounds=1 --set capacity.compass_cut_check=true"
BH=scratch/boards/qmtech-bh26/qmtech-bh26.kicad_pcb; QM=scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb
ESP=scratch/boards/esp-rust-board/4907cec7fec3/esp-rust-board.kicad_pcb
b() { local n=$1 p=$2; shift 2; TOPOR_UNRELEASED_SETTINGS=1 python -m harness.score_runs "$OUT/tip-$n" "$p" --only 0 --no-png --threads 2 "$@" > "$OUT/tip-$n.log" 2>&1 9>&-; echo "tip-$n rc $?" >> "$OUT/rc.txt"; }
det() { b qm $QM $C1 & b esp $ESP $C1 & b bh26 $BH $C1 & (export TOPO_VIADBG=1; b qmdbg $QM $C1) & wait; MUT_ONLY=W1,W2,W5 RAYON_NUM_THREADS=4 python3 tools/dls_r7_mut.py /root/$TAG-mut r9 > $OUT/mut.log 2>&1 9>&-; echo "mut rc $?" >> $OUT/rc.txt; cp /root/$TAG-mut/mutants-r9.json $OUT/ 2>/dev/null; rm -rf /root/$TAG-mut; }
export -f b det; export OUT C1 BH QM ESP TAG
git rev-parse HEAD > $OUT/rev.txt 2>/dev/null || cat REV > $OUT/rev.txt 2>/dev/null
hzq run --threads 8 --name $TAG-det --pin -- bash -c 'det' 9>&- &
wait
echo "all done" >> $OUT/rc.txt
