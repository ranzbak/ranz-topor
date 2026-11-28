#!/usr/bin/env bash
# draw-loss-shorts r5 (verifier r1 fix round; one billed ccx43 hour): real = qm r25 + esp at real settings (main's cached
# real command, --clock wall --timeout 600, 4 threads; both base runs ended at their round cap); rel = clippy + every release
# test binary once (rule 14c: never drop's kept-via fallback and the shrink price change default behaviour) + the pytest of
# the changed Python + the via_band_side pattern arms + docs_gen; mut-d / mut-sv = tools/dls_r5_mut.py groups.
set -u
OUT=$HZ_RUN_DIR; TAG=${HZ_TAG:-dlsr5}
QM=scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb; ESP=scratch/boards/esp-rust-board/4907cec7fec3/esp-rust-board.kicad_pcb
real() { local n=$1 p=$2; shift 2; TOPOR_UNRELEASED_SETTINGS=1 python -m harness.score_runs "$OUT/$n" "$p" --only 0 --no-png --clock wall --timeout 600 --threads 4 "$@" > "$OUT/$n.log" 2>&1 9>&-; echo "$n rc $?" >> "$OUT/rc.txt"; }
rel() {
  rustup component add clippy > /dev/null 2>&1
  (cd engine; CARGO_BUILD_JOBS=6 cargo clippy --release --all-targets > $OUT/clippy.log 2>&1 9>&-; echo "clippy rc $?" >> $OUT/rc.txt)
  (cd engine; RUST_TEST_THREADS=6 cargo test --release --no-fail-fast > $OUT/rel.log 2>&1 9>&-; echo "rel rc $?" >> $OUT/rc.txt)
  (CI=1 python -m pytest -q tests/test_kicad_env.py tests/test_engine_surface.py tests/test_docs_links.py tests/plugin/test_config.py tests/plugin/test_config_docs.py tests/test_model_export.py > $OUT/pytest.log 2>&1 9>&-; echo "pytest rc $?" >> $OUT/rc.txt)
  (CI=1 RAYON_NUM_THREADS=2 python -m pytest -q tests/test_drc_patterns_e2e.py -m drcpat -k via_band_side -rxX > $OUT/drcpat.log 2>&1 9>&-; echo "drcpat rc $?" >> $OUT/rc.txt)
  (cd plugin; PYTHONPATH=. python -m topor.docs_gen --check > $OUT/docs_gen.log 2>&1 9>&-; echo "docs_gen rc $?" >> $OUT/rc.txt)
}
mut() { for g in "$@"; do RAYON_NUM_THREADS=3 python3 tools/dls_r5_mut.py $OUT/mut $g > $OUT/mut-$g.log 2>&1 9>&-; echo "mut-$g rc $?" >> $OUT/rc.txt; done; }
export -f real rel mut; export OUT QM ESP
git rev-parse HEAD > $OUT/rev.txt 2>/dev/null || cat REV > $OUT/rev.txt 2>/dev/null
hzq run --threads 4 --name $TAG-qm --pin -- bash -c 'real R-tip-qm-r25 $QM --set optimize.rounds=25' 9>&- &
sleep 3
hzq run --threads 4 --name $TAG-esp --pin -- bash -c 'real R-tip-esp $ESP' 9>&- &
sleep 3
hzq run --threads 6 --name $TAG-rel --pin -- bash -c 'rel' 9>&- &
sleep 3
hzq run --threads 3 --name $TAG-mutd --pin -- bash -c 'mut d' 9>&- &
sleep 3
hzq run --threads 3 --name $TAG-mutsv --pin -- bash -c 'mut s v' 9>&- &
wait
echo "all done" >> $OUT/rc.txt
