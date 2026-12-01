#!/usr/bin/env bash
# error-kinds copper identity (bulk, 3 units): det s0 (rounds=1 runs=1) on qmtech-bh26, qmtech-minimig (4 threads) and esp (2);
# base = cached f1585987 (engine = main f6e1069b; hz-runs/dpb1/tip, same options); copper must be identical at the defaults.
set -u
OUT=${HZ_RUN_DIR:?}; TAG=${HZ_TAG:-ek1}
DET="--set optimize.rounds=1 --set optimize.runs=1"
BH=scratch/boards/qmtech-bh26/qmtech-bh26.kicad_pcb; QM=scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb
ESP=scratch/boards/esp-rust-board/4907cec7fec3/esp-rust-board.kicad_pcb
unit() { local n=$1 p=$2 th=$3; python -m harness.score_runs "$OUT/tip/$n" "$p" --only 0 --no-png --threads $th $DET > "$OUT/tip-$n.log" 2>&1 9>&-; echo "tip-$n rc $?" >> "$OUT/rc.txt"; }
export -f unit; export OUT DET
git rev-parse HEAD > $OUT/rev.txt 2>/dev/null || cat REV > $OUT/rev.txt 2>/dev/null
ONLY=${1:-}  # one unit name (bh26 | qm | esp) or all
for u in "bh26 $BH 4" "qm $QM 4" "esp $ESP 2"; do set -- $u; [ -n "$ONLY" ] && [ "$1" != "$ONLY" ] && continue; hzq run --threads $3 --name $TAG-$1 --pin -- bash -c "unit $1 $2 $3" 9>&- & sleep 3; done
wait
echo "all done" >> $OUT/rc.txt
