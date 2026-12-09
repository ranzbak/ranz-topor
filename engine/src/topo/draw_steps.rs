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
