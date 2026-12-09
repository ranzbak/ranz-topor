//! Steps of the round's drawing moved out of `route_round_in` as free fns with explicit arguments
//! (code-health CH-7, RB extraction steps 6-7); a child of `core`, so it sees core's private items.

use super::*;

/// 5.4 `[vias] relocate` (only with `[search] length = "taut"`): every via of the plan at the force
/// balance of its free interval ([`super::super::viaopt::relocate_vias`]), grid moves that cut off
/// more pour undone; the sites go to the drawer (`via_site`, `via_site_tight`, `site_slack`).
/// via-reloc-pack: a candidate pays the overflow its traversal adds to the plan's packing (`cm`,
/// the plan's capacity model, moved with the vias and given the plan's traversals back after)
/// and the loop's factor prices of `reg`. Returns the report lines.
#[allow(clippy::too_many_arguments)]
pub(super) fn relocate_plan_vias(model: &BoardModel, opts: &Options, st: &State, b: &board::Board, packer: &Packer, bottom: i32, lr: &layers::LayerReport, plans: &mut BTreeMap<WireId, Plan>, dr: &mut Drawer, cm: &mut CapModel, reg: &Registry) -> Vec<String> {
    let mut lines = Vec::new();
    // 5.4 task 1: the via's room is the real rule ([`crate::vias::via_reach`],
    // [`crate::vias::via_via_need`]: copper, hole clearance, hole to hole), plus the margin.
    let first = |net: i32| crate::vias::via_sizes(&model.rules, net, opts).first().copied();
    let via_r = |net: i32| first(net).map_or(0.0, |s| crate::vias::via_reach(&model.rules, net, s));
    let margin = opts.margin_nm as f64;
    let clear = |net: i32| crate::vias::net_clear(&model.rules, net) + margin;
    let via_via = |a: i32, b: i32| match (first(a), first(b)) {
        (Some(sa), Some(sb)) => crate::vias::via_via_need(&model.rules, a, sa, b, sb, margin),
        _ => 0.0,
    };
    // draw-loss-shorts r2 (E): the smaller sizes the drawing falls back to at a site.
    let alt_r = |net: i32| crate::vias::via_sizes(&model.rules, net, opts).into_iter().skip(1).map(|s| crate::vias::via_reach(&model.rules, net, s)).collect::<Vec<f64>>();
    let via_via_k = |a: i32, k: usize, b: i32| match (crate::vias::via_sizes(&model.rules, a, opts).get(k).copied(), first(b)) {
        (Some(sa), Some(sb)) => crate::vias::via_via_need(&model.rules, a, sa, b, sb, margin),
        _ => 0.0,
    };
    let pair_net = |n: i32| model.rules.pair_disc(n);
    // via-room-split: the drill's hole-to-hole reach to the board's drills, per size.
    let via_hole = |net: i32, k: usize| crate::vias::via_sizes(&model.rules, net, opts).get(k).map_or(f64::NEG_INFINITY, |&s| crate::vias::via_hole_need(&model.rules, s, margin));
    let cx = super::super::viaopt::ViaCtx { st, margin, via_r: &via_r, clear: &clear, via_via: &via_via, pair_room: opts.via_pair_room, grid: super::super::gridsnap::via_grid(opts), site_slack: if packer.site_planned { packer.site_slack } else { 0.0 }, window_taut: packer.site_window_taut, graded: opts.via_relocate_cost == ViaRelocateCost::Graded, alt_r: &alt_r, via_via_k: &via_via_k, pair_net: &pair_net, via_hole: &via_hole, price: super::super::viaopt::SitePrice::of(reg, (model.rules.default.width + model.rules.default.clearance) as f64) };
    let planned: BTreeSet<(usize, usize)> = cm.overfull_list().into_iter().collect();
    // I3: the no-site counts are repriced per moved wire against the others' vias, so they depend
    // on the restore order: they come back as they were, like the traversals
    let (nosite0, total0) = (cm.nosite.clone(), cm.total());
    let mut pk = PlanPack { cm, ev: &lr.events, orig: BTreeMap::new() };
    let (mut sites, rr) = super::super::viaopt::relocate_vias(&cx, plans, &lr.events, Some(&mut pk));
    // I1: the edge-layers the plan packed that the relocated vias leave over-full
    let unpacked = pk.cm.overfull_list().into_iter().filter(|x| !planned.contains(x)).count();
    let PlanPack { cm, orig, .. } = pk;
    for (w, ks) in orig {
        cm.set_via_ks(w, &lr.events[w], &ks);
    }
    cm.nosite = nosite0;
    // I3: the plan's model is the plan again, bit for bit (plan_vs_draw and the compass read it)
    debug_assert_eq!(cm.total().to_bits(), total0.to_bits());
    // grid-snap r2: a via moved onto the grid must not change the plan's pour cut-offs (the
    // pour term the plan priced, [`super::super::pourplan`]): with the grid moves the plan copper
    // cuts off no more than without them, else the moves of the vias on the wires that bound a
    // new cut-off piece go back, and if it still cuts off more, every grid move goes back.
    if !rr.grid_moves.is_empty() {
        let pb = super::super::pourplan::PourBase::new(model, super::super::pourplan::CELLS);
        if pb.any {
            let tracks: Vec<Item> = super::super::pourplan::plan_items(st, packer, b, &lr.events, bottom).into_iter().filter(|it| matches!(it, Item::Track(_))).collect();
            let via = |w: WireId, p: Vec2| first(st.wires[w].net).map(|sz| super::super::draw::via_item(st.wires[w].net, p, sz, Some(w)));
            let back = super::super::pourplan::undo_grid_cuts(model, &tracks, &mut sites, &rr.grid_moves, &via, &pb);
            if back > 0 {
                lines.push(format!("grid snap: {back} of {} via grid moves undone: they cut off more pour than the sites without them", rr.grid_moves.len()));
            }
        }
    }
    dr.via_site = sites;
    dr.via_site_tight = rr.tight.iter().copied().collect();
    dr.site_slack = cx.site_slack;
    lines.push(format!(
        "via relocation ([vias] relocate; Dayan & Dai 1991, force balance): {} vias, {} moved in their free interval to the most clearance, smallest gap {:+.3} mm in total; {unpacked} edge-layers the plan packed over-full after the moves{}",
        rr.vias,
        rr.moved,
        rr.gap_gain / MM,
        if rr.grid_moves.is_empty() { String::new() } else { format!(", {} onto the via grid ([drawing] grid_snap)", rr.grid_moves.len()) }
    ));
    if crate::dbg::on("TOPO_VIAREL") {
        for &(w, i, a, b, g0, g1) in &rr.moves {
            eprintln!("VIAREL wire {w} via {i} ({:.3},{:.3}) -> ({:.3},{:.3}) gap {:.3} -> {:.3} mm", a.x / MM, -a.y / MM, b.x / MM, -b.y / MM, g0 / MM, g1 / MM);
        }
    }
    lines
}

/// via-reloc-pack: the plan's capacity model as the relocation prices and moves it; `orig` = the
/// plan's traversals of every wire a via of which moved.
struct PlanPack<'m, 'a> {
    cm: &'m mut CapModel<'a>,
    ev: &'m [Vec<super::super::refine::LEv>],
    orig: BTreeMap<WireId, Vec<usize>>,
}

impl super::super::viaopt::ViaPack for PlanPack<'_, '_> {
    fn over(&mut self, w: WireId, i: usize, ka: usize, kb: usize) -> Vec<Option<f64>> {
        self.cm.via_k_over(w, &self.ev[w], i, ka, kb)
    }
    fn take(&mut self, w: WireId, i: usize, k: usize) {
        let ks = self.cm.via_k[w].clone();
        self.orig.entry(w).or_insert(ks);
        self.cm.set_via_at(w, &self.ev[w], i, k);
    }
}

/// One move of the fuse or the polish with the state it replaced: the drawn wire, the outcome and
/// the necked stretches of its connection.
pub(super) type Saved = (WireOut, Outcome, Vec<(usize, Event)>);

/// What the fuse pour check reads, as `route_round_in` has it after the octilinear polish.
pub(super) struct PourCtx<'a, 'p> {
    pub(super) model: &'a BoardModel,
    pub(super) opts: &'a Options,
    pub(super) dec: &'a crate::decompose::Decomposition,
    pub(super) term_over: &'a BTreeMap<usize, (TermRef, TermRef)>,
    pub(super) signal: &'a [u32],
    pub(super) reg: &'a Registry,
    pub(super) ctl: &'a RunControl,
    /// The round's stop tests: the drawing's cut step (the stitching marks it) and the limit's cut test.
    pub(super) rstop: &'a RoundStop<'a>,
    pub(super) conn_of: &'a [usize],
    pub(super) wire_conn: &'a [usize],
    pub(super) st: &'a State<'p>,
    /// The fuse and polish moves applied, in the order made, each with the state it replaced.
    pub(super) moves: &'a [(super::super::fusepour::Move, Saved)],
    /// Per polish move (index in `moves`) its segments and length added (nm).
    pub(super) polish_of: &'a BTreeMap<usize, (usize, f64)>,
}

/// Fuse pour check ([`super::super::fusepour`], after the octilinear polish): undo the fuse and
/// polish moves that leave pour pieces cut off which the copper without them keeps connected
/// (moves undone in rounds, then re-checked); `fused` and `polish` lose the undone moves. Returns
/// the report lines. Called only with moves.
pub(super) fn fuse_pour_check(c: &PourCtx, book: &mut DrawBook, dr: &mut Drawer, fused: &mut Vec<(f64, f64)>, polish: &mut Option<(usize, f64)>) -> Vec<String> {
    let PourCtx { model, opts, dec, term_over, signal, reg, ctl, rstop, conn_of, wire_conn, st, moves, polish_of } = *c;
    let mut lines = Vec::new();
    use super::super::fusepour;
    let t_pc = Instant::now();
    let sreg = Registry::of(&opts.factors);
    // Part of the drawing's last steps: a limit acting as hard cuts its stitching as it cuts
    // the variant table's (verify V6); a cut stitching decides nothing (the moves stay).
    rstop.cut_step.set(CutStep::Stitching);
    let pc_cut = std::cell::Cell::new(false);
    // Test hook "fuse pour cut": the stitching is cut at once.
    let test_cut = ctl.test_point("fuse pour cut");
    // Test point (acts, e.g. reaches the limit; the answer is not used): the stitching begins.
    let _ = ctl.test_point("fuse pour check begin");
    let pc_stop = || {
        // Accept never cuts it (user 2026-12-05): only Cancel (discard) and the limit
        let c = test_cut || ctl.is_discarded() || rstop.limit_cut();
        if c {
            pc_cut.set(true);
        }
        c
    };
    // The pieces a stitching leaves cut off in the copper of `o` (the variant table's pass).
    let left_of = |o: &[Outcome]| {
        let a = assemble(model, dec, o, term_over, signal[0], reg);
        let pads = super::super::stitch::routed_pour_pads(model, &a.reports);
        super::super::stitch::stitch_until(model, opts, &sreg, &a.items, &pads, None, &pc_stop).left
    };
    let mut unfused = book.out().to_vec();
    for (m, sv) in moves.iter().rev() {
        unfused[conn_of[wire_conn[m.w]]] = sv.1.clone();
    }
    let base = left_of(&unfused);
    let mut cur = left_of(book.out());
    let first = cur.len();
    let first_new = fusepour::new_pieces(&cur, &base).len();
    let mv: Vec<fusepour::Move> = moves.iter().map(|(m, _)| m.clone()).collect();
    let mut live = vec![true; mv.len()];
    let mut rounds = 0usize;
    let mut undone_nets: BTreeSet<String> = BTreeSet::new();
    let net_name = |w: WireId| model.net_name(st.wires[w].net).map_or_else(|| st.wires[w].net.to_string(), String::from);
    // Undo the moves of `set` that are still kept, latest first: each wire ends at the state
    // its earliest undone move replaced (drawn wire with the drawing's index, outcome, necked
    // stretches). Returns how many it undid.
    let undo = |set: &BTreeSet<usize>, live: &mut Vec<bool>, book: &mut DrawBook, dr: &mut Drawer, names: &mut BTreeSet<String>| -> usize {
        let mut n = 0;
        for &i in set.iter().rev() {
            if !std::mem::replace(&mut live[i], false) {
                continue;
            }
            n += 1;
            let (m, sv) = &moves[i];
            book.restore(dr, conn_of[wire_conn[m.w]], m.w, sv);
            names.insert(net_name(m.w));
        }
        n
    };
    // Test hooks: judge the moved copper worse whatever it leaves, so every move is undone;
    // undo the first fuse move in one round whatever the counts (a partial undo); report the
    // first kept fuse move's wire as clashing once in the re-check (verify V3).
    let undo_all = ctl.test_point("fuse pour undo all");
    let partial = ctl.test_point("fuse pour partial undo");
    let fake_clash = std::cell::Cell::new(ctl.test_point("fuse pour clash"));
    // Hook "fuse pour worse": the first round judges the copper worse whatever the counts and
    // seeds its undo with the first kept fuse move (the nearest-move choice, which needs a real
    // new piece), so `fuse_pour_rounds` (0: every move at once) decides what is undone.
    let worse = ctl.test_point("fuse pour worse");
    let mut rechecked = 0usize;
    while !pc_cut.get() && (undo_all || (partial && rounds == 0) || (worse && rounds == 0) || !fusepour::fused_ok(&cur, &base)) && !ctl.is_discarded() {
        let mut seed: BTreeSet<usize> = BTreeSet::new();
        if partial && rounds == 0 {
            seed.extend(mv.iter().position(|m| m.onto != fusepour::NO_WIRE));
        } else if rounds < opts.fuse_pour_rounds && !undo_all {
            if worse {
                seed.extend(mv.iter().zip(&live).position(|(m, l)| *l && m.onto != fusepour::NO_WIRE));
            }
            for c in fusepour::new_pieces(&cur, &base) {
                seed.extend(fusepour::nearest_move(&mv, &live, &fusepour::piece_points(model, c)));
            }
        }
        let all = seed.is_empty();
        if all {
            seed = (0..mv.len()).filter(|&i| live[i]).collect();
        }
        // The violations of each wire with a kept move before this round's undo: the re-check
        // undoes a kept move only where the copper that came back adds violations.
        let pre: BTreeMap<WireId, usize> = if all {
            BTreeMap::new()
        } else {
            mv.iter().zip(&live).filter(|(_, l)| **l).map(|(m, _)| m.w).collect::<BTreeSet<_>>().into_iter().map(|w| (w, book.drawn().get(&w).map_or(0, |wo| dr.wire_viols(wo)))).collect()
        };
        undo(&fusepour::with_dependents(&mv, &seed), &mut live, book, dr, &mut undone_nets);
        // Re-check (verify V3): the moves kept were legal with the undone copper in place;
        // the copper that came back may clash with them. Undo those too, until none clashes.
        while !all && live.iter().any(|l| *l) {
            let fake_w = fake_clash.get().then(|| mv.iter().zip(&live).find(|(m, l)| **l && m.onto != fusepour::NO_WIRE).map(|(m, _)| m.w)).flatten();
            fake_clash.set(false);
            let clash = fusepour::recheck_seed(&mv, &live, &pre, &|w| book.drawn().get(&w).map_or(0, |wo| dr.wire_viols(wo)) + if fake_w == Some(w) { 1_000_000 } else { 0 });
            if clash.is_empty() {
                break;
            }
            rechecked += undo(&clash, &mut live, book, dr, &mut undone_nets);
        }
        rounds += 1;
        if all || live.iter().all(|l| !l) {
            cur = base.clone();
            break;
        }
        cur = left_of(book.out());
    }
    let n_undone = live.iter().filter(|l| !**l).count();
    let n_fuse = mv.iter().filter(|m| m.onto != fusepour::NO_WIRE).count();
    let fuse_undone = mv.iter().zip(&live).filter(|(m, l)| m.onto != fusepour::NO_WIRE && !**l).count();
    // Self-check: the undone wires' tracks are back in the drawing's index.
    let stale = moves.iter().enumerate().filter(|(i, (m, _))| !live[*i] && book.drawn().get(&m.w).is_some_and(|wo| !dr.handles_hold(wo))).count();
    if stale > 0 {
        lines.push(format!("fuse pour self-check: {stale} undone moves left wires whose tracks are not in the drawing's index (engine bug)"));
    }
    if n_undone > 0 {
        // The fuse line counts the fuse moves kept (`fused` holds one entry per fuse move, in
        // the order of the fuse moves in `moves`), the polish line the polish moves kept.
        let mut it = mv.iter().zip(&live).filter(|(m, _)| m.onto != fusepour::NO_WIRE).map(|(_, l)| *l);
        fused.retain(|_| it.next().unwrap_or(true));
        if let Some((n, len)) = polish.as_mut() {
            for (i, (k, d)) in polish_of {
                if !live[*i] {
                    *n -= k;
                    *len -= d;
                }
            }
        }
    }
    lines.push(format!(
        "fuse pour check: the stitching leaves {first} pour pieces cut off in the copper after the fuse and the octilinear polish, {} without their moves ({first_new} of the first not cut off without the moves); {n_undone} of {} moves undone (fuse {fuse_undone} of {n_fuse}, polish {} of {}; {rechecked} by the re-check of the kept moves){}, now {} ({} of them new){} ({:.2} s; these steps never cut off a pour piece the copper without them keeps connected, piece sets not counts, errors first, TopoR 6.3 p. 72)",
        base.len(),
        mv.len(),
        n_undone - fuse_undone,
        mv.len() - n_fuse,
        if undone_nets.is_empty() { String::new() } else { format!(" ({})", undone_nets.iter().cloned().collect::<Vec<_>>().join(", ")) },
        cur.len(),
        fusepour::new_pieces(&cur, &base).len(),
        if pc_cut.get() { "; the time limit cut its stitching: the moves not undone by then stay" } else { "" },
        t_pc.elapsed().as_secs_f64()
    ));
    lines
}
