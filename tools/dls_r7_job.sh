#!/usr/bin/env bash
# draw-loss-shorts r7: hzq units on one VM, 2 threads each (rev = main e65ffab4 + this script, the merge, or a tip).
#   tools/dls_r7_job.sh <arm> <what...>: what = det (det s0 C1 qm/esp/bh26, runs=1 rounds=1) and/or real (qm r25 as
#   r6: cpu clock 2400 s, 2 threads, ends at the round cap); run in order inside one unit; kd = TOPO_KEPTDBG on.
#   both = det and real side by side in one unit (THR=4 for the driver).
#   Driver: tools/dls_r7_job.sh drv <arm>:<what,what> ... starts one hzq unit (2 threads) per arm and waits.
set -u
OUT=${HZ_RUN_DIR:?}; ROOT=$(cd "$(dirname "$0")/.." && pwd); cd $ROOT
note() { echo "$*" >> $OUT/rc.txt; }
if [ "$1" = drv ]; then
  shift; git rev-parse HEAD > $OUT/rev.txt 2>/dev/null || cat REV > $OUT/rev.txt 2>/dev/null
  for u in "$@"; do hzq run --threads ${THR:-2} --name ${HZ_TAG:-dlsr7}-${u%%:*} --pin -- bash tools/dls_r7_job.sh ${u%%:*} $(echo ${u#*:} | tr , ' ') 9>&- & sleep 3; done
  wait; note "all done"; exit 0
fi
A=$1; shift
C1="--set optimize.runs=1 --set optimize.rounds=1 --set capacity.compass_cut_check=true"
BH=scratch/boards/qmtech-bh26/qmtech-bh26.kicad_pcb; QM=scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb
ESP=scratch/boards/esp-rust-board/4907cec7fec3/esp-rust-board.kicad_pcb
b() { local n=$1 p=$2; shift 2; TOPOR_UNRELEASED_SETTINGS=1 python -m harness.score_runs "$OUT/$A-$n" "$p" --only 0 --no-png --threads 2 "$@" > "$OUT/$A-$n.log" 2>&1 9>&-; note "$A-$n rc $?"; }
for w in "$@"; do
  case $w in
    det) b qm $QM $C1; b esp $ESP $C1; b bh26 $BH $C1 ;;
    real) b R-qm $QM --clock cpu --timeout 2400 --set optimize.rounds=25 ;;
    kd) export TOPO_KEPTDBG=1 ;;
    both) (b qm $QM $C1; b esp $ESP $C1; b bh26 $BH $C1) & b R-qm $QM --clock cpu --timeout 2400 --set optimize.rounds=25; wait ;;
  esac
done
note "$A done"
