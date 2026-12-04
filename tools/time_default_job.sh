set -u
# time-default final (rule 14c defaults change): every test binary once: debug cargo suite (2 buckets) + release
# (clippy, cargo release, full pytest CI=1, docs_gen --check). Mutants: see report (one-line default).
OUT=$HZ_RUN_DIR; TAG=${HZ_TAG:-tdf}
dbg() {
  ls engine/tests/*.rs | xargs -n1 basename | sed 's/\.rs$//' | sort > $OUT/bins.txt
  split -n l/2 -d $OUT/bins.txt $OUT/bucket.
  (cd engine; CARGO_TARGET_DIR=$OUT/tgt-dbg cargo test --no-run --lib --tests 9>&- > $OUT/dbg-build.log 2>&1)
  for b in 00 01; do
    ( args=""; for t in $(cat $OUT/bucket.$b); do args="$args --test $t"; done
      [ $b = 00 ] && args="--lib $args"
      cd engine; RUST_TEST_THREADS=4 CARGO_TARGET_DIR=$OUT/tgt-dbg cargo test $args --no-fail-fast 9>&- > $OUT/dbg-$b.log 2>&1; echo "dbg-$b rc $?" >> $OUT/rc.txt ) &
  done; wait
  (cd engine; CARGO_TARGET_DIR=$OUT/tgt-dbg cargo test --doc 9>&- > $OUT/dbg-doc.log 2>&1; echo "dbg-doc rc $?" >> $OUT/rc.txt)
}
rel() {
  rustup component add clippy > /dev/null 2>&1
  ( CI=1 python -m pytest -q > $OUT/pytest.log 2>&1 9>&-; echo "pytest rc $?" >> $OUT/rc.txt ) &
  (cd engine; CARGO_BUILD_JOBS=4 cargo clippy --release --all-targets > $OUT/clippy.log 2>&1 9>&-; echo "clippy rc $?" >> $OUT/rc.txt)
  (cd engine; RUST_TEST_THREADS=4 cargo test --release --no-fail-fast > $OUT/rel.log 2>&1 9>&-; echo "rel rc $?" >> $OUT/rc.txt)
  (PYTHONPATH=plugin python -m topor.docs_gen --check > $OUT/docs_gen.log 2>&1; echo "docs_gen rc $?" >> $OUT/rc.txt)
  wait
}
export -f dbg rel; export OUT
cat REV > $OUT/rev.txt 2>/dev/null
# one unit (brief: runs <= 2 units, 1 used by the discovery job sal): dbg and rel side by side
hzq run --threads 16 --name $TAG-all --pin -- bash -c 'dbg & rel & wait' 9>&- &
wait
rm -rf $OUT/tgt-dbg
echo "all done" >> $OUT/rc.txt
