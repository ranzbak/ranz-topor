//! The TopoR loop's space: the real topology of one route as the loop's `Space` (`Sp`, its cycle body)
//! and the single-wire move (`Rr`). Moved out of `route_round_in` unchanged (code-health CH-7); a child of
//! `core`, so it sees core's private items.

use super::*;
use super::super::optimise::{evaluation, k_osc, reroute_set, wire_amp, CycleCtx, CycleStats, Predicted, Rerouter, Space, VIA_FACTORS};

pub(super) type PlaceFn<'f, 'p> = &'f dyn Fn(&mut State<'p>, usize, usize, &mut Vec<usize>, &Registry) -> bool;
pub(super) type CrossFn<'f, 'p> = &'f dyn Fn(&mut State<'p>, &mut Vec<usize>, &mut Vec<u32>, &mut layers::LayerReport, &mut usize, usize);
pub(super) type MeasureFn<'f, 'p> = &'f dyn Fn(&State<'p>, &layers::LayerReport) -> Predicted;
pub(super) type AssignFn<'f, 'p> = &'f dyn Fn(&State<'p>, u64) -> layers::LayerReport;
/// CB-3: the one price of a wire ([`Placer::path_price`]): `(state without the wire, connection,
/// wire, its path, registry)`.
pub(super) type PriceFn<'f, 'p> = &'f dyn Fn(&State<'p>, usize, &super::super::state::Wire, &[(super::super::state::EdgeId, usize)], &Registry) -> f64;
pub(super) type LocalFn<'f, 'p> = &'f dyn Fn(&mut State<'p>, &super::super::state::Topology, &[WireId], &[WireId], &layers::LayerReport, &Predicted, u64) -> (layers::LayerReport, Predicted);
/// The single-wire move's price and placement ([`Rerouter`]).
pub(super) struct Rr<'a, 'p> {
    pub(super) price: PriceFn<'a, 'p>,
    /// The try's registries per connection: `regs[reg_ix(ci)]` = (the search's, its price registry:
    /// the same coefficients with the board factors at 0, [`Registry::local`]: the predicted
    /// violations and the vias are priced by the board's own measure, [`Rerouter::violations`]).
    pub(super) regs: &'a [(Registry, Registry)],
    pub(super) reg_ix: &'a dyn Fn(usize) -> Option<usize>,
    /// The price registry of a wire of a connection outside the move (laid again by the placing's
    /// double-crossing swaps, [`Rr::place`]): the board's registry with the board factors at 0, no
    /// try coefficients (one rule for the single reroute and the pair move).
    pub(super) other: &'a Registry,
    pub(super) wire_conn: &'a mut Vec<usize>,
    pub(super) place: PlaceFn<'a, 'p>,
    pub(super) rank: &'a [usize],
    pub(super) cap: usize,
    pub(super) forced: &'a std::cell::RefCell<BTreeSet<usize>>,
    pub(super) saved: Option<BTreeSet<usize>>,
    pub(super) viol_mm: f64,
    /// The predicted violations' price of the state before the try.
    pub(super) viol_old: f64,
    /// The try's price of one via (the `via` factor's weight with the wire's coefficient
    /// and the cycle's emphasis) and the board's vias before the try (its layering).
    pub(super) via_mm: f64,
    pub(super) vias_old: f64,
    pub(super) assign_t: AssignFn<'a, 'p>,
    pub(super) ties: u64,
    pub(super) measure: MeasureFn<'a, 'p>,
    /// The layering and predicted violations of the state after the try.
    pub(super) pending: Option<(layers::LayerReport, Predicted)>,
    /// loop-local: the local judge (None = every try layers the whole board) and the
    /// layering and predicted violations before the try.
    pub(super) local: Option<LocalFn<'a, 'p>>,
    pub(super) lr_old: &'a layers::LayerReport,
    pub(super) pred_old: Predicted,
}
impl<'p> Rerouter<'p> for Rr<'_, 'p> {
    fn price(&mut self, st: &mut State<'p>, w: WireId) -> f64 {
        let _pg = super::super::prof::g(super::super::prof::K::RrPrice);
        let ci = self.wire_conn[w];
        let path = st.detach(w);
        let wire = st.wires[w].clone();
        let reg = (self.reg_ix)(ci).map_or(self.other, |i| &self.regs[i].1);
        let c = (self.price)(st, ci, &wire, &path, reg);
        st.reattach(w, &path);
        c
    }
    fn place(&mut self, st: &mut State<'p>, gone: &[WireId]) -> Option<Vec<WireId>> {
        let _pg = super::super::prof::g(super::super::prof::K::RrPlace);
        let mut cis: Vec<usize> = gone.iter().map(|&g| self.wire_conn[g]).collect();
        cis.sort_by_key(|&ci| self.rank[ci]);
        cis.dedup();
        self.saved = Some(self.forced.borrow().clone());
        // loop-local: the wires this placing's double-crossing swaps take part in.
        st.took_part.clear();
        let n0 = st.wires.len();
        for ci in cis {
            let ix = (self.reg_ix)(ci).expect("a placed connection is one of the move's");
            if !(self.place)(st, ci, self.cap, self.wire_conn, &self.regs[ix].0) {
                return None;
            }
        }
        Some((n0..st.wires.len()).filter(|&w| st.wires[w].alive).collect())
    }
    fn violations(&mut self, st: &mut State<'p>, after: bool) -> f64 {
        if !after {
            return self.viol_old + self.via_mm * self.vias_old;
        }
        // The new state is layered as the loop layers it (the current tie seed) and judged
        // by the archive's measure: its predicted violations and its vias (5.2c: the vias
        // the reroute adds or removes on the whole board, also on the wires it crosses,
        // not the wire's own estimate against the present layers).
        let _pg = super::super::prof::g(super::super::prof::K::RrViolAfter);
        let lr = (self.assign_t)(st, self.ties);
        let p = (self.measure)(st, &lr);
        let v = p.price(self.viol_mm) + self.via_mm * lr.vias_w;
        self.pending = Some((lr, p));
        v
    }
    fn violations_after(&mut self, st: &mut State<'p>, saved: &super::super::state::Topology, gone: &[WireId], new: &[WireId]) -> f64 {
        let Some(local) = self.local else {
            return self.violations(st, true);
        };
        let (lr, p) = local(st, saved, gone, new, self.lr_old, &self.pred_old, self.ties);
        let v = p.price(self.viol_mm) + self.via_mm * lr.vias_w;
        self.pending = Some((lr, p));
        v
    }
    fn undo(&mut self) {
        if let Some(f) = self.saved.take() {
            *self.forced.borrow_mut() = f;
        }
        self.pending = None;
    }
}
/// 5.8: one obstructed via pair of a wire ([`Sp::obstructed_pairs`]): its stretch (events
/// `span`), the layers before and after it (`lv`, `lu`), the layer `t` it would go onto
/// and the wires crossing it there; the stretch's length (nm) and its graded price (mm,
/// [`pair_len_price`]).
pub(super) struct PairCand {
    pub(super) span: (usize, usize),
    pub(super) t: i32,
    pub(super) lv: i32,
    pub(super) lu: i32,
    pub(super) obs: Vec<WireId>,
    pub(super) len: f64,
    pub(super) price: f64,
}
/// The real topology of this route as the loop's [`Space`].
pub(super) struct Sp<'a, 'p> {
    pub(super) st: &'a mut State<'p>,
    pub(super) wire_conn: &'a mut Vec<usize>,
    pub(super) lr: &'a mut layers::LayerReport,
    pub(super) reroutes: &'a mut Vec<u32>,
    pub(super) stuck: Vec<u32>,
    pub(super) tries: Vec<u32>,
    pub(super) conns: &'a [Conn],
    pub(super) conn_of: &'a [usize],
    pub(super) tiers: &'a [u8],
    pub(super) rank: &'a [usize],
    pub(super) reg: &'a Registry,
    pub(super) lp: LayerParams,
    pub(super) n_sig: usize,
    pub(super) bottom: i32,
    pub(super) cap: usize,
    pub(super) ws0: f64,
    pub(super) overflow_mm: f64,
    pub(super) viol_mm: f64,
    pub(super) obj: Objective,
    pub(super) via_area_mm: f64,
    pub(super) crossing_share: f64,
    pub(super) max_ripped: usize,
    pub(super) max_moves: usize,
    pub(super) cut_vias: bool,
    pub(super) packer: &'a Packer<'p>,
    pub(super) forced: &'a std::cell::RefCell<BTreeSet<usize>>,
    pub(super) place: PlaceFn<'a, 'p>,
    pub(super) price: PriceFn<'a, 'p>,
    pub(super) assign_t: AssignFn<'a, 'p>,
    pub(super) measure: MeasureFn<'a, 'p>,
    pub(super) cross: CrossFn<'a, 'p>,
    pub(super) xkept: &'a dyn Fn() -> usize,
    /// The tie seed the current layering came from (0 = the first optimum).
    pub(super) ties: u64,
    /// The predicted violations of the current state and layering.
    pub(super) pred: Predicted,
    /// 5.8 `[vias] pair_move`: the length scale (nm, `[vias] pair_max_mm`) of the graded
    /// stretch price ([`super::super::viaopt::pair_len_price`]); `None` = off.
    pub(super) pair_move: Option<f64>,
    /// The price of a via (mm, the `via` factor's weight), the unit of that stretch price.
    pub(super) via_mm: f64,
    /// loop-local Step A: the per-wire stretch cache of the layerings (exact).
    pub(super) scache: Option<&'a layers::StretchCache>,
    /// loop-local Step B: the local judge of the moves (None = `loop_judge = "global"`),
    /// whether `pred` came from it (then the next whole-board comparison measures the board
    /// first), and the work counters.
    pub(super) local: Option<LocalFn<'a, 'p>>,
    pub(super) pred_local: bool,
    pub(super) lctr: &'a LoopCtr,
    /// Debug (`TOPO_LOOPDBG`): one line per reroute and per cycle stage.
    pub(super) dbg: bool,
    pub(super) dbg_tag: u64,
    /// TW3: this run's pre-loop decisions (every snapshot carries them).
    pub(super) pre: std::sync::Arc<PreLoop>,
    /// The run's control: the test hook's markers between the cycle's stages.
    pub(super) ctl: &'a RunControl,
    /// TW7 D (`[factors] detour`): the detour coefficient and its per-connection amounts
    /// (refreshed at each cycle's start).
    pub(super) detour_k: f64,
    pub(super) detour_amt: Vec<f64>,
    /// last-preview: the board (layers of the plan sketch) and the sketch bookkeeping.
    pub(super) board: &'a board::Board,
    pub(super) sk: SketchBook,
    /// plan-dots: the places of the plan's predicted violations (its sketch's dots).
    pub(super) places: &'a dyn Fn(&State<'p>, &layers::LayerReport) -> super::super::compass::PlanPlaces,
}
impl<'p> Sp<'_, 'p> {
    /// last-preview: the plan sketch of the current state (its layer stretches and planned
    /// vias, [`super::super::pourplan::plan_items`], KiCad frame), labelled with `crit`, with the
    /// places of its predicted violations (plan-dots, [`super::super::compass::plan_places`]: one
    /// per counted violation but the forced connections). Reads the state only (the via
    /// site cache and the edge memo it may fill are pure memos). O(passes + a capacity
    /// model build).
    pub(super) fn plan_sketch(&self, cycle: usize, crit: &Criteria) -> crate::control::Sketch {
        let t0 = std::time::Instant::now();
        let items = super::super::pourplan::plan_items(self.st, self.packer, self.board, &self.lr.events, self.bottom);
        let at = (self.places)(self.st, self.lr).at;
        let sk = sketch_of(self.ctl.run.max(1), cycle, "plan", crit, items, at);
        let dt = t0.elapsed().as_secs_f64();
        self.ctl.with_progress(|p| p.sketch_build_s += dt);
        sk
    }
    /// Debug: the criteria now as one short text.
    pub(super) fn dbg_crit(&mut self) -> String {
        let c = self.criteria();
        format!("viol {} (graded {:.3}) vias {} len {:.3} shr {} eval {:.3}", c.errors, self.pred.graded, c.vias, c.length_mm, c.shrinkages, evaluation(&self.obj, &c, self.viol_mm))
    }
    pub(super) fn via_counts(&self) -> BTreeMap<usize, usize> {
        let _pg = super::super::prof::g(super::super::prof::K::ViaCounts);
        via_counts(self.st, self.wire_conn, &self.lr.events, self.n_sig)
    }
    /// Make `lr` the current layering: the stretches' present layers for the layer-aware
    /// reroute ([`State::layers_now`]) and its predicted violations (`p`, or measured).
    pub(super) fn set_lr(&mut self, lr: layers::LayerReport, p: Option<Predicted>) {
        *self.lr = lr;
        // The search's view of the layering, all of it at once (TW6 r4: the via intervals
        // of the B search term cannot be left behind, [`State::apply_layering`]).
        self.st.apply_layering(&self.lr.events, self.bottom);
        if p.is_none() {
            self.pred_local = false;
        }
        self.pred = p.unwrap_or_else(|| (self.measure)(self.st, self.lr));
    }
    /// loop-local: after locally judged moves `pred` is the sum of their changes; a
    /// whole-board comparison (layer re-optimisation, crossing pass) and every offered
    /// variant take the board's measure of the present layering instead (no layering).
    pub(super) fn resync(&mut self) {
        if self.pred_local {
            self.pred = (self.measure)(self.st, self.lr);
            self.pred_local = false;
        }
    }
    /// The evaluation of the current topology every whole-board move is judged by
    /// ([`evaluation`]: the archive's objective value plus the violation weight per
    /// predicted violation).
    pub(super) fn eval_now(&mut self) -> f64 {
        let c = self.criteria();
        evaluation(&self.obj, &c, self.viol_mm)
    }
    /// A whole-board layering move (layer re-optimisation, floating up): `lr` becomes the
    /// layering when the evaluation does not rise (Polubasov 2010: the layer
    /// re-optimisation "never worsens the quality of the routing"; among equal ones the new
    /// one is taken, so the random choice among equal layerings stays), else the one before
    /// comes back. Whether it was taken.
    pub(super) fn try_layers(&mut self, lr: layers::LayerReport, ties: u64) -> bool {
        self.resync();
        let _pg = super::super::prof::g(super::super::prof::K::TryLayers);
        let e0 = self.eval_now();
        let (lr0, p0) = (self.lr.clone(), self.pred);
        self.set_lr(lr, None);
        if self.eval_now() <= e0 + 1e-6 {
            self.ties = ties;
            true
        } else {
            self.set_lr(lr0, Some(p0));
            false
        }
    }
    /// The search registry of a try on wire `w`: [`Sp::conn_reg`] of its connection.
    pub(super) fn try_reg(&self, w: WireId, seed: u64, amp: f64, via_w: f64) -> (Registry, f64) {
        self.conn_reg(self.wire_conn[w], seed, amp, via_w)
    }
    /// The search registry of a try on connection `ci`: its oscillating coefficients (the
    /// amplitude widened by its fruitless tries) with the via weight `via_w`, and that
    /// amplitude.
    pub(super) fn conn_reg(&self, ci: usize, seed: u64, amp: f64, via_w: f64) -> (Registry, f64) {
        let id = self.conn_of[ci];
        let (amp_i, visit) = (wire_amp(amp, self.stuck[ci]), self.tries[ci]);
        // The search: a pass over the room of its passage (on all layers together) is a
        // likely violation, so the search steers away from it at the `violation` weight
        // ("the errors have the highest weight; once gone they are very unlikely to come
        // back", Luzin & Polubasov 2006 p. 75). A crossing is layer-aware (5.2b): the via
        // it implies against the crossed stretch's present layer is priced as a via
        // ([`State::held_layers`], `cross_vias`), so only `crossing_share` of the
        // `crossing` factor stays for the crossing itself.
        let over_k = (self.viol_mm / self.overflow_mm).max(1.0);
        let share = self.crossing_share;
        let reg_w = self.reg.scaled(|i, name| {
            let e = if name == "crossing" {
                via_w * share
            } else if VIA_FACTORS.contains(&name) {
                via_w
            } else if name == "overflow" {
                over_k
            } else if name == "length" && self.detour_k > 0.0 {
                // TW7 D: the connection's last detour raises its length coefficient.
                1.0 + self.detour_k * self.detour_amt.get(ci).copied().unwrap_or(0.0)
            } else {
                1.0
            };
            k_osc(seed, id, i, visit, amp_i) * e
        });
        (reg_w, amp_i)
    }
    /// One single-wire rip-up and reroute of `w` (and the branches on its junctions) with the
    /// wire's oscillating coefficients and the via weight `via_w`; whether it was kept.
    pub(super) fn reroute(&mut self, topo: &mut Topo, w: WireId, seed: u64, amp: f64, via_w: f64) -> bool {
        let _pg = super::super::prof::g(super::super::prof::K::Reroute);
        let ci = self.wire_conn[w];
        let (reg_w, amp_i) = self.try_reg(w, seed, amp, via_w);
        // The price the move is kept by (5.2a): the same coefficients without the search's
        // own over-room count; the board's predicted violations are priced by the
        // archive's measure instead ([`Rerouter::violations`]). 5.2c: likewise the vias:
        // the search estimates a path's vias against the stretches' present layers (the
        // `via` factor, layer-aware crossings), but whether the board gains or loses a via
        // is decided by the layering of the whole state after the move (Polubasov 2010
        // «Оптимизация расслоения»: the layering is global; figs 4-5: a wire's detour pays
        // off when another wire then passes without a via). So the kept price counts the
        // board's vias of the layering after the move (the archive's count) at the wire's
        // via coefficient, and not the wire's own estimate.
        let via_mm = reg_w.weight("via").unwrap_or(0.0);
        let gone: BTreeSet<WireId> = std::iter::once(w).collect();
        let mut set: Vec<WireId> = std::iter::once(w).chain(tree::dependents(self.st, &gone)).collect();
        set.sort_by_key(|&x| (self.rank[self.wire_conn[x]], x));
        let extra: f64 = set.iter().map(|&x| {
            let c = self.wire_conn[x];
            let ctx = WireCtx { net: self.conns[c].net, tier: self.tiers[c] };
            reg_w.price(&Event::Rerouted { wire: x, count: self.reroutes[c] }, &ctx)
        }).sum();
        let regs = [(reg_w.clone(), reg_w.local())];
        let reg_price = &regs[0].1;
        topo.reg = reg_w;
        let cis: Vec<usize> = set.iter().map(|&x| self.wire_conn[x]).collect();
        let by_old = if self.dbg {
            let mut m: BTreeMap<&'static str, f64> = BTreeMap::new();
            for &x in &set {
                for (k, v) in topo.wire_price_by(self.st, x, self.wire_conn[x], reg_price) {
                    *m.entry(k).or_insert(0.0) += v;
                }
            }
            m
        } else {
            BTreeMap::new()
        };
        let vias_before = self.lr.vias;
        let vc_before = if self.dbg { self.via_counts() } else { BTreeMap::new() };
        let len_before: f64 = set.iter().map(|&x| self.st.wire_len(x) / MM).sum();
        let (out, pending) = self.relay(&set, &regs, &|c| cis.contains(&c).then_some(0), via_mm, extra);
        if self.dbg && out.kept {
            let neww: Vec<WireId> = (0..self.st.wires.len()).filter(|&x| self.st.wires[x].alive && self.wire_conn.get(x).is_some_and(|c| cis.contains(c))).collect();
            let mut m: BTreeMap<&'static str, f64> = BTreeMap::new();
            for &x in &neww {
                for (k, v) in topo.wire_price_by(self.st, x, self.wire_conn[x], reg_price) {
                    *m.entry(k).or_insert(0.0) += v;
                }
            }
            let len_after: f64 = neww.iter().map(|&x| self.st.wire_len(x) / MM).sum();
            let keys: BTreeSet<&str> = by_old.keys().chain(m.keys()).copied().collect();
            let diff: Vec<String> = keys.iter().map(|k| format!("{k} {:.2}->{:.2}", by_old.get(k).copied().unwrap_or(0.0), m.get(k).copied().unwrap_or(0.0))).collect();
            let vc_after = pending.as_ref().map_or_else(BTreeMap::new, |(lr2, _)| via_counts(self.st, self.wire_conn, &lr2.events, self.n_sig));
            let ks: BTreeSet<usize> = vc_before.keys().chain(vc_after.keys()).copied().collect();
            let dv: Vec<String> = ks.into_iter().filter(|c| vc_before.get(c) != vc_after.get(c)).map(|c| format!("c{c}:{}->{}", vc_before.get(&c).copied().unwrap_or(0), vc_after.get(&c).copied().unwrap_or(0))).collect();
            eprintln!("LOOPDBG[{}] kept wire {w} conn {ci} (net {}): len {len_before:.3}->{len_after:.3} board vias {vias_before}->{} (per conn {}) factors {}", self.dbg_tag, self.conns[ci].net, pending.as_ref().map_or(0, |p| p.0.vias), dv.join(" "), diff.join(", "));
        }
        if self.dbg {
            let pn = pending.as_ref().map(|p| format!("pred {} graded {:.3} vias {}", p.1.count, p.1.graded, p.0.vias)).unwrap_or_default();
            eprintln!("LOOPDBG[{}] reroute wire {w} conn {ci} set {set:?} via_w {via_w:.3} amp {amp_i:.3} old {:.3} (viol {:.3}) new {:.3} (viol {:.3}) extra {:.3} kept {} {pn}", self.dbg_tag, out.old, out.viol_old, out.new, out.viol_new, extra, out.kept);
        }
        self.tries[ci] += 1;
        if out.kept {
            let (lr, p) = pending.expect("a kept reroute was measured");
            let _pg2 = super::super::prof::g(super::super::prof::K::RrSetLr);
            self.set_lr(lr, Some(p));
            self.pred_local = self.local.is_some();
            for c in cis {
                self.reroutes[c] += 1;
            }
            self.stuck[ci] = 0;
        } else {
            self.stuck[ci] += 1;
        }
        out.kept
    }
}
impl<'p> Sp<'_, 'p> {
    /// RA-5 (CB-3): the one relay keep of the loop, for a single reroute and the pair move alike:
    /// the wires `set` taken out and laid again ([`reroute_set`]), connection `ci` with the
    /// registries `regs[reg_ix(ci)]` (a connection outside the move, laid again by a swap: [`Rr::other`]); kept when their price (the price registries) plus `extra`
    /// plus the board's predicted violations and vias (at `via_mm` per via, [`Rerouter::violations`])
    /// after the move is below the same before. Returns the outcome and the measured layering of the
    /// state after it (`Some` when kept).
    fn relay(&mut self, set: &[WireId], regs: &[(Registry, Registry)], reg_ix: &dyn Fn(usize) -> Option<usize>, via_mm: f64, extra: f64) -> (super::super::optimise::RerouteOut, Option<(layers::LayerReport, Predicted)>) {
        let viol_mm = self.viol_mm;
        let other = self.reg.local();
        let mut rr = Rr {
            price: self.price,
            regs,
            reg_ix,
            other: &other,
            wire_conn: self.wire_conn,
            place: self.place,
            rank: self.rank,
            cap: self.cap,
            forced: self.forced,
            saved: None,
            viol_mm,
            viol_old: self.pred.price(viol_mm),
            via_mm,
            vias_old: self.lr.vias_w,
            assign_t: self.assign_t,
            ties: self.ties,
            measure: self.measure,
            pending: None,
            local: self.local,
            lr_old: &*self.lr,
            pred_old: self.pred,
        };
        let out = reroute_set(self.st, set, &mut rr, extra);
        (out, rr.pending.take())
    }
}
/// RA-13: per connection the planned vias of its live wires under the layering `events` (the
/// loop's via-rose test and the debug line's count). O(wires x events).
fn via_counts(st: &State, wire_conn: &[usize], events: &[Vec<(usize, f64, i32)>], n_sig: usize) -> BTreeMap<usize, usize> {
    let mut m = BTreeMap::new();
    for w in (0..st.wires.len()).filter(|&w| st.wires[w].alive && w < events.len()) {
        if let Some(&ci) = wire_conn.get(w).filter(|&&c| c != usize::MAX) {
            *m.entry(ci).or_insert(0) += plan(&events[w], n_sig).vias.len();
        }
    }
    m
}

impl<'p> Sp<'_, 'p> {
    /// TW7 D: per connection its detour amount `(r - 1)^2` now, `r` = the projected length
    /// of its wires ([`State::wire_len`], taut with `[search] length = "taut"`) over the straight
    /// distance of its ends (0 for none). O(wires x path).
    pub(super) fn detour_amounts(&self) -> Vec<f64> {
        let mut len = vec![0.0f64; self.conns.len()];
        for w in (0..self.st.wires.len()).filter(|&w| self.st.wires[w].alive) {
            if let Some(&ci) = self.wire_conn.get(w).filter(|&&ci| ci < len.len()) {
                len[ci] += self.st.wire_len(w);
            }
        }
        self.conns
            .iter()
            .zip(&len)
            .map(|(c, &l)| {
                let d = (self.st.proj.pos[c.b] - self.st.proj.pos[c.a]).len();
                if d > 0.0 && l > 0.0 { (l / d - 1.0).max(0.0).powi(2) } else { 0.0 }
            })
            .collect()
    }
    /// 5.8: the obstructed via pairs of wire `w` (Luzin, Popov & Popov 2013 p. 134 steps
    /// 1-8): a stretch of events `i..=j` on layer `l` between two layer changes `v`
    /// (from `Lv`, the layer of event `i-1`) and `u` (to `Lu`, event `j+1`; an SMD pad end
    /// counts by its event), whose part that must stay on `l` (events `i..=j`, the vias
    /// may sit anywhere in their intervals; measured where the wire meets the wires it
    /// crosses, [`super::super::viaopt::crossing_stretch_len`]) carries a price that grows with
    /// its length on the scale `scale` ([`super::super::viaopt::pair_len_price`]: no cutoff). The
    /// stretch may go onto `T` = `Lv` or `Lu` when every event of it is allowed there
    /// (step 4); the wires crossing it on `T` (`Lv ∩ Lcross`, step 8) obstruct that. With
    /// `Lv = Lu` both vias go, else the one on `T`'s side (the other changes type, step
    /// 8.2). A target crossed on `T` by nothing is the label lift's (`pair_min`), not
    /// this move's. The cheapest stretch first, per stretch the target with fewer
    /// obstructing wires first (step 6). O(events of `w` x path corners).
    pub(super) fn obstructed_pairs(&self, w: WireId, scale: f64) -> Vec<PairCand> {
        let mut out = Vec::new();
        let has_conn = |x: WireId| self.st.wires.get(x).is_some_and(|wi| wi.alive) && self.wire_conn.get(x).is_some_and(|&c| c != usize::MAX);
        if !has_conn(w) || w >= self.lr.events.len() || w >= self.lr.partner.len() || w >= self.lr.mask.len() {
            return out;
        }
        let ev = &self.lr.events[w];
        let n_sig = self.n_sig as i32;
        let mut i = 1;
        while i < ev.len() {
            let l = ev[i].2;
            let mut j = i;
            while j + 1 < ev.len() && ev[j + 1].2 == l {
                j += 1;
            }
            let (lv, lu) = (ev[i - 1].2, ev.get(j + 1).map_or(l, |e| e.2));
            let sig = |x: i32| (0..n_sig).contains(&x);
            if j + 1 < ev.len() && lv != l && lu != l && sig(l) {
                let len = super::super::viaopt::crossing_stretch_len(self.st, w, &self.lr.events, &self.lr.partner[w], i, j);
                let price = super::super::viaopt::pair_len_price(len, scale, self.via_mm);
                let mut cands: Vec<PairCand> = Vec::new();
                for t in if lv == lu { vec![lv] } else { vec![lv, lu] } {
                    if !sig(t) || !(i..=j).all(|k| self.lr.mask[w].get(k).is_some_and(|m| (m >> t) & 1 == 1)) {
                        continue;
                    }
                    let mut obs: Vec<WireId> = (i..=j)
                        .filter_map(|k| self.lr.partner[w].get(k).copied().flatten())
                        .filter(|&(w2, i2)| w2 != w && self.lr.events.get(w2).and_then(|e| e.get(i2)).is_some_and(|e| e.2 == t))
                        .map(|(w2, _)| w2)
                        .filter(|&w2| has_conn(w2) && self.st.wires[w2].net != self.st.wires[w].net)
                        .collect();
                    obs.sort_unstable();
                    obs.dedup();
                    if !obs.is_empty() {
                        cands.push(PairCand { span: (i, j), t, lv, lu, obs, len, price });
                    }
                }
                cands.sort_by_key(|c| c.obs.len());
                out.extend(cands);
            }
            i = j + 1;
        }
        out.sort_by(|a, b| a.price.total_cmp(&b.price));
        out
    }

    /// 5.8 `[vias] pair_move`, the obstructing-wire half of the local via-pair
    /// minimisation (Luzin, Popov & Popov 2013 p. 134 step 8.1, fig. 1: "on the layers
    /// `Lv ∩ Lcross` lead the wires crossing the wire joining v and u round u"; Luzin 2013
    /// p. 104 fig. 21c: the variant without vias "cannot be obtained by a single reroute
    /// of wires"). Wire `a`'s stretch `c.span` is held to `c.t` for the search (its
    /// present layers, [`State::held_layers`], as if copied onto `c.t`: the via interval
    /// on the other side then joins `c.t` and that side's layer), the wires `c.obs`
    /// crossing it on `c.t` (and the branches on their junctions) are taken out together
    /// and laid again, in route order, each with its own try coefficients (as a single
    /// reroute of it: [`Sp::conn_reg`]) at the via weight `via_w`, so each prices crossing
    /// the stretch as the via it would imply and goes round it where that is cheaper; the
    /// change is kept by the single reroute's own price ([`Sp::relay`], RA-5): the wires'
    /// prices with their coefficients plus the board's predicted violations and vias (layered
    /// again with the loop's tie seed; a via at the `via` weight times `via_w`, no per-wire
    /// oscillation: the move is several wires'), plus their reroute counters and the stretch's
    /// graded price (`c.price`, [`super::super::viaopt::pair_len_price`]) on the new side; else
    /// everything comes back exactly. Every obstructing wire's connection counts the try (its
    /// fruitless tries widen its coefficients, as a reroute's). A priced move, not a gate:
    /// nothing is refused by a threshold. Whether it was kept.
    pub(super) fn pair_move(&mut self, a: WireId, c: &PairCand, seed: u64, amp: f64, via_w: f64) -> bool {
        let _pg = super::super::prof::g(super::super::prof::K::PairMove);
        let ev = self.lr.events[a].clone();
        let (i, j) = c.span;
        if let Some(now) = self.st.layers_now.get_mut(a).filter(|n| !n.is_empty()) {
            let n = now.len();
            let at = |k: usize| k.min(n - 1);
            let bit = |l: i32| 1u64 << l.clamp(0, 63);
            let (kv, ki, kj, ku) = (if i == 0 { 0 } else { at(ev[i - 1].0) }, at(ev[i].0), at(ev[j].0), ev.get(j + 1).map_or(n - 1, |e| at(e.0)));
            // The stretch and the via intervals that go onto `t`; the interval on the
            // side whose layer is not `t` keeps its via (`t` and that layer).
            let (k0, k1) = (if c.t == c.lv { kv } else { ki }, if c.t == c.lu { ku } else { kj });
            for x in &mut now[k0.min(k1)..=k1.max(k0)] {
                *x = bit(c.t);
            }
            if c.t != c.lv {
                for x in &mut now[kv.min(ki)..=ki.max(kv)] {
                    *x = bit(c.lv) | bit(c.t);
                }
            }
            if c.t != c.lu {
                for x in &mut now[kj.min(ku)..=ku.max(kj)] {
                    *x = bit(c.t) | bit(c.lu);
                }
            }
        }
        let obs_cis: BTreeSet<usize> = c.obs.iter().map(|&x| self.wire_conn[x]).collect();
        let gone: BTreeSet<WireId> = c.obs.iter().copied().collect();
        let mut set: Vec<WireId> = gone.iter().copied().chain(tree::dependents(self.st, &gone)).collect();
        set.sort_by_key(|&x| (self.rank[self.wire_conn[x]], x));
        let mut cis: Vec<usize> = set.iter().map(|&x| self.wire_conn[x]).collect();
        cis.sort_unstable();
        cis.dedup();
        let regs: Vec<(Registry, Registry)> = cis.iter().map(|&ci| {
            let r = self.conn_reg(ci, seed, amp, via_w).0;
            let l = r.local();
            (r, l)
        }).collect();
        let reg_ix = |ci: usize| cis.binary_search(&ci).ok();
        let extra = c.price + set.iter().map(|&x| {
            let ci = self.wire_conn[x];
            let ctx = WireCtx { net: self.conns[ci].net, tier: self.tiers[ci] };
            regs[reg_ix(ci).expect("a wire of the move")].0.price(&Event::Rerouted { wire: x, count: self.reroutes[ci] }, &ctx)
        }).sum::<f64>();
        let via_mm = self.reg.weight("via").unwrap_or(0.0) * via_w;
        let (out, pending) = self.relay(&set, &regs, &reg_ix, via_mm, extra);
        if self.dbg {
            eprintln!("LOOPDBG[{}] pair move wire {a} events {i}..={j} ({} -> {} -> {}) onto {}: stretch {:.3} mm price {:.3}: wires {:?} laid again, old {:.3} (viol {:.3}) new {:.3} (viol {:.3}) extra {extra:.3} kept {}", self.dbg_tag, c.lv, ev[i].2, c.lu, c.t, c.len / MM, c.price, c.obs, out.old, out.viol_old, out.new, out.viol_new, out.kept);
        }
        if let (true, Some((lr, p))) = (out.kept, pending) {
            self.set_lr(lr, Some(p));
            self.pred_local = self.local.is_some();
            for &ci in &cis {
                self.reroutes[ci] += 1;
            }
        } else {
            // The held stretch goes back to its layering.
            self.st.apply_layering(&self.lr.events, self.bottom);
        }
        let kept = out.kept;
        for ci in obs_cis {
            self.tries[ci] += 1;
            if kept {
                self.stuck[ci] = 0;
            } else {
                self.stuck[ci] += 1;
            }
        }
        kept
    }
}
impl<'p> Space for Sp<'_, 'p> {
    type Var = LoopVar;
    fn criteria(&mut self) -> Criteria {
        let _pg = super::super::prof::g(super::super::prof::K::Criteria);
        // The predicted violations (5.2a): the same measure the moves paid for; the cut
        // model's necks are shrinkages too (2.4).
        plan_criteria(self.st, self.lr, self.pred, &self.obj, self.viol_mm, self.ws0, self.via_area_mm)
    }
    fn snapshot(&mut self) -> LoopVar {
        let _pg = super::super::prof::g(super::super::prof::K::Snapshot);
        LoopVar { topo: self.st.topology(), wire_conn: self.wire_conn.clone(), lr: self.lr.clone(), forced: self.forced.borrow().clone(), reroutes: self.reroutes.clone(), pred: self.pred, pred_local: self.pred_local, pre: self.pre.clone() }
    }
    fn fingerprint(&mut self) -> u64 {
        // TW3: the wires' paths (triangles, turns, the pass points: their order on the
        // edges) and the layering events; equal states give equal values. O(state).
        let _pg = super::super::prof::g(super::super::prof::K::Fingerprint);
        let mut h: u64 = 0x5EED_F1A9_0000_0001;
        let mut add = |x: u64| {
            h = (h ^ x).wrapping_mul(0x0100_0000_01B3).rotate_left(29);
        };
        for (w, wi) in self.st.wires.iter().enumerate().filter(|(_, wi)| wi.alive) {
            add(w as u64);
            add(wi.net as u64);
            wi.tris.iter().for_each(|&t| add(t as u64));
            wi.turns.iter().for_each(|&(k, v)| add(((k as u64) << 32) ^ v as u64));
            for &p in &wi.passes {
                let q = self.st.pass_point(p);
                add(q.x.to_bits());
                add(q.y.to_bits());
            }
            if let Some(ev) = self.lr.events.get(w) {
                ev.iter().for_each(|&(k, f, l)| add((k as u64) ^ f.to_bits().rotate_left(7) ^ ((l as u64) << 48)));
            }
        }
        h
    }
    fn after_cycle(&mut self, cycle: usize, pick: &Criteria, own: &Criteria, restarts: usize) {
        // last-preview: the cycle's own state goes to the progress (the Last round row, the
        // cycle counter); a changed pick is the run's new best (the Last run row). Sketches
        // only while the caller shows them: the run's pick when it changed to its own end
        // state, the end state when one is asked for.
        let run = self.ctl.run.max(1);
        let at = self.ctl.since_start_s();
        self.ctl.with_progress(|p| note_loop_cycle(p, run, cycle, restarts, at, own, &self.obj));
        let changed = self.sk.pick.as_ref() != Some(pick);
        if changed {
            self.sk.pick = Some(*pick);
            self.ctl.with_progress(|p| note_run_pick(p, run, cycle, at, "plan", pick, &self.obj));
        }
        if !self.ctl.sketches.enabled() {
            return;
        }
        let want = self.ctl.sketches.wanted();
        let mut sent_last = false;
        if changed && own == pick {
            // the run's new pick is its own end state: the same sketch is the last one
            let sk = self.plan_sketch(cycle, own);
            sent_last = want;
            self.ctl.publish_sketch(sk, crate::control::SketchTo { last: want, best: true });
        }
        if want && !sent_last {
            let sk = self.plan_sketch(cycle, own);
            self.ctl.publish_sketch(sk, crate::control::SketchTo { last: true, best: false });
        }
    }
    fn restore(&mut self, v: &LoopVar) {
        let _pg = super::super::prof::g(super::super::prof::K::SpRestore);
        self.st.restore(v.topo.clone());
        self.wire_conn.clone_from(&v.wire_conn);
        self.reroutes.clone_from(&v.reroutes);
        *self.forced.borrow_mut() = v.forced.clone();
        self.set_lr(v.lr.clone(), Some(v.pred));
        self.pred_local = v.pred_local;
    }
    fn cycle(&mut self, c: &CycleCtx, stop: &mut dyn FnMut() -> bool) -> CycleStats {
        let _pg = super::super::prof::g(super::super::prof::K::Cycle);
        if super::super::prof::on() {
            super::super::prof::units(super::super::prof::K::Cycle, self.st.wires.iter().filter(|w| w.alive).count());
        }
        let t0 = Instant::now();
        let k0 = (self.lctr.layer_global.get(), self.lctr.measure_global.get(), self.lctr.layer_local.get(), self.lctr.local_free.get(), self.lctr.local_model.get());
        let mut cs = self.cycle_body(c, stop, t0);
        let l = self.lctr;
        cs.layer_global = l.layer_global.get() - k0.0;
        cs.measure_global = l.measure_global.get() - k0.1;
        cs.layer_local = l.layer_local.get() - k0.2;
        cs.local_free = l.local_free.get() - k0.3;
        cs.local_model = l.local_model.get() - k0.4;
        cs
    }
}
impl<'p> Sp<'_, 'p> {
    /// One TopoR loop cycle ([`Space::cycle`]; the counters are taken round it).
    pub(super) fn cycle_body(&mut self, c: &CycleCtx, stop: &mut dyn FnMut() -> bool, t0: Instant) -> CycleStats {
        let mut plap = Instant::now();
        let mut cs = CycleStats::default();
        if self.detour_k > 0.0 {
            self.detour_amt = self.detour_amounts();
        }
        if self.dbg {
            let t = self.dbg_crit();
            eprintln!("LOOPDBG[{}] cycle {} start (amp {:.3}): {t}", self.dbg_tag, c.cycle, c.amp);
        }
        // Only the price is read here (the sweep order); the predicted violations are the board
        // measure's.
        let mut topo = Topo::new(self.reg.clone(), self.conns.to_vec(), self.tiers.to_vec(), self.wire_conn.clone(), self.reroutes.clone(), self.ws0, self.cap);
        // The sweep: every wire once, the most to gain first (its price minus the price of its
        // straight length); the via weight rises from the cycle's start to its end (5.3).
        let ids: Vec<WireId> = (0..self.st.wires.len()).filter(|&w| self.st.wires[w].alive && self.wire_conn.get(w).is_some_and(|&ci| ci != usize::MAX)).collect();
        let mut ws: Vec<(f64, WireId)> = ids.into_iter().map(|w| (topo.potential(self.st, w), w)).collect();
        ws.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        super::super::prof::lap(&mut plap, super::super::prof::K::TopoSetup);
        let mut ripped = 0usize;
        self.stage_sweep(c, stop, &mut topo, &ws, &mut cs, &mut ripped);
        // limit_grace_s: the cycle's later steps are not begun once the loop is to stop (the
        // caller drops a cycle cut short, so the state it leaves is never offered).
        super::super::prof::lap(&mut plap, super::super::prof::K::StSweep);
        self.ctl.test_point("loop stage 1 check");
        if stop() {
            cs.busy_s = t0.elapsed().as_secs_f64();
            return cs;
        }
        self.ctl.test_point("loop stage 2 begin");
        let (vias0, vias1) = self.stage_relayer(c, &mut cs);
        super::super::prof::lap(&mut plap, super::super::prof::K::StUncrossReopt);
        self.stage_via_rose(c, stop, &mut topo, &mut cs, &mut ripped, &vias0, &vias1);
        super::super::prof::lap(&mut plap, super::super::prof::K::StViarose);
        self.ctl.test_point("loop stage 2 check");
        if stop() {
            cs.busy_s = t0.elapsed().as_secs_f64();
            return cs;
        }
        self.ctl.test_point("loop stage 3 begin");
        self.stage_float(c, &mut cs);
        super::super::prof::lap(&mut plap, super::super::prof::K::StFloat);
        self.ctl.test_point("loop stage 3 check");
        if stop() {
            cs.busy_s = t0.elapsed().as_secs_f64();
            return cs;
        }
        self.ctl.test_point("loop stage 4 begin");
        self.stage_crossing(c, &mut cs);
        super::super::prof::lap(&mut plap, super::super::prof::K::StCross);
        self.stage_pair_move(c, stop, &mut cs, &mut ripped);
        super::super::prof::lap(&mut plap, super::super::prof::K::StPairmove);
        // loop-local: the variant this cycle offers carries the board's measure.
        self.resync();
        cs.busy_s = t0.elapsed().as_secs_f64();
        if self.dbg {
            let t = self.dbg_crit();
            eprintln!("LOOPDBG[{}] cycle {} end (crossing passes {}, undone {}): {t}", self.dbg_tag, c.cycle, cs.cross_kept, cs.undone);
        }
        cs
    }
    /// Stage 1, the sweep: every wire of `ws` once (its order), the via weight rising over it.
    fn stage_sweep(&mut self, c: &CycleCtx, stop: &mut dyn FnMut() -> bool, topo: &mut Topo, ws: &[(f64, WireId)], cs: &mut CycleStats, ripped: &mut usize) {
        let n = ws.len().max(1);
        for (j, &(_, w)) in ws.iter().enumerate() {
            if *ripped >= self.max_ripped || stop() {
                break;
            }
            if !self.st.wires[w].alive {
                continue;
            }
            let via_w = c.emphasis.via_at(j as f64 / n as f64);
            *ripped += 1;
            cs.tried += 1;
            let k = self.reroute(topo, w, c.seed, c.amp, via_w);
            cs.kept += usize::from(k);
        }
        if self.dbg {
            let t = self.dbg_crit();
            eprintln!("LOOPDBG[{}] cycle {} after sweep ({}/{} kept): {t}", self.dbg_tag, c.cycle, cs.kept, cs.tried);
        }
    }
    /// Stage 2a: uncrossing and the layer re-optimisation; the via counts before and after it.
    fn stage_relayer(&mut self, c: &CycleCtx, cs: &mut CycleStats) -> (BTreeMap<usize, usize>, BTreeMap<usize, usize>) {
        if self.st.uncross_all(50) > 0 {
            let lr = (self.assign_t)(self.st, self.ties);
            self.set_lr(lr, None);
            if self.dbg {
                let t = self.dbg_crit();
                eprintln!("LOOPDBG[{}] cycle {} after uncross: {t}", self.dbg_tag, c.cycle);
            }
        }
        // Layer re-optimisation, a random one of the equal layerings (Polubasov 2010),
        // taken when the board's evaluation does not rise. The via counts before it are the
        // baseline of the via-rose relay below: the candidates are the wires whose via count
        // rose in the re-layering (Polubasov 2010, «Оптимизация расслоения»: «Хорошими
        // кандидатами на перекладку выступают те проводники, на которых увеличилось число
        // переходов», fig. 9a), not the ones that paid a via in the sweep.
        let vias0 = self.via_counts();
        let tl = Instant::now();
        let lr = (self.assign_t)(self.st, c.seed | 1);
        if self.dbg {
            let p = (self.measure)(self.st, &lr);
            eprintln!("LOOPDBG[{}] cycle {} layer re-opt candidate: vias {} pred {} graded {:.3}", self.dbg_tag, c.cycle, lr.vias, p.count, p.graded);
        }
        cs.layer_kept += usize::from(self.try_layers(lr, c.seed | 1));
        if self.dbg {
            let t = self.dbg_crit();
            eprintln!("LOOPDBG[{}] cycle {} after layer re-opt (taken {}): {t}", self.dbg_tag, c.cycle, cs.layer_kept);
        }
        cs.layer_runs += 1;
        cs.layer_s += tl.elapsed().as_secs_f64();
        // The wires whose via count rose are laid again, at the end-of-cycle via weight.
        let vias1 = self.via_counts();
        (vias0, vias1)
    }
    /// Stage 2b: the wires whose via count rose in the re-layering laid again.
    #[allow(clippy::too_many_arguments)]
    fn stage_via_rose(&mut self, c: &CycleCtx, stop: &mut dyn FnMut() -> bool, topo: &mut Topo, cs: &mut CycleStats, ripped: &mut usize, vias0: &BTreeMap<usize, usize>, vias1: &BTreeMap<usize, usize>) {
        let rose: Vec<WireId> = (0..self.st.wires.len())
            .filter(|&w| self.st.wires[w].alive && self.wire_conn.get(w).is_some_and(|&ci| ci != usize::MAX && vias1.get(&ci).copied().unwrap_or(0) > vias0.get(&ci).copied().unwrap_or(0)))
            .collect();
        for w in rose {
            if *ripped >= self.max_ripped || stop() {
                break;
            }
            if !self.st.wires[w].alive {
                continue;
            }
            cs.relaid += 1;
            *ripped += 1;
            if self.reroute(topo, w, c.seed ^ 0xA5A5, c.amp, c.emphasis.via_at(1.0)) {
                cs.relaid_kept += 1;
            }
        }
        if self.dbg {
            let t = self.dbg_crit();
            eprintln!("LOOPDBG[{}] cycle {} after via-rose relay ({}/{} kept): {t}", self.dbg_tag, c.cycle, cs.relaid_kept, cs.relaid);
        }
        if cs.relaid_kept > 0 {
            if self.st.uncross_all(50) > 0 {
                let lr = (self.assign_t)(self.st, self.ties);
                self.set_lr(lr, None);
            }
            let tl = Instant::now();
            let t = (c.seed ^ 0x5A5A) | 1;
            let lr = (self.assign_t)(self.st, t);
            cs.layer_kept += usize::from(self.try_layers(lr, t));
            cs.layer_runs += 1;
            cs.layer_s += tl.elapsed().as_secs_f64();
        }
    }
    /// Stage 3: floating up.
    fn stage_float(&mut self, c: &CycleCtx, cs: &mut CycleStats) {
        // Floating up (Polubasov 2010 «всплытие»): the label moves (crossing flips, via
        // shifts, segment lifting), each kept when the price drops; the new labelling is
        // taken when the board's evaluation does not rise.
        {
            let dirs = self.packer.taut_dirs(self.st);
            let cm = CapModel::new(self.st, self.packer, &dirs, &self.lr.events, self.bottom, self.overflow_mm);
            let (mask, partner) = (self.lr.mask.clone(), self.lr.partner.clone());
            let mut lb = Labels {
                st: self.st,
                cm,
                evl: self.lr.events.clone(),
                mask: &mask,
                partner: &partner,
                bottom: self.bottom,
                cost: layers::LayerCost::of(&self.lp, self.st.proj.n_layers),
                n_signal: self.n_sig,
                evals: 0,
                max_evals: self.max_moves,
                add_vias: self.cut_vias,
                tally: Tally::default(),
            };
            let lt = descend_labels(&mut lb);
            let evl = std::mem::take(&mut lb.evl);
            drop(lb);
            let moved: usize = lt.applied.iter().sum::<usize>();
            if moved > 0 {
                let mut lr = self.lr.clone();
                layers::relabel_cached(self.st, &evl, &self.lp, &mut lr, self.scache);
                let t = self.ties;
                if self.try_layers(lr, t) {
                    cs.float_kept = moved;
                } else {
                    cs.undone += 1;
                }
            }
        }
        if self.dbg {
            let t = self.dbg_crit();
            eprintln!("LOOPDBG[{}] cycle {} after floating up (kept {}, undone {}): {t}", self.dbg_tag, c.cycle, cs.float_kept, cs.undone);
        }
    }
    /// Stage 4: the crossing rules.
    fn stage_crossing(&mut self, c: &CycleCtx, cs: &mut CycleStats) {
        // The crossing rules (clinches, double crossings, crossings no layer separates),
        // taken when the board's evaluation does not rise.
        let x0 = (self.xkept)();
        self.resync();
        let before = self.snapshot();
        let e0 = self.eval_now();
        let mut rip = 0usize;
        (self.cross)(self.st, self.wire_conn, self.reroutes, self.lr, &mut rip, 100 + c.cycle);
        if (self.xkept)() > x0 {
            let lr = self.lr.clone();
            self.set_lr(lr, None);
            if self.eval_now() <= e0 + 1e-6 {
                cs.cross_kept = (self.xkept)() - x0;
                self.ties = 0;
            } else {
                self.restore(&before);
                cs.undone += 1;
            }
        }
    }
    /// Stage 5: `[vias] pair_move`.
    fn stage_pair_move(&mut self, c: &CycleCtx, stop: &mut dyn FnMut() -> bool, cs: &mut CycleStats, ripped: &mut usize) {
        // 5.8 `[vias] pair_move`, the obstructing-wire half (Luzin-Popov 2013 step 8.1):
        // per wire (id order) its obstructed via pairs, each tried once at the
        // end-of-cycle via weight; after a kept move the wire's pairs are read again from
        // the new layering (the pair it removed is gone, the next one moves up).
        if let Some(scale) = self.pair_move {
            let mut w = 0;
            while w < self.st.wires.len() {
                let mut skip = 0usize;
                let mut tries = 0usize;
                let mut limit = usize::MAX;
                loop {
                    let pairs = self.obstructed_pairs(w, scale);
                    limit = limit.min(pairs.len());
                    if tries >= limit || *ripped >= self.max_ripped || stop() {
                        break;
                    }
                    let Some(pc) = pairs.into_iter().nth(skip) else { break };
                    tries += 1;
                    cs.pair_moved += 1;
                    cs.pair_moved_wires += pc.obs.len();
                    *ripped += pc.obs.len();
                    let (t0, c0) = (Instant::now(), super::super::prof::cpu_ns());
                    let kept = self.pair_move(w, &pc, c.seed ^ 0x3C3C, c.amp, c.emphasis.via_at(1.0));
                    cs.pair_ns += t0.elapsed().as_nanos() as u64;
                    cs.pair_cpu_ns += super::super::prof::cpu_ns().saturating_sub(c0);
                    if kept {
                        cs.pair_moved_kept += 1;
                        cs.pair_moved_long += usize::from(pc.len > scale);
                    } else {
                        skip += 1;
                    }
                }
                w += 1;
            }
        }
    }
}
