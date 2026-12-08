//! The plane stage: plane stubs placed once on the static board (`PlaneStubs`, `place_plane_stubs`, far-pad selection).
//! Moved out of `core.rs` unchanged (code-health CH-6); a child of `core`, so it sees core's private items.

use super::*;

/// The plane stubs of a route, placed once on the static board before any topology (D6a): the
/// planner sees them as obstacles (`extra`), so it leaves them room and no signal is planned
/// where a stub goes (wiccon-2023 GPIO0 vs the MODE1.2 GND stub, D5). `res` per plane
/// connection id, in the plane stage's order.
#[derive(Default)]
pub(super) struct PlaneStubs {
    pub(super) res: Vec<(usize, Result<planes::Out, String>)>,
    pub(super) extra: Vec<board::Extra>,
    /// Pads of pour nets that no stub via inside the pour's fill serves: the decomposition joins
    /// them by signal connections ([`crate::decompose::decompose_with`], D6b).
    pub(super) signal_pads: BTreeSet<usize>,
    /// One report line per such pad.
    pub(super) notes: Vec<String>,
    /// 4.4: plane pads no stub serves, wired to their pour's filled copper by a wire of the plan
    /// (their end is an [`board::Extra::Terminal`] of `extra`).
    pub(super) far: Vec<planes::FarTerm>,
    /// pour-pads (`[planes] fanout`): fan-out pads the stage found no via site for, joined to
    /// their pour by its fill again ([`crate::decompose::decompose_with`]); `spoke_only` = those of
    /// them with no connection left (their spokes join them, user 2026-12-05: not a violation).
    pub(super) pour_kept: BTreeSet<usize>,
    pub(super) spoke_only: Vec<usize>,
    /// fanout-via-size: fan-out pads whose stub is the track into their own-layer fill, the last
    /// fallback ([`planes::place_track`]).
    pub(super) fanout_track: usize,
}

/// Place every plane stub on the static board (pads, holes, outline, keepouts, copper shapes,
/// existing copper; the stubs placed before it), each at its cheapest site ([`planes::place`]).
pub(super) fn place_plane_stubs(model: &BoardModel, opts: &Options, ctl: &RunControl) -> PlaneStubs {
    // Cancel ends the placement at once (K1: Cancel was ignored here on a live run); the route that
    // follows sees the same stop. The time limit ends it only with `[run] timeout_mode = "hard"`:
    // the soft limit (M2.TL, default) cuts no step, and the initial routing that follows needs every
    // stub to give a complete plan (verify-m2 F2); past the overrun cap (F3) it acts as hard.
    let stop = || ctl.is_cancelled() || (ctl.limit.cuts() && ctl.limit.note_cut_in(CutStep::PlaneStubs));
    let signal: Vec<u32> = model.layers.iter().filter(|l| l.routable).map(|l| l.id).collect();
    if signal.len() < 2 {
        return PlaneStubs::default();
    }
    // pour-pads ("never block signal fan-out", user 2026-12-05): the signal connections' pad exits
    // ([`exit_requests`], the geometry of `[search] pad_exit_stubs`), so a stub via or stub reaching
    // into one pays `[planes] fanout_exit_cost` ([`planes::SiteCost::fanout_price`]). Taken from a
    // board of their own: in the stage's board they would be copper, a keep-out (lead D2: priced).
    let exits = if crate::decompose::fanout_mode(model, opts) == crate::model::Fanout::Never {
        Vec::new()
    } else {
        let mut d0 = decompose_with(model, opts, &signal, &BTreeSet::new(), &BTreeSet::new());
        d0.connections.retain(|c| !matches!(c.from.kind, TermKind::Pour(_)) && !matches!(c.to.kind, TermKind::Pour(_)));
        exit_requests(model, &d0)
    };
    let exit_polys: Vec<(i32, Vec<Vec2>, f64)> = if exits.is_empty() {
        Vec::new()
    } else {
        board::build_full(model, &build_opts(opts), &[], &exits).map(|be| be.exit_stubs.iter().map(|&(o, pad)| (model.pads[pad].net, be.proj.obstacles[o].poly.clone(), be.proj.obstacles[o].clear)).collect()).unwrap_or_default()
    };
    // pour-pads r3: the same connections' straight fan-out courses ([`planes::COURSE_REACH`]), both
    // ways (r4, lead: the pocket behind a pin row, toward the part's body, is a pin's exit room too;
    // qm d31cac79 moved ADV7511.31's via there off HPD's course).
    let courses: Vec<(i32, Vec2, Vec2, f64)> = exits
        .iter()
        .filter_map(|x| {
            let board::Extra::Exit { pad, toward, w, s } = *x else { return None };
            let a = model.pads[pad].center.to_vec2();
            let d = toward - a;
            let l = d.len();
            (l > 1.0).then(|| d * (l.min(planes::COURSE_REACH) / l)).map(|d| [(model.pads[pad].net, a, a + d, 0.5 * w + s), (model.pads[pad].net, a, a - d, 0.5 * w + s)])
        })
        .flatten()
        .collect();
    let Ok(b) = board::build(model, &build_opts(opts)) else { return PlaneStubs::default() };
    // D2: exits and courses are priced, never copper of the stage's board (r1 had them as copper).
    assert!(b.exit_stubs.is_empty(), "plane stage: exit stubs on the stage's board would be a keep-out");
    let reg = Registry::of(&opts.factors);
    let edge_ignored = model.rules.ignored_checks.iter().any(|c| c == "copper_edge_clearance");
    let relaxed;
    let check_model: &BoardModel = if edge_ignored {
        let mut m = model.clone();
        m.rules.edge_clearance = 0;
        relaxed = m;
        &relaxed
    } else {
        model
    };
    let checker = Checker::new(check_model, opts);
    // Planes as terminals (`[planes] terminals`): the pours' connectivity before the run (the KiCad
    // fill of the ripped board, its tracks and vias, the pads; no routed copper). Only fill in its
    // net's main component is the net's copper: a stub or wire ending in a cut-off island
    // connects nothing (user 2026-11-12: "given that the pour is connected to the rest of the net").
    let live = (opts.plane_terminals && model.pours.iter().any(|z| !z.fills.is_empty())).then(|| crate::pourcheck::check_pour_reach(model, &[], &[]));
    let mut by_ref: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, p) in model.pads.iter().enumerate().filter(|(_, p)| !p.ref_.is_empty()) {
        by_ref.entry(p.ref_.as_str()).or_default().push(i);
    }
    let cost = planes::SiteCost {
        mm: reg.price(&Event::Length { wire: 0, mm: 1.0, scale: 1.0 }, &WireCtx::default()),
        reg: &reg,
        live: live.as_ref(),
        fills: planes::FillIndex::new(model),
        exits: exit_polys,
        exit_cost: opts.plane_fanout_exit_cost.max(0.0),
        side_mm: opts.plane_fanout_side_mm.max(0.0),
        share_excess: opts.plane_fanout_share_excess.max(0.0),
        courses,
        course_cost: opts.plane_fanout_course_cost.max(0.0),
        two_pad: by_ref.values().filter(|v| v.len() == 2).flatten().copied().collect(),
        small_via_mm: opts.plane_small_via_mm.max(0.0),
        octi: opts.draw_style == crate::model::DrawStyle::Octilinear,
    };
    // A pad whose stub finds no via site inside the pour's fill is joined by a signal connection
    // instead; the decomposition then changes (connection ids), so place again until no new pad
    // drops out (each pass drops at least one pad, so at most one pass per plane pad).
    let mut signal_pads: BTreeSet<usize> = BTreeSet::new();
    let mut notes: Vec<String> = Vec::new();
    let mut pour_kept: BTreeSet<usize> = BTreeSet::new();
    loop {
        let dec = decompose_with(model, opts, &signal, &signal_pads, &pour_kept);
        let reqs = plane_requests(model, opts, &b, &dec, &pour_kept);
        let st = State::new(&b.proj);
        let mut dr = Drawer::new(model, opts, &b, &st, &checker);
        let mut out = PlaneStubs::default();
        let mut vias: Vec<(Vec2, f64)> = Vec::new();
        // 4.4 (`[planes] share_vias`): the own-net copper on the plane a stub may end on. The
        // existing vias of the board standing in a fill of their net's pour come first; every
        // stub via placed joins them. Default "outside_bga" (user 2026-11-13: "no shared vias
        // under bga chips, shared vias are okay outside of BGA footprints"; for the balls:
        // "sharing only when not possible in any other way, usually there is a good reason
        // multiple balls are assigned for the same net"): by footprint membership, a share where
        // the pad or the via is a ball's ([`planes::bga_footprints`] pads) is a last resort (the
        // `[planes] bga_share_cost` price, one warning per such via); other pads, also parts
        // under a BGA, share freely among themselves; a shared via is not re-sited into a BGA
        // area none of its pads stands in. "never": no pad shares (empty, so the re-siting and
        // merge rounds below do nothing); "always": every pad shares at the plain price.
        let bga_fp = if opts.plane_share_vias == ShareVias::OutsideBga { planes::bga_footprints(model, &opts.plane_bga_refs) } else { Vec::new() };
        for f in &bga_fp {
            notes.push(format!(
                "BGA area {}: ({:.2}, {:.2})-({:.2}, {:.2}) mm, {} balls ({}); its plane balls share a via only where no own via site is within reach ([planes] share_vias = \"outside_bga\", bga_share_cost)",
                f.ref_,
                f.area.min.x / 1e6,
                -f.area.max.y / 1e6,
                f.area.max.x / 1e6,
                -f.area.min.y / 1e6,
                f.balls,
                if f.forced { "forced by [planes] bga_refs" } else { "detected; [planes] bga_refs = [\"-REF\"] keeps a footprint out" }
            ));
        }
        let bga: Vec<crate::geom::Aabb> = bga_fp.iter().map(|f| f.area).collect();
        let share_mode = opts.plane_share_vias;
        let balls: BTreeSet<usize> = bga_fp.iter().flat_map(|f| f.pads.iter().copied()).collect();
        let is_ball = |rq: &planes::Req| balls.contains(&rq.pad);
        let last_resort = opts.plane_bga_share_cost.max(0.0);
        let pad_at = |rq: &planes::Req| model.pads[rq.pad].center.to_vec2();
        let mut shared: Vec<planes::PlaneVia> = if matches!(share_mode, ShareVias::OutsideBga | ShareVias::Always) { existing_plane_vias(model) } else { Vec::new() };
        let mut outs: Vec<Option<planes::Out>> = vec![None; reqs.len()];
        let mut placed: Vec<Option<Result<planes::Out, String>>> = vec![None; reqs.len()];
        let mut dropped = false;
        // Far terminals (4.4): per plane pad no stub serves, the stub stage's reason and the
        // candidate ends on its net's connected fill; the path search picks one after the stubs.
        let mut pending: Vec<(usize, String, Vec<planes::FarTerm>)> = Vec::new();
        // fan-out pads with no via site: they try a nearby passive pad's via once every stub of the pass stands
        let mut no_site: Vec<usize> = Vec::new();
        let mut fanout_track = 0usize;
        // stub-angles r6b (user 2026-12-07): with fan-out pads the 2-pad parts' pads go first, so a pin can join
        // its decoupling cap's via at a price (stub + its share of that via) against a whole via of its own
        let mut order: Vec<usize> = (0..reqs.len()).collect();
        if reqs.iter().any(|r| r.fanout) {
            order.sort_by_key(|&i| !cost.two_pad.contains(&reqs[i].pad));
        }
        for i in order {
            let rq = &reqs[i];
            if stop() {
                return PlaneStubs::default();
            }
            let mut r = planes::place(&mut dr, rq, &cost, &vias, &shared, is_ball(rq), last_resort);
            if let (true, Ok(o)) = (rq.fanout, &r) {
                if planes::best_join(&dr, rq, &cost, &reqs, &outs, &vias).is_some_and(|(pj, ..)| pj < o.price) {
                    for &h in &o.handles {
                        dr.uncommit(h);
                    }
                    let j = planes::join_pad(&mut dr, rq, &cost, &reqs, &outs, &vias).expect("the join just found");
                    let (p, q) = (&model.pads[rq.pad], &model.pads[j.joined.expect("joined").0]);
                    notes.push(format!("pour pad {}.{}: joined to the via of {}.{} by a stub to that pad's centre, cheaper than a via of its own ([planes] fanout)", p.ref_, p.number, q.ref_, q.number));
                    r = Ok(j);
                }
            }
            match &r {
                Ok(o) => {
                    if let Some(v) = o.via {
                        vias.push((v, 0.5 * o.size.d as f64));
                        if share_mode != ShareVias::Never {
                            shared.push(planes::PlaneVia { at: v, size: o.size, net: rq.net, load: rq.w, owner: Some(i), users: Vec::new(), dead: false, ball: is_ball(rq), pts: vec![dr.b.proj.obstacles[rq.obs].center] });
                        }
                    }
                    if let Some(k) = o.shared {
                        shared[k].load += rq.w;
                        shared[k].users.push(i);
                        shared[k].pts.push(dr.b.proj.obstacles[rq.obs].center);
                        shared[k].ball |= is_ball(rq);
                    }
                }
                // No clean via site inside the pour's fill near the pad. 4.4: the pour is a
                // terminal of the net, so the pad is wired to its net's connected filled copper
                // (a wire of the plan, ending on it: no length inside the pour); without such a
                // place, or with `[planes] terminals` off, a signal connection joins it to its
                // net's copper instead.
                // pour-pads: a fan-out pad with no site joins a nearby passive pad's via, else its
                // pour by the fill again (its spokes, user 2026-12-05; below); a pad the fill does
                // not reach then takes the path below.
                Err(_) if rq.fanout => no_site.push(i),
                Err(e) => {
                    let cands = if opts.plane_terminals { planes::far_candidates(&dr, rq, &cost) } else { Vec::new() };
                    if cands.is_empty() {
                        notes.push(format!("{e}: joined to its net's copper by a signal connection instead"));
                        signal_pads.insert(rq.pad);
                        dropped = true;
                    } else {
                        pending.push((i, e.clone(), cands));
                    }
                }
            }
            outs[i] = r.as_ref().ok().cloned();
            placed[i] = Some(r);
        }
        let results: Vec<Result<planes::Out, String>> = placed.into_iter().map(|r| r.expect("every request placed")).collect();
        // fanout-via-size (user 2026-12-07): the fallback after every size and site failed.
        for i in no_site {
            match planes::join_pad(&mut dr, &reqs[i], &cost, &reqs, &outs, &vias) {
                Some(o) => {
                    let (p, q) = (&model.pads[reqs[i].pad], &model.pads[o.joined.expect("joined").0]);
                    notes.push(format!("pour pad {}.{}: no fan-out via site within 3 mm; joined to the via of {}.{} by a stub to that pad's centre ([planes] fanout)", p.ref_, p.number, q.ref_, q.number));
                    outs[i] = Some(o);
                }
                None => match planes::place_track(&mut dr, &reqs[i], &cost, &vias) {
                    // lead 2026-12-07 (never drop): a connected pad beats a clean-looking unconnected one
                    Some(o) => {
                        let p = &model.pads[reqs[i].pad];
                        notes.push(format!("pour pad {}.{}: no fan-out via site within 3 mm and no nearby passive pad's via to join; joined by a track into its own-layer pour ([planes] fanout)", p.ref_, p.number));
                        fanout_track += 1;
                        outs[i] = Some(o);
                    }
                    None => {
                        pour_kept.insert(reqs[i].pad);
                        dropped = true;
                    }
                },
            }
        }
        if !dropped {
            // 4.4: a stub via that other pads' stubs share moves to where their stubs are
            // shortest together (plane_via_3r: the three GND stubs meet at the centre). A pad
            // left with a via of its own is then offered the moved vias again (the order of the
            // first pass decided which via it saw), and the groups that grew move again; at most
            // as many rounds as there are vias, each round removes one or ends.
            for _ in 0..=shared.len() {
                for v in shared.iter_mut() {
                    if stop() {
                        return PlaneStubs::default();
                    }
                    if v.dead || v.owner.is_none() || v.users.is_empty() {
                        continue;
                    }
                    let old = v.at;
                    let members: Vec<Vec2> = v.owner.into_iter().chain(v.users.iter().copied()).map(|i| pad_at(&reqs[i])).collect();
                    let site_ok = |p: Vec2| share_mode != ShareVias::OutsideBga || planes::resite_ok(&bga, &members, p);
                    if planes::resite(&mut dr, &reqs, &mut outs, v, &cost, &vias, &site_ok) {
                        if let Some(e) = vias.iter_mut().find(|e| (e.0 - old).len() <= 1.0) {
                            e.0 = v.at;
                        }
                    }
                }
                let mut merged = false;
                for k in 0..shared.len() {
                    let Some(i) = shared[k].owner.filter(|_| !shared[k].dead && shared[k].users.is_empty()) else { continue };
                    let Some(prev) = outs[i].clone() else { continue };
                    for &h in &prev.handles {
                        dr.uncommit(h);
                    }
                    shared[k].dead = true;
                    let at = shared[k].at;
                    let others: Vec<(Vec2, f64)> = vias.iter().copied().filter(|e| (e.0 - at).len() > 1.0).collect();
                    match planes::place(&mut dr, &reqs[i], &cost, &others, &shared, is_ball(&reqs[i]), last_resort) {
                        Ok(o) if o.shared.is_some() => {
                            let j = o.shared.expect("shared");
                            shared[j].load += reqs[i].w;
                            shared[j].users.push(i);
                            shared[j].pts.push(dr.b.proj.obstacles[reqs[i].obs].center);
                            shared[j].ball |= is_ball(&reqs[i]);
                            vias = others;
                            outs[i] = Some(o);
                            merged = true;
                        }
                        // Not cheaper to share: put the pad's own copper back as it was.
                        Ok(o) => {
                            for &h in &o.handles {
                                dr.uncommit(h);
                            }
                            shared[k].dead = false;
                            let mut back = prev;
                            back.handles = back.items.iter().map(|it| dr.commit(it)).collect();
                            outs[i] = Some(back);
                        }
                        Err(_) => {
                            shared[k].dead = false;
                            let mut back = prev;
                            back.handles = back.items.iter().map(|it| dr.commit(it)).collect();
                            outs[i] = Some(back);
                        }
                    }
                }
                if !merged {
                    break;
                }
            }
            for (i, (rq, r)) in reqs.iter().zip(results).enumerate() {
                if pending.iter().any(|f| f.0 == i) {
                    continue; // a wire of the plan (4.4), not a stub
                }
                match &outs[i] {
                    Some(o) => {
                        out.extra.extend(planes::extras(&b, rq, o));
                        out.res.push((rq.conn, Ok(o.clone())));
                    }
                    None => out.res.push((rq.conn, r)),
                }
            }
            // One warning per via a ball shares (the last resort of "outside_bga"): check it by hand.
            for v in shared.iter().filter(|v| !v.dead && v.ball && !v.users.is_empty()) {
                let names: Vec<String> = v.owner.into_iter().chain(v.users.iter().copied()).map(|i| {
                    let p = &model.pads[reqs[i].pad];
                    format!("{}.{}", p.ref_, p.number)
                }).collect();
                notes.push(format!(
                    "BGA ball shares a plane via (last resort, no own via site within reach): the {} at ({:.3}, {:.3}) mm serves {} ([planes] bga_share_cost)",
                    if v.owner.is_some() { "stub via" } else { "existing via" },
                    v.at.x / 1e6,
                    -v.at.y / 1e6,
                    names.join(", ")
                ));
            }
            let nshared = shared.iter().filter(|v| !v.dead && v.owner.is_some()).map(|v| v.users.len()).sum::<usize>();
            let nexist = shared.iter().filter(|v| v.owner.is_none()).map(|v| v.users.len()).sum::<usize>();
            if nshared + nexist > 0 {
                notes.push(format!(
                    "shared plane vias ([planes] share_vias): {nshared} plane stub(s) end on another pad's stub via, {nexist} on an existing via of the board; {} stub via(s) for {} plane pad(s)",
                    shared.iter().filter(|v| !v.dead && v.owner.is_some()).count(),
                    outs.iter().filter(|o| o.is_some()).count()
                ));
            }
            // 4.4: the end of each far terminal's wire, picked by the path search among its
            // candidates on the board with every stub in place.
            let picks = select_far(model, opts, &reg, &dec, &dr, &out.extra, &reqs, &pending, &mut notes);
            if picks.iter().any(Option::is_none) {
                // No candidate clear of the stubs: a signal connection; the decomposition changes,
                // so place again.
                for ((i, e, _), _) in pending.iter().zip(&picks).filter(|(_, p)| p.is_none()) {
                    notes.push(format!("{e}: joined to its net's copper by a signal connection instead"));
                    signal_pads.insert(reqs[*i].pad);
                }
                continue;
            }
            for ((i, e, _), ft) in pending.iter().zip(picks.into_iter().flatten()) {
                let rq = &reqs[*i];
                notes.push(format!(
                    "{e}: wired to its pour's filled copper at ({:.3}, {:.3}) mm instead (planes as terminals)",
                    ft.at.x / 1e6,
                    -ft.at.y / 1e6
                ));
                out.extra.push(board::Extra::Terminal { net: rq.net, at: ft.at, layers: ft.layers.clone(), size: ft.size });
                out.far.push(ft);
            }
            // pour-pads: the rungs that found no via room, and stubs in a signal pad's exit
            let pad_name = |pi: usize| format!("{}.{}", model.pads[pi].ref_, model.pads[pi].number);
            for (rq, o) in reqs.iter().zip(&outs) {
                let Some(o) = o else { continue };
                if o.course > 0.0 {
                    notes.push(format!("plane stub of pad {} lies on a signal pin's straight fan-out course (weighted depth {:.2}, at ({:.3}, {:.3}) mm): it may block that pin's fan-out ([planes] fanout_course_cost)", pad_name(rq.pad), o.course, o.end.x / 1e6, -o.end.y / 1e6));
                }
                if o.exit > 0.0 {
                    notes.push(format!("plane stub of pad {} reaches into a signal pad's exit (depth {:.2} of a via + 2 clearances, at ({:.3}, {:.3}) mm): it may block that pin's fan-out ([planes] fanout_exit_cost)", pad_name(rq.pad), o.exit, o.end.x / 1e6, -o.end.y / 1e6));
                }
            }
            let has_conn = |pi: usize| dec.connections.iter().any(|c| matches!(c.from.kind, TermKind::Pad(p) if p == pi) || matches!(c.to.kind, TermKind::Pad(p) if p == pi));
            out.spoke_only = pour_kept.iter().copied().filter(|&pi| !has_conn(pi)).collect();
            for &pi in &out.spoke_only {
                notes.push(format!("pour pad {}: no fan-out via site within 3 mm and no nearby passive pad's via to join; joined to its pour by its spokes only ([planes] fanout)", pad_name(pi)));
            }
            out.pour_kept = pour_kept;
            out.fanout_track = fanout_track;
            out.signal_pads = signal_pads;
            out.notes = notes;
            return out;
        }
    }
}

/// The far terminal each pending plane pad's wire ends on (4.4; user 2026-11-12: routing over a
/// connected pour has no length, the trace ends there): of its candidates ([`planes::far_candidates`],
/// cheapest straight price first) those that keep clear of the stubs placed, then the one the P2
/// path search on the bare board (every stub and every candidate in the projection, no wire
/// routed yet) reaches cheapest: its taut length, its layer changes and walls priced as in P2,
/// nothing inside the pour. A pad with one candidate left keeps it without a search; `None`: no candidate
/// is clear of the stubs. Then the same search between that end and the candidates the spacing
/// set aside next to it ([`planes::FarTerm::alts`]). Decided once per route (decide early: the
/// planner gets one terminal per pad). O(2 board builds + two P2 searches per pending pad).
#[allow(clippy::too_many_arguments)]
pub(super) fn select_far(model: &BoardModel, opts: &Options, reg: &Registry, dec: &crate::decompose::Decomposition, dr: &Drawer, stub_extra: &[board::Extra], reqs: &[planes::Req], pending: &[(usize, String, Vec<planes::FarTerm>)], notes: &mut Vec<String>) -> Vec<Option<planes::FarTerm>> {
    // Clear of the stubs on at least one of its layers (those layers kept).
    let clear_of = |net: i32, f: &planes::FarTerm| {
        let layers: Vec<u32> = f.layers.iter().copied().filter(|&l| dr.check_ok(&draw::track_item(net, l, f.size, f.at, f.at + Vec2 { x: 1.0, y: 0.0 }, None))).collect();
        (!layers.is_empty()).then(|| planes::FarTerm { layers, ..f.clone() })
    };
    let pads: Vec<usize> = pending.iter().map(|p| p.0).collect();
    let clear: Vec<Vec<planes::FarTerm>> = pending.iter().map(|(i, _, cands)| cands.iter().filter_map(|f| clear_of(reqs[*i].net, f)).collect()).collect();
    let picks = pick_far(model, opts, reg, dec, stub_extra, reqs, &pads, &clear, notes);
    let mut out: Vec<Option<planes::FarTerm>> = clear.iter().zip(&picks).map(|(c, &k)| c.get(k).cloned()).collect();
    // Second round, by the same path price: the picked end against the candidates its spacing
    // set aside (`FarTerm::alts`, e.g. the corner next to an edge point that was straighter from
    // the pad: pour_zero J3.1). The spacing only spreads the first round over the pour.
    let round2: Vec<Vec<planes::FarTerm>> = out
        .iter()
        .zip(&pads)
        .map(|(p, &i)| p.as_ref().map_or_else(Vec::new, |f| std::iter::once(f.clone()).chain(f.alts.iter().filter_map(|a| clear_of(reqs[i].net, a))).collect()))
        .collect();
    if round2.iter().any(|c| c.len() > 1) {
        let picks2 = pick_far(model, opts, reg, dec, stub_extra, reqs, &pads, &round2, notes);
        for (o, (c, &k)) in out.iter_mut().zip(round2.iter().zip(&picks2)) {
            if c.len() > 1 {
                *o = c.get(k).cloned();
            }
        }
    }
    out
}

/// The index of the candidate per pending pad (`pads[k]` indexes `reqs`, `cands[k]` its
/// candidates) the P2 path search reaches cheapest from the pad, on the board with the stubs and
/// every candidate in the projection; 0 where there is nothing to choose or no search. The pick
/// compares ends whose paths differ by a few mm: always the taut length here. The "even" length
/// overrates straight paths on long triangulation edges (`[search] length`) and picked an end
/// off the straight line (plane_terminal J1.1: 16.74 mm instead of 15.57) or round the far side
/// of a connector row (pour_zero J3.1). One board build plus one search per pad.
#[allow(clippy::too_many_arguments)]
pub(super) fn pick_far(model: &BoardModel, opts: &Options, reg: &Registry, dec: &crate::decompose::Decomposition, stub_extra: &[board::Extra], reqs: &[planes::Req], pads: &[usize], cands: &[Vec<planes::FarTerm>], notes: &mut Vec<String>) -> Vec<usize> {
    let pad_name = |i: usize| format!("{}.{}", model.pads[reqs[i].pad].ref_, model.pads[reqs[i].pad].number);
    if cands.iter().all(|c| c.len() <= 1) {
        return vec![0; cands.len()];
    }
    let mut extra = stub_extra.to_vec();
    for (&i, cs) in pads.iter().zip(cands) {
        for f in cs {
            extra.push(board::Extra::Terminal { net: reqs[i].net, at: f.at, layers: f.layers.clone(), size: f.size });
        }
    }
    let b2 = match board::build_full(model, &build_opts(opts), &[], &extra) {
        Ok(b2) => b2,
        Err(e) => {
            notes.push(format!(
                "far terminal ends of {}: the board with the candidate ends did not build ({e}); each takes its straightest candidate, unchecked by the path search",
                pads.iter().zip(cands).filter(|(_, c)| c.len() > 1).map(|(&i, _)| pad_name(i)).collect::<Vec<_>>().join(", ")
            ));
            return vec![0; cands.len()];
        }
    };
    let mut st = State::new(&b2.proj);
    st.cross_vias = opts.crossing_vias == CrossingVias::Via;
    st.free_crossing = opts.free_crossing;
    st.taut_len = true;
    let ws0 = (model.rules.default.width + model.rules.default.clearance) as f64;
    let term_obs = |net: i32, at: Vec2| (0..b2.proj.obstacles.len()).find(|&o| b2.pad_of[o] == usize::MAX && b2.proj.obstacles[o].net == Some(net) && (b2.proj.obstacles[o].center - at).len() <= 2.0 && b2.centre[o].is_some());
    let end = |o: ObsId| b2.centre[o].map(|v| super::super::init::TreeEnd { v, obs: o, on: None, adj: 0.0, arms: [None; 4] });
    let mut out = Vec::with_capacity(cands.len());
    for (&i, cs) in pads.iter().zip(cands) {
        let rq = &reqs[i];
        if cs.len() <= 1 {
            out.push(0);
            continue;
        }
        let pad_obs = (0..b2.proj.obstacles.len()).find(|&o| b2.pad_of[o] == rq.pad);
        let ends: Vec<(usize, super::super::init::TreeEnd)> = cs.iter().enumerate().filter_map(|(k, f)| term_obs(rq.net, f.at).and_then(end).map(|e| (k, e))).collect();
        let (Some(src), false) = (pad_obs.and_then(end), ends.is_empty()) else {
            notes.push(format!("far terminal end of {}: the pad or its candidate ends are not in the projection; it takes its straightest candidate, unchecked by the path search", pad_name(i)));
            out.push(0);
            continue;
        };
        let c = &dec.connections[rq.conn];
        let w = rq.w;
        let s = c.clearance as f64;
        let conn = Conn { net: rq.net, pa: src.obs, pb: ends[0].1.obs, a: src.v, b: ends[0].1.v, w, s };
        let wt = InitWeights { max_expansions: opts.max_expansions.max(1), ..InitWeights::from_registry(reg, &WireCtx { net: rq.net, tier: c.tier }) };
        let dst: Vec<super::super::init::TreeEnd> = ends.iter().map(|e| e.1).collect();
        match st.search_tree(&conn, &[src], &dst, &wt, (w + s) / ws0, None) {
            Some((_, _, j)) => out.push(ends[j].0),
            None => {
                notes.push(format!("far terminal end of {}: the path search reached none of its candidate ends; it takes its straightest candidate", pad_name(i)));
                out.push(0);
            }
        }
    }
    out
}

/// The existing through vias of the board that stand in a fill of a pour of their own net (4.4): own-net
/// copper already on the plane, which a plane pad's stub may end on like on a stub via. O(vias x
/// pours x fill vertices).
pub(super) fn existing_plane_vias(model: &BoardModel) -> Vec<planes::PlaneVia> {
    // Through vias only: a blind or buried one may not reach the pad's layer.
    let all = model.all_layer_ids();
    model
        .vias
        .iter()
        .filter(|v| v.net > 0 && (v.layers.is_empty() || crate::model::via_layers(&v.layers, &all).len() == all.len()))
        .filter(|v| model.pours.iter().any(|z| z.net == v.net && planes::in_fill(z, v.at.to_vec2(), 0.5 * v.d as f64)))
        .map(|v| planes::PlaneVia { at: v.at.to_vec2(), size: crate::vias::ViaSize { d: v.d, drill: v.drill }, net: v.net, load: 0.0, owner: None, users: Vec::new(), dead: false, ball: false, pts: Vec::new() })
        .collect()
}
