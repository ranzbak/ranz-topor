//! The drawer's via placement: candidate sites, room, the plan's via and the site search, forced vias, reach and side tests (moved from draw.rs, E5).

use super::*;

impl<'a> Drawer<'a> {
    /// Candidate via sites of a via interval, best first: `(traversal, point)`. The planned
    /// traversal `at` (P3/P4) goes first, then the triangles no other wire traverses, wide
    /// enough, widest first.
    pub(super) fn via_candidates(&self, w: WireId, ka: usize, kb: usize, need_r: f64, at: Option<usize>) -> Vec<(usize, Vec2)> {
        let (st, pr) = (self.st, &self.b.proj);
        let wi = &st.wires[w];
        let mut c: Vec<(bool, usize, bool, f64, usize, Vec2)> = Vec::new();
        for k in ka..=kb {
            let t = wi.tris[k];
            if pr.tri_out[t] || !pr.tri_obs[t].is_empty() {
                continue;
            }
            let others = st.tri_trav[t].iter().filter(|&&(o, _)| o != w).count();
            let [a, b, cc] = pr.tris[t].map(|v| pr.pos[v]);
            let inr = pr.inradius(t);
            for p in super::super::pack::tri_site_points(a, b, cc) {
                c.push((Some(k) != at, others, inr < need_r, -inr, k, p));
            }
        }
        c.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)).then(x.3.total_cmp(&y.3)).then(x.4.cmp(&y.4)));
        c.into_iter().map(|x| (x.4, x.5)).collect()
    }

    /// Via sites on the nominal chord of wire `w` in traversal `k` (from its packed crossing of
    /// the edge it enters by to the one it leaves by, or its terminal; turn corners included),
    /// its two ends first: where the packing gave the via its room (the disc items of
    /// [`layer_items`]). Empty when the passes have no packed position yet. O(turns).
    pub(super) fn chord_sites(&self, w: WireId, k: usize) -> Vec<(usize, Vec2)> {
        let (st, pr) = (self.st, &self.b.proj);
        let wi = &st.wires[w];
        let n = wi.passes.len();
        let nom = |j: usize| self.iv.nom.get(wi.passes[j]).copied().filter(|f| f.is_finite());
        let entry = if k == 0 {
            Some(pr.pos[wi.a])
        } else {
            nom(k - 1).map(|f| self.portal(w, k - 1, f, f).0)
        };
        let exit = if k >= n { Some(pr.pos[wi.b]) } else { nom(k).map(|f| self.portal(w, k, f, f).0) };
        let (Some(a), Some(b)) = (entry, exit) else { return Vec::new() };
        let mut pl = vec![a];
        pl.extend(wi.turns.iter().filter(|x| x.0 == k).map(|x| pr.pos[x.1]));
        pl.push(b);
        let total: f64 = pl.windows(2).map(|x| (x[1] - x[0]).len()).sum();
        if total < 1.0 {
            return vec![(k, a)];
        }
        let at = |f: f64| {
            let mut d = f * total;
            for x in pl.windows(2) {
                let l = (x[1] - x[0]).len();
                if d <= l {
                    return x[0] + (x[1] - x[0]) * (d / l.max(1e-9));
                }
                d -= l;
            }
            *pl.last().expect("chord")
        };
        // A junction of the wire in this traversal first (D6b): a via there is the tee itself
        // (its arms meet on both layers, Polubasov 2001 §5 p. 9: the via leaves the branch point
        // for an arm only when the point cannot hold it). Then the packed crossings themselves:
        // there the packing kept the disc off the edge's end obstacles and its neighbours on that
        // edge.
        let turns = wi.turns.iter().filter(|x| x.0 == k).map(|x| (k, pr.pos[x.1]));
        turns.chain([1.0, 0.0, 0.5, 0.75, 0.25, 0.9, 0.1].iter().map(|&f| (k, at(f)))).collect()
    }

    /// Least slack (nm) the packing leaves on the passage-layers next to a via of wire `w` in
    /// traversal `k` (the edges of its passes `k - 1` and `k`, every layer); infinite when none.
    pub fn via_slack(&self, w: WireId, k: usize) -> f64 {
        let ps = &self.st.wires[w].passes;
        let nl = self.b.proj.n_layers;
        [k.checked_sub(1), Some(k)]
            .into_iter()
            .flatten()
            .filter(|&j| j < ps.len())
            .flat_map(|j| {
                let e = self.st.passes[ps[j]].edge;
                (0..nl).map(move |l| e * nl + l)
            })
            .map(|i| self.spare[i])
            .fold(f64::INFINITY, f64::min)
    }

    /// The packed (nominal) chord of wire `o` in its traversal `k`: from its crossing of the
    /// edge it enters by (or its terminal) to the one it leaves by. `None` before packing.
    pub(super) fn nom_chord(&self, o: WireId, k: usize) -> Option<(Vec2, Vec2)> {
        let (st, pr) = (self.st, &self.b.proj);
        let oi = &st.wires[o];
        let n = oi.passes.len();
        let nom = |j: usize| self.iv.nom.get(oi.passes[j]).copied().filter(|f| f.is_finite());
        let a = if k == 0 { Some(pr.pos[oi.a]) } else { nom(k - 1).map(|f| self.portal(o, k - 1, f, f).0) }?;
        let b = if k >= n { Some(pr.pos[oi.b]) } else { nom(k).map(|f| self.portal(o, k, f, f).0) }?;
        Some((a, b))
    }

    /// Free room (nm) around a via `sz` at `p` in traversal `k` of wire `w`: the least gap past
    /// the rules to the copper indexed so far ([`Drawer::point_room`]) and to the packed chords of
    /// the other nets' wires through that triangle ([`Drawer::chord_room`], the via as its reach
    /// disc). O(objects nearby + traversals of the triangle).
    pub fn via_room(&self, w: WireId, k: usize, p: Vec2, sz: ViaSize) -> f64 {
        let net = self.st.wires[w].net;
        self.point_room(p, sz, net).min(self.chord_room(w, k, p, 2.0 * crate::vias::via_reach(&self.model.rules, net, sz), false))
    }

    /// The part of [`Drawer::via_room`] the packed chords of the other nets' wires through the
    /// via's triangle leave; `undrawn`: only of wires not drawn yet (r8: a forced via's planned
    /// room, its deficits against drawn copper being in its violations). plan-via-overlap
    /// (reserve planned room): also the chords of the wires not drawn yet through the triangles
    /// sharing a vertex with it, so a site moved off the wire's own path does not take the room of
    /// a corridor that runs beside its triangle (qm R_EXT's via relocated onto ADV_HPD's corridor,
    /// HPD then necked into the via). O(traversals of the triangle's vertex star).
    pub fn chord_room(&self, w: WireId, k: usize, p: Vec2, d: f64, undrawn: bool) -> f64 {
        let (st, pr) = (self.st, &self.b.proj);
        let wi = &st.wires[w];
        let mut room = f64::INFINITY;
        let t = wi.tris[k];
        let mut star: Vec<TriId> = pr.tris[t].iter().flat_map(|&v| pr.vert_tris[v].iter().copied()).filter(|&u| u != t).collect();
        star.sort_unstable();
        star.dedup();
        let trav = st.tri_trav[t].iter().map(|&x| (x, false)).chain(star.iter().flat_map(|&u| st.tri_trav[u].iter().map(|&x| (x, true))));
        for ((o, ok), ring) in trav {
            let oi = &st.wires[o];
            if o == w || !oi.alive || oi.net == wi.net || ((undrawn || ring) && self.drawn_once[o]) {
                continue;
            }
            if let Some((a, b)) = self.nom_chord(o, ok) {
                room = room.min(seg_dist(p, a, b) - 0.5 * oi.w - 0.5 * d - oi.s.max(wi.s));
            }
        }
        room
    }

    /// The plan's (taut) chord of wire `o` in its traversal `k`: its taut crossing of the edge it
    /// enters by (or its terminal), the turn corners there, its taut crossing of the edge it
    /// leaves by (or its terminal). O(turns) after the cached taut path.
    pub fn taut_chord(&self, o: WireId, k: usize) -> Vec<Vec2> {
        let (st, pr) = (self.st, &self.b.proj);
        let oi = &st.wires[o];
        let n = oi.passes.len();
        let t = self.packer.taut(st, o);
        let at = |j: usize| t.at.get(j).copied();
        let a = if k == 0 { Some(pr.pos[oi.a]) } else { at(k - 1) };
        let b = if k >= n { Some(pr.pos[oi.b]) } else { at(k) };
        let (Some(a), Some(b)) = (a, b) else { return Vec::new() };
        let mut pl = vec![a];
        pl.extend(oi.turns.iter().filter(|x| x.0 == k).map(|x| pr.pos[x.1]));
        pl.push(b);
        pl
    }

    /// Via sites on wire `w`'s own taut chord in traversal `k` (where the plan's path runs, so
    /// the crossings with the other wires keep the plan's order along it): its middle first,
    /// then towards both ends. O(turns).
    pub(super) fn taut_sites(&self, w: WireId, k: usize) -> Vec<(usize, Vec2)> {
        let pl = self.taut_chord(w, k);
        let total: f64 = pl.windows(2).map(|x| (x[1] - x[0]).len()).sum();
        if pl.len() < 2 || total < 1.0 {
            return Vec::new();
        }
        let at = |f: f64| {
            let mut d = f * total;
            for x in pl.windows(2) {
                let l = (x[1] - x[0]).len();
                if d <= l {
                    return x[0] + (x[1] - x[0]) * (d / l.max(1e-9));
                }
                d -= l;
            }
            *pl.last().expect("chord")
        };
        [0.5, 0.375, 0.625, 0.25, 0.75, 0.125, 0.875].iter().map(|&f| (k, at(f))).collect()
    }

    /// P6: price of a via of wire `w` (reach diameter `d`, [`crate::vias::via_reach`] x 2: the
    /// disc or the drill's hole clearance, whichever reaches further) at `p` for the room the plan keeps for the
    /// other nets' wires not drawn yet through the triangles of its interval `k0..=k1`: per such
    /// wire, the depth by which the via disc plus the clearance reaches into the corridor of the
    /// wire's planned path (its taut chord and its packed nominal chord there; half its width
    /// plus the clearance either side), priced like the
    /// octilinear `planned_room` factor, `room x pitch x (x + x^2)` with `x = depth / pitch` and
    /// `pitch = width + clearance`: graded, no wall; 0 when the via keeps every planned corridor
    /// free. Earlier-drawn copper keeps the room the plan gives later wires (Dayan & Dai 1991,
    /// UCSC-CRL-91-40 §6 p. 6: for each net the other nets act as obstacles on its movable
    /// points, vias included §7; §8 p. 6: a non-linear force function bounds a quantity without
    /// a hard limit). O(traversals of the interval's triangles x turns).
    pub fn via_plan_price(&self, w: WireId, k0: usize, k1: usize, p: Vec2, d: f64) -> f64 {
        let wi = &self.st.wires[w];
        let tris: Vec<TriId> = (k0..=k1.min(wi.tris.len().saturating_sub(1))).map(|k| wi.tris[k]).collect();
        self.via_plan_price_in(w, &tris, p, d)
    }

    pub(super) fn via_plan_price_in(&self, w: WireId, tris: &[TriId], p: Vec2, d: f64) -> f64 {
        let room = self.octi.room;
        if room <= 0.0 {
            return 0.0;
        }
        let st = self.st;
        let wi = &st.wires[w];
        let mut seen: Vec<(WireId, usize)> = Vec::new();
        // every traversal at its depth: `pitch x (x + x^2)`, `x = depth / pitch`
        let mut parts: Vec<f64> = Vec::new();
        for &t in tris {
            for &(o, ok) in &st.tri_trav[t] {
                let oi = &st.wires[o];
                if o == w || !oi.alive || oi.net == wi.net || self.drawn_once[o] || seen.contains(&(o, ok)) {
                    continue;
                }
                seen.push((o, ok));
                // Both views of where the plan puts the wire: its taut chord (where the drawing
                // pulls it) and its packed nominal chord (the side test's and the via walls').
                let nom = self.plan_chord(o, ok);
                let taut = self.taut_chord(o, ok);
                let Some(dist) = taut.windows(2).chain(nom.windows(2)).map(|x| seg_dist(p, x[0], x[1])).reduce(f64::min) else { continue };
                let s = oi.s.max(wi.s);
                let pitch = (oi.w + s).max(1.0);
                let depth = 0.5 * d + s + 0.5 * oi.w - dist;
                if depth > 0.0 {
                    if crate::dbg::on("TOPO_VIAPLANDBG") {
                        eprintln!("VIAPLANP wire {w} at ({:.3},{:.3}) other {o} net {} ok {ok} dist {:.3} depth {:.3} pitch {:.3}", p.x / 1e6, -p.y / 1e6, oi.net, dist / 1e6, depth / 1e6, pitch / 1e6);
                    }
                    let x = depth / pitch;
                    parts.push(pitch * graded(x));
                }
            }
        }
        room * parts.iter().sum::<f64>()
    }

    /// P6: price of the room a via pair keeps for the wires the plan crosses between its two
    /// vias. With the wire's previous via at `prev` (traversal, centre, size), a via of size
    /// `sz` at `p` in traversal `k` leaves the wires of `xs` that cross the wire in traversals
    /// `prev.k..=k` (and are not drawn yet) the gap between the two discs; they need the reach of
    /// each via ([`crate::vias::via_reach`], 5.4 task 1), their widths and a clearance either side. Short of that by `depth`, the price is
    /// `room x pitch x (x + x^2)` with `x = depth / pitch` and `pitch` the widths plus clearances
    /// of those wires: graded, no wall, like [`Drawer::via_plan_price`]. 0 without a previous via
    /// or a wire crossing between. O(crossings).
    pub(super) fn via_pair_price(&self, w: WireId, prev: Option<(usize, Vec2, ViaSize)>, xs: &[(usize, WireId)], k: usize, p: Vec2, sz: ViaSize) -> f64 {
        let Some((k0, q, sq)) = prev else { return 0.0 };
        let wi = &self.st.wires[w];
        let (lo, hi) = (k0.min(k), k0.max(k));
        let mut seen: Vec<WireId> = Vec::new();
        let mut pitch = 0.0;
        for &(xk, o) in xs {
            if xk < lo || xk > hi || self.drawn_once[o] || seen.contains(&o) {
                continue;
            }
            if self.site_slack > 0.0 && !self.taut_between(o, q, p) {
                continue;
            }
            seen.push(o);
            let oi = &self.st.wires[o];
            pitch += oi.w + oi.s.max(wi.s);
        }
        if pitch <= 0.0 {
            return 0.0;
        }
        // Each via as its reach (5.4 task 1: the hole clearance of a small via's drill reaches
        // past its disc's clearance), then the crossing wires and their clearances.
        let r = &self.model.rules;
        let need = crate::vias::via_reach(r, wi.net, sq) + crate::vias::via_reach(r, wi.net, sz) + wi.s + pitch;
        let depth = need - (p - q).len();
        if depth <= 0.0 {
            return 0.0;
        }
        let x = depth / pitch;
        self.octi.room * pitch * graded(x)
    }

    /// M3 slack: wire `o`'s planned (taut) track crosses the segment `q`-`p` (between two vias of
    /// one wire). O(passes).
    pub(super) fn taut_between(&self, o: WireId, q: Vec2, p: Vec2) -> bool {
        let (st, pr) = (self.st, &self.b.proj);
        let oi = &st.wires[o];
        let t = self.packer.taut(st, o);
        let pts: Vec<Vec2> = std::iter::once(pr.pos[oi.a]).chain(t.at.iter().copied()).chain(std::iter::once(pr.pos[oi.b])).collect();
        pts.windows(2).any(|x| super::super::viaopt::seg_seg(x[0], x[1], q, p) <= 0.0)
    }

    /// Free room (nm) a via `sz` of `net` at `p` leaves past every rule to the copper and drills
    /// indexed so far (static board and committed items, any layer); the part of
    /// [`Drawer::via_room`] that needs no wire (D6a, plane stub vias). CB-2 (via-room-one,
    /// docs/dev/design/via-room.md "Static room"): one measure with the plan. The via is its reach disc
    /// ([`crate::vias::via_reach`]: copper clearance or its drill's hole clearance, whichever
    /// reaches further); the board's obstacles, drills, edge and via keepouts are the plan's own
    /// term ([`super::super::pack::static_free`]: clearance regions, the polygon's sagitta, hole_to_hole
    /// to every drill, own net included); a via placed here keeps [`crate::vias::via_via_need`]
    /// (hole_to_hole to an own-net via too); other copper the larger clearance.
    /// shortcut: drawn copper reads no clearance regions (the checker does), upgrade when a
    /// region-bound drawn-copper case shows in DRC. O(objects nearby + keepouts + holes + outline).
    pub fn point_room(&self, p: Vec2, sz: ViaSize, net: i32) -> f64 {
        use super::super::pack::{static_free, Nb};
        let (r, pr) = (&self.model.rules, &self.b.proj);
        let rv = crate::vias::via_reach(r, net, sz);
        let own = r.clearance_of(net) as f64;
        // the drill's hole_to_hole reach past the reach radius (the packer's `via_hole_k`)
        let hk = crate::vias::via_hole_need(r, sz, 0.0) - rv;
        let fixed = std::iter::once(Nb::Edge).chain((0..pr.holes.len()).map(Nb::Hole)).chain((0..pr.no_via.len()).map(Nb::NoVia));
        let mut room = fixed.map(|nb| static_free(pr, p, nb, own, hk, rv) - rv).fold(f64::INFINITY, f64::min);
        let n_obs = pr.obstacles.len();
        let mut ids = self.grid.query(bbox_of(&[p]).grow(2.0e6 + 2.0 * rv));
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let e = &self.ents[id];
            if !e.live {
                continue;
            }
            if id < n_obs {
                if pr.via_foreign(&pr.obstacles[id], net) {
                    room = room.min(static_free(pr, p, Nb::Obs(id), own, hk, rv) - rv);
                }
                continue;
            }
            // the board edge is the plan's term above
            if matches!(e.core, Core::Seg(..)) && e.net.is_none() && e.fixed {
                continue;
            }
            let dist = match &e.core {
                Core::Poly(q) => poly_dist(p, q),
                Core::Seg(a, b) => seg_dist(p, *a, *b),
                Core::Pt(q) => (p - *q).len(),
            };
            if e.drill > 0.0 {
                // a via placed here: KiCad's via rules, hole_to_hole to an own-net one too
                let other = ViaSize { d: (2.0 * e.grow).round() as i64, drill: e.drill.round() as i64 };
                room = room.min(dist - crate::vias::via_via_need(r, net, sz, e.net.unwrap_or(0), other, 0.0));
                continue;
            }
            if e.net == Some(net) {
                continue;
            }
            let need = if e.fixed { e.clear } else { e.clear.max(own) };
            room = room.min(dist - e.grow - rv - need);
        }
        room
    }

    /// Place the vias of wire `w` (ids of the indexed items in `ids`), or the reason it cannot be.
    /// DR-7: one rung per site source, in this order: the lead via of a continued dangling end
    /// ([`Drawer::via_lead`]), the plan's site ([`Drawer::via_planned`]), the search over the sizes
    /// ([`Drawer::via_search`]), the legal site out of the plan's class, then in force mode the forced
    /// site ([`Drawer::via_fallback`]); none of them: the error.
    pub fn place_vias(&mut self, w: WireId, plan: &Plan, ids: &mut Vec<usize>) -> Result<Vec<(usize, Vec2, ViaSize)>, String> {
        let net = self.st.wires[w].net;
        let sizes = via_sizes(&self.model.rules, net, self.opts);
        // r8: never drop's forced via may take the sizes that do not carry, priced ([`carry_price`])
        let all_sizes = sizes.clone();
        // draw-loss-shorts r5 (power via rule, lead 2026-11-27): with the room-driven size choice
        // a smaller via keeps `pi x drill >= the trace width` (the net class via stays first).
        let sizes = if self.opts.via_size_room || self.opts.via_search_room { carrying_sizes(&sizes, self.st.wires[w].w) } else { sizes };
        let class_d = sizes[0].d as f64;
        // a new placement of the wire: its earlier shrink reasons go (a kept via keeps its own)
        let old: Vec<(WireId, usize)> = self.shrink_why.range((w, 0)..(w + 1, 0)).map(|(k, _)| *k).filter(|k| !self.kept_vias.contains_key(k)).collect();
        for k in old {
            self.shrink_why.remove(&k);
        }
        let mut out: Vec<(usize, Vec2, ViaSize)> = Vec::new();
        // P6: the other nets' wires the plan crosses this wire with (their traversal here), for
        // the room a via pair keeps between its two vias.
        let xs: Vec<(usize, WireId)> = if self.octi.room > 0.0 {
            self.st.crossings(w).iter().filter(|x| self.st.wires[x.other].net != net).map(|x| (x.k, x.other)).collect()
        } else {
            Vec::new()
        };
        // The plan's crossings of this wire, per traversal and layer: a via site's reach may go
        // over a drawn track only where the plan crosses it ([`Drawer::via_reach`]).
        let crossed = self.class_crossings(w);
        self.lead_via.remove(&(w, 0));
        self.lead_via.remove(&(w, 1));
        let cx = ViaCx { net, sizes, all_sizes, class_d, xs, crossed };
        for (i, &(ka, kb)) in plan.vias.iter().enumerate() {
            // keep-legal-vias: a via its failed drawing kept at the plan's site stays as it is
            if let Some((k, p, sz, id)) = self.kept_vias.remove(&(w, i)) {
                ids.push(id);
                out.push((k, p, sz));
                continue;
            }
            let ka = out.last().map_or(ka, |l| ka.max(l.0));
            if self.via_lead(w, plan, i, ka, ids, &mut out) {
                continue;
            }
            let missed = match self.via_planned(&cx, w, plan, i, (ka, kb), ids, &mut out) {
                ControlFlow::Break(()) => continue,
                ControlFlow::Continue(missed) => missed,
            };
            let oob = match self.via_search(&cx, w, plan, i, (ka, kb), missed, ids, &mut out) {
                ControlFlow::Break(()) => continue,
                ControlFlow::Continue(oob) => oob,
            };
            if self.via_fallback(&cx, w, plan, i, (ka, kb), oob, ids, &mut out) {
                continue;
            }
            self.via_none_dbg(&cx, w, (ka, kb));
            return Err(format!("via {} of {}: no site in its interval (no free disc for a via)", i + 1, plan.vias.len()));
        }
        Ok(out)
    }

    /// keep-legal-vias: wire `w`'s drawing failed; of its placed `vias` (handles `ids`, one per via)
    /// those phase 1 put at the plan's site stay in the copper for never drop (the plan owns the
    /// via point); returns the handles of the others, which go with the failed drawing.
    pub(in crate::topo) fn keep_plan_vias(&mut self, w: WireId, vias: &[(usize, Vec2, ViaSize)], ids: &[usize]) -> Vec<usize> {
        let mut gone = Vec::new();
        for (i, (&(k, p, sz), &id)) in vias.iter().zip(ids).enumerate() {
            if self.via_why.get(&(w, i)).is_some_and(|v| v["rung"] == "planned") {
                self.kept_vias.insert((w, i), (k, p, sz, id));
            } else {
                gone.push(id);
            }
        }
        gone
    }

    /// keep-legal-vias: the vias wire `w` kept leave the copper (it is not drawn after all).
    pub(in crate::topo) fn release_kept(&mut self, w: WireId) {
        let ks: Vec<(WireId, usize)> = self.kept_vias.range((w, 0)..(w + 1, 0)).map(|(k, _)| *k).collect();
        for k in ks {
            if let Some((.., id)) = self.kept_vias.remove(&k) {
                self.uncommit(id);
            }
        }
    }

    /// DR-7: via `i` of wire `w` at `(k, p, sz)` (traversal, centre, size), between the plan's layers
    /// `i` and `i + 1`: indexed, marked, recorded in `ids` and `out`, with why it is smaller than the
    /// net class via (`why`, reported per net); `origin`: the rung that placed it (`TOPO_VIAFINAL`). O(log n).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn commit_via(&mut self, w: WireId, plan: &Plan, i: usize, (k, p, sz): (usize, Vec2, ViaSize), origin: &str, why: Option<&'static str>, ids: &mut Vec<usize>, out: &mut Vec<(usize, Vec2, ViaSize)>) {
        let id = self.commit(&via_item(self.st.wires[w].net, p, sz, Some(w)));
        // copper-trace: the rung, the planned site (and how far from it) and why it was refused
        let planned = self.via_site.get(&(w, i)).map(|s| s.1);
        let mut why_v = serde_json::json!({"rung": origin, "k": k, "d_mm": sz.d as f64 / 1e6, "layers": [plan.layers[i], plan.layers[i + 1]], "planned_site": planned.map(super::super::trace::pt), "off_planned_mm": planned.map(|q| ((q - p).len() / 1e3).round() / 1e3)});
        if let Some(m) = self.via_miss.remove(&(w, i)) {
            why_v["planned_refused"] = serde_json::Value::from(m);
        }
        if let Some(sw) = why {
            why_v["smaller_than_class"] = serde_json::Value::from(sw);
        }
        self.via_why.insert((w, out.len()), why_v);
        self.via_marks.push((w, k, p, plan.layers[i], plan.layers[i + 1], id));
        self.via_place_dbg(w, i, p, sz, origin);
        ids.push(id);
        out.push((k, p, sz));
        if let Some(why) = why {
            self.shrink_why.insert((w, out.len() - 1), why);
        }
    }

    /// DR-7 rung 1. exist-term r4/r5: the plan changes layer at a continued dangling end's lead end: the
    /// via at the lead's via end, the size that end was found for (net class first,
    /// `vias::lead_via_sizes`; it fits there against the static copper, the checks below
    /// judge the copper drawn so far). Refused: the plan's site / search / force below.
    /// True: placed. O(checker query).
    pub(super) fn via_lead(&mut self, w: WireId, plan: &Plan, i: usize, ka: usize, ids: &mut Vec<usize>, out: &mut Vec<(usize, Vec2, ViaSize)>) -> bool {
        let net = self.st.wires[w].net;
        if let Some((end, (ve, sz))) = self.lead_via_site(w, i, ka, plan) {
            let item = via_item(net, ve, sz, Some(w));
            let k = if end == 0 { 0 } else { self.st.wires[w].passes.len() };
            if self.via_side_ok(w, k, ve, plan.layers[i], plan.layers[i + 1]) && self.check_ok(&item) && self.via_hole_ok(ve, sz, net) && self.via_own_pad_ok(ve, sz, net) && self.pair_via_ok(w, ve, sz, net) {
                self.commit_via(w, plan, i, (k, ve, sz), "lead", None, ids, out);
                self.lead_via.insert((w, end), ve);
                self.stats.planned_sites += 1;
                return true;
            }
        }
        false
    }

    /// DR-7 rung 2 (5.4): via `i` of wire `w` at the plan's site, as it is, when every rule holds
    /// there; else `Continue` with the site the search starts next to (P6 (d); `None`: no planned
    /// site, or one the relocation marked tight). O(sizes x checker query).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn via_planned(&mut self, cx: &ViaCx, w: WireId, plan: &Plan, i: usize, (ka, kb): (usize, usize), ids: &mut Vec<usize>, out: &mut Vec<(usize, Vec2, ViaSize)>) -> ControlFlow<(), Option<Vec2>> {
        let (net, sizes, xs, class_d) = (cx.net, &cx.sizes, &cx.xs, cx.class_d);
        let Some(&(k, p)) = self.via_site.get(&(w, i)).filter(|s| (ka..=kb.max(ka)).contains(&s.0)) else { return ControlFlow::Continue(None) };
        // draw-loss-shorts r2 (reserve planned room): of the sizes that keep every rule at
        // the plan's site, the first that also keeps the planned corridors of the wires not
        // drawn yet ([`Drawer::via_plan_price`] 0); where none does, the one that takes the
        // least of them (ties: the larger). Before, the first legal size against the
        // copper drawn so far: a net class via that fits only because its neighbour is not
        // drawn yet took that neighbour's room (esp +3V3 next to IO9_BOOT: IO9_BOOT then
        // forced across the +3V3 trace).
        let room_size = self.opts.via_size_room && sizes.len() > 1;
        let mut pick: Option<(f64, ViaSize, Item)> = None;
        for &sz in sizes {
            let item = via_item(net, p, sz, Some(w));
            // The side test on the drawing's nominal chords, or on the plan's taut
            // geometry the relocation balanced the via on (the drawing's checker then
            // judges the partners). M6 (user 2026-11-18) removed P6 a's partner move
            // (`follow_vias`), which led a wire crossing a via wire's part back to the side
            // the plan gave it (Polubasov 2001, printed p. 4). Its effect depends on the
            // plan: on esp-rust-board (seed 0, new net numbering) the forced USB_D- then runs
            // across IO21_TX on B.Cu next to its own via: 14 shorts, +43 DRC. In other plans
            // it is -12 or 0. The real fix is ERBS sheets with the placed vias, or the plan
            // itself (TopoR-way plan), not a drawing stand-in.
            let (la, lb) = (plan.layers[i], plan.layers[i + 1]);
            let taut_ok = || !self.via_site_tight.contains(&(w, i)) && self.via_side_ok_taut(w, k, p, la, lb);
            // P6 (d): with the previous via as drawn (the plan's site of that one may not
            // have been free), the pair still leaves the wires that cross between them
            // their room ([`Drawer::via_pair_price`] 0); else the search prices the site.
            let pair_ok = || self.via_pair_price(w, out.last().copied(), xs, k, p, sz) <= 0.0;
            if (self.via_side_ok(w, k, p, la, lb) || taut_ok()) && pair_ok() && self.check_ok(&item) && self.via_hole_ok(p, sz, net) && self.via_own_pad_ok(p, sz, net) && self.pair_via_ok(w, p, sz, net) {
                let pp = if room_size { self.via_plan_price(w, ka, kb.max(ka), p, 2.0 * crate::vias::via_reach(&self.model.rules, net, sz)) } else { 0.0 };
                // r5: a smaller size pays its shrink (graded; the class via pays 0), so it
                // wins only by the planned room it gives back.
                let price = pp + if room_size { via_shrink_price(self.opts.via_shrink_price, self.octi.room, class_d, sz.d as f64) } else { 0.0 };
                if room_size_better(pick.as_ref().map(|b| b.0), price) {
                    pick = Some((price, sz, item));
                }
                if pp <= 0.0 {
                    // every smaller size pays more shrink and takes no less room
                    break;
                }
            }
        }
        if let Some((_, sz, _)) = pick {
            // r5: why the via is smaller than the class via (reported per net), judged
            // before it is committed (its own drill would refuse the class via there)
            let why = (sz != sizes[0]).then(|| if self.check_ok(&via_item(net, p, sizes[0], Some(w))) && self.via_hole_ok(p, sizes[0], net) { SHRINK_ROOM } else { SHRINK_NO_SITE });
            self.commit_via(w, plan, i, (k, p, sz), "planned", why, ids, out);
            self.stats.planned_sites += 1;
            self.pair_via_dbg(w, i, "planned", p, sz, 0);
            return ControlFlow::Break(());
        }
        self.stats.planned_sites_missed += 1;
        let miss = self.via_miss_why(cx, w, plan, i, (k, p), out.last().copied());
        self.via_miss.insert((w, i), miss);
        self.via_miss_dbg(cx, w, plan, i, (k, p), out.last().copied());
        // A site the relocation marked tight (no legal room on the plan's geometry,
        // planned_crossing_window: the taut crossing lies outside the via window) tells
        // nothing about where the next-best site is: the search runs as without a plan.
        ControlFlow::Continue((!self.via_site_tight.contains(&(w, i))).then_some(p))
    }

    /// copper-trace: the first test that refused the planned site `(k, p)` of via `i` (net class
    /// size), as text: wrong side, the pair room, what the clearance check hit, the hole, the own
    /// pad, the pair via. Read-only. O(checker query).
    pub(super) fn via_miss_why(&self, cx: &ViaCx, w: WireId, plan: &Plan, i: usize, (k, p): (usize, Vec2), prev: Option<(usize, Vec2, ViaSize)>) -> String {
        let (net, sz) = (cx.net, cx.sizes[0]);
        let (la, lb) = (plan.layers[i], plan.layers[i + 1]);
        if self.via_site_tight.contains(&(w, i)) {
            return "the via relocation marked the planned site tight (no legal room on the plan's geometry)".into();
        }
        if !self.via_side_ok(w, k, p, la, lb) && !self.via_side_ok_taut(w, k, p, la, lb) {
            return "wrong side: the drawn chords put a planned crossing on the other side of the via".into();
        }
        let pp = self.via_pair_price(w, prev, &cx.xs, k, p, sz);
        if pp > 0.0 {
            return format!("via pair: the wires crossing between this via and the previous one lose room (price {:.3} mm)", pp / 1e6);
        }
        let item = via_item(net, p, sz, Some(w));
        let rep = self.checker.check_against(&self.idx, std::slice::from_ref(&item), &[]);
        if let Some(v) = rep.violations.first() {
            return format!("clearance: {} at gap {:.3} mm < {:.3} mm", v.against, v.gap as f64 / 1e6, v.required as f64 / 1e6);
        }
        if !self.via_hole_ok(p, sz, net) {
            return "hole rule (hole to hole / hole clearance)".into();
        }
        if !self.via_own_pad_ok(p, sz, net) {
            return "own pad (the via would dip partly into a pad of its net)".into();
        }
        if !self.pair_via_ok(w, p, sz, net) {
            return "diff pair via rule".into();
        }
        "every size refused (a smaller size broke a rule the class size keeps)".into()
    }

    /// `TOPO_VIADBG` diagnosis only: which test refused the planned site `(k, p)` of via `i` (first size).
    pub(super) fn via_miss_dbg(&self, cx: &ViaCx, w: WireId, plan: &Plan, i: usize, (k, p): (usize, Vec2), prev: Option<(usize, Vec2, ViaSize)>) {
        let (net, sizes, xs) = (cx.net, &cx.sizes, &cx.xs);
        if crate::dbg::on("TOPO_VIADBG") {
            // Diagnosis only: which test refused the planned site (first size).
            let sz = sizes[0];
            let item = via_item(net, p, sz, Some(w));
            let (la, lb) = (plan.layers[i], plan.layers[i + 1]);
            let rep = self.checker.check_against(&self.idx, std::slice::from_ref(&item), &[]);
            eprintln!(
                "VIAMISS wire {w} net {net} via {i} planned ({:.3},{:.3}) d {} side {} taut {} tight {} pair {} check {:?} hole {} own {} pairdisc {}",
                p.x / 1e6, -p.y / 1e6, sz.d,
                self.via_side_ok(w, k, p, la, lb), self.via_side_ok_taut(w, k, p, la, lb), self.via_site_tight.contains(&(w, i)),
                self.via_pair_price(w, prev, xs, k, p, sz),
                rep.violations.iter().take(3).map(|v| (v.against.clone(), v.gap, v.required)).collect::<Vec<_>>(),
                self.via_hole_ok(p, sz, net), self.via_own_pad_ok(p, sz, net), self.pair_via_ok(w, p, sz, net)
            );
        }
    }

    /// DR-7 rung 3: the search for via `i` of wire `w` over the sizes (net class first): of the valid
    /// sites in the first traversal that has one, the cheapest ([`Drawer::via_plan_price`], the
    /// pair price, the squeeze, the short prices); `missed`: the planned site that was not free
    /// (the search starts next to it). `Continue` with the cheapest legal site out of the plan's
    /// class, for [`Drawer::via_fallback`]. O(sizes x sites x checker query).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn via_search(&mut self, cx: &ViaCx, w: WireId, plan: &Plan, i: usize, (ka, kb): (usize, usize), missed: Option<Vec2>, ids: &mut Vec<usize>, out: &mut Vec<(usize, Vec2, ViaSize)>) -> ControlFlow<(), Option<OobSite>> {
        let (net, sizes, xs, crossed, class_d) = (cx.net, &cx.sizes, &cx.xs, &cx.crossed, cx.class_d);
        // The cheapest legal site out of the plan's class ([`Drawer::via_reach`]): taken only
        // when no site in the class exists at all.
        let mut oob: Option<OobSite> = None;
        // draw-loss-shorts r3 (`[drawing] via_search_room`): the cheapest site of a size whose
        // best site still takes another wire's planned room (room < 0), carried over the
        // smaller sizes: a legal one there wins by the short price ([`search_short_price`]).
        let search_room = self.opts.via_search_room;
        let mut carry: Option<(f64, f64, (usize, Vec2, ViaSize))> = None;
        // r5: the class size had a legal best site (it took planned room: carried on)
        let mut class_best_room = false;
        for (si, &sz) in sizes.iter().enumerate() {
            let need_r = crate::vias::via_need_copper(&self.model.rules, net, sz, 0.0, self.opts.margin_nm.max(0) as f64);
            let at = plan.at.get(i).copied().filter(|&k| (ka..=kb.max(ka)).contains(&k));
            let sites = self.search_sites(w, (ka, kb), sz, need_r, at, missed);
            // Of the valid sites (side test, clearance) in the first triangle that has one
            // (the planned one first: the plan fixed which crossings lie on which side of
            // the via, and its packing kept the disc's room there), the one that takes the
            // least of the room planned for the wires not drawn yet (P6,
            // [`Drawer::via_plan_price`], [`Drawer::via_pair_price`]) plus the same price on
            // free room short of one via diameter around it (the `via_squeeze` measure); at
            // the same price the one with the most free room. Measured: letting a cheaper site
            // in a later triangle win (with a crossing-order check) moved vias out of the
            // packed bus on qmtech (round 1: 49 -> 55 connections with violations); kept in
            // the first triangle it is 47.
            let mut best: Option<(f64, usize, Vec2)> = None;
            let mut best_price = f64::INFINITY;
            // copper-trace: the chosen site's price terms and the best rejected site (price, place)
            let mut best_terms = serde_json::Value::Null;
            let mut second: Option<(f64, Vec2)> = None;
            let dbg = crate::dbg::on("TOPO_VIADBG");
            let (mut n_side, mut n_check) = (0usize, 0usize);
            // In a traversal where the wire turns at a junction, only the junction itself:
            // elsewhere in it the via could stand on the wrong side of the tee (D6b).
            let turn_at = |k: usize| self.st.wires[w].turns.iter().find(|x| x.0 == k).map(|x| self.b.proj.pos[x.1]);
            for (k, p) in sites {
                // The first traversal with a legal site decides.
                if best.is_some_and(|b| b.1 != k) {
                    break;
                }
                if turn_at(k).is_some_and(|q| (q - p).len() > 1.0) {
                    continue;
                }
                if dbg {
                    self.via_rej_at_dbg(w, plan, i, (k, p, sz));
                }
                if !self.via_side_ok(w, k, p, plan.layers[i], plan.layers[i + 1]) {
                    n_side += usize::from(Some(k) == at);
                    if dbg && Some(k) == at && crate::dbg::on("TOPO_VIASIDE") {
                        eprintln!("VIASIDE wire {w} via {i} k {k} at ({:.3},{:.3}) la {} lb {} entry ({:.3},{:.3}) exit ({:.3},{:.3})", p.x / 1e6, -p.y / 1e6, plan.layers[i], plan.layers[i + 1], self.chord_pt(w, k).x / 1e6, -self.chord_pt(w, k).y / 1e6, self.chord_pt(w, k + 1).x / 1e6, -self.chord_pt(w, k + 1).y / 1e6);
                    }
                    continue;
                }
                let item = via_item(net, p, sz, Some(w));
                if dbg && Some(k) == at && !(self.check_ok(&item) && self.via_hole_ok(p, sz, net) && self.via_own_pad_ok(p, sz, net)) {
                    n_check += 1;
                    if n_check <= 2 {
                        let rep = self.checker.check_against(&self.idx, std::slice::from_ref(&item), &[]);
                        eprintln!("VIAREJ wire {w} via {i} k {k} at ({:.3},{:.3}): {:?} hole {} own {}", p.x / 1e6, -p.y / 1e6, rep.violations.first().map(|v| (v.against.clone(), v.gap, v.required)), self.via_hole_ok(p, sz, net), self.via_own_pad_ok(p, sz, net));
                    }
                }
                if self.check_ok(&item) && self.via_hole_ok(p, sz, net) && self.via_own_pad_ok(p, sz, net) && self.pair_via_ok(w, p, sz, net) {
                    let room = self.via_room(w, k, p, sz);
                    // The room around the via is priced the same way (short of one via
                    // diameter of free room, the `via_squeeze` measure), so a site free of the
                    // planned corridors does not win when it squeezes the via against other
                    // copper; where nothing is planned this orders the sites by room as before.
                    let dv = (sz.d as f64).max(1.0);
                    let xq = (dv - room).max(0.0) / dv;
                    let squeeze = self.octi.room * dv * graded(xq);
                    // P6 (d): away from a planned site that was not free, graded.
                    let xm = missed.map_or(0.0, |p0| (p - p0).len() / dv);
                    let squeeze = squeeze + self.octi.room * dv * graded(xm);
                    // 5.4 task 1: the via as its reach disc (the hole rule included).
                    let dr = 2.0 * crate::vias::via_reach(&self.model.rules, net, sz);
                    let plan_p = self.via_plan_price(w, ka, kb.max(ka), p, dr);
                    let price = plan_p + self.via_pair_price(w, out.last().copied(), xs, k, p, sz) + squeeze;
                    // In the plan's class only; the reach's violations priced like the squeeze
                    // (one via diameter of squeeze per violation unit, graded).
                    let (in_class, reach, reach_short) = self.via_reach_short(w, k, p, plan.layers[i], plan.layers[i + 1], crossed);
                    // `[vias] reach_price` (default off): the reach's violations priced too.
                    let price = price + self.reach_cost(reach, self.octi.room * dv);
                    // r3 (`via_search_room`): a site taking another wire's planned room is a
                    // forced wire (its run then crosses or shorts the via): the short price,
                    // ramped in the room's deficit ([`search_short_price`]).
                    // r4 (`via_reach_short`): a reach over another net's drawn copper is the
                    // same short (one per site: the deeper of the two).
                    let (price, room_carry) = self.via_site_short(net, price, room, reach_short, dv);
                    // r5: a size smaller than the class via pays its shrink in the carry over
                    // the sizes (graded: the largest size that keeps the room wins).
                    let price = price + if search_room { via_shrink_price(self.opts.via_shrink_price, self.octi.room, class_d, sz.d as f64) } else { 0.0 };
                    if dbg {
                        eprintln!("VIACAND wire {w} via {i} k {k} at ({:.3},{:.3}) room {:.0} price {:.0} plan {plan_p:.0} squeeze {squeeze:.0} reach {reach:.2} reach_short {reach_short:.0} in class {in_class}", p.x / 1e6, -p.y / 1e6, room, price);
                    }
                    if !in_class {
                        if oob.as_ref().is_none_or(|o| price < o.0 - 1.0 || (price <= o.0 + 1.0 && room > o.1 + 1.0)) {
                            oob = Some((price, room, k, p, sz, reach_short));
                        }
                        continue;
                    }
                    // r4: the carry over the sizes reads a reach short like taken room.
                    let room = room_carry;
                    if best.is_none_or(|b| price < best_price - 1.0 || (price <= best_price + 1.0 && room > b.0 + 1.0)) {
                        if let Some(b) = best {
                            second = Some((best_price, b.2));
                        }
                        best = Some((room, k, p));
                        best_price = price;
                        best_terms = serde_json::json!({"price_mm": price / 1e6, "planned_room": plan_p / 1e6, "squeeze": squeeze / 1e6, "reach_short": reach_short / 1e6, "room_mm": room / 1e6});
                    } else if second.is_none_or(|s| price < s.0) {
                        second = Some((price, p));
                    }
                }
            }
            // r3 (`via_search_room`): a best site taking planned room waits for the smaller
            // sizes; the cheapest of the carried and this size's best is taken at the last.
            if si == 0 && best.is_some() {
                class_best_room = true;
            }
            let best = if search_room {
                let (take, keep) = search_size_pick(carry.take(), best.map(|(room, k, p)| (best_price, room, (k, p, sz))), si + 1 == sizes.len());
                carry = keep;
                take.map(|(_, room, (k, p, sz))| (room, k, p, sz))
            } else {
                best.map(|(room, k, p)| (room, k, p, sz))
            };
            if let Some((room, k, p, sz)) = best {
                if dbg {
                    for pad in self.model.pads.iter().filter(|pad| pad.net == net) {
                        for &l in &pad.layers {
                            let d = crate::geom::point_skeleton(p, &self.model.skeleton(pad, l));
                            if d < 0.5 * sz.d as f64 + 1e5 {
                                eprintln!("VIAOWN wire {w} via at ({:.3},{:.3}) pad {}.{} layer {l} d {d:.0} r {}", p.x / 1e6, -p.y / 1e6, pad.ref_, pad.number, sz.d / 2);
                            }
                        }
                    }
                    eprintln!("VIAPICK wire {w} net {net} via {i} ka {ka} kb {kb} planned {at:?} chosen k {k} at ({:.3},{:.3}) room {:.0} size {} (planned triangle: {n_side} wrong side, {n_check} rejected)", p.x / 1e6, -p.y / 1e6, room, sz.d);
                }
                // r5: a smaller size in the search: the class via's best site took planned
                // room (the carry), else the class via had no legal site
                let why = (sz != sizes[0]).then_some(if search_room && class_best_room { SHRINK_SEARCH_ROOM } else { SHRINK_NO_SITE });
                self.commit_via(w, plan, i, (k, p, sz), "searched", why, ids, out);
                if let Some(v) = self.via_why.get_mut(&(w, out.len() - 1)) {
                    v["chosen"] = best_terms.clone();
                    v["best_rejected"] = second.map_or(serde_json::Value::Null, |(pr, q)| serde_json::json!({"price_mm": pr / 1e6, "at": super::super::trace::pt(q), "lost": "higher price (first traversal with a legal site decides)"}));
                }
                self.stats.via_searched += 1;
                self.pair_via_dbg(w, i, if self.via_site.contains_key(&(w, i)) { "searched (planned site not free)" } else { "searched (no planned site)" }, p, sz, 0);
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(oob)
    }

    /// The search's candidate sites of via `i`'s interval `ka..=kb` (via of size `sz`, copper radius
    /// `need_r`, the plan's traversal `at`, the planned site `missed` that was not free), in the
    /// order the search tries them. O(interval).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn search_sites(&self, w: WireId, (ka, kb): (usize, usize), sz: ViaSize, need_r: f64, at: Option<usize>, missed: Option<Vec2>) -> Vec<(usize, Vec2)> {
        let net = self.st.wires[w].net;
        let mut sites = at.map_or(Vec::new(), |k| self.chord_sites(w, k));
        if let Some(k) = at {
            sites.extend(self.taut_sites(w, k));
        }
        sites.extend(self.via_candidates(w, ka, kb.max(ka), need_r, at));
        if self.opts.via_offset_sites {
            sites.extend(self.via_extra(w, ka, kb.max(ka), sz.d as f64, self.model.rules.clearance_of(net) as f64));
        }
        // P6 (d): a planned site that was not free: the next-best site is the nearest one
        // to it on the plan's taut path (the force balance put it there; the plan's
        // crossings keep their order along that path), so those come first, nearest
        // first, and the distance is priced (below). Polubasov 2001, printed p. 4.
        if let Some(p0) = missed {
            let mut near: Vec<(usize, Vec2)> = Vec::new();
            for k in ka..=kb.max(ka) {
                let pl = self.taut_chord(w, k);
                for x in pl.windows(2) {
                    near.extend((0..=16).map(|j| (k, x[0] + (x[1] - x[0]) * (j as f64 / 16.0))));
                }
            }
            near.sort_by(|a, b| (a.1 - p0).len2().total_cmp(&(b.1 - p0).len2()));
            near.extend(sites);
            sites = near;
        }
        // D7: a via pair keeps out of its pads' fan-out zone where a site farther away exists
        // (sites near the pads go last, in their order).
        if let Some(&keep) = self.pair_keep.get(&net) {
            let wi = &self.st.wires[w];
            let (ea, eb) = (self.b.proj.pos[wi.a], self.b.proj.pos[wi.b]);
            let near = |p: Vec2| (p - ea).len().min((p - eb).len()) < keep;
            let (far, close): (Vec<_>, Vec<_>) = sites.into_iter().partition(|&(_, p)| !near(p));
            sites = far.into_iter().chain(close).collect();
        }
        sites
    }

    /// `TOPO_VIADBG` RCA aid: `TOPO_VIAREJAT="x,y;x,y"` (KiCad mm): every test of the search's
    /// sites `(k, p)` of size `sz` within 0.06 mm of such a point, with the blocking item's net.
    pub(super) fn via_rej_at_dbg(&self, w: WireId, plan: &Plan, i: usize, (k, p, sz): (usize, Vec2, ViaSize)) {
        let net = self.st.wires[w].net;
        // RCA aid: TOPO_VIAREJAT="x,y;x,y" (KiCad mm): every test of the sites within
        // 0.06 mm of that point, with the blocking item's net.
        let pts: Vec<(f64, f64)> = crate::dbg::val("TOPO_VIAREJAT").unwrap_or_default().split(';').filter_map(|v| v.split_once(',').and_then(|(a, b)| Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?)))).collect();
        {
            if pts.iter().any(|&(qx, qy)| (p.x / 1e6 - qx).hypot(-p.y / 1e6 - qy) < 0.06) {
                let item = via_item(net, p, sz, Some(w));
                let rep = self.checker.check_against(&self.idx, std::slice::from_ref(&item), &[]);
                let who: Vec<_> = rep.violations.iter().take(3).map(|v| (v.against.clone(), v.against.strip_prefix("item:").and_then(|x| x.parse::<usize>().ok()).and_then(|id| self.idx.net_of(id)), v.gap, v.required)).collect();
                eprintln!("VIAREJAT wire {w} via {i} k {k} at ({:.3},{:.3}) side {} check {who:?} hole {} own {} pair {}", p.x / 1e6, -p.y / 1e6, self.via_side_ok(w, k, p, plan.layers[i], plan.layers[i + 1]), self.via_hole_ok(p, sz, net), self.via_own_pad_ok(p, sz, net), self.pair_via_ok(w, p, sz, net));
            }
        }
    }

    /// DR-7 rungs 4 and 5. No legal site in the plan's class: in force mode the cheapest site in the class with
    /// its violations (costly, not failed); with no site in the class at all, the cheapest
    /// legal one out of it (as before the class test), counted and reported.
    /// `oob`: the search's cheapest legal site out of the class. True: placed. O(sites x sizes x checker query).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn via_fallback(&mut self, cx: &ViaCx, w: WireId, plan: &Plan, i: usize, (ka, kb): (usize, usize), oob: Option<OobSite>, ids: &mut Vec<usize>, out: &mut Vec<(usize, Vec2, ViaSize)>) -> bool {
        let (net, sizes, all_sizes, crossed) = (cx.net, &cx.sizes, &cx.all_sizes, &cx.crossed);
        // r10: the trace's anchors either side of the via (the way out of the class, [`Drawer::way_depth`])
        let (st, bd) = (self.st, self.b);
        let pos = &bd.proj.pos;
        let wi = &st.wires[w];
        let prev = out.last().map_or(pos[wi.a], |x| x.1);
        let next = if i + 1 == plan.vias.len() { Some(pos[wi.b]) } else { self.via_site.get(&(w, i + 1)).map(|x| x.1) };
        let forced_in = if self.force { self.force_via(w, plan, i, ka, kb.max(ka), all_sizes, crossed, true, (prev, next)) } else { None };
        // draw-loss-shorts r7 (lead 2026-11-28, qm real MAX_SCLK x MAX_I2S0): a short costs more
        // than any clearance shortfall, the class test included: an in-class forced site that
        // shorts gives way to a legal site out of the class, else to the forced site of every
        // site where that has no short ([`class_short_gives_way`]).
        let (forced_in, short_in) = if forced_in.as_ref().is_some_and(|f| f.4[0] > 0.0) { (None, forced_in) } else { (forced_in, None) };
        // r9: the legal site out of the class pays its trace's way across the drawn track
        // that puts it out of the class ([`way_cross_short`]); it beats a shorting class site
        // only when that is the smaller short.
        let oob_wins = |o: &OobSite| short_in.as_ref().is_none_or(|s| class_short_gives_way(s.4, Some([way_cross_short(self.way_depth(w, o.2, o.3, plan.layers[i], plan.layers[i + 1], prev, next), wi.w), 0.0, 0.0])));
        if let (Some(o), Some(sh), true) = (oob.as_ref(), short_in.as_ref(), crate::dbg::on("TOPO_VIADBG")) {
            // r10 RCA (copper-neutral): the out-of-class site's chord reach vs its way from the anchors
            eprintln!("VIAWAY wire {w} via {i} oob ({:.3},{:.3}) reach_short {:.0} way {:.0} short_in {:?}", o.3.x / 1e6, -o.3.y / 1e6, o.5, self.way_depth(w, o.2, o.3, plan.layers[i], plan.layers[i + 1], prev, next), sh.4);
        }
        if forced_in.is_none() && oob.as_ref().is_some_and(oob_wins) {
            if let Some((_, room, k, p, sz, _)) = oob {
                if crate::dbg::on("TOPO_VIADBG") {
                    eprintln!("VIAPICK wire {w} net {net} via {i} out of class at ({:.3},{:.3}) room {room:.0} size {}", p.x / 1e6, -p.y / 1e6, sz.d);
                }
                self.commit_via(w, plan, i, (k, p, sz), "out_of_class", (sz != sizes[0]).then_some(SHRINK_NO_SITE), ids, out);
                self.stats.via_searched += 1;
                self.stats.via_out_of_class += 1;
                return true;
            }
        }
        if self.force {
            // Never drop (M-B1): the site with the least violation price.
            let any_site = forced_in.is_none();
            let pick = forced_in.or_else(|| {
                let any = self.force_via(w, plan, i, ka, kb.max(ka), all_sizes, crossed, false, (prev, next));
                match short_in {
                    Some(s) if !class_short_gives_way(s.4, any.as_ref().map(|a| a.4)) => Some(s),
                    _ => any,
                }
            });
            if let Some((k, p, sz, vs, _)) = pick {
                // A site forced over every site may be out of the class: counted like the legal one.
                let out_of_class = any_site && !self.via_in_class(w, k, p, plan.layers[i], plan.layers[i + 1], crossed);
                if out_of_class {
                    self.stats.via_out_of_class += 1;
                }
                let why = (sz != sizes[0]).then(|| if sizes.contains(&sz) { SHRINK_FORCED } else { SHRINK_NOT_CARRYING });
                self.commit_via(w, plan, i, (k, p, sz), "forced", why, ids, out);
                if let Some(v) = self.via_why.get_mut(&(w, out.len() - 1)) {
                    v["out_of_class"] = serde_json::Value::Bool(out_of_class);
                    v["forced_viol"] = serde_json::Value::Array(vs.iter().map(|x| serde_json::json!({"kind": x.kind, "against": x.against, "depth_mm": x.depth_nm / 1e6})).collect());
                }
                self.pair_via_dbg(w, i, if self.via_site.contains_key(&(w, i)) { "forced (planned site not free)" } else { "forced (no planned site)" }, p, sz, vs.len());
                let mut vs = vs;
                let base = ViolSrc { mech: "forced_via", cand: "via", run: i, w_nm: self.st.wires[w].w, w_min_nm: self.st.w_min(net, self.st.wires[w].w), ..ViolSrc::default() };
                self.tag_viols(&mut vs, &base);
                self.via_viol.entry(w).or_default().extend(vs);
                self.stats.via_forced += 1;
                return true;
            }
        }
        false
    }

    /// `TOPO_VIADBG` diagnosis only (D1 via stage): why via interval `ka..=kb` of wire `w` has no site.
    pub(super) fn via_none_dbg(&self, cx: &ViaCx, w: WireId, (ka, kb): (usize, usize)) {
        let (net, sizes) = (cx.net, &cx.sizes);
        if crate::dbg::on("TOPO_VIADBG") {
            let wi = &self.st.wires[w];
            let pr = &self.b.proj;
            let need_r = 0.5 * sizes[0].d as f64 + self.model.rules.clearance_of(net) as f64;
            let tr: Vec<(f64, bool, usize)> = (ka..=kb.max(ka)).map(|k| { let t = wi.tris[k]; (pr.inradius(t), pr.tri_out[t] || !pr.tri_obs[t].is_empty(), self.st.tri_trav[t].len()) }).collect();
            let best = tr.iter().filter(|x| !x.1).map(|x| x.0).fold(0.0, f64::max);
            // Report only (D1 via-stage diagnosis): would a via inside one of the wire's
            // own-net pads in the interval (via-in-pad, at the pad centre) be clean?
            let own: std::collections::BTreeSet<usize> = (ka..=kb.max(ka))
                .flat_map(|k| pr.tri_obs[wi.tris[k]].iter().copied())
                .filter(|&o| pr.obstacles[o].net == Some(net) && pr.obstacles[o].kind == super::super::state::ObsKind::Pad)
                .collect();
            let vip = own.iter().any(|&o| {
                let c = pr.obstacles[o].center;
                sizes.iter().any(|&sz| self.check_ok(&via_item(net, c, sz, Some(w))) && self.via_hole_ok(c, sz, net))
            });
            let blocked = tr.iter().filter(|x| !x.1 && x.0 >= need_r).count();
            let mid = pr.pos[pr.tris[wi.tris[(ka + kb.max(ka)) / 2]][0]];
            // Every candidate site of every size against the static board only (no
            // other via placed yet), and what rejects it there.
            let (mut n_sites, mut static_ok, mut hole_only, mut own_only) = (0usize, 0usize, 0usize, 0usize);
            let r = &self.model.rules;
            let hole_req = r.via_hole_clear() + self.opts.margin_nm;
            let copper_req = r.clearance_of(net) + self.opts.margin_nm;
            for &sz in sizes {
                let need = 0.5 * sz.d as f64 + r.clearance_of(net) as f64;
                let mut sites = self.via_candidates(w, ka, kb.max(ka), need, None);
                if self.opts.via_offset_sites {
                    sites.extend(self.via_extra(w, ka, kb.max(ka), sz.d as f64, r.clearance_of(net) as f64));
                }
                for (_, p) in sites {
                    n_sites += 1;
                    let rep = self.checker.check_items(&[via_item(net, p, sz, Some(w))]);
                    let hole = self.via_hole_ok(p, sz, net);
                    let own_ok = self.via_own_pad_ok(p, sz, net);
                    if rep.violations.is_empty() && hole && own_ok {
                        static_ok += 1;
                    } else if rep.violations.is_empty() && hole {
                        own_only += 1;
                    } else if hole_req != copper_req && !rep.violations.is_empty() && rep.violations.iter().all(|v| v.required == hole_req) {
                        hole_only += 1;
                    }
                }
            }
            eprintln!(
                "VIADBG wire {w} net {net} ka {ka} kb {kb} tris {} usable {} wide-enough {} best inradius {:.0} need_r {:.0} sizes {} sites {} static-ok {} hole-only {} own-pad-only {} own-pads {} via-in-pad-ok {} at ({:.3},{:.3})",
                tr.len(),
                tr.iter().filter(|x| !x.1).count(),
                blocked,
                best,
                need_r,
                sizes.len(),
                n_sites,
                static_ok,
                hole_only,
                own_only,
                own.len(),
                vip,
                mid.x / 1e6,
                -mid.y / 1e6
            );
        }
    }

    /// Via `i` of wire `w` by force (M-B1 never drop): of every candidate site in its interval
    /// `ka..=kb` (the legal search's sites, then every triangle's site points, obstacles or not)
    /// and every via size, the one with the least short amount (via copper over foreign copper,
    /// KiCad's `shorting_items`, plus its drill there, `hole_clearance`: no graded judgement call,
    /// [`viol_key`]; grid-snap r2: a site on a foreign track won over a clearance-only site), then
    /// the least `violation` price (a site on the wrong side of another wire's chord counts one
    /// violation more: its run would cross that wire), ties by the most room. Its violations go
    /// with it. O(sites x sizes x checker query).
    /// `class`: the plan's crossings of `w` ([`Drawer::class_crossings`]); `Some` = only sites in the
    /// plan's class ([`Drawer::via_reach`]), their reach violations added to the price with
    /// `[vias] reach_price`; `None` = every site.
    /// r8: the chosen site's key comes last; `sizes` may hold sizes whose drill does not carry the
    /// trace (the power via rule): they pay [`carry_price`], below any short.
    #[allow(clippy::type_complexity)]
    #[allow(clippy::too_many_arguments)]
    pub fn force_via(&self, w: WireId, plan: &Plan, i: usize, ka: usize, kb: usize, sizes: &[ViaSize], crossed: &ClassCrossings, class_only: bool, anchors: (Vec2, Option<Vec2>)) -> Option<(usize, Vec2, ViaSize, Vec<Viol>, [f64; 3])> {
        let net = self.st.wires[w].net;
        let (st, pr) = (self.st, &self.b.proj);
        let wi = &st.wires[w];
        let turn_at = |k: usize| wi.turns.iter().find(|x| x.0 == k).map(|x| pr.pos[x.1]);
        #[allow(clippy::type_complexity)]
        let mut best: Option<([f64; 3], f64, usize, Vec2, ViaSize, Vec<Viol>)> = None;
        // pad-snap r2b debug (`TOPO_VIADBG`): every forced candidate site with its price
        let fdbg = crate::dbg::on("TOPO_VIADBG");
        let mut cands: Vec<(f64, usize, Vec2, i64, String)> = Vec::new();
        // TOPO_VIADBG (copper-neutral): every priced site as (price, short amount, k, site, size).
        let dbg = crate::dbg::on("TOPO_VIADBG");
        let mut seen: Vec<(f64, f64, usize, Vec2, i64)> = Vec::new();
        // r8: the trace width the power via rule prices a smaller drill against (0 = rule off)
        let carry_w = if self.opts.via_size_room || self.opts.via_search_room { wi.w } else { 0.0 };
        for &sz in sizes {
            let need_r = crate::vias::via_need_copper(&self.model.rules, net, sz, 0.0, self.opts.margin_nm.max(0) as f64);
            let at = plan.at.get(i).copied().filter(|&k| (ka..=kb).contains(&k));
            for (k, p) in self.force_sites(w, ka, kb, need_r, at) {
                if turn_at(k).is_some_and(|q| (q - p).len() > 1.0) {
                    continue;
                }
                let vs = self.via_site_viols(w, p, sz);
                let side = if self.via_side_ok(w, k, p, plan.layers[i], plan.layers[i + 1]) { 0.0 } else { 1.0 };
                // In the class only (`class_only`), its reach priced; over every site (r9) a site
                // out of the class pays its trace's way across the drawn track ([`way_cross_short`]).
                let (in_class, reach, _) = self.via_reach_short(w, k, p, plan.layers[i], plan.layers[i + 1], crossed);
                if class_only && !in_class {
                    continue;
                }
                let reach = if class_only { self.reach_cost(reach, 1.0) } else { 0.0 };
                let extra = side + reach + carry_price(carry_w, sz.drill as f64, sz == sizes[0]);
                let planned = self.opts.via_search_room.then(|| self.chord_room(w, k, p, 2.0 * crate::vias::via_reach(&self.model.rules, net, sz), true));
                let mut key = force_site_key(&vs, extra, self.opts.margin_nm.max(0) as f64, planned, sz.d as f64);
                if !in_class {
                    key[0] += way_cross_short(self.way_depth(w, k, p, plan.layers[i], plan.layers[i + 1], anchors.0, anchors.1), wi.w);
                }
                let room = self.via_room(w, k, p, sz);
                if dbg {
                    seen.push((key[2], key[0], k, p, sz.d));
                }
                if fdbg {
                    cands.push((key[2], k, p, sz.d, vs.iter().map(|v| format!("{} {} d{:.0} l{:.0}", v.kind, v.against, v.depth_nm / 1e3, v.len_nm / 1e3)).collect::<Vec<_>>().join("; ")));
                }
                if best.as_ref().is_none_or(|b| force_via_better(key, b.0) || !force_via_better(b.0, key) && room > b.1 + 1.0) {
                    best = Some((key, room, k, p, sz, vs));
                }
            }
        }
        if fdbg {
            cands.sort_by(|a, b| a.0.total_cmp(&b.0));
            eprintln!("FORCEVIA wire {w} net {net} via {i} class {class_only} chosen {:?} of {} sites", best.as_ref().map(|b| (b.0, b.3.x / 1e6, -b.3.y / 1e6)), cands.len());
            for c in cands.iter().take(8) {
                eprintln!("  FORCEVIA cand price {:.3} k {} ({:.4},{:.4}) d {} [{}]", c.0, c.1, c.2.x / 1e6, -c.2.y / 1e6, c.3, c.4);
            }
        }
        if dbg {
            let line = |x: &(f64, f64, usize, Vec2, i64)| format!("{:.2}/short {:.2} k{} ({:.3},{:.3}) d{}", x.0, x.1, x.2, x.3.x / 1e6, -x.3.y / 1e6, x.4);
            let mut by_price = seen.clone();
            by_price.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut by_short = seen.clone();
            by_short.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.total_cmp(&b.0)));
            eprintln!(
                "FORCEVIASITES wire {w} via {i} class {class_only} sites {} short-free {} | cheapest [{}] | least short [{}]",
                seen.len(),
                seen.iter().filter(|x| x.1 <= 0.0).count(),
                by_price.iter().take(6).map(line).collect::<Vec<_>>().join("; "),
                by_short.iter().take(4).map(line).collect::<Vec<_>>().join("; ")
            );
        }
        best.map(|b| (b.2, b.3, b.4, b.5, b.0))
    }

    /// r8 RCA (`TOPO_VIAFINAL`, copper-neutral): a via just placed, how (`origin`), and its
    /// violations against the copper indexed now.
    pub(super) fn via_place_dbg(&self, w: WireId, i: usize, p: Vec2, sz: ViaSize, origin: &str) {
        if crate::dbg::on("TOPO_VIAFINAL") {
            let v = self.via_site_viols(w, p, sz);
            eprintln!("VIAPLACE wire {w} via {i} {origin} at ({:.4},{:.4}) d {} viols [{}]", p.x / 1e6, -p.y / 1e6, sz.d, v.iter().map(|x| format!("{} {} {:.0}", x.kind, x.against, x.depth_nm)).collect::<Vec<_>>().join("; "));
        }
    }

    /// The candidate sites of [`Drawer::force_via`] in the interval `ka..=kb` of wire `w` (via
    /// copper radius `need_r`, the plan's traversal `at`): the plan's chord there, the wire's own
    /// terminal centre when the interval holds it (r7, qm real r25 MAX_SCLK: E moved the plan's
    /// site off the chord's end, and the forced via shorted MAX_I2S0's via beside the pad centre
    /// main uses), the legal search's candidates, every triangle's site points. O(interval).
    pub(super) fn force_sites(&self, w: WireId, ka: usize, kb: usize, need_r: f64, at: Option<usize>) -> Vec<(usize, Vec2)> {
        let (wi, pr) = (&self.st.wires[w], &self.b.proj);
        let mut sites = at.map_or(Vec::new(), |k| self.chord_sites(w, k));
        sites.extend([(ka == 0).then(|| (0, pr.pos[wi.a])), (kb >= wi.passes.len()).then(|| (kb, pr.pos[wi.b]))].into_iter().flatten());
        sites.extend(self.via_candidates(w, ka, kb, need_r, at));
        for k in ka..=kb.min(wi.tris.len().saturating_sub(1)) {
            let t = wi.tris[k];
            if pr.tri_out[t] {
                continue;
            }
            let [a, b, c] = pr.tris[t].map(|v| pr.pos[v]);
            sites.extend(super::super::pack::tri_site_points(a, b, c).into_iter().map(|p| (k, p)));
        }
        sites
    }

    /// The violations a via `sz` of wire `w` at `p` has against the copper indexed now: the
    /// checker's (copper, drill), a copper shape too near its drill, the diff pair partner's
    /// copper, an own-net pad it would sliver ([`Drawer::force_via`]'s price of a site; draw-loss-
    /// shorts r5: the price of never drop's fallback on the vias kept from a failed drawing).
    /// O(checker query).
    pub fn via_site_viols(&self, w: WireId, p: Vec2, sz: ViaSize) -> Vec<Viol> {
        let net = self.st.wires[w].net;
        let item = via_item(net, p, sz, Some(w));
        let rep = self.checker.check_against(&self.idx, std::slice::from_ref(&item), &[]);
        let mut vs = self.viols_of(std::slice::from_ref(&item), &rep);
        if !self.via_hole_ok(p, sz, net) {
            vs.push(Viol { kind: "hole_clearance", at: p, layer: u32::MAX, depth_nm: self.model.rules.via_hole_clear().max(1) as f64, len_nm: sz.d as f64, against: "copper shape".into(), via: true, src: ViolSrc::default() });
        }
        if !self.pair_via_ok(w, p, sz, net) {
            vs.push(Viol { kind: "clearance", at: p, layer: u32::MAX, depth_nm: self.model.rules.clearance_of(net).max(1) as f64, len_nm: sz.d as f64, against: "diff pair partner copper".into(), via: true, src: ViolSrc::default() });
        }
        if !self.via_own_pad_ok(p, sz, net) {
            vs.push(Viol { kind: "connection_width", at: p, layer: u32::MAX, depth_nm: self.model.rules.min_connection.max(1) as f64, len_nm: sz.d as f64, against: "own-net pad".into(), via: true, src: ViolSrc::default() });
        }
        vs
    }

    /// draw-loss-shorts r5: the vias placed for wires (`place_vias`) that are still in the copper
    /// while their wire is not drawn (`drawn(w)` false): an invariant 0 after never drop (a via
    /// left committed would be an obstacle no wire owns). O(vias).
    pub fn orphan_vias(&self, drawn: &dyn Fn(WireId) -> bool) -> usize {
        self.via_marks.iter().filter(|m| !drawn(m.0) && self.handles.get(m.5).is_some_and(|h| self.ents.get(h.1).is_some_and(|e| e.live))).count()
    }

    /// `[vias] reach_price` (Options `via_reach_price`, default off): the price a via site pays for
    /// the violation amount `reach` of its reach ([`Drawer::via_reach`]), at `scale` per unit
    /// (`octi.room x via diameter` in the legal search, 1 in the forced search); 0 when off (the
    /// class verdict applies either way).
    pub fn reach_cost(&self, reach: f64, scale: f64) -> f64 {
        if self.opts.via_reach_price {
            scale * reach
        } else {
            0.0
        }
    }

    /// The plan's crossings of wire `w` with other nets, as `(traversal of w, other net, the other
    /// wire's layer there)` (layer -1: open there, a via interval of its own, or no pass layers
    /// known). The class test of a via site ([`Drawer::via_reach`]) reads it per traversal and
    /// layer: a crossing elsewhere on the wire, or on the other layer, does not make a drawn track
    /// crossable here. O(crossings of w).
    pub fn class_crossings(&self, w: WireId) -> ClassCrossings {
        let st = self.st;
        let net = st.wires[w].net;
        let layer = |o: WireId, ok: usize| -> i32 {
            if self.prov_layer.is_empty() {
                return -1;
            }
            let ps = &st.wires[o].passes;
            let a = if ok > 0 { self.prov_layer[ps[ok - 1]] } else { -2 };
            let b = if ok < ps.len() { self.prov_layer[ps[ok]] } else { -2 };
            match (a, b) {
                (-2, -2) => -1,
                (-2, x) | (x, -2) => x,
                (x, y) if x == y => x,
                _ => -1,
            }
        };
        st.crossings(w).iter().filter(|x| st.wires[x.other].net != net).map(|x| (x.k, st.wires[x.other].net, layer(x.other, x.other_k))).collect()
    }

    /// Whether via site `p` in traversal `k` of wire `w` keeps the plan's class, and the graded
    /// price of reaching it. The runs on the via's layers `la` and `lb` leave the plan's path in
    /// `k` (the point of [`Drawer::taut_chord`] nearest `p`) for `p`: a straight reach segment at
    /// the wire's width per layer, checked against the copper drawn so far. A reach on layer `l`
    /// that overlaps (a short) a drawn track of another net `n` goes over that wire: the site is on
    /// its far side, which changes the topological class (vias are placed homotopically, Dayan &
    /// Dai 1991, UCSC-CRL-91-40, PDF p. 1; a rubber band's ends are terminals, vias or junctions,
    /// Dayan 1997 PDF p. 29 = printed p. 18), so it is out of class unless the plan crosses `w`
    /// with net `n` in this traversal `k` on that layer `l` (or there with `n`'s layer open):
    /// `crossed` = [`Drawer::class_crossings`]. A crossing elsewhere on the wire or on the other
    /// layer does not count (qmtech JS_INTB_5V: crossed with VIN5V elsewhere, the site past
    /// VIN5V's F.Cu track in its via traversal was judged in class).
    /// Price: the violation amounts of both reach segments ([`Viol::amount`], graded; 0 for a free
    /// reach). O(chord + objects nearby).
    pub fn via_reach(&self, w: WireId, k: usize, p: Vec2, la: usize, lb: usize, crossed: &ClassCrossings) -> (bool, f64) {
        self.via_reach_(w, k, p, la, lb, crossed, true)
    }

    /// nd-perf F2: the class verdict of [`Drawer::via_reach`] without its price (the reach
    /// segments' violations are not measured). O(chord + objects nearby).
    pub fn via_in_class(&self, w: WireId, k: usize, p: Vec2, la: usize, lb: usize, crossed: &ClassCrossings) -> bool {
        self.via_reach_(w, k, p, la, lb, crossed, false).0
    }

    /// nd-perf F2: [`Drawer::via_reach`] where its price is read ([`reach_priced`]: `[vias]
    /// reach_price` on), else its verdict and 0 (the price `reach_cost` would give then).
    #[cfg(test)]
    pub fn via_reach_for_price(&self, w: WireId, k: usize, p: Vec2, la: usize, lb: usize, crossed: &ClassCrossings) -> (bool, f64) {
        if reach_priced(self.opts) {
            self.via_reach(w, k, p, la, lb, crossed)
        } else {
            (self.via_in_class(w, k, p, la, lb, crossed), 0.0)
        }
    }

    /// draw-loss-shorts r3/r4: the via search's short at a site of net `net` (via diameter `dv`)
    /// with search price `price`, planned room `room` ([`Drawer::via_room`]) and reach short depth
    /// `reach_short` ([`Drawer::via_reach_short`]): `(price with the short, room for the size carry)`.
    /// The short is [`search_short_price`] of [`search_short_room`] (one per site, the deeper of
    /// planned room with `[drawing] via_search_room` and the reach with `[drawing] via_reach_short`);
    /// the carry over the sizes reads a reach short like taken room (both options on). O(1).
    pub fn via_site_short(&self, net: i32, price: f64, room: f64, reach_short: f64, dv: f64) -> (f64, f64) {
        let (room_on, reach_on) = (self.opts.via_search_room, self.opts.via_reach_short);
        let room_s = search_short_room(room, reach_short, room_on, reach_on);
        let price = search_site_price(room_on || reach_on, price, room_s, dv, self.model.rules.clearance_of(net) as f64, self.octi.room);
        let carry = if reach_on && room_on { room_s } else { room };
        (price, carry)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn via_reach_(&self, w: WireId, k: usize, p: Vec2, la: usize, lb: usize, crossed: &ClassCrossings, priced: bool) -> (bool, f64) {
        let (ok, price, _) = self.via_reach_short_(w, k, p, la, lb, crossed, priced);
        (ok, price)
    }

    /// draw-loss-shorts r4 (`[drawing] via_reach_short`): [`Drawer::via_reach_for_price`] and the
    /// reach's short depth (nm): the deepest overlap (`-gap`, gap <= 0) of a reach segment with
    /// another net's drawn copper on its layer, 0 for none. A reach over a net the plan crosses
    /// there stays in class (the class test), but its copper still overlaps that net's track: the
    /// run is forced across it (qm HPD_C x HDMI5V). Read from the class test's own report. O(chord
    /// + objects nearby).
    pub fn via_reach_short(&self, w: WireId, k: usize, p: Vec2, la: usize, lb: usize, crossed: &ClassCrossings) -> (bool, f64, f64) {
        self.via_reach_short_(w, k, p, la, lb, crossed, reach_priced(self.opts))
    }

    /// The point of the plan's chord of wire `w` in traversal `k` ([`Drawer::taut_chord`]) nearest
    /// `p` (the class test's reach start); `None` for an empty chord. O(chord).
    pub(super) fn chord_foot(&self, w: WireId, k: usize, p: Vec2) -> Option<Vec2> {
        let chord = self.taut_chord(w, k);
        match chord.len() {
            0 => None,
            1 => Some(chord[0]),
            _ => chord
                .windows(2)
                .map(|x| {
                    let d = x[1] - x[0];
                    let l2 = d.len2();
                    let t = if l2 > 0.0 { ((p - x[0]).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
                    x[0] + d * t
                })
                .min_by(|a, b| (*a - p).len2().total_cmp(&(*b - p).len2())),
        }
    }

    /// draw-loss-shorts r10: the deepest overlap (nm, `-gap`) of wire `w`'s straight run through
    /// `pts` on layer `l` with another net's drawn copper (indexed items), 0 for none. O(checker query).
    pub(super) fn run_cross_depth(&self, w: WireId, l: usize, pts: &[Vec2]) -> f64 {
        let net = self.st.wires[w].net;
        let items = self.run_items(w, l, pts);
        let rep = self.checker.check_against(&self.idx, &items, &[]);
        rep.violations
            .iter()
            .filter(|v| v.gap <= 0 && v.against.strip_prefix("item:").and_then(|x| x.parse::<usize>().ok()).and_then(|id| self.idx.net_of(id)).is_some_and(|(n, _)| n != net))
            .map(|v| -(v.gap as f64))
            .fold(0.0, f64::max)
    }

    /// draw-loss-shorts r10 (lead 2026-11-28, det qm DDCSCL via 1: the reach from the plan's chord
    /// crossed a drawn track the run from the previous via never crossed): the crossing depth (nm)
    /// of the trace's way to via site `p` (traversal `k`, run layers `la` before and `lb` after the
    /// via): per layer the lower of the reach from the plan's chord and the straight run from the
    /// previous anchor `prev` (on `la`; the previous via or the terminal) or to the next anchor
    /// `next` (on `lb`; `None` = not known: the reach alone), the deeper of the two layers. Priced by
    /// [`way_cross_short`]. O(4 checker queries).
    /// shortcut: the min of two proxies (chord reach, straight run from / to an anchor) is optimistic: a far terminal's straight run is not the drawn path, and a middle via without a planned site (`next` None) is judged by its reach alone; upgrade when a drawn trace crosses where this said 0 (VIAWAY print, `TOPO_VIADBG`).
    #[allow(clippy::too_many_arguments)]
    pub fn way_depth(&self, w: WireId, k: usize, p: Vec2, la: usize, lb: usize, prev: Vec2, next: Option<Vec2>) -> f64 {
        let q = self.chord_foot(w, k, p);
        let reach = |l: usize| q.map_or(0.0, |q| self.run_cross_depth(w, l, &[q, p]));
        let a = reach(la).min(self.run_cross_depth(w, la, &[prev, p]));
        let r = reach(lb);
        let b = next.map_or(r, |n| r.min(self.run_cross_depth(w, lb, &[p, n])));
        a.max(b)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn via_reach_short_(&self, w: WireId, k: usize, p: Vec2, la: usize, lb: usize, crossed: &ClassCrossings, priced: bool) -> (bool, f64, f64) {
        let net = self.st.wires[w].net;
        let Some(q) = self.chord_foot(w, k, p) else { return (true, 0.0, 0.0) };
        if (p - q).len2() <= 1.0 {
            return (true, 0.0, 0.0);
        }
        let (mut ok, mut price, mut short) = (true, 0.0, 0.0f64);
        for (j, &l) in [la, lb].iter().enumerate() {
            if j == 1 && lb == la {
                break;
            }
            let items = self.run_items(w, l, &[q, p]);
            let rep = self.checker.check_against(&self.idx, &items, &[]);
            for v in &rep.violations {
                let other = v.against.strip_prefix("item:").and_then(|x| x.parse::<usize>().ok()).and_then(|id| self.idx.net_of(id));
                if let Some((n2, false)) = other {
                    if n2 != net && !crossed.contains(&(k, n2, l as i32)) && !crossed.contains(&(k, n2, -1)) && v.gap <= 0 {
                        ok = false;
                    }
                    if n2 != net && v.gap <= 0 {
                        short = short.max(-(v.gap as f64));
                    }
                }
            }
            // nd-perf F2: the class verdict above reads the report alone.
            if priced {
                price += self.viols_of(&items, &rep).iter().map(Viol::amount).sum::<f64>();
            }
        }
        (ok, price, short)
    }

    /// The via site `p` in traversal `k` of wire `w` (run layers `la` before the via, `lb` after)
    /// lies on the side the topology gives it of every other wire's chord through that triangle
    /// on `la` or `lb`: the via sits on `w`'s chord, so it is on the side of `w`'s exit point
    /// (for a chord on `lb`) or entry point (on `la`). Chords are the nominal ones (evenly spread
    /// pass points and turn corners, [`State::polyline`]); a chord whose layer is still open (a
    /// via interval of its own) or of the same net is no constraint. A via on the wrong side
    /// leaves its run on a layer no way to its first pass but across that wire (wiccon MOSI,
    /// D2). O(traversals of the triangle x chord corners).
    pub fn via_side_ok(&self, w: WireId, k: usize, p: Vec2, la: usize, lb: usize) -> bool {
        self.via_side_ok_(w, k, p, la, lb, false)
    }

    /// [`Drawer::via_side_ok`] on the plan's taut geometry (every wire's chord the taut path
    /// [`Packer::taut`] that the via relocation balanced the via on), not the drawing's packed
    /// nominal chords. A planned site that holds here keeps the plan's crossing order (the
    /// partners are judged by the drawing's checker).
    pub fn via_side_ok_taut(&self, w: WireId, k: usize, p: Vec2, la: usize, lb: usize) -> bool {
        self.via_side_ok_(w, k, p, la, lb, true)
    }

    /// Wire `o`'s packed nominal chord through traversal `ok`: [`Drawer::chord_pt`] `ok`, its turn
    /// points there, `ok + 1` (the plan's path; the side test, the via walls, the taut pull's
    /// guards and the round-i class test all read it). O(turns).
    pub(super) fn plan_chord(&self, o: WireId, ok: usize) -> Vec<Vec2> {
        let mut c = vec![self.chord_pt(o, ok)];
        c.extend(self.st.wires[o].turns.iter().filter(|x| x.0 == ok).map(|x| self.b.proj.pos[x.1]));
        c.push(self.chord_pt(o, ok + 1));
        c
    }

    /// exist-term r4: whether via `i` of wire `w` (first traversal `ka` of its class) is the
    /// plan's layer change at a continued dangling end's lead end, and that end (0 / 1) with the
    /// lead's via end ([`super::super::board::KeptEndOut::via_end`]). At the lead end = the wire's first
    /// via with its pass interval starting at the terminal (`ka` 0: the layer may change before
    /// the first pass), or its last with the interval reaching the end (after the last pass):
    /// topologically the via may sit anywhere there, the via end included (the drawing keeps the
    /// plan's interval, like the planned site's test). O(terminals).
    pub(super) fn lead_via_site(&self, w: WireId, i: usize, ka: usize, plan: &Plan) -> Option<(usize, (Vec2, ViaSize))> {
        let wi = &self.st.wires[w];
        let last = plan.vias.len().checked_sub(1)?;
        for (end, ob) in [(0usize, wi.pa), (1, wi.pb)] {
            // the layer change before the wire's first pass / after its last (no stretch of the
            // plan's topology on the lead's layer moves to the other)
            let n = wi.passes.len();
            if (end == 0 && (i != 0 || ka != 0)) || (end == 1 && (i != last || plan.vias[i].1 < n)) || ob == super::super::state::NO_OBS {
                continue;
            }
            let Some(k) = self.b.kept_ends.iter().find(|k| k.obs == ob) else { continue };
            if let (Some(_), Some(ve)) = (k.lead, k.via_end) {
                // tw4 T3: a wire that starts short of the lead's end has its via end only where
                // it lies on the part of the lead it draws
                let p = self.b.proj.pos[if end == 0 { wi.a } else { wi.b }];
                if !k.choices.is_empty() && k.lead_point_t(&self.b.proj, p).is_some_and(|t| (ve.0 - k.at).len() > t + 1.0) {
                    continue;
                }
                return Some((end, ve));
            }
        }
        None
    }

    /// Point `j` of wire `w`'s chord polyline (0: its start terminal, `n + 1`: its end, else
    /// the crossing of pass `j - 1`): the packed nominal crossing once the edges are packed
    /// (where the drawing and the via sites put it, D3), else the evenly spread pass point of
    /// [`State::polyline`].
    pub(super) fn chord_pt(&self, w: WireId, j: usize) -> Vec2 {
        let wi = &self.st.wires[w];
        let n = wi.passes.len();
        if j == 0 {
            return self.b.proj.pos[wi.a];
        }
        if j > n {
            return self.b.proj.pos[wi.b];
        }
        match self.iv.nom.get(wi.passes[j - 1]).copied().filter(|f| f.is_finite()) {
            Some(f) => self.portal(w, j - 1, f, f).0,
            None => self.polys[w][j],
        }
    }

    pub(super) fn via_side_ok_(&self, w: WireId, k: usize, p: Vec2, la: usize, lb: usize, taut: bool) -> bool {
        if self.prov_layer.is_empty() {
            return true;
        }
        let st = self.st;
        let wi = &st.wires[w];
        let t = wi.tris[k];
        let chord_layer = |o: WireId, ok: usize| -> i32 {
            let ps = &st.wires[o].passes;
            let a = if ok > 0 { self.prov_layer[ps[ok - 1]] } else { -2 };
            let b = if ok < ps.len() { self.prov_layer[ps[ok]] } else { -2 };
            match (a, b) {
                (-2, x) | (x, -2) => x,
                (x, y) if x == y => x,
                _ => -1,
            }
        };
        for &(o, ok) in &st.tri_trav[t] {
            let oi = &st.wires[o];
            if o == w || !oi.alive || oi.net == wi.net || self.polys[o].is_empty() {
                continue;
            }
            let lo = chord_layer(o, ok);
            let own = if taut { self.taut_chord(w, k) } else { Vec::new() };
            let r = if lo == lb as i32 {
                own.last().copied().unwrap_or_else(|| self.chord_pt(w, k + 1))
            } else if lo == la as i32 {
                own.first().copied().unwrap_or_else(|| self.chord_pt(w, k))
            } else {
                continue;
            };
            let chord = if taut && self.taut_chord(o, ok).len() >= 2 {
                self.taut_chord(o, ok)
            } else {
                self.plan_chord(o, ok)
            };
            let crossings = chord.windows(2).filter(|c| seg_proper(r, p, c[0], c[1])).count();
            if crossings % 2 == 1 {
                return false;
            }
        }
        true
    }

    /// Walls that keep a run of wire `w` (traversals `k0..=k1`, on `layer`) on the topology's
    /// side of the vias placed by other nets in its triangles: the chord of the via's wire on
    /// `layer`, from the via centre to its pass point (the nominal one of its interval) on the
    /// edge it leaves through (layer after the via) or enters through (layer before), or to its
    /// terminal. The run crosses no such chord in the topology; a via is a point, so without the
    /// wall the run may pass it on either side and take the room its wire needs (wiccon MOSI,
    /// D2: the 3.3v wire ran between the via and the pad corner the via's wire had to pass).
    /// Only until the via's wire is drawn. O(vias).
    pub fn via_walls(&self, w: WireId, k0: usize, k1: usize, layer: usize) -> Vec<(Vec2, Vec2)> {
        let (st, pr) = (self.st, &self.b.proj);
        let wi = &st.wires[w];
        let tris: Vec<TriId> = wi.tris[k0..=k1].to_vec();
        let mut out = Vec::new();
        for &(v, k, p, la, lb, h) in &self.via_marks {
            let vi = &st.wires[v];
            if v == w || vi.net == wi.net || !tris.contains(&vi.tris[k]) {
                continue;
            }
            let (_, ent) = self.handles[h];
            if !self.ents.get(ent).is_some_and(|e| e.live) {
                continue;
            }
            // Once the via's wire is drawn its copper is the obstacle (it may run off the
            // nominal chord); the wall stands for it only until then.
            if self.drawn_once[v] {
                continue;
            }
            let n = vi.passes.len();
            let end = if layer == lb {
                if k < n {
                    let f = self.iv.nom[vi.passes[k]];
                    if !f.is_finite() {
                        continue;
                    }
                    self.portal(v, k, f, f).0
                } else {
                    pr.pos[vi.b]
                }
            } else if layer == la {
                if k > 0 {
                    let f = self.iv.nom[vi.passes[k - 1]];
                    if !f.is_finite() {
                        continue;
                    }
                    self.portal(v, k - 1, f, f).0
                } else {
                    pr.pos[vi.a]
                }
            } else {
                continue;
            };
            // 10 um past the edge, so a run along the edge through the pass point crosses it.
            let past = (end - p).unit().map_or(end, |u| end + u * 10_000.0);
            out.push((p, past));
        }
        out
    }

    /// The violations of `items` (as the checker reported them in `rep`, against the indexed
    /// copper) as [`Viol`]s: depth = required minus gap, length = the part of the track whose
    /// copper is below the rule against that object (probed every 0.5 mm, then every 50 um around the hits; a via:
    /// its diameter). O(violations x samples x checker query).
    pub fn viols_of(&self, items: &[Item], rep: &CheckReport) -> Vec<Viol> {
        viols_with(self.model, self.opts, self.checker, &self.idx, items, rep)
    }

    /// draw-absorb A0: give each of `vs` (about to be written) the provenance `base` and what its
    /// copper hits: the router wire owning the indexed item it names (`item:N`, live now), whether
    /// that is a band the joint commit reserved, and that wire's packed room away from the
    /// violation ([`Drawer::slack_away_near`]). Measurement only. O(violations x handles).
    pub(in crate::topo) fn tag_viols(&self, vs: &mut [Viol], base: &ViolSrc) {
        for v in vs.iter_mut() {
            let mut s = base.clone();
            if let Some((hw, reserved)) = against_item(&v.against).and_then(|id| self.wire_of_item(id)) {
                s.hit_wire = Some(hw);
                s.hit_reserved = reserved;
                s.hit_slack_nm = self.slack_away_near(hw, v.at);
            }
            v.src = s;
        }
    }

    /// The router wire of the live indexed item `id` and whether it is a reserved band (its wire
    /// not drawn yet). The index reuses freed ids: the live handle holding `id` is the one.
    /// O(handles).
    pub(super) fn wire_of_item(&self, id: usize) -> Option<(WireId, bool)> {
        let h = (0..self.handles.len()).rev().find(|&h| self.handles[h].0 == id && self.ents.get(self.handles[h].1).is_some_and(|e| e.live))?;
        let w = self.ent_wire.get(&self.handles[h].1).copied().or_else(|| self.joint.band_ids.get(&id).map(|x| x.0))?;
        Some((w, self.joint.owner.contains_key(&h)))
    }

    /// draw-absorb A0: the packed room (nm) of wire `o` on the side away from `p`, at its pass
    /// whose packed lane point (`iv.nom`) lies nearest to `p` (the room a re-taut of `o` inside its
    /// sleeve could give); `None` when no pass of
    /// `o` is packed. O(passes of `o`).
    pub(super) fn slack_away_near(&self, o: WireId, p: Vec2) -> Option<f64> {
        let (st, pr) = (self.st, &self.b.proj);
        let mut best: Option<(f64, f64)> = None;
        for &pid in st.wires.get(o)?.passes.iter() {
            let (Some(&lo), Some(&hi), Some(&nom)) = (self.iv.lo.get(pid), self.iv.hi.get(pid), self.iv.nom.get(pid)) else { continue };
            if !(lo.is_finite() && hi.is_finite() && nom.is_finite()) {
                continue;
            }
            let [a, b] = pr.edges[st.passes[pid].edge];
            let (a, b) = (pr.pos[a], pr.pos[b]);
            let len = (b - a).len();
            if len < 1.0 {
                continue;
            }
            let lane = a + (b - a) * nom;
            let slack = if (p - lane).dot(b - a) > 0.0 { (nom - lo) * len } else { (hi - nom) * len };
            let d = (p - lane).len();
            if best.is_none_or(|x| d < x.0) {
                best = Some((d, slack));
            }
        }
        best.map(|x| x.1)
    }

    /// draw-absorb A0: the provenance of a run's violations of wire `w` (run `r`, band status
    /// `cut`, the plan neck `pneck`) written by `mech` from candidate `cand` with octilinear
    /// outcome `form`; `items` = the run's copper (its narrowest track).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::topo) fn run_src(&self, w: WireId, mech: &'static str, cand: &'static str, form: &'static str, cut: &'static str, r: usize, wrong_side: bool, plan_neck: bool, items: &[Item]) -> ViolSrc {
        let wi = &self.st.wires[w];
        let drawn = items.iter().filter_map(|i| match i {
            Item::Track(t) => Some(t.width as f64),
            _ => None,
        });
        ViolSrc {
            mech,
            cand,
            form,
            cut,
            run: r,
            wrong_side,
            plan_neck,
            w_nm: wi.w,
            w_min_nm: self.st.w_min(wi.net, wi.w),
            drawn_w_nm: drawn.fold(f64::NAN, f64::min).max(0.0),
            ..ViolSrc::default()
        }
    }
}
