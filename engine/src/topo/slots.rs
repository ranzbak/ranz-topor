//! Slot pool of the topo runs: the run/lane thread budget (`Slots`), its state, the lanes `Pool` impl and the slot guard.
//! Moved out of `core.rs` unchanged (code-health CH-6); a child of `core`, so it sees core's private items.

use super::*;

/// A counting semaphore: at most `n` runs compute at once (the others' threads wait idle, so the
/// busy threads stay at the engine's share, `min(runs, rayon threads)`). A run that waits for its
/// FIRST slot (not begun yet) goes before one that waits to go on.
///
/// sync-wait (docs/dev/design/sync-wait.md): fair slots. Every waiter has a key (class, clock,
/// run): class 0 = its first slot, 1 = to go on; clock = the TopoR loop cycles it has finished. A
/// free slot goes to the waiter with the lowest key, and a loop run at each cycle boundary gives
/// its slot to a waiter with a lower key ([`Slots::turn`]): more runs than slots then share the
/// slots round-robin in cycles (no run begins late), a run waiting at the variant table hands its
/// slot to the run it waits for, and a run that gave its slot (stable or not) gets one back as soon
/// as it is the lowest. Copper-neutral: a run's cycles depend only on its own state and its table
/// views, never on when it computes. User 2026-11-17 "free the slot" (a stable loop gives its slot
/// to a run not yet begun) is the case class 0 < class 1. O(log waiters) per call.
///
/// par-refine (docs/design/47-parallel-refine.md §6): there are as many slots as rayon threads;
/// a run takes one for its steps and its refinements borrow the free ones as lanes
/// (`[optimize] refine_lanes = "auto"`, [`super::super::refine_par::lanes::Pool`]) for one epoch at a
/// time, never while any run waits for a slot (its first one or one to go on): a slot a loop
/// yields to a run not yet begun is never borrowed as a lane before that run has it.
///
/// It also measures the slot idle time of the TopoR loops: slot-seconds free while at least one
/// run is in its loop ([`Slots::enter_loop`], [`Slots::idle`]).
pub(super) struct Slots {
    pub(super) st: std::sync::Mutex<SlotState>,
    pub(super) cv: std::sync::Condvar,
}

/// A waiter's place: (class, clock, run, ticket); the ticket keeps keys distinct.
pub(super) type SlotKey = (u8, usize, usize, u64);

#[derive(Debug)]
pub(super) struct SlotState {
    /// The slots in all.
    pub(super) n: usize,
    /// Free slots; below 0 only for a moment after [`Slots::take_now`] (a slot owed).
    pub(super) free: isize,
    /// Runs waiting for their first slot ([`Slots::acquire_first`]).
    pub(super) first: usize,
    /// Runs waiting in [`Slots::acquire`] to go on (par-refine: no lane is lent while one waits).
    pub(super) waiting: usize,
    /// Every waiter's key; the lowest takes the next free slot.
    pub(super) queue: BTreeSet<SlotKey>,
    pub(super) ticket: u64,
    /// Runs in their TopoR loop now; the free slot-seconds while it is above 0, and those seconds.
    pub(super) loops: usize,
    pub(super) idle_s: f64,
    pub(super) span_s: f64,
    pub(super) last: Instant,
}

impl SlotState {
    /// Add the free slot-time since the last change (while a loop runs). O(1).
    pub(super) fn tick(&mut self) {
        let now = Instant::now();
        if self.loops > 0 {
            let dt = now.duration_since(self.last).as_secs_f64();
            self.idle_s += self.free.max(0) as f64 * dt;
            self.span_s += dt;
        }
        self.last = now;
    }
}

impl Slots {
    pub(super) fn new(n: usize) -> Slots {
        let n = n.max(1);
        Slots { st: std::sync::Mutex::new(SlotState { n, free: n as isize, first: 0, waiting: 0, queue: BTreeSet::new(), ticket: 0, loops: 0, idle_s: 0.0, span_s: 0.0, last: Instant::now() }), cv: std::sync::Condvar::new() }
    }

    /// Waits until a slot is free and `(class, clock, run)` is the lowest waiter, and takes it.
    /// O(log waiters) + the wait.
    pub(super) fn acquire_as(&self, class: u8, clock: usize, run: usize) {
        let Ok(mut g) = self.st.lock() else { return };
        g.tick();
        let key = Self::enqueue(&mut g, class, clock, run);
        self.wait_for(g, key);
    }

    /// Puts `(class, clock, run)` in the waiter queue (lock held). O(log waiters).
    pub(super) fn enqueue(g: &mut SlotState, class: u8, clock: usize, run: usize) -> SlotKey {
        let key = (class, clock, run, g.ticket);
        g.ticket += 1;
        g.queue.insert(key);
        if class == 0 { g.first += 1 } else { g.waiting += 1 }
        key
    }

    /// Waits (lock held, queued as `key`) until a slot is free and `key` is the lowest waiter, and
    /// takes it. O(log waiters) + the wait.
    pub(super) fn wait_for(&self, mut g: std::sync::MutexGuard<'_, SlotState>, key: SlotKey) {
        let class = key.0;
        while !(g.free > 0 && g.queue.first() == Some(&key)) {
            g = match self.cv.wait(g) {
                Ok(g) => g,
                Err(_) => return,
            };
        }
        g.tick();
        g.queue.remove(&key);
        if class == 0 { g.first -= 1 } else { g.waiting -= 1 }
        g.free -= 1;
        let more = g.free > 0 && !g.queue.is_empty();
        drop(g);
        if more {
            // the next lowest waiter may take the next free slot
            self.cv.notify_all();
        }
    }

    /// Waits to go on (after a wait that gave the slot back), behind every run waiting for its
    /// first slot. O(log waiters) + the wait.
    pub(super) fn acquire(&self) {
        self.acquire_as(1, 0, usize::MAX);
    }

    /// A run's first slot: waits for a free one (before the runs that wait to go on). O(log
    /// waiters) + the wait.
    pub(super) fn acquire_first(&self) {
        self.acquire_as(0, 0, usize::MAX);
    }

    /// The caller (loop run `run`, `clock` cycles finished) holds a slot: when a lower waiter
    /// waits (a run not begun, or a loop run with fewer cycles finished, or as many and a lower
    /// index), gives the slot to it and waits to go on at `(clock, run)`; returns whether it did.
    /// O(log waiters) + the wait.
    pub(super) fn turn(&self, clock: usize, run: usize) -> bool {
        let Ok(mut g) = self.st.lock() else { return false };
        let lower = g.queue.first().is_some_and(|k| (k.0, k.1, k.2) < (1, clock, run));
        if !lower {
            return false;
        }
        g.tick();
        g.free += 1;
        // queued under the same lock that frees the slot: no waiter behind this run can take the
        // slot back in between (the lower waiter takes it, then this run is next)
        let key = Self::enqueue(&mut g, 1, clock, run);
        self.cv.notify_all();
        self.wait_for(g, key);
        true
    }

    /// Takes a slot without waiting (a slot owed while none is free): a panic unwinding through
    /// [`DrawGate::offer`], whose [`SlotGuard`] gives the slot back once more. O(1).
    pub(super) fn take_now(&self) {
        if let Ok(mut g) = self.st.lock() {
            g.tick();
            g.free -= 1;
        }
    }

    /// Gives a slot back. O(1).
    pub(super) fn release(&self) {
        self.give_back(1);
    }

    /// Gives `k` slots back. O(1).
    pub(super) fn give_back(&self, k: usize) {
        if let Ok(mut g) = self.st.lock() {
            g.tick();
            g.free += k as isize;
        }
        // waiters of several keys: wake all, each tests whether it is the lowest
        self.cv.notify_all();
    }

    /// A run begins its TopoR loop (the idle measure runs while one does). O(1).
    pub(super) fn enter_loop(&self) {
        if let Ok(mut g) = self.st.lock() {
            g.tick();
            g.loops += 1;
        }
    }

    /// A run ended its TopoR loop. O(1).
    pub(super) fn leave_loop(&self) {
        if let Ok(mut g) = self.st.lock() {
            g.tick();
            g.loops = g.loops.saturating_sub(1);
        }
    }

    /// (free slot-seconds while a loop ran, seconds a loop ran, slots), up to now. O(1).
    pub(super) fn idle(&self) -> (f64, f64, usize) {
        self.st.lock().map_or((0.0, 0.0, 1), |mut g| {
            g.tick();
            (g.idle_s, g.span_s, g.n)
        })
    }
}

impl super::super::refine_par::lanes::Pool for Slots {
    /// Up to `k` free slots, none while a run waits for one (its first slot or one to go on: a
    /// run's step goes first, also before a yielded slot is borrowed). O(1).
    fn try_take(&self, k: usize) -> usize {
        let Ok(mut g) = self.st.lock() else { return 0 };
        if g.waiting > 0 || g.first > 0 || g.free <= 0 {
            return 0;
        }
        g.tick();
        let t = k.min(g.free as usize);
        g.free -= t as isize;
        t
    }

    fn give(&self, k: usize) {
        if k > 0 {
            self.give_back(k);
        }
    }
}

/// Holds a [`Slots`] slot for its scope (also while a panic unwinds). O(1).
pub(super) struct SlotGuard<'s>(pub(super) &'s Slots);

impl<'s> SlotGuard<'s> {
    /// A run's first slot ([`Slots::acquire_first`]): with the TopoR loop a run takes one slot,
    /// for its one cycle. O(1) + the wait.
    pub(super) fn take(s: &'s Slots) -> SlotGuard<'s> {
        s.acquire_first();
        SlotGuard(s)
    }
}

impl Drop for SlotGuard<'_> {
    fn drop(&mut self) {
        self.0.release();
    }
}
