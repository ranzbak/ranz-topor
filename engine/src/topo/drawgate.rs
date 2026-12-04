//! The draw gate: which wire a run may draw next (`DrawGate`), its state and guard.
//! Moved out of `core.rs` unchanged (code-health CH-6); a child of `core`, so it sees core's private items.

use super::*;

/// M2 = 6.1 draw once: which runs draw what. Every run offers its TopoR loop pick with its
/// predicted criteria (the plan's measure, nothing drawn) or withdraws (it was not begun, or
/// Cancel came before its initial routing ended: nothing kept); when no run can offer any more,
/// the rows of the four bests of the call's one variant table (TW3, `table`) are given out to the
/// runs that hold them ([`DrawGate::assign`]); without a table the best `[drawing] candidates`
/// picks by the objective draw (ties: the lower run), after Cancel / OK only the best one. TopoR judges its variants on the
/// topology and draws the one picked (6.3 manual pp. 72-73; Polubasov 2010: the exact geometry
/// «на метрическом этапе»). Every run has a thread of its own ([`run_all`]), so the decision sees
/// every run's pick and does not depend on the thread count; only `slots` of them compute at a
/// time ([`Slots`]: the engine's share of the cores), a run waiting here gives its slot back.
pub(super) struct DrawGate {
    pub(super) st: std::sync::Mutex<GateState>,
    pub(super) cv: std::sync::Condvar,
    /// The runs that compute at once (and the refinements' spare lanes).
    pub(super) slots: std::sync::Arc<Slots>,
    /// TW3: the call's one variant table; its four bests are drawn
    /// ([`DrawGate::assign`]). `None`: the gate picks runs by their own picks (before TW3).
    pub(super) table: Option<std::sync::Arc<super::super::table::SharedTable<LoopVar>>>,
}

pub(super) struct GateState {
    /// `[drawing] candidates` (at least 1).
    pub(super) quota: usize,
    /// Runs that may still offer.
    pub(super) open: BTreeSet<usize>,
    /// TW3: the offering runs' pre-loop keys and the rows each run draws (once given out).
    pub(super) compat: BTreeMap<usize, u64>,
    pub(super) rows: Option<BTreeMap<usize, Vec<Assigned>>>,
}

impl DrawGate {
    pub(super) fn new(n: usize, quota: usize, slots: usize) -> DrawGate {
        DrawGate {
            st: std::sync::Mutex::new(GateState { quota: quota.max(1), open: (0..n).collect(), compat: BTreeMap::new(), rows: None }),
            cv: std::sync::Condvar::new(),
            slots: std::sync::Arc::new(Slots::new(slots)),
            table: None,
        }
    }

    /// TW3: run `k` (pre-loop key `compat`, its own pick `crit`) ended its loop; waits until no
    /// run can offer any more, then the distinct rows of the table's four bests (TopoR 6.3 manual
    /// pp. 72-73: the user picks among the table's variants; here they are drawn and compared at
    /// 100 % drawn) are given out, `[drawing] candidates` of them (after Cancel / OK the overall
    /// best only): each row to its own run when that run offered, else to the offering run with
    /// the same pre-loop key that has the fewest rows (ties: the lower run). Returns the rows run
    /// `k` draws, in role order (empty: none). O(runs x rows) + the wait.
    pub(super) fn assign(&self, k: usize, compat: u64, cancel: bool) -> Vec<Assigned> {
        self.slots.release();
        struct Retake<'s>(&'s Slots);
        impl Drop for Retake<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() { self.0.take_now() } else { self.0.acquire() }
            }
        }
        let _retake = Retake(&self.slots);
        const POISONED: &str = "TW3 draw gate: its lock is poisoned (a run panicked while the four bests were given out)";
        let mut g = self.st.lock().expect(POISONED);
        g.open.remove(&k);
        g.compat.insert(k, compat);
        self.cv.notify_all();
        while g.rows.is_none() && !g.open.is_empty() {
            g = self.cv.wait_timeout(g, std::time::Duration::from_millis(200)).expect(POISONED).0;
        }
        if g.rows.is_none() {
            let table = self.table.as_ref().expect("assign needs the table");
            let bests = table.final_bests();
            let keys: Vec<(usize, u64)> = bests.iter().map(|b| (b.3.run, b.3.compat)).collect();
            let who = assign_runs(&keys, &g.compat, if cancel { 1 } else { g.quota });
            let mut out: BTreeMap<usize, Vec<Assigned>> = BTreeMap::new();
            for ((roles, label, c, row), w) in bests.into_iter().zip(who) {
                // `None`: no run has the row's pre-loop key, the row is not drawn
                if let Some(r) = w {
                    out.entry(r).or_default().push(Assigned { roles, label, crit: c, row });
                }
            }
            // a run with its own row draws it first; the rows of one run keep the role order
            g.rows = Some(out);
        }
        g.rows.as_ref().and_then(|m| m.get(&k).cloned()).unwrap_or_default()
    }

    /// TW3: why a run draws nothing ([`DrawGate::assign`] gave it no row). O(runs).
    pub(super) fn why_not(&self, cancel: bool) -> String {
        let g = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let runs: Vec<String> = g.rows.as_ref().map(|m| m.keys().map(|r| (r + 1).to_string()).collect()).unwrap_or_default();
        if cancel {
            format!("after Accept only the overall best of the variant table is drawn, by run {}", runs.join(", "))
        } else {
            format!("[drawing] candidates = {}: the rows of the variant table's four bests are drawn by run(s) {}", g.quota, runs.join(", "))
        }
    }

    /// Run `k` will not offer (not begun, nothing kept, or it offered already: then nothing
    /// changes). Idempotent. O(log runs).
    pub(super) fn withdraw(&self, k: usize) {
        // also from a run's Drop while a panic unwinds: never panic here, take the state as it is
        // (the gate's state is a set and two maps, consistent between its statements)
        let mut g = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.open.remove(&k);
        drop(g);
        // TW3: a run that withdraws holds no cycle of the table back
        if let Some(t) = &self.table {
            t.end(k);
        }
        self.cv.notify_all();
    }
}

/// Withdraws its run from the [`DrawGate`] when dropped (also while a panic unwinds the run's
/// thread, so the other runs never wait for it).
pub(super) struct GateGuard<'g>(pub(super) &'g DrawGate, pub(super) usize);

impl Drop for GateGuard<'_> {
    fn drop(&mut self) {
        self.0.withdraw(self.1);
    }
}
