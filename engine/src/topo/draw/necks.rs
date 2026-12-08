//! The drawer's taut pull, run items, necks and the diagnosis (moved from draw.rs, E5).

use super::*;

impl<'a> Drawer<'a> {
    /// P6 (c): the drawn run `pts` of wire `w` (traversals `k0..=k1`, on `layer`) pulled taut
    /// inside its own corridor: a vertex goes where the straight leg between its neighbours keeps
    /// every rule (the checker against all copper accepted so far), keeps the wire on the same
    /// side of every wire not drawn yet (the parity of its crossings with their nominal chords on
    /// this layer in the run's triangles, and with the walls of their vias, [`Drawer::via_walls`],
    /// is unchanged: the homotopy class stays) and, in the octilinear style, makes no 0/45/90
    /// degree run any-angle. Repeated until nothing changes. A rubber band has no bumps: the
    /// drawn wire is the shortest path of its homotopy class (Dayan 1997, pp. 15-16 and 22, the
    /// spokes keep the spacing; Popov & Popov 2012, TopoR's minimum-length wire path under the
    /// design rules), so the +-0.03 mm bumps and the spikes the lane walls left (P6 evidence,
    /// interleaved_boundary) cannot survive, and KiCad's Cleanup finds nothing to merge there.
    /// `None` when no vertex goes. O(passes x vertices x checker query).
    #[allow(clippy::type_complexity, clippy::too_many_arguments)]
    pub(in crate::topo) fn pull_taut(&self, w: WireId, k0: usize, k1: usize, layer: usize, lid: u32, pts: &[Vec2], pneck: &Option<super::super::exact::Neck>) -> Option<(Vec<Vec2>, Vec<Item>, Option<(f64, [f64; super::super::exact::NECK_ZONES])>)> {
        let cur = self.pull_pts(w, k0, k1, layer, pts, None)?;
        self.realise(w, layer, lid, &cur, pneck).map(|(its, pn)| (cur, its, pn))
    }

    /// The vertex removal of [`Drawer::pull_taut`]; with `forced = Some(price)` (a run drawn by
    /// force, never drop) a leg is taken when the whole run's violation price stays at most
    /// `price` (then lowered to the new one) instead of when the leg is legal.
    /// Test access to the forced pull (P6 c): `pts` pulled at its own violation key, as the
    /// forced run's call does.
    #[cfg(test)]
    pub(in crate::topo) fn pull_forced(&self, w: WireId, k0: usize, k1: usize, layer: usize, pts: &[Vec2]) -> Option<Vec<Vec2>> {
        let its = self.run_items(w, layer, pts);
        let rep = self.checker.check_against(&self.idx, &its, &[]);
        let mut vs = self.viols_of(&its, &rep);
        vs.extend(self.graze_viols(w, &its));
        self.pull_pts(w, k0, k1, layer, pts, Some(viol_key(&vs)))
    }

    pub(super) fn pull_pts(&self, w: WireId, k0: usize, k1: usize, layer: usize, pts: &[Vec2], mut forced: Option<(f64, f64)>) -> Option<Vec<Vec2>> {
        if pts.len() < 3 {
            return None;
        }
        let st = self.st;
        let wi = &st.wires[w];
        // The guards: undrawn wires' chords on this layer and their via walls.
        let mut guards: Vec<(Vec2, Vec2)> = self.via_walls(w, k0, k1.min(wi.tris.len().saturating_sub(1)), layer);
        let lay = |o: WireId, j: usize| -> i32 { st.wires[o].passes.get(j).map_or(-2, |&q| self.prov_layer.get(q).copied().unwrap_or(-2)) };
        for k in k0..=k1.min(wi.tris.len().saturating_sub(1)) {
            for &(o, ok) in &st.tri_trav[wi.tris[k]] {
                let oi = &st.wires[o];
                if o == w || !oi.alive || oi.net == wi.net || self.drawn_once[o] || self.polys[o].is_empty() {
                    continue;
                }
                let (a, b) = (if ok > 0 { lay(o, ok - 1) } else { -2 }, lay(o, ok));
                let on = |x: i32| x == layer as i32;
                if !(on(a) || on(b)) {
                    continue;
                }
                let c = self.plan_chord(o, ok);
                guards.extend(c.windows(2).map(|x| (x[0], x[1])));
            }
        }
        // `seg_proper`, not the exact `proper_crossings` (round j, parked): the guards are single
        // segments whose ends (pass points, via centres) a run may touch, where the translation
        // of the run decides arbitrarily (bornhack +3V3 at main 385e043).
        let cross = |poly: &[Vec2], g: &(Vec2, Vec2)| poly.windows(2).filter(|x| seg_proper(x[0], x[1], g.0, g.1)).count() % 2;
        // The planned room of those wires (reserve planned room): a shortcut that reaches deeper
        // into the corridor of an undrawn wire's planned path (its taut and packed chords, half
        // its width plus the clearance either side) than the two legs it replaces is not taken.
        // Priced like `planned_room` (`pitch x (x + x^2)`, `x = depth / pitch`), compared, no wall.
        // Not in a forced run: there a shortcut is taken only when it lowers or keeps the run's
        // violations and adds or deepens no short ([`viol_key`]); measured on qmtech, the room
        // test there kept forced runs on their violations (new DRC 177 -> 658, shorts 62 -> 241),
        // without it 245 / 45 (main 434 / 104), planned_crossing_window cycles stays short-free.
        let mut corr: Vec<(Vec<Vec2>, f64, f64)> = Vec::new();
        let (ka, kb) = (k0.saturating_sub(1), (k1 + 1).min(wi.tris.len().saturating_sub(1)));
        for k in ka..=kb {
            for &(o, ok) in &st.tri_trav[wi.tris[k]] {
                let oi = &st.wires[o];
                if o == w || !oi.alive || oi.net == wi.net || self.drawn_once[o] || self.polys[o].is_empty() {
                    continue;
                }
                let (a, b) = (if ok > 0 { lay(o, ok - 1) } else { -2 }, lay(o, ok));
                if !(a == layer as i32 || b == layer as i32) {
                    continue;
                }
                let s = oi.s.max(wi.s);
                let reach = 0.5 * wi.w + s + 0.5 * oi.w;
                let pitch = (oi.w + s).max(1.0);
                corr.push((self.plan_chord(o, ok), reach, pitch));
                let taut = self.taut_chord(o, ok);
                if taut.len() >= 2 {
                    corr.push((taut, reach, pitch));
                }
            }
        }
        let room_price = |legs: &[Vec2]| -> f64 {
            let mut tot = 0.0;
            for (c, reach, pitch) in &corr {
                let d = legs.windows(2).flat_map(|l| c.windows(2).map(move |x| seg_seg_dist(l[0], l[1], x[0], x[1]))).fold(f64::INFINITY, f64::min);
                let depth = reach - d;
                if depth > 0.0 {
                    let x = depth / pitch;
                    tot += pitch * graded(x);
                }
            }
            tot
        };
        let octi = self.octi.on;
        // first-draw-45 P5: with the octilinear style a corner goes only where the shortcut is
        // cheaper on the octilinear DP's scale, length plus the `any_angle` price of the legs
        // ([`super::super::octi::any_price`]): an octilinear leg is not traded for free angle for a little
        // length (esp / qmtech: the DP's 45 degree legs next to a kept taut piece were pulled into
        // one free-angle leg). Graded, not a cutoff: a shortcut saving more than its any-angle
        // price is taken. Before (two octilinear legs kept, any other corner removed).
        let any_nm = self.octi.any_nm;
        let style = |q: &[Vec2]| -> f64 { poly_len(q) + any_nm * super::super::octi::any_price(q) };
        let mut cur = pts.to_vec();
        let mut changed = false;
        for _pass in 0..8 {
            let mut any = false;
            let mut i = 1;
            while i + 1 < cur.len() {
                let (a, b, c) = (cur[i - 1], cur[i], cur[i + 1]);
                // A corner next to an octilinear leg whose shortcut is free angle (P5).
                let octi_corner = octi && super::super::octi::octi_dir(c - a).is_none() && (super::super::octi::octi_dir(b - a).is_some() || super::super::octi::octi_dir(c - b).is_some());
                // r4 (qmtech PS2_DAT1 RCA): in a forced run the corner is judged below on the forced
                // run's own scale, its violations included (`forced_form_key`): the style price
                // alone kept four short legs across a VIN5V track the base pull had merged into one
                // crossing (KiCad: one crossing became a crossing and three shorting items).
                let keep_octi = octi_corner && forced.is_none() && style(&[a, c]) >= style(&[a, b, c]);
                if keep_octi || (c - a).len2() < 1.0 || guards.iter().any(|g| cross(&[a, b, c], g) != cross(&[a, c], g)) || (forced.is_none() && room_price(&[a, c]) > room_price(&[a, b, c]) + 1.0) {
                    i += 1;
                    continue;
                }
                let ok = match forced {
                    None => self.checker.check_against(&self.idx, &self.run_items(w, layer, &[a, c]), &[]).violations.is_empty(),
                    Some(price) => {
                        let mut cand = cur.clone();
                        cand.remove(i);
                        let its = self.run_items(w, layer, &cand);
                        let rep = self.checker.check_against(&self.idx, &its, &[]);
                        let mut vs = self.viols_of(&its, &rep);
                        vs.extend(self.graze_viols(w, &its));
                        let k2 = viol_key(&vs);
                        // P5 in a forced run: a corner next to an octilinear leg goes when the
                        // shortcut is cheaper on the forced scale (shorts first, then `violation`
                        // x amount + length + `any_angle` price, `forced_form_key`'s weights).
                        let pays = !octi_corner || k2.0 < price.0 - 1e-9 || self.octi.viol_nm * k2.1 + style(&cand) < self.octi.viol_nm * price.1 + style(&cur) - 1e-9;
                        if pays && key_le(k2, price) {
                            forced = Some(k2);
                            true
                        } else {
                            false
                        }
                    }
                };
                if ok {
                    cur.remove(i);
                    any = true;
                    changed = true;
                } else {
                    i += 1;
                }
            }
            if !any {
                break;
            }
        }
        changed.then_some(cur)
    }

    /// The tracks of the run `pts` of wire `w` when they pass the checker as the drawing's attempts
    /// do: at the nominal width, else with the plan's necks (`pneck`, M-C) at the widest width
    /// that passes; and no own-net pad grazed. `(items, plan neck width and lengths)`.
    #[allow(clippy::type_complexity)]
    pub(in crate::topo) fn realise(&self, w: WireId, layer: usize, lid: u32, pts: &[Vec2], pneck: &Option<super::super::exact::Neck>) -> Option<(Vec<Item>, Option<(f64, [f64; super::super::exact::NECK_ZONES])>)> {
        let items = self.run_items(w, layer, pts);
        let (items, pn) = if self.checker.check_against(&self.idx, &items, &[]).violations.is_empty() {
            (items, None)
        } else {
            let (wn, its, ls) = self.plan_neck_run(w, lid, pts, pneck.as_ref()?)?;
            (its, Some((wn, ls)))
        };
        self.track_own_pad_ok(w, &items).then_some((items, pn))
    }

    /// Track items of the run polyline `pts` of wire `w` on `layer`: the wire's width, or the
    /// per-segment width of [`Drawer::widths`].
    pub(in crate::topo) fn run_items(&self, w: WireId, layer: usize, pts: &[Vec2]) -> Vec<Item> {
        let wi = &self.st.wires[w];
        let lid = self.layer_id(layer);
        match &self.widths {
            None => Self::items_of(wi.net, lid, wi.w, pts, Some(w)),
            Some(x) => pts.windows(2).filter(|p| (p[1] - p[0]).len2() > 1.0).map(|p| track_item(wi.net, lid, (x.seg)(w, layer, p[0], p[1]), p[0], p[1], Some(w))).collect(),
        }
    }

    /// Width of the segment `a-b` of wire `w` on `layer` (see [`Drawer::widths`]); `dflt` without.
    pub(in crate::topo) fn seg_width(&self, w: WireId, layer: usize, a: Vec2, b: Vec2, dflt: f64) -> f64 {
        match &self.widths {
            Some(x) if layer != usize::MAX => (x.seg)(w, layer, a, b),
            _ => dflt,
        }
    }

    /// Track items of the polyline `pts` at width `w`.
    pub(super) fn items_of(net: i32, lid: u32, w: f64, pts: &[Vec2], wire: Option<usize>) -> Vec<Item> {
        pts.windows(2).filter(|p| (p[1] - p[0]).len2() > 1.0).map(|p| track_item(net, lid, w, p[0], p[1], wire)).collect()
    }

    /// Neck zones of a run (item 3): where the wire may be narrowed to the net's floor, at the pad
    /// ends of the run (`ps` start pad, `pe` end pad). `None` without `neck_to_pad` or room to narrow.
    pub(in crate::topo) fn neck_zones(&self, w: WireId, ps: bool, pe: bool) -> Option<super::super::exact::Neck> {
        let wi = &self.st.wires[w];
        // Only a pad end necks (a node terminal, `NO_OBS`, has no pad).
        let (ps, pe) = (ps && wi.pa != super::super::state::NO_OBS, pe && wi.pb != super::super::state::NO_OBS);
        let rules = &self.model.rules;
        let min_w = super::super::pack::neck_floor(rules, wi.net, wi.w);
        if !self.opts.neck_to_pad || min_w >= wi.w || !(ps || pe) {
            return None;
        }
        let pr = &self.b.proj;
        let ext = |ob: usize| pr.obstacles[ob].poly.iter().map(|&p| (p - pr.obstacles[ob].center).len()).fold(0.0, f64::max);
        let cap = |ob: usize| if self.opts.neck_max_nm > 0 { self.opts.neck_max_nm as f64 } else { 4.0 * ext(ob) };
        // Euclidean radius half the neck length: the neck is cut by path length, which is longer.
        let zone = |ob: usize| (pr.pos[if ob == wi.pa { wi.a } else { wi.b }], 0.5 * cap(ob));
        let mut ends = [None; super::super::exact::NECK_ZONES];
        ends[0] = ps.then(|| zone(wi.pa));
        ends[1] = pe.then(|| zone(wi.pb));
        Some(super::super::exact::Neck { min_w, ends })
    }

    /// The necked stretches of wire `w` as the plan decided them (M-C, [`State::refit_wire`]):
    /// a zone around a pad end reaching the far side of the last necked pass's edge (the drawn
    /// crossing lies somewhere on it), the whole board when the wire is necked end to end, and a
    /// zone around each run of necked passes in between (its edges' extent). `None`: the plan
    /// keeps the wire at its nominal width.
    pub(in crate::topo) fn plan_neck(&self, w: WireId) -> Option<super::super::exact::Neck> {
        let st = self.st;
        let wi = &st.wires[w];
        let (na, nb, mid) = st.neck_runs(w);
        if crate::dbg::on("TOPO_NECKDBG") {
            let nm = self.model.net_name(wi.net).unwrap_or("?");
            eprintln!("PLANNECK wire {w} net {nm} a ({:.3},{:.3}) b ({:.3},{:.3}) n {} na {na} nb {nb} mid {mid:?} widths {:?}", self.b.proj.pos[wi.a].x / 1e6, -self.b.proj.pos[wi.a].y / 1e6, self.b.proj.pos[wi.b].x / 1e6, -self.b.proj.pos[wi.b].y / 1e6, wi.passes.len(), wi.passes.iter().map(|&p| st.pass_w[p]).collect::<Vec<_>>());
        }
        if na == 0 && nb == 0 && mid.is_empty() {
            return None;
        }
        let pr = &self.b.proj;
        let n = wi.passes.len();
        let min_w = st.w_min(wi.net, wi.w);
        // The zone reaches one pitch (width + clearance) past the farthest point of the last
        // necked pass's edge: the full-width wire beyond it keeps its clearance to the obstacles
        // that make the bottleneck.
        let far = |k: usize, c: Vec2| -> f64 {
            let [p, q] = pr.edges[st.passes[wi.passes[k]].edge];
            (pr.pos[p] - c).len().max((pr.pos[q] - c).len()) + wi.w + wi.s
        };
        let mut ends = [None; super::super::exact::NECK_ZONES];
        // neck-regrow (user 2026-11-26, option a): necks at both ends are drawn as one over the
        // whole wire (never narrow-wide-narrow); the plan keeps the middle's full-width room.
        // r5: not a coupled pair's envelope (`NetRule::pair_disc`, D7 `diffpair`): its end necks
        // are the pair's fan-out zones to its two pads, the coupled middle is two tracks at their
        // own width `+-p/2` off the centre line (`diffpair::realise`). Necking the whole envelope
        // drew the centre line at the narrow envelope's clearance, and the offset tracks then lay
        // over the next pad (qmtech ADV_TXC-: out of pad 32 diagonally across ADV_TXC+'s pad 33,
        // 22 violations, KiCad's Cleanup deleting both tracks).
        let pair = self.model.rules.pair_disc(wi.net);
        if na == n || (na > 0 && nb > 0 && !pair) {
            let c = pr.pos[wi.a];
            ends[0] = Some((c, f64::INFINITY));
            return Some(super::super::exact::Neck { min_w, ends });
        }
        if na > 0 {
            let c = pr.pos[wi.a];
            ends[0] = Some((c, (0..na).map(|k| far(k, c)).fold(0.0, f64::max)));
        }
        if nb > 0 {
            let c = pr.pos[wi.b];
            ends[1] = Some((c, (n - nb..n).map(|k| far(k, c)).fold(0.0, f64::max)));
        }
        // Runs of necked passes in between (without `neck_from_pad`): one zone each.
        let mut z = super::super::exact::MID_ZONE;
        let mut i = 0;
        while i < mid.len() && z < super::super::exact::NECK_ZONES {
            let mut j = i;
            while j + 1 < mid.len() && mid[j + 1] == mid[j] + 1 {
                j += 1;
            }
            let pts: Vec<Vec2> = (mid[i]..=mid[j]).flat_map(|k| pr.edges[st.passes[wi.passes[k]].edge].map(|v| pr.pos[v])).collect();
            let c = pts.iter().fold(Vec2::default(), |a, &p| a + p) * (1.0 / pts.len() as f64);
            ends[z] = Some((c, pts.iter().map(|&p| (p - c).len()).fold(0.0, f64::max) + wi.w + wi.s));
            z += 1;
            i = j + 1;
        }
        Some(super::super::exact::Neck { min_w, ends })
    }

    /// Track items of the polyline `pts` with the parts inside the zones of `neck` at width
    /// `wn` (each segment cut where it crosses a zone's circle) and the rest at the wire's width;
    /// with the necked length per zone. neck-regrow: an end zone (0: the wire's end `a`, 1: `b`,
    /// finite radius) is the contiguous stretch from its own end: it narrows only a run that
    /// starts (ends) at that end of the wire, from there up to where the run first leaves the
    /// circle; a run that comes back into the circle, or another run of the wire passing within
    /// it, keeps the full width (user 2026-11-26: never widen again downstream of a neck).
    /// O(segments x zones).
    pub(in crate::topo) fn neck_items(&self, w: WireId, lid: u32, pts: &[Vec2], neck: &super::super::exact::Neck, wn: f64) -> (Vec<Item>, [f64; super::super::exact::NECK_ZONES]) {
        let wi = &self.st.wires[w];
        let mut items = Vec::new();
        let mut lens = [0.0; super::super::exact::NECK_ZONES];
        // Pieces of the run, cut at every finite zone circle.
        let mut pieces: Vec<(Vec2, Vec2)> = Vec::new();
        for p in pts.windows(2) {
            let (a, b) = (p[0], p[1]);
            let d = b - a;
            let l2 = d.len2();
            if l2 <= 1.0 {
                continue;
            }
            let mut cuts = vec![0.0, 1.0];
            for (c, r) in neck.ends.iter().flatten() {
                if !r.is_finite() {
                    continue;
                }
                // |a + t d - c| = r
                let f = a - *c;
                let (qb, qc) = (f.dot(d), f.len2() - r * r);
                let disc = qb * qb - l2 * qc;
                if disc > 0.0 {
                    let sq = disc.sqrt();
                    for t in [(-qb - sq) / l2, (-qb + sq) / l2] {
                        if t > 0.0 && t < 1.0 {
                            cuts.push(t);
                        }
                    }
                }
            }
            cuts.sort_by(f64::total_cmp);
            for c in cuts.windows(2) {
                let (u, v) = (a + d * c[0], a + d * c[1]);
                if (v - u).len2() <= 1.0 {
                    continue;
                }
                pieces.push((u, v));
            }
        }
        // End zones: the prefix (zone 0) / suffix (zone 1) of the pieces inside the circle, for a
        // run that starts (ends) at the wire's own end.
        let near = |p: Vec2, end: usize| (p - self.run_end(w, end)).len() <= 1000.0 || (p - self.b.proj.pos[if end == 0 { wi.a } else { wi.b }]).len() <= 1000.0;
        let inside = |x: &(Vec2, Vec2), i: usize| neck.ends[i].is_some_and(|(cc, r)| ((x.0 + x.1) * 0.5 - cc).len() <= r);
        let np = pieces.len();
        // A whole-wire zone (unbounded) and the zones in between (only without `neck_from_pad`).
        let mut zone_of: Vec<Option<usize>> = pieces.iter().map(|x| (0..super::super::exact::NECK_ZONES).find(|&i| inside(x, i) && (i >= super::super::exact::MID_ZONE || neck.ends[i].is_some_and(|z| !z.1.is_finite())))).collect();
        if pts.first().is_some_and(|&p| near(p, 0)) {
            for (k, x) in pieces.iter().enumerate() {
                if !inside(x, 0) {
                    break;
                }
                zone_of[k] = zone_of[k].or(Some(0));
            }
        }
        if pts.last().is_some_and(|&p| near(p, 1)) {
            for k in (0..np).rev() {
                if !inside(&pieces[k], 1) {
                    break;
                }
                zone_of[k] = zone_of[k].or(Some(1));
            }
        }
        for (k, &(u, v)) in pieces.iter().enumerate() {
            if let Some(zi) = zone_of[k] {
                lens[zi] += (v - u).len();
            }
            items.push(track_item(wi.net, lid, if zone_of[k].is_some() { wn } else { wi.w }, u, v, Some(w)));
        }
        (items, lens)
    }

    /// neck-regrow r6 (verifier r5 finding 4, lead r6 brief 2): the drawn wire `out` never gets
    /// wider again after a neck, along the whole wire from end `a` to end `b`, across its vias
    /// too (user 2026-11-07 never narrow-wide-narrow, 2026-11-26 never widen after a neck). Each
    /// run is necked on its own (`plan_neck_run`: full width first, the plan's zones trimmed per
    /// run), so a via wire whose both ends needed a neck (`plan_neck`'s whole-wire zone, option
    /// a) could come out narrow | full | narrow across its vias. Its track widths are made
    /// monotone by narrowing only ([`monotone_widths`]: the cheaper of the running minimum from
    /// either end, by narrowed width x length): narrower copper keeps every clearance it had and
    /// grazes no own-net pad it did not graze (`track_own_pad_ok` only gains from a smaller half
    /// width), so no rule breaks; the wire keeps its geometry, and its widths are ones it already
    /// has (at or above the neck floor). Then the wire's necked stretches are read off its copper
    /// (one entry per contiguous stretch: a whole-wire neck over several runs is one stretch, so
    /// the whole-supply warning sees it; a narrowed stretch nobody recorded gets its entry).
    /// Not for a coupled pair's envelope (its end necks are the fan-out zones), per-segment
    /// widths (`Drawer::widths`), or `neck_from_pad = false` (necks in the middle are wanted
    /// there). O(tracks).
    pub(super) fn monotone_necks(&mut self, w: WireId, out: &mut WireOut, committed: &[usize]) {
        let wi = &self.st.wires[w];
        if !self.opts.neck_from_pad || self.widths.is_some() || self.model.rules.pair_disc(wi.net) {
            return;
        }
        let n = out.items.len();
        if n == 0 || n != committed.len() {
            return;
        }
        let mut ws = Vec::with_capacity(n);
        let mut ls = Vec::with_capacity(n);
        for it in &out.items {
            let Item::Track(t) = it else { return };
            ws.push(t.width as f64);
            ls.push(prim_len(&t.prim));
        }
        if ws.iter().all(|&x| x >= wi.w - 0.5) {
            return;
        }
        let new = monotone_widths(&ws, &ls);
        if let Some(nw) = &new {
            let narrowed: Vec<Item> = out
                .items
                .iter()
                .zip(nw)
                .map(|(it, &x)| match it {
                    Item::Track(t) if x < t.width as f64 - 0.5 => Item::Track(TrackItem { width: x.round() as i64, ..t.clone() }),
                    other => other.clone(),
                })
                .collect();
            let mut narrowed = narrowed;
            // defaults-flip-a1 (one never-widen step, A1 too): a pad-end stub this step narrowed
            // from full width that KiCad's Cleanup would then delete as a track wholly inside its
            // pad (tidy 2a) is moved out of that delete (`joint::stub_out_of_pad`, A1 r2 finding
            // 2b), so the trace keeps its pad-centre end. Only a stub that was at full width: its
            // neighbour then has the stub's width (the running minimum), so the moved copper lies
            // in the full-width disc round the old joint and hits nothing new.
            let mut stubs = 0;
            if n >= 2 {
                let end_ok = |k: usize| ws[k] >= wi.w - 0.5 && nw[k] < ws[k] - 0.5;
                let ends = [(narrowed[0].clone(), end_ok(0), true), (narrowed[n - 1].clone(), end_ok(n - 1), false)];
                let ends: Vec<(IVec2, bool)> = ends.iter().filter_map(|(it, ok, first)| match it {
                    Item::Track(t) => Some((if *first { t.prim.start() } else { t.prim.end() }, *ok)),
                    _ => None,
                }).collect();
                let pads: Vec<usize> = (0..self.model.pads.len()).filter(|&i| self.model.pads[i].net == wi.net && wi.net != 0).collect();
                let in_pad = |a: IVec2, b: IVec2, width: f64, layer: u32| {
                    ends.iter().any(|&(p, ok)| ok && p == a) && pads.iter().any(|&pi| super::super::tidy::track_in_pad(self.model, pi, layer, a, b, width))
                };
                stubs = super::super::joint::stub_out_of_pad(&mut narrowed, wi.w, &in_pad);
            }
            for (k, it) in narrowed.into_iter().enumerate() {
                let moved = it != out.items[k];
                if nw[k] < ws[k] - 0.5 || moved {
                    if nw[k] < ws[k] - 0.5 {
                        self.stats.mono_mm += ls[k] / 1e6;
                    }
                    self.recommit(committed[k], &it);
                    if let Item::Track(t) = &it {
                        ls[k] = prim_len(&t.prim);
                    }
                    out.items[k] = it;
                    ws[k] = nw[k].round().min(ws[k]);
                }
            }
            self.stats.mono_stubs += stubs;
            self.stats.mono_wires += 1;
            self.neck_why.entry(w).or_default().push(serde_json::json!({"kind": "monotone profile", "widths_um": ws.iter().map(|x| (x / 1e3).round()).collect::<Vec<_>>(), "how": "the wire's track widths made monotone by narrowing only (the cheaper running minimum from either end, by narrowed width x length): every item from the pad up to the last narrowed one takes its width"}));
            if crate::dbg::on("TOPO_NECKDBG") {
                eprintln!("NECKMONO wire {w} narrowed to a monotone profile: {:?}", ws.iter().map(|x| (x / 1e3).round()).collect::<Vec<_>>());
            }
        }
        let st = neck_stretches(&ws, &ls, wi.w);
        if new.is_some() || st.len() != out.necks.len() {
            let at = |k: usize, start: bool| -> Vec2 {
                let Item::Track(t) = &out.items[k] else { unreachable!("tracks only") };
                (if start { t.prim.start() } else { t.prim.end() }).math()
            };
            out.necks = st.iter().map(|&(i, j, wn, l)| (if i > 0 && j + 1 == n { at(j, false) } else { at(i, true) }, wn, l)).collect();
            if new.is_none() {
                // narrower tracks no neck step recorded: the run itself was drawn at that width
                self.neck_why.entry(w).or_default().push(serde_json::json!({"kind": "drawn narrower", "widths_um": ws.iter().map(|x| (x / 1e3).round()).collect::<Vec<_>>(), "how": "the run was drawn narrower than the wire's width by its drawing (its band's width, a funnel or repair candidate), not by a neck zone; found when the wire's necks are counted"}));
            }
        }
    }

    /// Replace the copper of `handle` by `item` (same handle: the run's crossings and the
    /// rollback lists keep pointing at it).
    pub(super) fn recommit(&mut self, handle: usize, item: &Item) {
        self.uncommit(handle);
        let i = self.idx.insert(item);
        let e = self.add_dynamic(item);
        self.handles[handle] = (i, e);
    }

    /// The run drawn with the plan's necks (M-C) at the widest width in `[floor, nominal]` the
    /// checker accepts (TopoR 6.3 manual p. 56: the minimum width only where needed); `None`
    /// when even the floor is rejected. Returns `(width, items, necked length per zone)`.
    #[allow(clippy::type_complexity)]
    pub(super) fn plan_neck_run(&self, w: WireId, lid: u32, pts: &[Vec2], neck: &super::super::exact::Neck) -> Option<(f64, Vec<Item>, [f64; super::super::exact::NECK_ZONES])> {
        let wi = &self.st.wires[w];
        let ok = |wn: f64| {
            let its = self.neck_items(w, lid, pts, neck, wn).0;
            self.checker.check_against(&self.idx, &its, &[]).violations.is_empty()
        };
        if ok(wi.w) {
            let (items, lens) = self.neck_items(w, lid, pts, neck, wi.w);
            return Some((wi.w, items, lens));
        }
        if !ok(neck.min_w) {
            return None;
        }
        let (mut lo, mut hi) = (neck.min_w, wi.w);
        for _ in 0..12 {
            let mid = 0.5 * (lo + hi);
            if ok(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let wn = lo.floor().max(neck.min_w);
        let nk = if self.opts.neck_trim { self.fit_neck(w, lid, pts, neck, wn) } else { *neck };
        let (items, lens) = self.neck_items(w, lid, pts, &nk, wn);
        // neck-regrow r6 (verifier r5 finding 1): the caller takes these items as legal, so the
        // fitted zones are checked; where they break a rule the plan's zones (which passed at
        // `wn` above) are drawn instead. Never a violation without a report.
        if nk.ends != neck.ends && !self.checker.check_against(&self.idx, &items, &[]).violations.is_empty() {
            if crate::dbg::on("TOPO_NECKDBG") {
                eprintln!("NECKFITBAD wire {w} wn {wn:.0}: the fitted zones break a rule, the plan's zones are drawn");
            }
            let (items, lens) = self.neck_items(w, lid, pts, neck, wn);
            return Some((wn, items, lens));
        }
        Some((wn, items, lens))
    }

    /// ho-widths (H1, the joint commit's neck on conflict): the run `pts` with the plan's zones
    /// `neck` (untrimmed) at the widest width in `[floor, hi]` the checker accepts against the
    /// index, else at the floor. `(items, (width, necked length per zone), clean)`; `None` when the
    /// form grazes an own-net pad. O(14 checks of the run).
    #[allow(clippy::type_complexity)]
    pub(in crate::topo) fn neck_to_fit(&self, w: WireId, lid: u32, pts: &[Vec2], neck: &super::super::exact::Neck, hi: f64) -> Option<(Vec<Item>, (f64, [f64; super::super::exact::NECK_ZONES]), bool)> {
        let ok = |wn: f64| self.checker.check_against(&self.idx, &self.neck_items(w, lid, pts, neck, wn).0, &[]).violations.is_empty();
        let clean = ok(neck.min_w);
        let (mut lo, mut hi) = (neck.min_w, hi.max(neck.min_w));
        if clean {
            for _ in 0..12 {
                let mid = 0.5 * (lo + hi);
                if ok(mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
        }
        let wn = lo.floor().max(neck.min_w);
        let (items, lens) = self.neck_items(w, lid, pts, neck, wn);
        self.track_own_pad_ok(w, &items).then_some((items, (wn, lens), clean))
    }

    /// draw-via-neck B (`[drawing] neck_trim`, lead 2026-11-24): the neck width of the run `pts`
    /// with the plan's zones `neck` when no width passes the checker ([`Drawer::plan_neck_run`]
    /// is `None`: a violation the width cannot remove, e.g. a terminal closer to the board edge
    /// than the edge clearance). The widest width in `[floor, nominal]` that adds no violation to
    /// the floor's: every object it violates (the same pad, track, via, hole or edge on the same
    /// layer) is one the floor violates too. Graded, not by count: the floor's violations only
    /// deepen by the width step itself (half the extra width; the run's centre line is fixed), so
    /// the unavoidable one does not grow past what the width costs, and nothing new is hit. The
    /// floor when even a little more width hits something new. TopoR 6.3 manual p. 56: the
    /// minimum width only where needed. O(14 checks of the run).
    pub(super) fn plan_neck_widest(&self, w: WireId, lid: u32, pts: &[Vec2], neck: &super::super::exact::Neck) -> f64 {
        let wi = &self.st.wires[w];
        let hit = |wn: f64| -> std::collections::BTreeSet<(String, u32)> {
            let its = self.neck_items(w, lid, pts, neck, wn).0;
            self.checker.check_against(&self.idx, &its, &[]).violations.into_iter().map(|v| (v.against, v.layer)).collect()
        };
        let floor = hit(neck.min_w);
        let ok = |wn: f64| hit(wn).is_subset(&floor);
        if ok(wi.w) {
            return wi.w;
        }
        let (mut lo, mut hi) = (neck.min_w, wi.w);
        for _ in 0..12 {
            let mid = 0.5 * (lo + hi);
            if ok(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        if crate::dbg::on("TOPO_NECKDBG") {
            eprintln!("NECKWIDEST wire {w} floor {:.0} -> {:.0} (violated objects {})", neck.min_w, lo.floor(), floor.len());
        }
        lo.floor().max(neck.min_w)
    }

    /// draw-via-neck B (`[drawing] neck_trim`): the plan's neck zones of the run `pts` (necked to
    /// `wn`) cut to where the room ends. Each zone first shrinks to the smallest radius the checker
    /// accepts ([`Drawer::trim_neck`]; a zone over the whole wire is tried from either end, the
    /// shorter neck wins); then, between that radius and the plan's, the radius of least price
    /// `necked length + sum over the full-width part of (room price at full width - at wn)` is
    /// taken, the room price being the planned room of the wires not drawn yet
    /// ([`Drawer::via_plan_price`] per sample, over the wire's pitch): the neck reaches further
    /// only where another trace needs that room (TopoR 6.3 manual p. 56, the minimum width only
    /// where needed). Graded, no cutoff. O(zones x 14 checks of the run + zones x 65 x segments).
    pub(in crate::topo) fn fit_neck(&self, w: WireId, lid: u32, pts: &[Vec2], neck: &super::super::exact::Neck, wn: f64) -> super::super::exact::Neck {
        let wi = &self.st.wires[w];
        let ext = |c: Vec2| pts.iter().map(|&p| (p - c).len()).fold(0.0, f64::max) + 1.0;
        let len_of = |n: &super::super::exact::Neck| self.neck_items(w, lid, pts, n, wn).1.iter().sum::<f64>();
        // A zone over the whole wire: from the end where the shorter neck does.
        // neck-regrow r6 (verifier r5 finding 1, esp USB_D-): the candidate from end `a` is zone 0,
        // the one from end `b` zone 1 (`neck_items` narrows zone 0 only as the prefix of a run
        // that starts at `a`, zone 1 only as the suffix of a run that ends at `b`). r5 put both in
        // the whole-wire zone's slot 0: from `b` on the last run of a via wire it narrowed nothing,
        // `trim_neck` then dropped it (no violation more than its own base), and the shortest
        // "neck" won, length 0, the run at full width with its violations. A candidate is judged
        // by its violations first, then by its necked length.
        let mut base = *neck;
        if let Some(i) = neck.ends.iter().position(|z| z.is_some_and(|(_, r)| !r.is_finite())) {
            let pr = &self.b.proj;
            let nv = |n: &super::super::exact::Neck| self.checker.check_against(&self.idx, &self.neck_items(w, lid, pts, n, wn).0, &[]).violations.len();
            let mut best: Option<(usize, f64, super::super::exact::Neck)> = None;
            for (k, c) in [(0usize, pr.pos[wi.a]), (1, pr.pos[wi.b])] {
                let mut n = *neck;
                n.ends[i] = None;
                n.ends[k] = Some((c, ext(c)));
                let t = self.trim_neck(w, lid, pts, &n, wn);
                let (v, l) = (nv(&t), len_of(&t));
                if best.as_ref().is_none_or(|b| v < b.0 || (v == b.0 && l < b.1 - 1.0)) {
                    best = Some((v, l, n));
                }
            }
            base = best.map_or(base, |b| b.2);
        }
        let mut nk = self.trim_neck(w, lid, pts, &base, wn);
        let trimmed_dbg = nk;
        let room = self.octi.room;
        let nv = |n: &super::super::exact::Neck| self.checker.check_against(&self.idx, &self.neck_items(w, lid, pts, n, wn).0, &[]).violations.len();
        let nv0 = nv(&nk);
        let ok = |n: &super::super::exact::Neck| nv(n) <= nv0;
        let last = wi.tris.len().saturating_sub(1);
        let pitch = (wi.w + wi.s).max(1.0);
        // Room price of the full width over the necked width at `q`, per nm of track.
        let extra = |q: Vec2| ((self.via_plan_price(w, 0, last, q, wi.w) - self.via_plan_price(w, 0, last, q, wn)) / pitch).max(0.0);
        for i in 0..super::super::exact::NECK_ZONES {
            let Some((c, r1)) = base.ends[i] else { continue };
            let Some((_, r0)) = nk.ends[i] else { continue };
            let r1 = if r1.is_finite() { r1 } else { ext(c) };
            if room <= 0.0 || r1 <= r0 + 1.0 {
                continue;
            }
            // Samples of the run between the trimmed and the plan's circle (50 um apart).
            let mut samples: Vec<(f64, f64)> = Vec::new(); // (distance to c, price x length)
            for s in pts.windows(2) {
                let l = (s[1] - s[0]).len();
                let n = ((l / 5.0e4).ceil() as usize).max(1);
                for j in 0..n {
                    let q = s[0] + (s[1] - s[0]) * ((j as f64 + 0.5) / n as f64);
                    let d = (q - c).len();
                    if d > r0 && d <= r1 {
                        samples.push((d, extra(q) * l / n as f64));
                    }
                }
            }
            if samples.iter().all(|s| s.1 <= 0.0) {
                continue;
            }
            let mut pick = (f64::INFINITY, r0);
            // Radii 25 um apart (at most 64 steps): only lengths, no checker.
            let steps = (((r1 - r0) / 2.5e4).ceil() as usize).clamp(1, 64);
            for j in 0..=steps {
                let r = r0 + (r1 - r0) * j as f64 / steps as f64;
                let mut n = nk;
                n.ends[i] = Some((c, r));
                let necked = self.neck_items(w, lid, pts, &n, wn).1[i];
                let full: f64 = samples.iter().filter(|s| s.0 > r).map(|s| s.1).sum();
                let price = necked + room * full;
                if price < pick.0 - 1.0 {
                    pick = (price, r);
                }
            }
            let mut n = nk;
            n.ends[i] = Some((c, pick.1));
            if pick.1 > r0 && ok(&n) {
                nk = n;
            }
        }
        let nk = self.neck_out_of_pads(w, lid, pts, nk);
        if crate::dbg::on("TOPO_NECKDBG") {
            eprintln!("NECKFIT wire {w} wn {wn:.0} plan {:?} trim {:?} fit {:?}", neck.ends.iter().flatten().map(|z| z.1.round()).collect::<Vec<_>>(), trimmed_dbg.ends.iter().flatten().map(|z| z.1.round()).collect::<Vec<_>>(), nk.ends.iter().flatten().map(|z| z.1.round()).collect::<Vec<_>>());
        }
        nk
    }

    /// `neck` with each zone shrunk to the smallest radius at which the run `pts` necked to `wn`
    /// still passes the checker (zone by zone, bisection; a zone the run does not need is
    /// dropped; an unbounded zone starts at the run's extent from its centre). For runs whose
    /// geometry is not the plan's (the forced ones), whose plan zones can reach far past the
    /// bottleneck. O(zones x 13 checks of the run).
    pub(super) fn trim_neck(&self, w: WireId, lid: u32, pts: &[Vec2], neck: &super::super::exact::Neck, wn: f64) -> super::super::exact::Neck {
        let mut nk = *neck;
        // No more violations than with the plan's zones (none for a legal run; a run that keeps
        // some elsewhere, e.g. a forced one, is still trimmed where the neck adds nothing).
        let nv = |n: &super::super::exact::Neck| self.checker.check_against(&self.idx, &self.neck_items(w, lid, pts, n, wn).0, &[]).violations.len();
        let base = nv(neck);
        let ok = |n: &super::super::exact::Neck| nv(n) <= base;
        for i in 0..super::super::exact::NECK_ZONES {
            let Some((c, r)) = nk.ends[i] else { continue };
            let r = if r.is_finite() { r } else { pts.iter().map(|&p| (p - c).len()).fold(0.0, f64::max) + 1.0 };
            nk.ends[i] = None;
            if ok(&nk) {
                continue;
            }
            let (mut lo, mut hi) = (0.0, r);
            for _ in 0..12 {
                let mid = 0.5 * (lo + hi);
                nk.ends[i] = Some((c, mid));
                if ok(&nk) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            nk.ends[i] = Some((c, hi));
        }
        nk
    }

    /// The plan's zones `neck` of the run `pts` necked to `wn` (at which they pass the checker)
    /// trimmed to the stretch this geometry needs ([`Drawer::trim_neck`], then
    /// [`Drawer::neck_out_of_pads`]), with their items and necked lengths. neck-regrow r6: when
    /// the trimmed zones break a rule (a whole-wire zone on a run that touches neither end of the
    /// wire narrows nothing once it is a circle round end `a`), `neck` itself: the caller takes
    /// the copper as legal, never silently otherwise. O(zones x 13 checks of the run).
    #[allow(clippy::type_complexity)]
    pub(super) fn trim_checked(&self, w: WireId, lid: u32, pts: &[Vec2], neck: &super::super::exact::Neck, wn: f64) -> (super::super::exact::Neck, Vec<Item>, [f64; super::super::exact::NECK_ZONES]) {
        let tz = self.neck_out_of_pads(w, lid, pts, self.trim_neck(w, lid, pts, neck, wn));
        let (its, ls) = self.neck_items(w, lid, pts, &tz, wn);
        if tz.ends != neck.ends && !self.checker.check_against(&self.idx, &its, &[]).violations.is_empty() {
            let (its, ls) = self.neck_items(w, lid, pts, neck, wn);
            return (*neck, its, ls);
        }
        (tz, its, ls)
    }

    /// draw-via-neck r6 ([`neck_out_of_pad`]) at both pad ends of the run `pts` of wire `w` on
    /// the layer `lid` (`[drawing] neck_trim` only: main's whole-zone neck is kept as it was).
    /// r7 (verifier r6 F6): only at a pad on the run's layer (a middle run from a via inside an
    /// SMD end pad's outline on the other layer has no pad there). O(zones x run).
    pub(super) fn neck_out_of_pads(&self, w: WireId, lid: u32, pts: &[Vec2], mut nk: super::super::exact::Neck) -> super::super::exact::Neck {
        if !self.opts.neck_trim {
            return nk;
        }
        let wi = &self.st.wires[w];
        let pr = &self.b.proj;
        let li = self.b.signal_layers.iter().position(|&x| x == lid);
        for (end, ob) in [(0usize, wi.pa), (1, wi.pb)] {
            if ob == super::super::state::NO_OBS || ob >= pr.obstacles.len() || li.is_some_and(|l| !pr.obstacles[ob].layers.has(l)) {
                continue;
            }
            let run: Vec<Vec2> = if end == 0 { pts.to_vec() } else { pts.iter().rev().copied().collect() };
            neck_out_of_pad(&mut nk, &run, &pr.obstacles[ob].poly);
        }
        nk
    }

    /// The polyline of one run from `s` (in traversal `k0`) to `e` (in traversal `k1`); `attempt`
    /// 0 = full intervals, 1 = intervals halved towards nominal, 2 = nominal points.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn run_polyline(&self, w: WireId, k0: usize, k1: usize, s: Vec2, e: Vec2, attempt: usize, layer: usize) -> Vec<Vec2> {
        let wi = &self.st.wires[w];
        let pre = self.base_polyline(w, k0, k1, s, e, attempt);
        self.repair(wi.net, wi.w, wi.s, layer, pre)
    }

    /// Shopping list 5.10: obstacle `o` is an exit stub ([`Board::exit_stubs`]). O(log stubs).
    pub(in crate::topo) fn is_exit_stub(&self, o: usize) -> bool {
        self.b.exit_stubs.binary_search_by_key(&o, |x| x.0).is_ok()
    }

    /// exist-term: obstacle `o` is a terminal on existing copper ([`Board::kept_ends`]): the
    /// wires of its own net pass it freely (it lies on their own track copper, or is the
    /// planned lead of one). `kept_ends` are in obstacle order. O(log terminals).
    pub(in crate::topo) fn is_kept_end(&self, o: usize) -> bool {
        self.b.kept_ends.binary_search_by_key(&o, |k| k.obs).is_ok()
    }

    /// Shopping list 5.10: edge `e` lies inside the copper of `net` with an exit stub at one of its
    /// ends (both ends on obstacles of `net`, one of them an exit stub, [`Board::exit_stubs`]).
    /// O(log stubs).
    pub(in crate::topo) fn in_own_stub(&self, net: i32, e: EdgeId) -> bool {
        let pr = &self.b.proj;
        let of = |v: VertId| match pr.vkind[v] {
            VertKind::Outline(o) | VertKind::Centre(o) if pr.obstacles[o].net == Some(net) => Some(o),
            _ => None,
        };
        let [p, q] = pr.edges[e];
        match (of(p), of(q)) {
            (Some(a), Some(b)) => self.is_exit_stub(a) || self.is_exit_stub(b),
            _ => false,
        }
    }

    /// The polyline before the repair.
    pub(super) fn base_polyline(&self, w: WireId, k0: usize, k1: usize, s: Vec2, e: Vec2, attempt: usize) -> Vec<Vec2> {
        let st = self.st;
        let wi = &st.wires[w];
        let mut portals = Vec::with_capacity(k1 - k0);
        let mut nominal = vec![s];
        for k in k0..k1 {
            let pid = wi.passes[k];
            // 5.10: inside the wire's own pad and exit stub the plan's passes are no portals (the
            // copper there is the wire's own; the sliver edges between the two zigzagged the
            // funnel).
            if self.in_own_stub(wi.net, st.passes[pid].edge) {
                continue;
            }
            let (lo, hi, nom) = (self.iv.lo[pid], self.iv.hi[pid], self.iv.nom[pid]);
            let (lo, hi) = match attempt {
                0 => match self.tight_span(pid) {
                    Some((a, b)) => {
                        let [p, q] = self.b.proj.edges[st.passes[pid].edge];
                        let len = (self.b.proj.pos[q] - self.b.proj.pos[p]).len().max(1.0);
                        let (a, b) = ((a / len).clamp(0.0, 1.0), (b / len).clamp(0.0, 1.0));
                        if self.tight {
                            (a, b)
                        } else if lo.max(a) <= hi.min(b) {
                            // The S2 interval, narrowed to what the drawn neighbours left (the
                            // same interval while they keep to theirs).
                            (lo.max(a), hi.min(b))
                        } else {
                            // A neighbour drawn outside its own interval (its exact or
                            // octilinear run) took this one: the room it left, in the order of
                            // the lane, instead of a portal through its copper (wiccon 3.3v
                            // J1.1 -> U1.3: the S2 portals at the U1 end lay inside the bundle
                            // drawn hugging the pads, the run had no legal geometry).
                            (a, b)
                        }
                    }
                    None => (lo, hi),
                },
                1 => (nom - 0.5 * (nom - lo), nom + 0.5 * (hi - nom)),
                _ => (nom, nom),
            };
            let (l, r) = self.portal(w, k, lo, hi);
            portals.push((l, r));
            let (a, b) = self.portal(w, k, nom, nom);
            nominal.push((a + b) * 0.5);
        }
        nominal.push(e);
        if attempt >= 2 {
            nominal.dedup_by(|a, b| (*a - *b).len2() < 1.0);
            nominal
        } else {
            funnel(s, e, &portals)
        }
    }

    /// Fill a [`Diag`] for the run `k0..k1` of `w` that was rejected: re-draws the three attempts
    /// without the repair and with it, and classifies. Only on failure. O(attempts x segments).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn diagnose(&mut self, w: WireId, layer: usize, k0: usize, k1: usize, s: Vec2, e: Vec2, last: &Violation, last_pts: &[Vec2]) {
        let wi = &self.st.wires[w];
        let mut pre_bad = [false; 3];
        let mut pre0: Vec<Vec2> = Vec::new();
        for (a, bad) in pre_bad.iter_mut().enumerate() {
            let pre = self.base_polyline(w, k0, k1, s, e, a);
            let items = self.run_items(w, layer, &pre);
            *bad = !self.checker.check_against(&self.idx, &items, &[]).violations.is_empty();
            if a == 0 {
                pre0 = pre;
            }
        }
        let neck = self.neck_zones(w, k0 == 0, k1 == wi.passes.len());
        let pl = self.b.proj.n_layers;
        let over_passes = (k0..k1).filter(|&k| self.over[self.st.passes[wi.passes[k]].edge * pl + layer]).count();
        // Segment of the last attempt that violates; is it next to a vertex the repair inserted?
        let seg = last.item.min(last_pts.len().saturating_sub(2));
        let (pa, pb) = (last_pts[seg], last_pts[seg + 1]);
        let inserted = |p: Vec2| !pre0.iter().any(|q| (*q - p).len2() < 1e-6);
        let repair_vertex = inserted(pa) || inserted(pb);
        let class = if over_passes > 0 {
            "packing"
        } else if !pre_bad[0] || repair_vertex {
            "repair"
        } else {
            "chord"
        };
        let bumps = last_pts.len().saturating_sub(pre0.len());
        let deep = crate::dbg::on("TOPO_DIAG_DEEP");
        self.only_static.store(deep, std::sync::atomic::Ordering::Relaxed);
        let static_infeasible = deep && self.exact_fix(w, k0, k1, layer, pre0.clone(), neck).is_none();
        self.only_static.store(false, std::sync::atomic::Ordering::Relaxed);
        if crate::dbg::on("TOPO_DEBUG") {
            // Diagnosis (D1): per pass of the run, the room its packed lane promised (`lmin ..
            // rmax`) and what the neighbours drawn so far left of it (`tight_span`).
            let pr = &self.b.proj;
            for k in k0..k1 {
                let pid = wi.passes[k];
                let e = self.st.passes[pid].edge;
                let Some((_, sl, i, lmin, rmax)) = self.slot[pid] else {
                    eprintln!("LANE wire {w} k {k} e{e}: no fitting lane (pass layer {})", self.pass_layer[pid]);
                    continue;
                };
                let (lo, hi) = self.tight_span(pid).unwrap_or((f64::NAN, f64::NAN));
                // The lane of the pass's own layer.
                let Some(lane) = self.lanes.get(&(e, sl)) else { continue };
                let nb: Vec<String> = lane
                    .pids
                    .iter()
                    .enumerate()
                    .filter(|&(j, _)| j != i)
                    .map(|(j, &q)| {
                        let (ql, qr) = self.slot[q].map_or((f64::NAN, f64::NAN), |s| (s.3, s.4));
                        let elen = (pr.pos[pr.edges[e][1]] - pr.pos[pr.edges[e][0]]).len();
                        format!(
                            "{}{}@{}[slot {:.3}..{:.3} iv {:.3}..{:.3}]",
                            if j < i { "<" } else { ">" },
                            self.st.passes[q].wire,
                            self.live_x(q).map_or("-".into(), |x| format!("{:.3}", x / 1e6)),
                            ql / 1e6,
                            qr / 1e6,
                            self.iv.lo[q] * elen / 1e6,
                            self.iv.hi[q] * elen / 1e6
                        )
                    })
                    .collect();
                let [p, q] = pr.edges[e];
                let mid = (pr.pos[p] + pr.pos[q]) * 0.5;
                eprintln!(
                    "LANE wire {w} k {k} e{e} p ({:.3},{:.3}) {:?} q ({:.3},{:.3}) {:?} at ({:.3},{:.3}) len {:.3}: slot {i} lmin {:.3} rmax {:.3} spare {:.3}; left by drawn neighbours {:.3}..{:.3}{} | {}",
                    pr.pos[p].x / 1e6,
                    -pr.pos[p].y / 1e6,
                    pr.vkind[p],
                    pr.pos[q].x / 1e6,
                    -pr.pos[q].y / 1e6,
                    pr.vkind[q],
                    mid.x / 1e6,
                    -mid.y / 1e6,
                    (pr.pos[q] - pr.pos[p]).len() / 1e6,
                    lmin / 1e6,
                    rmax / 1e6,
                    (rmax - lmin) / 1e6,
                    lo / 1e6,
                    hi / 1e6,
                    if lo > hi + 1.0 || (hi - lo).abs() < 1.0 { " SQUEEZED" } else { "" },
                    nb.join(" ")
                );
            }
        }
        self.diag.push(Diag {
            wire: w,
            net: wi.net,
            layer,
            width_nm: wi.w,
            passes: k1 - k0,
            k0,
            k1,
            over_passes,
            class,
            against: last.against.clone(),
            gap_nm: last.gap,
            req_nm: last.required,
            at: (pa + pb) * 0.5,
            from: s,
            to: e,
            pre_bad,
            bumps,
            static_infeasible,
            against_via: last.against.strip_prefix("item:").and_then(|x| x.parse::<usize>().ok()).is_some_and(|id| self.idx.is_via(id)),
        });
    }

    /// Bend `pts` around every object it comes closer to than its clearance: a vertex at the
    /// object's nearest point pushed out along the line from the object to the segment. Repeats
    /// (the push grows by 12 % per repeat at one object) until clean or the cap is reached; the
    /// result is judged by the [`Checker`] anyway. O(rounds x segments x neighbours).
    pub(in crate::topo) fn repair(&self, net: i32, w: f64, s: f64, layer: usize, mut pts: Vec<Vec2>) -> Vec<Vec2> {
        let mut bumps: BTreeMap<usize, u32> = BTreeMap::new();
        // F6: the worst violation of a segment is a pure function of its two ends here (the objects
        // do not change during the repair), and a sweep changes only the segments it bumps: the
        // other segments' results are reused, not searched again. Keyed by the ends' bits.
        type Worst = Option<(f64, usize, Vec2, Vec2, f64)>;
        let mut memo: crate::fxhash::FxHashMap<[u64; 4], Worst> = crate::fxhash::map();
        for _ in 0..60 {
            // The worst violation of every segment: (segment, short, object, nearest point, push, need).
            let mut fixes: Vec<(usize, usize, Vec2, Vec2, f64)> = Vec::new();
            for i in 0..pts.len() - 1 {
                let (a, b) = (pts[i], pts[i + 1]);
                let key = [a.x.to_bits(), a.y.to_bits(), b.x.to_bits(), b.y.to_bits()];
                if let Some(&worst) = memo.get(&key) {
                    if let Some((_, id, q, n, need)) = worst {
                        fixes.push((i, id, q, n, need));
                    }
                    continue;
                }
                let mut ids = self.grid.query(bbox_of(&[a, b]).grow(self.qgrow));
                ids.sort_unstable();
                ids.dedup();
                let mut worst: Option<(f64, usize, Vec2, Vec2, f64)> = None;
                for id in ids {
                    let e = &self.ents[id];
                    if !e.live || (e.mask >> layer) & 1 == 0 || e.net == Some(net) {
                        continue;
                    }
                    let need = e.grow + if e.fixed { e.clear } else { e.clear.max(s) } + 0.5 * w + self.eps;
                    let (d, q, c) = seg_core(a, b, &e.core);
                    let short = need - d;
                    if short > 0.5 && worst.as_ref().is_none_or(|x| short > x.0) {
                        let centre = match &e.core {
                            Core::Poly(p) => p.iter().fold(Vec2 { x: 0.0, y: 0.0 }, |acc, &v| acc + v) * (1.0 / p.len() as f64),
                            Core::Seg(u, v) => (*u + *v) * 0.5,
                            Core::Pt(p) => *p,
                        };
                        let n = if d > 1e-6 { (c - q) * (1.0 / d) } else { (q - centre) * (1.0 / (q - centre).len().max(1e-9)) };
                        worst = Some((short, id, q, n, need));
                    }
                }
                memo.insert(key, worst);
                if let Some((_, id, q, n, need)) = worst {
                    fixes.push((i, id, q, n, need));
                }
            }
            if fixes.is_empty() {
                break;
            }
            let mut progressed = false;
            for &(i, id, q, n, need) in fixes.iter().rev() {
                let k = bumps.entry(id).or_insert(0);
                *k += 1;
                if *k > 8 {
                    continue;
                }
                progressed = true;
                let o = q + n * ((need + 3_000.0) * (1.0 + 0.12 * f64::from(*k - 1)));
                pts.insert(i + 1, o);
            }
            if !progressed {
                break;
            }
        }
        pts
    }
}
