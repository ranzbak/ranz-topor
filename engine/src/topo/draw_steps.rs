//! Steps of the round's drawing moved out of `route_round_in` as free fns with explicit arguments
//! (code-health CH-7, RB extraction steps 6-7); a child of `core`, so it sees core's private items.

use super::*;

/// 5.4 `[vias] relocate` (only with `[search] length = "taut"`): every via of the plan at the force
/// balance of its free interval ([`super::super::viaopt::relocate_vias`]), grid moves that cut off
/// more pour undone; the sites go to the drawer (`via_site`, `via_site_tight`, `site_slack`).
/// Returns the report lines.
#[allow(clippy::too_many_arguments)]
pub(super) fn relocate_plan_vias(model: &BoardModel, opts: &Options, st: &State, b: &board::Board, packer: &Packer, bottom: i32, lr: &layers::LayerReport, plans: &mut BTreeMap<WireId, Plan>, dr: &mut Drawer) -> Vec<String> {
    let proj = &b.proj;
    let mut lines = Vec::new();
    let outline = super::super::board::outline_segments(model);
    // 5.4 task 1: the via's room is the real rule ([`crate::vias::via_reach`],
    // [`crate::vias::via_via_need`]: copper, hole clearance, hole to hole), plus the margin.
    let first = |net: i32| crate::vias::via_sizes(&model.rules, net, opts).first().copied();
    let via_r = |net: i32| first(net).map_or(0.0, |s| crate::vias::via_reach(&model.rules, net, s));
    let margin = opts.margin_nm as f64;
    let clear = |net: i32| model.rules.net_rule(net).clearance.max(model.rules.min_clearance) as f64 + margin;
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
    let cx = super::super::viaopt::ViaCtx { st, outline: &outline, edge_clear: proj.edge_clear + margin, via_r: &via_r, clear: &clear, via_via: &via_via, pair_room: opts.via_pair_room, grid: super::super::gridsnap::via_grid(opts), site_slack: if packer.site_planned { packer.site_slack } else { 0.0 }, window_taut: packer.site_window_taut, graded: opts.via_relocate_cost == "graded", alt_r: &alt_r, via_via_k: &via_via_k, pair_net: &pair_net, via_hole: &via_hole };
    let (mut sites, rr) = super::super::viaopt::relocate_vias(&cx, plans, &lr.events);
    // grid-snap r2: a via moved onto the grid must not change the plan's pour cut-offs (the
    // pour term the plan priced, [`super::super::pourplan`]): with the grid moves the plan copper
    // cuts off no more than without them, else the moves of the vias on the wires that bound a
    // new cut-off piece go back, and if it still cuts off more, every grid move goes back.
    if !rr.grid_moves.is_empty() {
        let pb = super::super::pourplan::PourBase::new(model, opts.pour_cut_cells);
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
        "via relocation ([vias] relocate; Dayan & Dai 1991, force balance): {} vias, {} moved in their free interval to the most clearance, smallest gap {:+.3} mm in total{}",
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
