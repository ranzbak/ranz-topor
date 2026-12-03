//! `[run] threads` (thread-cap): a capped route runs all its parallel work (check and pour raster
//! items, draw and refine lanes, on the route's own thread and on its run threads) on its own pool
//! of exactly n threads, never on rayon's global pool, and it finishes with one thread and several
//! runs (F8: a pool worker parked in the run threads' scope deadlocked a run thread's pool work).
//! Own test binary: the global pool is built here (5 threads) and the probe is process-wide.

use std::sync::atomic::Ordering;
use std::sync::Mutex;
use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Options};
use topor_engine::route::{route_with, RouteResult, POOLS_SEEN, POOL_PROBE};

/// The probe is process-wide: one test at a time.
static ONE: Mutex<()> = Mutex::new(());

const GLOBAL: usize = 5;

/// eprom-to-kernal (checks of 16+ items, lanes; its pour has no fill) or the dvn crop (pour fills:
/// the pour-reach rasters of the stitching).
fn setup(name: &str) -> Option<BoardModel> {
    let _ = rayon::ThreadPoolBuilder::new().num_threads(GLOBAL).build_global();
    assert_eq!(rayon::current_num_threads(), GLOBAL, "the global pool of this binary");
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let s = std::fs::read_to_string(path).ok()?;
    Some(BoardModel::from_json(&s).expect("fixture parses"))
}

/// TopoR loop, `runs` runs (one std thread each), one cycle, fixed draw and refine lanes (so the
/// lanes start whatever the free slots), `threads` = the cap.
fn opts(threads: usize, runs: usize) -> Options {
    let j = format!(
        r#"{{"wall_clock_s": 86400.0, "opt_loop": "topor", "initial": "once", "search_length": "taut", "topo_rounds": 1, "runs": {runs}, "realise": "erbs", "draw_lanes": 2, "refine_lanes": 2, "threads": {threads}}}"#
    );
    Options::from_json(&j).expect("options parse")
}

fn route(m: &BoardModel, o: &Options) -> RouteResult {
    let ctl = RunControl::new();
    ctl.limit.init(o.wall_clock_s);
    route_with(m, o, &ctl)
}

/// Called on a worker of a 7-thread pool, beside a 5-thread global pool, a route with `threads` =
/// 2 and 3 runs starts parallel units only on 2-thread pool workers (M2/M3/M4 of
/// vfy-thread-cap-r2 and a lane scope on the current pool put some on the global pool; a guard
/// that takes any rayon worker for a route worker keeps the caller's checks on the 7-thread pool).
#[test]
fn capped_route_work_never_runs_on_another_pool() {
    let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let ambient = rayon::ThreadPoolBuilder::new().num_threads(7).build().expect("pool");
    for name in ["eprom-to-kernal-ripped.json", "dvn/model-dvn_crop_q2.json"] {
        let Some(m) = setup(name) else { continue };
        POOLS_SEEN.store(0, Ordering::SeqCst);
        POOL_PROBE.store(true, Ordering::SeqCst);
        let r = ambient.install(|| route(&m, &opts(2, 3)));
        POOL_PROBE.store(false, Ordering::SeqCst);
        let seen = POOLS_SEEN.load(Ordering::SeqCst);
        assert_eq!(r.threads_used, 2, "{name}");
        assert_eq!(seen, 1 << 2, "{name}: parallel units ran on pools of these sizes (bit n = n threads): {seen:#b}");
    }
}

/// One thread, three runs: the route ends (it hung on 95fca0ce). The deadline is generous; a
/// deadlock never ends.
#[test]
fn one_thread_several_runs_finishes() {
    let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for name in ["eprom-to-kernal-ripped.json", "dvn/model-dvn_crop_q2.json"] {
        let Some(m) = setup(name) else { continue };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let r = route(&m, &opts(1, 3));
            let _ = tx.send(r.threads_used);
        });
        let secs = if cfg!(debug_assertions) { 600 } else { 120 };
        match rx.recv_timeout(std::time::Duration::from_secs(secs)) {
            Ok(n) => assert_eq!(n, 1),
            Err(e) => panic!("{name}: threads = 1, runs = 3: no result after {secs} s ({e}): a deadlock"),
        }
    }
}
