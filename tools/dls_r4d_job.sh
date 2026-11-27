#!/usr/bin/env bash
# draw-loss-shorts r4d (live dlsr3 hour): targeted lib tests + call-site mutants (D1b, R5, R7) against the Drawer
# fixture test via_site_short_prices_drawn_reach_and_planned_room_per_option.
set -u
OUT=$HZ_RUN_DIR
(cd engine; RUST_TEST_THREADS=4 CARGO_BUILD_JOBS=8 cargo test --release --lib -- viaopt draw:: via_reach via_site_short > $OUT/tgt.log 2>&1 9>&-; echo "tgt rc $?" >> $OUT/rc.txt)
MUT_LIB_ONLY=1 RAYON_NUM_THREADS=8 python3 tools/dls_r3_mut.py $OUT/mut cs > $OUT/mut-cs.log 2>&1 9>&-; echo "mut-cs rc $?" >> $OUT/rc.txt
echo "all done" >> $OUT/rc.txt
