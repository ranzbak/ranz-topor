#!/usr/bin/env bash
# TEMP (via-room-one S2 checks): 2 hzq units x 4 threads.
# tst: clippy + the targeted release tests (lib, via room, relocation, drawing, plane vias, via patterns), ignored too.
# mut: 11 mutants of the S2 fixes, each against its tests, in one tree copy (own target dir): "SURVIVED" = no test caught it.
set -u
OUT=$HZ_RUN_DIR; W=/root/vro-chk-work; mkdir -p $W
cd "${TOPOR_TREE:-/root/topor}"
T="--test topo_via_room --test topo_cm1_room --test check_via_holes --test topo_d6a --test topo_d6b --test topo_via_band_side --test diffpair_via_disc --test topo_drawing_grace --test topo_site_price --test loop_local --test topo_pad_pour_via --test topo_stitch_vias_adv --test topo_vias54 --test topo_thick_layer"
tst() {
  rustup component add clippy > /dev/null 2>&1
  (cd engine; CARGO_BUILD_JOBS=4 cargo clippy --release --all-targets > $OUT/clippy.log 2>&1 9>&-; echo "clippy rc $?" >> $OUT/rc.txt)
  (cd engine; RUST_TEST_THREADS=4 cargo test --release --no-fail-fast --lib $T > $OUT/tst.log 2>&1 9>&-; echo "tst rc $?" >> $OUT/rc.txt)
  (cd engine; RUST_TEST_THREADS=4 cargo test --release --no-fail-fast --lib --test topo_via_room -- --ignored > $OUT/tst-ign.log 2>&1 9>&-; echo "tst-ign rc $? (1 known: the_plan_keeps_hole_clearance_to_a_foreign_drill)" >> $OUT/rc.txt)
}
mut() {
  local C=$W/tree; rm -rf $C; mkdir -p $C
  rsync -a --exclude '/target' --exclude '/engine/target' --exclude '/scratch' --exclude '.git' ./ $C/
  m1() { # name file from to tests...
    local n=$1 f=$2 a=$3 b=$4; shift 4
    cp $C/engine/$f $W/orig
    python3 - "$C/engine/$f" "$a" "$b" <<'PY'
import sys; p, a, b = sys.argv[1:]; s = open(p).read(); assert s.count(a) == 1, a; open(p, "w").write(s.replace(a, b))
PY
    (cd $C/engine; CARGO_TARGET_DIR=$W/tgt CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 cargo test --release --no-fail-fast "$@" > $OUT/mut-$n.log 2>&1 9>&-)
    local rc=$?; cp $W/orig $C/engine/$f
    echo "mut-$n rc $rc $([ $rc = 0 ] && echo SURVIVED || echo killed)" >> $OUT/rc.txt
  }
  m1 sag src/topo/pack.rs '- pr.obstacles[o].sag - pr.via_clear' '- pr.via_clear' --lib --test topo_via_room -- one_site_one_room hole_clearance_binds a_layer_bound
  m1 reach src/topo/draw.rs 'let rv = crate::vias::via_reach(r, net, sz);' 'let rv = 0.5 * sz.d as f64;' --lib -- one_site_one_room
  m1 static src/topo/draw.rs 'if pr.via_foreign(&pr.obstacles[id], net) {' 'if false && pr.via_foreign(&pr.obstacles[id], net) {' --lib -- one_site_one_room
  m1 owndrill src/topo/draw.rs 'if e.drill > 0.0 {' 'if e.drill > 0.0 && e.net != Some(net) {' --lib -- a_drawn_via_prices_own_net_hole_to_hole one_site_one_room
  m1 gapkeep src/topo/viaopt.rs 'for k in 0..st.proj.no_via.len() {' 'for k in 0..0 {' --lib -- relocation_refuses the_relocation_price_grows
  m1 costkeep src/topo/viaopt.rs 'for nb in foreign.chain((0..st.proj.no_via.len()).map(Nb::NoVia)) {' 'for nb in foreign.chain((0..0).map(Nb::NoVia)) {' --lib -- relocation_refuses the_relocation_price_grows
  m1 depth src/topo/viaopt.rs 'let d = rv - static_free(st.proj, p, nb, c, 0.0, rv);' 'let d = rv - static_free(st.proj, p, nb, c, 0.0, rv).max(0.0);' --lib -- relocation_refuses the_relocation_price_grows
  m1 disc src/topo/viacut.rs 'let copper = if a.net == b.net' 'if a.net == b.net { return None; } let copper = if a.net == b.net' --test topo_via_room --test topo_cm1_room -- disc_over own_net_via_pairs
  m1 partner src/topo/viacut.rs 'filter(|&w| st.wires[w].alive).collect();' 'filter(|&w| st.wires[w].alive && st.wires[w].net != net).collect();' --test topo_cm1_room -- own_net_via_pairs the_via_pair_cut
  m1 worse src/topo/viacut.rs 'Some(if y.0 > x.0 { y } else { x })' 'Some(x)' --lib -- the_worse_of_cut
  m1 worsewire src/topo/refine.rs 'viacut::worse(cut, disc)' 'cut.or(disc)' --lib --test topo_cm1_room --test topo_via_room
}
export -f tst mut; export OUT W T
git rev-parse HEAD > $OUT/rev.txt 2>/dev/null || cat REV > $OUT/rev.txt 2>/dev/null
hzq run --threads 4 --name vro-tst -- bash -c 'tst' 9>&- &
sleep 3
hzq run --threads 4 --name vro-mut --pin -- bash -c 'mut' 9>&- &
wait
rm -rf $W
echo "all done" >> $OUT/rc.txt
