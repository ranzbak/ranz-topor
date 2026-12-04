set -u
# time-default r2: the one test the 600 s tip broke (model_json, release) + the debug test that failed under VM load.
OUT=$HZ_RUN_DIR
hzq run --threads 4 --name tdf2 --pin -- bash -c "cd engine; CARGO_TARGET_DIR=$OUT/tgt cargo test --release --test model_json > $OUT/mj.log 2>&1; echo mj rc \$? >> $OUT/rc.txt; for i in 1 2 3; do CARGO_TARGET_DIR=$OUT/tgt-d cargo test --test topo_m2_draw_once the_pour_stitching_after_a_drawing > $OUT/d\$i.log 2>&1; echo d\$i rc \$? >> $OUT/rc.txt; done" 9>&- &
wait
echo "all done" >> $OUT/rc.txt
