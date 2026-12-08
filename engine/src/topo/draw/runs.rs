//! The drawer's runs: forced candidates, legality checks, commit, the run ladder, legal and forced drawing, refits (moved from draw.rs, E5).

use super::*;

impl<'a> Drawer<'a> {
    /// nd-perf F1: a forced candidate not priced yet: its graze violations (exact and cheap) and its
    /// checker report, measured by [`Drawer::price_cand`] only when the selection needs it.
    pub(in crate::topo) fn lazy_cand(&self, w: WireId, items: &[Item], rep: &CheckReport) -> (f64, Vec<Viol>, Option<CheckReport>) {
        (f64::NAN, self.graze_viols(w, items), Some(rep.clone()))
    }

    /// Price a lazy forced candidate: its measured violations, then its graze ones (the order the
    /// eager pricing had), and their price. A priced candidate stays as it is.
    pub(in crate::topo) fn price_cand(&self, c: &mut ForcedCand) {
        if let Some(rep) = c.5.take() {
            let mut vs = self.viols_of(&c.2, &rep);
            vs.append(&mut c.3);
            c.0 = vs.iter().map(Viol::amount).sum();
            c.3 = vs;
        }
    }

    /// The lower bound of a forced candidate's key ([`viols_measured`] without probes, plus its
    /// graze violations); a priced candidate's exact key.
    pub(in crate::topo) fn cand_bound(&self, c: &ForcedCand) -> ForcedKey {
        match &c.5 {
            None => forced_key(&c.3, c.0),
            Some(rep) => {
                let mut v = viols_measured(self.model, self.opts, self.checker, &self.idx, &c.2, rep, false);
                v.extend(c.3.iter().cloned());
                let p = v.iter().map(Viol::amount).sum();
                forced_key(&v, p)
            }
        }
    }

    /// nd-perf F1: the forced candidate to draw (least [`ForcedKey`], the first on ties), pricing
    /// only the candidates whose bound does not rule them out ([`pick_by_bound`]); the winner is
    /// priced. `TOPO_FORCED_CHECK=1` (debug) prices every candidate too and reports on stderr
    /// whether the exhaustive choice is the same and every bound held.
    pub(super) fn pick_forced(&self, w: WireId, cands: &mut [ForcedCand]) -> Option<usize> {
        let lbs: Vec<ForcedKey> = cands.iter().map(|c| self.cand_bound(c)).collect();
        let pick = pick_by_bound(&lbs, |j| {
            self.price_cand(&mut cands[j]);
            forced_key(&cands[j].3, cands[j].0)
        });
        debug_assert!(pick.is_none_or(|j| forced_key_cmp(&lbs[j], &forced_key(&cands[j].3, cands[j].0)).is_le()), "nd-perf F1: a forced candidate's bound above its price");
        if crate::dbg::on("TOPO_FORCED_CHECK") {
            let mut all: Vec<ForcedCand> = cands.to_vec();
            for c in all.iter_mut() {
                self.price_cand(c);
            }
            let keys: Vec<ForcedKey> = all.iter().map(|c| forced_key(&c.3, c.0)).collect();
            let old = (0..all.len()).min_by(|&a, &b| forced_key_cmp(&keys[a], &keys[b]));
            let same = old == pick;
            let held = (0..all.len()).all(|j| forced_key_cmp(&lbs[j], &keys[j]).is_le());
            eprintln!("FORCED CHECK wire {w}: {} candidates, {} priced, pick {pick:?} exhaustive {old:?}: {}, bounds {}", all.len(), cands.iter().filter(|c| c.5.is_none()).count(), if same { "same" } else { "MISMATCH" }, if held { "held" } else { "BROKEN" });
        }
        pick
    }

    /// The sliver connections of a run's `items` against pads and vias of its own net (what
    /// [`Drawer::track_own_pad_ok`] refuses), as `connection_width` [`Viol`]s: one per track that
    /// grazes, depth = KiCad's minimum connection width.
    pub(in crate::topo) fn graze_viols(&self, w: WireId, items: &[Item]) -> Vec<Viol> {
        let vs = items
            .iter()
            .filter(|it| matches!(it, Item::Track(_)) && !self.track_own_pad_ok(w, std::slice::from_ref(*it)))
            .filter_map(|it| {
                let Item::Track(t) = it else { return None };
                let TrackPrim::Seg { a, b } = t.prim else { return None };
                let (a, b) = (a.math(), b.math());
                Some(Viol {
                    kind: "connection_width",
                    at: (a + b) * 0.5,
                    layer: t.layer,
                    depth_nm: self.model.rules.min_connection.max(1) as f64,
                    len_nm: t.width as f64,
                    against: "own-net pad or via".into(),
                    via: false,
                    src: ViolSrc::default(),
                })
            })
            .collect();
        merge_viols(vs)
    }

    /// `item` violates nothing on the board and against the indexed copper.
    pub fn check_ok(&self, item: &Item) -> bool {
        self.checker.check_against(&self.idx, std::slice::from_ref(item), &[]).violations.is_empty()
    }

    /// The drill of a via of `size` at `p` keeps the hole clearance to every foreign copper polygon
    /// (pads, copper shapes): the checker does not test a drill against a no-net shape.
    pub fn via_hole_ok(&self, p: Vec2, size: ViaSize, net: i32) -> bool {
        let hole = 0.5 * size.drill as f64 + self.model.rules.via_hole_clear() as f64 + self.eps;
        let mut ids = self.grid.query(bbox_of(&[p]).grow(hole + 0.02e6 * 100.0));
        ids.sort_unstable();
        ids.dedup();
        ids.into_iter().all(|id| {
            let e = &self.ents[id];
            if !e.live || e.net == Some(net) {
                return true;
            }
            match &e.core {
                Core::Poly(_) if e.shape => seg_core(p, p, &e.core).0 >= e.grow + hole,
                _ => true,
            }
        })
    }

    /// A via of `size` at `p` does not overlap a pad of its own net only partly (D1): the overlap
    /// of the via disc with the pad copper is a lens whose chord is the narrowest copper between
    /// them, and KiCad's minimum connection width check flags it (seen on a 2-layer badge: a 0.6 mm
    /// via 4 um into a battery holder pad, "actual 0.1044 mm" < 0.127 mm). Clear of the pad (gap >= 0) or
    /// centred inside it is fine; with no minimum connection width set, anything goes.
    /// O(pads of the net x pad vertices).
    pub fn via_own_pad_ok(&self, p: Vec2, size: ViaSize, net: i32) -> bool {
        if self.model.rules.pair_disc(net) && !self.pair_disc_clear(p, size, net, None) {
            return false;
        }
        if self.model.rules.min_connection <= 0 || net == 0 {
            return true;
        }
        let r = 0.5 * size.d as f64;
        // KiCad's pad polygon reaches up to `max_error` past the arcs: a via that clears the
        // exact copper by less still touches it in a sliver (a capacitor pad, D6a: 6 um).
        let tol = self.model.rules.max_error.max(0) as f64;
        self.model.pads.iter().filter(|pad| pad.net == net).all(|pad| {
            pad.layers.iter().all(|&l| {
                let d = crate::geom::point_skeleton(p, &self.model.skeleton(pad, l));
                d >= r + tol || d <= 0.0
            })
        })
    }

    /// A pair's two-via disc of `size` at `p` (lead `net` of the planning model,
    /// [`crate::model::NetRule::pair_disc`]) keeps the net's clearance to the copper of its own
    /// net there: the static pads, copper shapes, kept copper and vias of both halves (the
    /// partner's carry the lead's net in the plan; the disc holds the N via as well as the P via,
    /// so none of it is own copper for it), and with `wire` (the wire the disc belongs to) the
    /// copper drawn so far of the pair's other wires (their tracks and discs: the other
    /// connections of the pair, own net in the plan, are partner copper in the drawing too).
    /// User 2026-11-13. O(objects nearby).
    pub fn pair_disc_clear(&self, p: Vec2, size: ViaSize, net: i32, wire: Option<WireId>) -> bool {
        let own = self.model.rules.clearance_of(net) as f64;
        let r = 0.5 * size.d as f64;
        let mut ids = self.grid.query(bbox_of(&[p]).grow(r + own + 2.0e6));
        ids.sort_unstable();
        ids.dedup();
        ids.into_iter().all(|id| {
            let e = &self.ents[id];
            if !e.live || e.net != Some(net) {
                return true;
            }
            // drawn copper: only with the disc's wire known, and only the pair's other wires'
            if id >= self.n_static && (wire.is_none() || self.ent_wire.get(&id).copied() == wire) {
                return true;
            }
            let dist = match &e.core {
                Core::Poly(q) => {
                    if super::super::state::point_in_poly(p, q) {
                        return false;
                    }
                    poly_dist(p, q)
                }
                Core::Seg(a, b) => seg_dist(p, *a, *b),
                Core::Pt(q) => (p - *q).len(),
            };
            dist - e.grow - r >= e.clear.max(own) - self.eps
        })
    }

    /// Diagnosis (`TOPO_PAIRVIADBG`): how via `i` of a pair wire was placed. O(1).
    pub(super) fn pair_via_dbg(&self, w: WireId, i: usize, how: &str, p: Vec2, sz: ViaSize, viols: usize) {
        let net = self.st.wires[w].net;
        if self.model.rules.pair_disc(net) && crate::dbg::on("TOPO_PAIRVIADBG") {
            let planned = self.via_site.get(&(w, i)).map(|s| format!("({:.3},{:.3})", s.1.x / 1e6, -s.1.y / 1e6)).unwrap_or_else(|| "none".into());
            eprintln!("PAIRVIA wire {w} net {net} via {i} {how} at ({:.3},{:.3}) d {} planned site {planned} violations {viols}", p.x / 1e6, -p.y / 1e6, sz.d);
        }
    }

    /// [`Drawer::pair_disc_clear`] of wire `w`'s disc at `p` against the static and the drawn copper;
    /// true for a via that is no pair disc. O(objects nearby).
    pub fn pair_via_ok(&self, w: WireId, p: Vec2, size: ViaSize, net: i32) -> bool {
        !self.model.rules.pair_disc(net) || self.pair_disc_clear(p, size, net, Some(w))
    }

    /// No track of `items` (a run of wire `w`) grazes a pad of its own net other than its end
    /// pads: either it keeps KiCad's `max_error` off the pad (KiCad's minimum connection width
    /// check builds the pad polygon up to that far outside the arcs) or its centre line runs
    /// into the pad. A graze is a sliver connection KiCad flags (a resistor pad, D2: a track
    /// 1.7 um off the corner arc, "actual 0.0023 mm" < 0.127 mm). Without a minimum connection
    /// width set, anything goes. O(tracks x pads of the net).
    pub fn track_own_pad_ok(&self, w: WireId, items: &[Item]) -> bool {
        let wi = &self.st.wires[w];
        if self.model.rules.min_connection <= 0 || wi.net == 0 {
            return true;
        }
        let pad_of = |o: usize| if o == super::super::state::NO_OBS { usize::MAX } else { self.b.pad_of[o] };
        let ends = [pad_of(wi.pa), pad_of(wi.pb)];
        let tol = self.model.rules.max_error as f64;
        let pads: Vec<usize> = (0..self.model.pads.len()).filter(|&i| self.model.pads[i].net == wi.net && !ends.contains(&i)).collect();
        // The vias other wires of the net placed (D5: a tree hub pad brings them close): a track
        // grazing one is the same sliver connection.
        let vias: Vec<(Vec2, f64)> = self
            .via_marks
            .iter()
            .filter(|m| m.0 != w && self.st.wires[m.0].net == wi.net)
            .filter_map(|m| self.handles.get(m.5).map(|h| &self.ents[h.1]).filter(|e| e.live).map(|e| (m.2, e.grow)))
            .collect();
        if pads.is_empty() && vias.is_empty() {
            return true;
        }
        items.iter().all(|it| {
            let Item::Track(t) = it else { return true };
            let TrackPrim::Seg { a, b } = t.prim else { return true };
            let (a, b) = (a.math(), b.math());
            let prim = crate::geom::Prim::Seg(crate::geom::Seg { a, b });
            pads.iter().all(|&i| {
                let pad = &self.model.pads[i];
                if !pad.layers.contains(&t.layer) {
                    return true;
                }
                let sk = self.model.skeleton(pad, t.layer);
                let d = crate::geom::dist::dist_prim_skeleton(&prim, &sk);
                d - 0.5 * t.width as f64 >= tol || d <= 0.0
            }) && vias.iter().all(|&(c, r)| {
                let d = (crate::geom::dist::seg_foot(c, a, b) - c).len() - r;
                d - 0.5 * t.width as f64 >= tol || d <= 0.0
            })
        })
    }

    /// A plane stub's track does not graze a pad of its net other than its own (`own`, an index
    /// into `model.pads`) nor an own-net via of `vias` (centre, radius): the sliver connection
    /// [`Drawer::track_own_pad_ok`] keeps wires from (D6a, a 0.5 mm pitch FPC connector: a GND stub to a
    /// via down-left grazed the neighbouring GND pad, "actual 0.0904 mm" < 0.127 mm). The pad keepoff
    /// holds whatever `min_connection` is (stub-angles r6, lead 2026-12-07: a stub grazing another pad
    /// of its net is an off-centre join, fanout_via_join); the via part only with `min_connection`.
    /// O(pads of the net).
    pub fn stub_own_ok(&self, stub: &Item, own: usize, vias: &[(Vec2, f64)]) -> bool {
        let Item::Track(t) = stub else { return true };
        if t.net == 0 {
            return true;
        }
        let TrackPrim::Seg { a, b } = t.prim else { return true };
        let (a, b) = (a.math(), b.math());
        let prim = crate::geom::Prim::Seg(crate::geom::Seg { a, b });
        let tol = self.model.rules.max_error as f64;
        let ok = |d: f64| d - 0.5 * t.width as f64 >= tol || d <= 0.0;
        // Another pad of the net: the stub keeps off it altogether. A centre line that only clips
        // a corner is still a sliver (the FPC pad again: 0.1025 mm), and a stub needs no other pad.
        // A pad the stub starts inside is the own pad's copper (D6b: a USB-C receptacle's A1 and
        // B12 are one GND pad drawn twice; every stub of A1 started inside B12 and was
        // refused, so J1.A1 became a 16 mm signal connection).
        let off = |d: f64| d - 0.5 * t.width as f64 >= tol;
        let root = crate::geom::Prim::Seg(crate::geom::Seg { a, b: a });
        self.model.pads.iter().enumerate().filter(|&(i, p)| i != own && p.net == t.net && p.layers.contains(&t.layer)).all(|(_, pad)| {
            let sk = self.model.skeleton(pad, t.layer);
            crate::geom::dist::dist_prim_skeleton(&root, &sk) <= 0.0 || off(crate::geom::dist::dist_prim_skeleton(&prim, &sk))
        })
            && (self.model.rules.min_connection <= 0 || vias.iter().all(|&(c, r)| ok((crate::geom::dist::seg_foot(c, a, b) - c).len() - r)))
    }

    /// Index `item` as accepted copper; its handle (for [`Drawer::uncommit`]).
    pub fn commit(&mut self, item: &Item) -> usize {
        let i = self.idx.insert(item);
        let e = self.add_dynamic(item);
        self.handles.push((i, e));
        self.handles.len() - 1
    }

    /// JSON of the drawing state for the debug picture (`TOPO_DUMP`): live dynamic segments,
    /// static pad polygons, failed runs.
    pub fn dump(&self) -> String {
        let pt = |p: Vec2| format!("[{:.0},{:.0}]", p.x, p.y);
        let mut segs = Vec::new();
        let mut polys = Vec::new();
        for e in self.ents.iter().filter(|e| e.live) {
            match &e.core {
                Core::Seg(a, b) if e.net.is_some() && !e.fixed => {
                    segs.push(format!("[{},{},{:.0},{},{}]", pt(*a), pt(*b), 2.0 * e.grow, e.mask, e.net.unwrap_or(0)))
                }
                Core::Poly(p) => polys.push(format!("[{},{}]", e.mask, p.iter().map(|&q| pt(q)).collect::<Vec<_>>().join(","))),
                Core::Pt(c) if e.grow > 0.0 => polys.push(format!(
                    "[{},{}]",
                    e.mask,
                    (0..16)
                        .map(|i| {
                            let a = i as f64 * std::f64::consts::PI / 8.0;
                            pt(*c + Vec2 { x: a.cos() * e.grow, y: a.sin() * e.grow })
                        })
                        .collect::<Vec<_>>()
                        .join(",")
                )),
                _ => {}
            }
        }
        let fails: Vec<String> = self
            .fails
            .iter()
            .map(|(w, l, at, r)| {
                let wi = &self.st.wires[*w];
                format!(
                    "{{\"wire\":{w},\"net\":{},\"w\":{},\"layer\":{l},\"reason\":{:?},\"tris\":{:?},\"tries\":[{}]}}",
                    wi.net,
                    wi.w,
                    r,
                    wi.tris,
                    at.iter().map(|p| format!("[{}]", p.iter().map(|&q| pt(q)).collect::<Vec<_>>().join(","))).collect::<Vec<_>>().join(",")
                )
            })
            .collect();
        let pr = &self.b.proj;
        let tris: Vec<String> = pr.tris.iter().map(|t| format!("[{}]", t.iter().map(|&v| pt(pr.pos[v])).collect::<Vec<_>>().join(","))).collect();
        // Per triangle: the wires traversing it `[wire, net, k]`.
        let trav: Vec<String> = self.st.tri_trav.iter().map(|v| format!("[{}]", v.iter().map(|&(w, k)| format!("[{w},{},{k}]", self.st.wires[w].net)).collect::<Vec<_>>().join(","))).collect();
        format!("{{\"segs\":[{}],\"polys\":[{}],\"fails\":[{}],\"tris\":[{}],\"trav\":[{}]}}", segs.join(","), polys.join(","), fails.join(","), tris.join(","), trav.join(","))
    }

    /// Take the copper of `handle` back out.
    pub fn uncommit(&mut self, handle: usize) {
        let (i, e) = self.handles[handle];
        // Idempotent: the index reuses freed ids, so a second removal would drop another item.
        if self.ents.get(e).is_some_and(|en| !en.live) {
            return;
        }
        self.idx.remove(i);
        if let Some(en) = self.ents.get_mut(e) {
            en.live = false;
            // first-draw-45 r9 (esp runtime): the dead object leaves the spatial grid too. Every
            // grid query skips dead objects, so the answers are the same; but each refit that
            // the checker refuses (straightening, polish, fuse) commits the run's old tracks
            // again as new objects, and the dead ones piled up in the grid cells (esp: the
            // via reduction's repair queries 12 x slower). O(cells of the object).
            let bb = self.ent_box[e].grow(en.grow + en.clear + 1.0);
            self.grid.remove(bb, e);
        }
        self.joint.on_uncommit(handle, i);
    }

    /// Draw wire `w` with its `plan` and placed `vias`; on success its copper is indexed.
    /// `ids` collects the indexed item ids for a rollback by the caller.
    pub fn draw_wire(&mut self, w: WireId, plan: &Plan, vias: &[(usize, Vec2, ViaSize)], ids: &mut Vec<usize>) -> WireOut {
        // TW2: copper this drawing takes out of the index belongs to `w` (`JointState::lost_to_other`).
        let cur = self.joint.cur.replace(w);
        let out = self.draw_wire_runs(w, plan, vias, ids);
        if !out.ok {
            // The reserved bands of its runs after the one that failed go with the wire.
            self.release_bands(w);
        }
        self.joint.cur = cur;
        out
    }

    pub(super) fn draw_wire_runs(&mut self, w: WireId, plan: &Plan, vias: &[(usize, Vec2, ViaSize)], ids: &mut Vec<usize>) -> WireOut {
        if (self.test.fail_via_wire || (self.test.fail_via_wire_main && !self.force)) && plan.layers.len() > 1 {
            return WireOut { reason: "drawing: injected by the test hook (fail via wire)".to_string(), ..WireOut::default() };
        }
        // 5.4 `[search] branch_relocate`: a junction point the plan moved splits the run it lies
        // in, like a via that keeps the layer (a zero-size via, never emitted).
        let split = self.split_plan(w, plan, vias);
        let (plan, vias) = match &split {
            None => (plan, vias),
            Some((p, v)) => (p, &v[..]),
        };
        let st = self.st;
        let wi = &st.wires[w];
        let n = wi.passes.len();
        let mut out = WireOut { wire: w, ..Default::default() };
        let mut committed: Vec<usize> = Vec::new();
        for r in 0..plan.layers.len() {
            let k0 = if r == 0 { 0 } else { vias[r - 1].0 };
            let k1 = if r == plan.layers.len() - 1 { n } else { vias[r].0 };
            // A branch ends on its trunk's drawn copper (D5 net trees, `end_at`), else at its vertex.
            // edge-clear: a pad end whose centre breaks a static clearance ends at its anchor (`pad_end`).
            // exist-term r4: a run between a lead end and its via there is none (the lead is
            // drawn up to the via below).
            let at_lead = |end: usize, j: usize| vias.get(j).is_some_and(|v| self.lead_via.get(&(w, end)) == Some(&v.1));
            if (r == 0 && at_lead(0, 0)) || (r == plan.layers.len() - 1 && r > 0 && at_lead(1, r - 1)) {
                continue;
            }
            let s = if r == 0 { self.run_end(w, 0) } else { vias[r - 1].1 };
            let e = if r == plan.layers.len() - 1 { self.run_end(w, 1) } else { vias[r].1 };
            let layer = plan.layers[r];
            let lid = self.layer_id(layer);
            let last = plan.layers.len() - 1;
            // M-C: the plan's necked stretches (width in P2); the drawing realises them.
            let pneck = self.plan_neck(w);
            let (res, band, band_len) = self.run_band(w, r, last, layer, (s, e));
            let run = Run { r, last, k0, k1, s, e, layer, lid, cut: self.cut_class(w, r, band.is_some()), pneck, band, band_len };
            let mut rt = RunTry { res, ..RunTry::default() };
            let ok = self.run_ladder(w, &run, &mut rt, &mut out, &mut committed, ids) || (self.force && self.force_run(w, &run, &mut rt, &mut out, &mut committed, ids));
            let RunTry { mut res, mut adopt, mut last_reason, last_viol, tried, .. } = rt;
            // A reserved band no attempt drew from leaves with its run.
            for h in adopt.take().into_iter().flatten().chain(res.take().map(|x| x.handles).into_iter().flatten()) {
                self.uncommit(h);
            }
            if !ok {
                // Never a blank reason (M6 F-1): when no attempt produced copper to check (the
                // exact path had no result and no later attempt ran), the wire still fails as a
                // drawing failure, so the never-drop pass draws it (its key is "drawing:") and the
                // report names why.
                last_reason = failed_run_reason(std::mem::take(&mut last_reason), self.model, lid);
                if let (Some(v), Some(pts)) = (last_viol.as_ref(), tried.last()) {
                    let pts = pts.clone();
                    self.diagnose(w, layer, k0, k1, s, e, v, &pts);
                }
                if crate::dbg::on("TOPO_DUMP") {
                    self.fails.push((w, layer, tried, last_reason.clone()));
                }
                for id in committed {
                    self.uncommit(id);
                }
                out.ok = false;
                out.reason = last_reason;
                out.items.clear();
                out.runs.clear();
                return out;
            }
        }
        self.finish_wire(w, vias, out, committed, ids)
    }

    /// 5.4 `[search] branch_relocate`: the plan and vias of wire `w` with the junction points the
    /// plan moved as zero-size vias that keep the layer (never emitted); `None`: no junction moved. O(vias).
    #[allow(clippy::type_complexity)]
    pub(super) fn split_plan(&self, w: WireId, plan: &Plan, vias: &[(usize, Vec2, ViaSize)]) -> Option<(Plan, Vec<(usize, Vec2, ViaSize)>)> {
        let sp = self.split_at.get(&w).filter(|v| !v.is_empty())?;
        let mut ev: Vec<(usize, Vec2, ViaSize, Option<usize>)> = vias.iter().enumerate().map(|(i, v)| (v.0, v.1, v.2, Some(i))).collect();
        for &(k, p) in sp {
            if !vias.iter().any(|v| v.0 == k) {
                ev.push((k, p, ViaSize { d: 0, drill: 0 }, None));
            }
        }
        ev.sort_by_key(|e| (e.0, e.3.is_some()));
        let mut layers = vec![plan.layers[0]];
        for e in &ev {
            let l = match e.3 {
                Some(i) => plan.layers[i + 1],
                None => *layers.last().expect("one layer"),
            };
            layers.push(l);
        }
        Some((Plan { layers, vias: ev.iter().map(|e| (e.0, e.0)).collect(), at: ev.iter().map(|e| e.0).collect() }, ev.iter().map(|e| (e.0, e.1, e.2)).collect()))
    }

    /// The band of run `r` (of `0..=last`) of wire `w` on `layer` from `s` to `e` (M3 `[drawing] realise
    /// = "erbs"`): the reservation the joint commit made for it (TW2), its ERBS (re-anchored at an
    /// elongated pad's tip, `pad_tip_anchor`) and the band length. O(runs of the wire).
    #[allow(clippy::type_complexity)]
    pub(super) fn run_band(&mut self, w: WireId, r: usize, last: usize, layer: usize, (s, e): (Vec2, Vec2)) -> (Option<super::super::joint::Reserved>, Option<Vec<Vec2>>, f64) {
        // M3 `[drawing] realise = "erbs"`: the run's ERBS first (attempt -1), checked like any
        // attempt against the copper drawn so far; the ladder below is the counted fallback.
        let rb = self.erbs.get(&w).and_then(|v| v.iter().find(|b| b.layer == layer && (b.s - s).len() < 1000.0 && (b.e - e).len() < 1000.0));
        if rb.is_none() && !self.erbs.is_empty() {
            // TW2: why the run has no band (result.json route.erbs.no_band_list).
            let on_layer = self.erbs.get(&w).map(|v| v.iter().filter(|b| b.layer == layer).map(|b| (b.s - s).len().max((b.e - e).len())).fold(f64::INFINITY, f64::min));
            let why = match on_layer {
                None => ("no stretch", 0),
                Some(d) if d.is_infinite() => ("other layer", 0),
                Some(d) => ("ends moved", d.round() as i64),
            };
            self.joint.no_band.insert((w, r), (layer as u32, why.0, why.1));
        }
        let band_len = rb.map_or(0.0, |b| b.band_len);
        let band = rb.map(|b| b.path.clone());
        // TW2: the run's band as the joint commit reserved it (`super::super::joint`): attempt -1
        // adopts its committed copper (`adopt`) instead of checking it against the copper
        // drawn so far. From here on it is this wire's copper.
        let mut res = self.joint.reserved.remove(&(w, r));
        for h in res.iter().flat_map(|x| &x.handles) {
            self.joint.owner.remove(h);
        }
        // draw-via-neck C (`[drawing] pad_tip_anchor`, r3): a band that reaches its own
        // elongated pad through the pad's side is re-anchored at the tip here, when the run
        // is drawn: the wires drawn before it are in the index as drawn (their octilinear
        // shapes, which leave their bands), the others as the joint commit reserved them, so
        // the anchor takes no room their copper holds (r2 decided it before the joint commit
        // from the bands alone: esp IO8_SCL lost its reserved band). The run's reservation
        // (the old tail) goes; the anchored band is then checked like any attempt -1.
        let band = match band {
            // r5: a reserved run's anchor was decided before any run was drawn
            // (`tip_anchor_reserved`, order-free); only runs without a reservation here.
            Some(b) if self.opts.pad_tip_anchor && res.is_none() && b.len() >= 2 && (r == 0 || r == last) => {
                let mut skip: Vec<usize> = res.iter().flat_map(|x| &x.handles).map(|&h| self.handles[h].0).collect();
                skip.sort_unstable();
                let mut p = b.clone();
                let mut moved = false;
                for end in [0usize, 1] {
                    if (end == 0 && r != 0) || (end == 1 && r != last) {
                        continue;
                    }
                    if let Some(np) = self.tip_anchor_path(w, end, layer, &p, &skip) {
                        p = np;
                        moved = true;
                    }
                }
                if moved {
                    for h in res.take().map(|x| x.handles).into_iter().flatten() {
                        self.uncommit(h);
                    }
                    self.stats.tip_anchored += 1;
                    // The wires drawn after it read its band (corridors, class test) as drawn.
                    if let Some(rb) = self.erbs.get_mut(&w).and_then(|v| v.iter_mut().find(|b| b.layer == layer && (b.s - s).len() < 1000.0 && (b.e - e).len() < 1000.0)) {
                        rb.path = p.clone();
                    }
                    Some(p)
                } else {
                    Some(b)
                }
            }
            other => other,
        };
        (res, band, band_len)
    }

    /// DR-5: the attempt ladder of a run (one rung per attempt, [`Drawer::attempt_pts`]): each
    /// attempt's copper checked against the copper drawn so far ([`Drawer::attempt_check`]), the
    /// first legal one finished and committed ([`Drawer::legal_finish`]). True: drawn. Force mode
    /// keeps every attempt with its violations in `rt.cands` for [`Drawer::force_run`].
    pub(super) fn run_ladder(&mut self, w: WireId, run: &Run, rt: &mut RunTry, out: &mut WireOut, committed: &mut Vec<usize>, ids: &mut Vec<usize>) -> bool {
        let st = self.st;
        let wi = &st.wires[w];
        let Run { k0, k1, layer, ref band, .. } = *run;
        let ladder: Vec<isize> = if self.opts.realise == crate::model::Realise::Erbs {
            if band.is_none() {
                self.stats.erbs_none += 1;
            }
            std::iter::once(-1).chain((0..6).filter(|&a| a != 2)).chain(std::iter::once(ERBS_KEPT)).collect()
        } else {
            (0..6).filter(|&a| a != 2).collect()
        };
        for attempt in ladder {
            // -1 (`realise = "erbs"`): the run's ERBS;
            // 0: the exact taut path at the nominal width; 1: the same with the plan's necked
            // stretches (M-C; TopoR 6.3 manual p. 56: the minimum width only where no other
            // path is available), only when the plan necks the wire; 2: not on the ladder (the
            // drawing's own pad-end necks, removed 2026-11-18); 3..5: S2a's funnel + repair attempts.
            let restored = attempt == ERBS_KEPT;
            if attempt >= 0 && rt.kept.is_none() {
                // A reserved band that did not end the run at attempt -1 leaves with it.
                for h in rt.adopt.take().into_iter().flatten().chain(rt.res.take().map(|x| x.handles).into_iter().flatten()) {
                    self.uncommit(h);
                }
            }
            if self.test.no_sequential && band.is_some() && (0..ERBS_KEPT).contains(&attempt) {
                continue;
            }
            if restored && rt.kept.is_none() {
                continue;
            }
            let Some(pts) = self.attempt_pts(w, run, rt, attempt) else { continue };
            if !restored {
                rt.tried.push(pts.clone());
            }
            // keep-legal-vias: the walls this run passes on the wrong side, as violations (force mode)
            let mut wall_v: Vec<Viol> = Vec::new();
            if attempt >= 3 && !restored {
                let walls = self.via_walls(w, k0, k1, layer);
                let hits: Vec<Vec2> = pts.windows(2).flat_map(|x| walls.iter().filter(move |&&(c, d)| seg_proper(x[0], x[1], c, d)).map(|&(c, _)| c)).collect();
                if !hits.is_empty() {
                    rt.last_reason = "drawing: passes a via of another net on the wrong side (topology)".to_string();
                    // CB-1 DR-6: never accepted as legal, force mode included. Force mode (never
                    // drop) meets the walls of the plan-site vias a failed wire keeps until never
                    // drop draws it (keep-legal-vias; every other live via's wire is drawn by
                    // then and `via_walls` skips drawn wires): there the run is a candidate
                    // priced as a short against that via (its wire has to cross the run).
                    if !self.force {
                        continue;
                    }
                    wall_v = hits.into_iter().map(|c| Viol { kind: "short", at: c, layer: run.lid, depth_nm: wi.w.max(1.0), len_nm: wi.w.max(1.0), against: "via of a wire not drawn yet, passed on the wrong side".into(), via: false, src: ViolSrc::default() }).collect();
                }
            }
            let (pts, items, pneck_out, rep) = self.attempt_check(w, run, rt, attempt, pts);
            if !wall_v.is_empty() {
                let (_, mut vs, lazy) = self.lazy_cand(w, &items, &rep);
                vs.extend(wall_v);
                let lazy = lazy.filter(|r| !r.violations.is_empty());
                let price = if lazy.is_some() { f64::NAN } else { vs.iter().map(Viol::amount).sum() };
                rt.cands.push((price, pts.clone(), items.clone(), vs, attempt_label(attempt), lazy));
                continue;
            }
            if rep.violations.is_empty() && !self.track_own_pad_ok(w, &items) {
                rt.last_reason = "drawing: a track grazes a pad or via of its own net (KiCad minimum connection width)".to_string();
                if self.force {
                    let vs = self.graze_viols(w, &items);
                    rt.cands.push((vs.iter().map(Viol::amount).sum(), pts.clone(), items.clone(), vs, attempt_label(attempt), None));
                }
                continue;
            }
            if rep.violations.is_empty() {
                if self.legal_finish(w, run, rt, attempt, (pts, items, pneck_out), out, committed, ids) {
                    return true;
                }
                continue;
            }
            if self.force {
                let (price, vs, lazy) = self.lazy_cand(w, &items, &rep);
                rt.cands.push((price, pts.clone(), items.clone(), vs, attempt_label(attempt), lazy));
            }
            let v = &rep.violations[0];
            rt.last_viol = Some(v.clone());
            if crate::dbg::on("TOPO_DEBUG") {
                eprintln!("wire {w} net {} layer {layer} attempt {attempt} k {k0}..{k1}: viol {} gap {} req {} pts {:?}", wi.net, v.against, v.gap, v.required, pts.iter().map(|p| (p.x.round() as i64 / 1000, -p.y.round() as i64 / 1000)).collect::<Vec<_>>());
            }
            rt.last_reason = format!(
                "drawing: {} gap {:.3} mm < {:.3} mm against {} on layer {}",
                if wi.w > 0.0 { "clearance" } else { "gap" },
                v.gap as f64 / 1e6,
                v.required as f64 / 1e6,
                v.against,
                self.model.layers.iter().find(|l| l.id == v.layer).map_or(v.layer.to_string(), |l| l.name.clone())
            );
        }
        false
    }

    /// DR-5: the points of `attempt` on the run's ladder: -1 (`realise = "erbs"`) the run's ERBS;
    /// 0 the exact taut path at the nominal width; 1 the same with the plan's necked stretches;
    /// 3..5 S2a's funnel + repair attempts; [`ERBS_KEPT`] the ERBS the length factor parked.
    /// `None`: the rung has no path for this run. O(the rung's path search).
    pub(super) fn attempt_pts(&mut self, w: WireId, run: &Run, rt: &RunTry, attempt: isize) -> Option<Vec<Vec2>> {
        let Run { k0, k1, s, e, layer, pneck, ref band, .. } = *run;
        if self.force && self.test.forced_straight {
            return (3..ERBS_KEPT).contains(&attempt).then(|| vec![s, e]);
        }
        let pts = match attempt {
            ERBS_KEPT => rt.kept.as_ref().map(|k| k.2.clone()).unwrap_or_default(),
            ..=-1 => match band {
                Some(b) if b.len() >= 2 => {
                    let mut b = b.clone();
                    b[0] = s;
                    let n = b.len();
                    b[n - 1] = e;
                    b
                }
                _ => return None,
            },
            0 if self.test.straight_seq && band.is_some() => vec![s, e],
            1 if pneck.is_none() => return None,
            0 | 1 => {
                let base = self.base_polyline(w, k0, k1, s, e, 0);
                let t_ex = std::time::Instant::now();
                let fixed = self.exact_fix(w, k0, k1, layer, base, if attempt == 1 { pneck } else { None });
                self.stats.exact_s += t_ex.elapsed().as_secs_f64();
                match fixed {
                    Some(p) => p,
                    None => {
                        self.stats.exact_none += 1;
                        return None;
                    }
                }
            }
            _ => self.run_polyline(w, k0, k1, s, e, (attempt - 3) as usize, layer),
        };
        Some(pts)
    }

    /// DR-5: the copper of `attempt` on `pts` and its check against the copper drawn so far: a
    /// reserved band adopted as committed (attempt -1), the plan's necks where the full width
    /// breaks a rule, an ERBS's own octilinear form where the any-angle one does. O(checker query).
    pub(super) fn attempt_check(&mut self, w: WireId, run: &Run, rt: &mut RunTry, attempt: isize, pts: Vec<Vec2>) -> (Vec<Vec2>, Vec<Item>, NeckOut, CheckReport) {
        let st = self.st;
        let wi = &st.wires[w];
        let Run { r, last, k0, k1, layer, lid, pneck, .. } = *run;
        let restored = attempt == ERBS_KEPT;
        let RunTry { res, adopt, kept, erbs_octi, .. } = rt;
        let adopted = if attempt < 0 { res.take() } else { None };
        let mut items = if restored {
            kept.as_ref().map(|k| k.3.clone()).unwrap_or_default()
        } else if let Some(x) = &adopted {
            x.items.clone()
        } else {
            self.run_items(w, layer, &pts)
        };
        let mut pneck_out: Option<(f64, [f64; super::super::exact::NECK_ZONES])> = if restored {
            kept.as_ref().and_then(|k| k.4)
        } else {
            adopted.as_ref().and_then(|x| x.pneck)
        };
        // A reserved band passed the joint check against every band and static item.
        let full = if restored || adopted.is_some() { CheckReport::default() } else { self.checker.check_against(&self.idx, &items, &[]) };
        if let Some(x) = adopted {
            *erbs_octi = x.octi;
            *adopt = Some(x.handles);
        }
        if pneck.is_some() && !full.violations.is_empty() && crate::dbg::on("TOPO_NECKDBG") {
            let nm = self.model.net_name(wi.net).unwrap_or("?");
            let vs: Vec<String> = full.violations.iter().map(|v| {
                let it = &items[v.item.min(items.len().saturating_sub(1))];
                format!("{}@L{} gap {} req {} item {} {:?}", v.against, v.layer, v.gap, v.required, v.item, it)
            }).collect();
            eprintln!("NECKWHY wire {w} net {nm} run {r} attempt {attempt} L{layer} pts {:?} full-width violations {vs:?}", pts.iter().map(|p| ((p.x / 1e3).round() / 1e3, (-p.y / 1e3).round() / 1e3)).collect::<Vec<_>>());
        }
        let mut rep = match &pneck {
            _ if full.violations.is_empty() => full,
            Some(pn) => match self.plan_neck_run(w, lid, &pts, pn) {
                Some((wn, its, ls)) => {
                    items = its;
                    pneck_out = Some((wn, ls));
                    CheckReport::default()
                }
                None => {
                    // draw-via-neck B: no width passes (a violation the width cannot
                    // remove): the widest width that adds none to the floor's, necked
                    // only where that changes something.
                    let wn = if self.opts.neck_trim { self.plan_neck_widest(w, lid, &pts, pn) } else { pn.min_w };
                    let nk = if self.opts.neck_trim { self.fit_neck(w, lid, &pts, pn, wn) } else { *pn };
                    items = self.neck_items(w, lid, &pts, &nk, wn).0;
                    self.checker.check_against(&self.idx, &items, &[])
                }
            },
            None => full,
        };
        // The ERBS is any-angle; the wires drawn before it were made octilinear, which
        // moves their corners outwards (an octagon's vertex lies at rho / cos 22.5 deg),
        // into the room this ERBS keeps at the exact pitch. Its own octilinear form keeps
        // the same pitch to them (Dayan 1997 PDF p. 33, Fig. 11: octilinear spokes
        // approximate the arc), so it is checked before the ladder takes over.
        let mut pts = pts;
        if attempt < 0 && !rep.violations.is_empty() && self.octi.on && pts.len() >= 2 {
            let exits = [if r == 0 { self.pad_exit(w, 0, pts[1]) } else { None }, if r == last { self.pad_exit(w, 1, pts[pts.len() - 2]) } else { None }];
            if let Some(o) = self.octilinear(w, k0, k1, layer, &pts, None, exits, None) {
                if let Some((its, pn)) = self.realise(w, layer, lid, &o.pts, &pneck) {
                    self.stats.octi_asis += o.asis;
                    self.stats.octi_asis_below += o.asis_below;
                    pts = o.pts;
                    items = its;
                    pneck_out = pn;
                    rep = CheckReport::default();
                    self.stats.erbs_octi += 1;
                    *erbs_octi = true;
                }
            }
        }
        (pts, items, pneck_out, rep)
    }

    /// DR-5: the finish of a legal attempt (M-45): its octilinear form ([`Drawer::legal_octi`]),
    /// pulled taut (P6 (c)), the M3 length factor of an ERBS against a sequential run
    /// ([`Drawer::length_factor`]), then committed ([`Drawer::commit_run`]) with its gap violations,
    /// necks, statistics and source. False: the ladder goes on (an ERBS parked by the length
    /// factor, or no octilinear form where any-angle is forbidden). O(octilinear DP + checker query).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn legal_finish(&mut self, w: WireId, run: &Run, rt: &mut RunTry, attempt: isize, (pts, items, pneck_out): RunCopper, out: &mut WireOut, committed: &mut Vec<usize>, ids: &mut Vec<usize>) -> bool {
        let st = self.st;
        let wi = &st.wires[w];
        let Run { r, k0, k1, layer, lid, pneck, ref band, band_len, cut, .. } = *run;
        let restored = attempt == ERBS_KEPT;
        // M-45: the legal taut run redrawn octilinear where that keeps every rule
        // (`super::super::octi`); else the taut run stays (its any-angle stretches priced).
        let (mut pts, mut items, mut pneck_out) = (pts, items, pneck_out);
        // Debug (`TOPO_ERBS_DEBUG`): the run before its octilinear form and pull.
        let pre_octi = (band.is_some() && crate::dbg::on("TOPO_ERBS_DEBUG")).then(|| pts.clone());
        // first-draw-45 r9 forensics (`TOPO_RUNPROV`): the run's octilinear outcome.
        let mut otag: &str = if restored { "erbs-kept" } else { "skip" };
        if self.octi.on && restored && crate::dbg::on("TOPO_OCTIDBG") {
            eprintln!("OCTISKIP wire {w} net {} L{layer} restored {restored} from ({:.4},{:.4})", wi.net, pts[0].x / 1e6, -pts[0].y / 1e6);
        }
        if self.octi.on && pts.len() >= 2 && !restored {
            let Some(tag) = self.legal_octi(w, run, rt, attempt, &mut pts, &mut items, &mut pneck_out) else { return false };
            otag = tag;
        }
        // P6 (c): pulled taut in its corridor (no bumps, no spikes). An ERBS is taut
        // by construction, and keeps the room of the wires not drawn yet.
        if self.opts.draw_pull_taut && attempt >= 0 && !restored {
            if let Some((p2, its2, pn2)) = self.pull_taut(w, k0, k1, layer, lid, &pts, &pneck) {
                if crate::dbg::on("TOPO_OCTIDBG") {
                    eprintln!("PULL wire {w} {:?} -> {:?}", pts.iter().map(|p| (p.x / 1e6, -p.y / 1e6)).collect::<Vec<_>>(), p2.iter().map(|p| (p.x / 1e6, -p.y / 1e6)).collect::<Vec<_>>());
                }
                self.stats.pulled += pts.len() - p2.len();
                pts = p2;
                items = its2;
                pneck_out = pn2;
            }
        }
        // M3 length factor: the ERBS against a sequential run (`erbs_vs_sequential`).
        let Some(((pts, items, pneck_out), src, replaced)) = self.length_factor(w, run, rt, attempt, (pts, items, pneck_out), &mut otag, pre_octi.as_ref()) else { return false };
        let adopted = match rt.adopt.take() {
            // The reserved band's copper is already in the index.
            Some(hs) if src < 0 => Some(hs),
            other => {
                for h in other.into_iter().flatten() {
                    self.uncommit(h);
                }
                None
            }
        };
        self.commit_run(w, run, &pts, &items, adopted, committed, ids);
        // TW2 `[drawing] erbs_gap_keep_max_mm`: a band kept across a model gap
        // carries the gap as its violation when it is drawn second (no hiding).
        if src < 0 {
            let mut gv = self.gap_viols(w, r, &items);
            let base = self.run_src(w, "gap_kept", "band", "", "kept", r, false, pneck.is_some(), &items);
            self.tag_viols(&mut gv, &base);
            out.viol.extend(gv);
        }
        if let (Some((wn, ls)), Some(pn)) = (pneck_out, pneck.as_ref()) {
            if wn < wi.w {
                for (z, l) in pn.ends.iter().zip(ls) {
                    if let (Some((c, _)), true) = (z, l > 0.0) {
                        out.necks.push((*c, wn, l));
                        self.neck_why.entry(w).or_default().push(serde_json::json!({"kind": "plan neck", "run": r, "zone_centre": super::super::trace::pt(*c), "w_mm": wn / 1e6, "len_mm": l / 1e6, "how": "the plan necks this wire here (M-C plan neck): the run drawn at the widest width that fits the plan's zone, the zone trimmed to where that width is needed"}));
                    }
                }
            }
        }
        // Debug (`TOPO_ERBS_DEBUG`): how each run of the ERBS drawing was drawn.
        if band.is_some() && crate::dbg::on("TOPO_ERBS_DEBUG") {
            eprintln!("ERBS draw wire {w} net {} L{layer} k {k0}..{k1}: src {src} len {:.3} band {:.3} replaced {replaced}", wi.net, poly_len(&pts) / 1e6, band_len / 1e6);
            let mm = |v: &[Vec2]| v.iter().map(|p| ((p.x / 1e3).round() / 1e3, (-p.y / 1e3).round() / 1e3)).collect::<Vec<_>>();
            eprintln!("  pre {:?}\n  drawn {:?}", pre_octi.as_deref().map(mm), mm(&pts));
        }
        if src < 0 {
            self.stats.erbs_ok += 1;
        } else if src <= 2 {
            self.stats.exact_ok += 1;
        } else {
            self.stats.fallback_ok += 1;
        }
        // A run the length factor gave to a sequential run is no fallback (the check
        // did not reject its ERBS): `erbs_long_replaced` counts it.
        if src >= 0 && band.is_some() && !replaced {
            self.stats.erbs_fallback += 1;
        }
        run_prov("ladder", w, wi.net, layer, src, otag, &pts);
        out.items.extend(items);
        out.runs.push((layer, pts));
        out.run_src.push(if self.opts.realise != crate::model::Realise::Erbs {
            super::super::joint::RunSrc::Seq
        } else if src < 0 {
            super::super::joint::RunSrc::Erbs { octi: rt.erbs_octi, octi_vs_band: rt.octi_vs_band }
        } else if replaced {
            super::super::joint::RunSrc::Replaced
        } else {
            super::super::joint::RunSrc::Cut(cut)
        });
        true
    }

    /// M-45: the legal taut run redrawn octilinear where that keeps every rule (`super::super::octi`), in
    /// place; else the taut run stays (its any-angle stretches priced). Its outcome tag
    /// (`TOPO_RUNPROV`); `None`: any-angle is forbidden and no octilinear form keeps the rules.
    /// O(octilinear DP + checker query).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn legal_octi(&mut self, w: WireId, run: &Run, rt: &mut RunTry, attempt: isize, pts: &mut Vec<Vec2>, items: &mut Vec<Item>, pneck_out: &mut NeckOut) -> Option<&'static str> {
        let st = self.st;
        let wi = &st.wires[w];
        let Run { r, last, k0, k1, layer, lid, pneck, .. } = *run;
        let (ps, pe) = (r == 0, r == last);
        let t_o = std::time::Instant::now();
        let wneck = if pneck_out.is_some() || attempt == 1 { pneck } else { None };
        let exits = [if ps { self.pad_exit(w, 0, pts[1]) } else { None }, if pe { self.pad_exit(w, 1, pts[pts.len() - 2]) } else { None }];
        let got = self.octilinear(w, k0, k1, layer, pts, wneck, exits, None);
        let dbg = crate::dbg::on("TOPO_OCTIDBG");
        let real = |o_pts: &[Vec2]| self.realise(w, layer, lid, o_pts, &pneck);
        let tag = match got {
            Some(o) => match real(&o.pts) {
                Some((its, pn)) => {
                    self.stats.octi_asis += o.asis;
                    self.stats.octi_asis_below += o.asis_below;
                    *pts = o.pts;
                    *items = its;
                    *pneck_out = pn;
                    self.stats.octi_ok += 1;
                    if attempt < 0 {
                        // The adopted band gives way to its own octilinear form.
                        rt.erbs_octi = true;
                        for h in rt.adopt.take().into_iter().flatten() {
                            self.uncommit(h);
                        }
                    }
                    "ok"
                }
                None => {
                    // TW2 (lead Q1): the D11 transform's share, counted.
                    if attempt < 0 && rt.adopt.is_some() && self.hits_band(w, layer, &o.pts) {
                                        rt.octi_vs_band = true;
                    }
                    if dbg {
                        eprintln!("OCTIREJ wire {w} pts {:?}", o.pts.iter().map(|p| (p.x / 1e6, -p.y / 1e6)).collect::<Vec<_>>());
                    }
                    self.stats.octi_rejected += 1;
                    "rejected"
                }
            },
            None => "none",
        };
        if dbg {
            let (any, _) = super::super::octi::breaks(pts);
            eprintln!(
                "OCTI wire {w} net {} L{layer} attempt {attempt} {tag}: {} pts, any-angle {} stretches {:.3} mm, from ({:.3},{:.3}) to ({:.3},{:.3})",
                wi.net,
                pts.len(),
                any.len(),
                any.iter().map(|a| a.2).sum::<f64>() / 1e6,
                pts[0].x / 1e6,
                -pts[0].y / 1e6,
                pts[pts.len() - 1].x / 1e6,
                -pts[pts.len() - 1].y / 1e6
            );
        }
        self.stats.octi_s += t_o.elapsed().as_secs_f64();
        if self.octi.any_forbidden && !super::super::octi::breaks(pts).0.is_empty() {
            rt.last_reason = "drawing: no octilinear geometry for this run ([drawing] any_angle = \"forbidden\")".to_string();
            if self.force {
                rt.cands.push((0.0, pts.clone(), items.clone(), Vec::new(), attempt_label(attempt), None));
            }
            return None;
        }
        Some(tag)
    }

    /// M3 length factor (`erbs_vs_sequential`): a legal ERBS priced past its band is parked in
    /// `rt.kept` (`None`: the ladder goes on to draw a sequential run to compare); a sequential
    /// run against a parked ERBS replaces it only when shorter by the margin and in the plan's
    /// class (round i), else the ERBS is drawn. The run's copper, its source attempt and
    /// whether it replaced the ERBS. O(class test).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn length_factor(&mut self, w: WireId, run: &Run, rt: &mut RunTry, attempt: isize, c: RunCopper, otag: &mut &'static str, pre_octi: Option<&Vec<Vec2>>) -> Option<(RunCopper, isize, bool)> {
        let st = self.st;
        let wi = &st.wires[w];
        let Run { layer, band_len, .. } = *run;
        let restored = attempt == ERBS_KEPT;
        let (mut pts, mut items, mut pneck_out) = c;
        let mut src = if restored { -1 } else { attempt };
        let mut replaced = false;
        if attempt < 0 {
            let le = poly_len(&pts);
            let pe = erbs_length_price(le, band_len, self.opts.erbs_length_weight);
            if erbs_vs_sequential(pe, band_len, self.opts.erbs_margin, None).is_some() {
                self.stats.erbs_long += 1;
                rt.kept = Some((pe, le, pts, items, pneck_out));
                return None;
            }
        } else if restored {
            if let Some(k) = rt.kept.take() {
                self.erbs_long.push((w, layer, k.1, band_len, f64::NAN, false));
            }
        } else if let Some(k) = rt.kept.take() {
            let ls = poly_len(&pts);
            replaced = erbs_vs_sequential(k.0, band_len, self.opts.erbs_margin, Some(ls)) == Some(true);
            // Round i: a competitor that crosses an undrawn wire's path with another
            // parity than the ERBS left the plan's class (`competitor_keeps_class`).
            if replaced && !self.test.no_class_keep {
                if self.class_ref.is_none() {
                    self.class_ref = Some(self.build_class_ref());
                }
                let (st, drawn) = (self.st, &self.drawn_once);
                let keep = |o: WireId| class_test_wire(w, wi.net, o, st.wires[o].alive, st.wires[o].net, drawn[o]);
                let cr = self.class_ref.as_ref().expect("built");
                let (xs, xe) = (cr.crossings(&pts, layer, &keep), cr.crossings(&k.2, layer, &keep));
                if crate::dbg::on("TOPO_ERBS_DEBUG") {
                    eprintln!("ERBS class check wire {w} L{layer}: competitor {xs:?}, the ERBS {xe:?}");
                }
                if !competitor_keeps_class(&xs, &xe) {
                    if crate::dbg::on("TOPO_ERBS_DEBUG") {
                        eprintln!("ERBS class kept wire {w} net {} L{layer}: competitor {:.3} mm crosses {xs:?}, the ERBS {xe:?}; pre {:?}", wi.net, ls / 1e6, pre_octi.as_ref().map(|v| v.len()));
                    }
                    replaced = false;
                    self.stats.erbs_class_kept += 1;
                }
            }
            self.erbs_long.push((w, layer, k.1, band_len, ls, replaced));
            if replaced {
                self.stats.erbs_long_replaced += 1;
                for h in rt.adopt.take().into_iter().flatten() {
                    self.uncommit(h);
                }
            } else {
                (pts, items, pneck_out, src) = (k.2, k.3, k.4, -1);
                *otag = "erbs-long-kept";
            }
        }
        Some(((pts, items, pneck_out), src, replaced))
    }

    /// DR-5: a run's copper into the index (`adopted`: a reserved band's handles, already in it) and
    /// into `committed` / `ids`; the run's crossings recorded at its first item. O(items x log n).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn commit_run(&mut self, w: WireId, run: &Run, pts: &[Vec2], items: &[Item], adopted: Option<Vec<usize>>, committed: &mut Vec<usize>, ids: &mut Vec<usize>) {
        let first = committed.len();
        match adopted {
            Some(hs) => {
                committed.extend(&hs);
                ids.extend(&hs);
            }
            None => {
                for it in items {
                    let id = self.commit(it);
                    committed.push(id);
                    ids.push(id);
                }
            }
        }
        if let Some(&h) = committed.get(first) {
            self.record_crossings(w, run.k0, run.k1, pts, h);
        }
    }

    /// DR-5, never drop (M-B1): the attempt with the least violation price is written; the
    /// funnels before the repair are candidates too (the repair's bumps can make a
    /// violation worse where no legal path exists, e.g. a gap too narrow for the track), and the
    /// relaxed exact paths ([`Drawer::forced_cands`]). The pick's octilinear form
    /// ([`Drawer::forced_octi`]), pull and necks ([`Drawer::forced_necks`]), committed with its
    /// violations. True: drawn. O(candidates x checker query).
    pub(super) fn force_run(&mut self, w: WireId, run: &Run, rt: &mut RunTry, out: &mut WireOut, committed: &mut Vec<usize>, ids: &mut Vec<usize>) -> bool {
        let st = self.st;
        let wi = &st.wires[w];
        let Run { r, k0, k1, layer, pneck, cut, .. } = *run;
        rt.cands.extend(self.forced_cands(w, run));
        let pick = self.pick_forced(w, &mut rt.cands);
        if crate::dbg::on("TOPO_FORCEDBG") {
            for c in &rt.cands {
                // A candidate the bound ruled out is not priced: "unpriced", graze violations only.
                eprintln!("FORCED wire {w} layer {layer} k {k0}..{k1}: {} price {}, {} pts, viols {:?}", c.4, if c.5.is_some() { "unpriced".to_string() } else { format!("{:.1}", c.0) }, c.1.len(), c.3.iter().map(|v| (v.kind, v.against.clone(), (v.depth_nm / 1e3).round(), (v.len_nm / 1e3).round())).collect::<Vec<_>>());
            }
        }
        // Shorts first, then the total violation price (a funnel run through a via must
        // not beat a relaxed run that only grazes clearances).
        let Some((_, pts, items, vs, src, _)) = pick.and_then(|j| std::mem::take(&mut rt.cands).into_iter().nth(j)) else { return false };
        // M-45, forced-draw (docs/dev/design/forced-draw.md): the forced run's
        // octilinear forms by the first draw's DP, its clearance priced at the full
        // rule, a short priced like a clearance unit and shorts first (two variants:
        // the DP prices per leg, the key per object), and the cheapest of the taut run
        // and its forms by one graded key (shorts first, then violation + style +
        // length), measured by the checker.
        let (mut pts, mut items, mut vs) = (pts, items, vs);
        let mut ftag = "skip";
        if self.octi.on && pts.len() >= 2 {
            ftag = self.forced_octi(w, run, &mut pts, &mut items, &mut vs);
        }
        // P6 (c): the forced run pulled taut too, where its violation price does not rise.
        if self.opts.draw_pull_taut && pneck.is_none() {
            if let Some(p2) = self.pull_pts(w, k0, k1, layer, &pts, Some(viol_key(&vs))) {
                let its = self.run_items(w, layer, &p2);
                let rep = self.checker.check_against(&self.idx, &its, &[]);
                let mut v2 = self.viols_of(&its, &rep);
                v2.extend(self.graze_viols(w, &its));
                if key_le(viol_key(&v2), viol_key(&vs)) {
                    self.stats.pulled += pts.len() - p2.len();
                    pts = p2;
                    items = its;
                    vs = v2;
                }
            }
        }
        // Counted, never silent: a forced run that keeps free-angle stretches.
        if self.octi.on {
            let any = super::super::octi::breaks(&pts).0;
            if !any.is_empty() {
                self.stats.forced_free_runs += 1;
                self.stats.forced_free_stretches += any.len();
                self.stats.forced_free_mm += any.iter().map(|a| a.2).sum::<f64>() / 1e6;
            }
        }
        match src {
            "relaxed" => self.stats.forced_relaxed += 1,
            "relaxed-local" => {
                self.stats.forced_relaxed += 1;
                self.stats.forced_relax_local += 1;
            }
            "funnel" => self.stats.forced_funnel += 1,
            _ => self.stats.forced_attempt += 1,
        }
        // The plan's necks on the forced run (its candidates draw the necked zones at
        // the floor): a run that came out legal takes the widest width the checker
        // accepts, each zone trimmed to the stretch this geometry needs (the forced
        // geometry is not the plan's, so the zones measured on the plan's edges do not
        // describe it; TopoR 6.3 manual p. 56: the minimum width only where needed);
        // the narrowed stretches are recorded either way (p. 72: shrinkages).
        let fnecks = self.forced_necks(w, run, &pts, &mut items, &vs);
        self.commit_run(w, run, &pts, &items, None, committed, ids);
        out.necks.extend(fnecks);
        run_prov("forced", w, wi.net, layer, src, ftag, &pts);
        let n_items = items.len();
        out.items.extend(items);
        out.runs.push((layer, pts));
        out.run_src.push(if self.opts.realise != crate::model::Realise::Erbs { super::super::joint::RunSrc::Seq } else { super::super::joint::RunSrc::Forced { erbs: src == "erbs", class: cut } });
        let base = self.run_src(w, "forced_run", src, ftag, if self.opts.realise != crate::model::Realise::Erbs { "" } else { cut.name() }, r, rt.last_reason.contains("wrong side"), pneck.is_some(), &out.items[out.items.len() - n_items..]);
        self.tag_viols(&mut vs, &base);
        out.viol.extend(vs);
        true
    }

    /// Never drop: the forced run's extra candidates: the exact path with the clearance relaxed by the
    /// least amount that gives one (fractions of clearance + half width, then two bisection steps):
    /// the geometry with the shallowest violation the sleeve allows; then the funnels before the
    /// repair. O(relax steps x exact path + checker query).
    pub(super) fn forced_cands(&mut self, w: WireId, run: &Run) -> Vec<ForcedCand> {
        let st = self.st;
        let wi = &st.wires[w];
        let Run { k0, k1, s, e, layer, lid, pneck, .. } = *run;
        let mut cands: Vec<ForcedCand> = Vec::new();
        if self.test.forced_straight {
            return cands;
        }
        let full = self.model.rules.clearance_of(wi.net) as f64 + 0.5 * wi.w + self.eps;
        let base0 = self.base_polyline(w, k0, k1, s, e, 0);
        // bundle-turn (2): the clearance is relaxed only to the bottleneck's objects
        // ([`Drawer::exact_fix_local`]; TopoR 6.3 manual p. 237: the minimal clearance only in
        // the narrowest spots); the run-wide relaxation (all objects) only when no local
        // one gives a path at any amount.
        let mut local = true;
        let mut set = super::super::exact::RelaxSet::default();
        let mut try_relax = |f: f64, local: bool, cands: &mut Vec<_>| -> bool {
            let t_ex = std::time::Instant::now();
            let got = if local {
                self.exact_fix_local(w, k0, k1, layer, base0.clone(), pneck, f * full, &mut set).map(|(p, _)| p)
            } else {
                self.exact_fix_relaxed(w, k0, k1, layer, base0.clone(), pneck, f * full)
            };
            self.stats.exact_s += t_ex.elapsed().as_secs_f64();
            let Some(pts) = got else { return false };
            let items = match &pneck {
                Some(pn) => self.neck_items(w, lid, &pts, pn, pn.min_w).0,
                None => self.run_items(w, layer, &pts),
            };
            let rep = self.checker.check_against(&self.idx, &items, &[]);
            let (price, vs, lazy) = self.lazy_cand(w, &items, &rep);
            cands.push((price, pts, items, vs, if local { "relaxed-local" } else { "relaxed" }, lazy));
            true
        };
        loop {
            let (mut lo, mut hi) = (0.0, f64::NAN);
            for f in [0.125, 0.25, 0.5, 1.0] {
                if try_relax(f, local, &mut cands) {
                    hi = f;
                    break;
                }
                lo = f;
            }
            if hi.is_finite() {
                for _ in 0..2 {
                    let mid = 0.5 * (lo + hi);
                    if try_relax(mid, local, &mut cands) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
            }
            if hi.is_finite() || !local {
                break;
            }
            local = false;
        }
        for a in 0..3 {
            let pts = self.base_polyline(w, k0, k1, s, e, a);
            if pts.len() < 2 || pts.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
                continue;
            }
            let items = match &pneck {
                Some(pn) => self.neck_items(w, lid, &pts, pn, pn.min_w).0,
                None => self.run_items(w, layer, &pts),
            };
            let rep = self.checker.check_against(&self.idx, &items, &[]);
            let (price, vs, lazy) = self.lazy_cand(w, &items, &rep);
            cands.push((price, pts, items, vs, "funnel", lazy));
        }
        cands
    }

    /// M-45, forced-draw (docs/dev/design/forced-draw.md): the forced run's octilinear forms by the
    /// first draw's DP (its clearance priced at the full rule, a short priced like a clearance unit
    /// and shorts first), the cheapest of the taut run and its forms by one graded key, in place.
    /// Its outcome tag (`TOPO_RUNPROV`). O(2 octilinear DPs + checker queries).
    pub(super) fn forced_octi(&mut self, w: WireId, run: &Run, pts: &mut Vec<Vec2>, items: &mut Vec<Item>, vs: &mut Vec<Viol>) -> &'static str {
        let Run { r, last, k0, k1, layer, lid, pneck, .. } = *run;
        let mut ftag = "none";
        let t_o = std::time::Instant::now();
        let (ps, pe) = (r == 0, r == last);
        let exits = [if ps { self.pad_exit(w, 0, pts[1]) } else { None }, if pe { self.pad_exit(w, 1, pts[pts.len() - 2]) } else { None }];
        let dbg = crate::dbg::on("TOPO_OCTIDBG");
        let mut forms: Vec<(Vec<Vec2>, Vec<Item>, Vec<Viol>)> = Vec::new();
        for short_nm in [self.octi.viol_nm, self.octi.short_nm] {
            let Some(o) = self.octilinear(w, k0, k1, layer, pts, pneck, exits, Some(short_nm)) else { continue };
            if forms.iter().any(|f| f.0 == o.pts) {
                continue;
            }
            let its = match &pneck {
                Some(pn) => self.neck_items(w, lid, &o.pts, pn, pn.min_w).0,
                None => self.run_items(w, layer, &o.pts),
            };
            let rep = self.checker.check_against(&self.idx, &its, &[]);
            let mut v2 = self.viols_of(&its, &rep);
            v2.extend(self.graze_viols(w, &its));
            forms.push((o.pts, its, v2));
        }
        let keys: Vec<(f64, f64)> = std::iter::once(forced_form_key(vs, pts, &self.octi)).chain(forms.iter().map(|f| forced_form_key(&f.2, &f.0, &self.octi))).collect();
        if dbg {
            let vl = |x: &[Viol]| x.iter().map(|v| format!("{} {} d{:.0} l{:.0} a{:.2}", v.kind, v.against, v.depth_nm / 1e3, v.len_nm / 1e3, v.amount())).collect::<Vec<_>>().join("; ");
            let pl = |x: &[Vec2]| x.iter().map(|p| format!("({:.4},{:.4})", p.x / 1e6, -p.y / 1e6)).collect::<Vec<_>>().join(" ");
            let dl = |x: &[Vec2]| self.forced_leg_deficits(w, layer, x, pneck).iter().map(|d| format!("{:.2}/{:.2}", d[0], d[1])).collect::<Vec<_>>().join(" ");
            eprintln!("OCTIFORCEDBG wire {w} L{layer} keys {keys:?}\n  taut viols [{}]\n  taut pts {}\n  taut dp-legs [{}]", vl(vs), pl(pts), dl(pts));
            for f in &forms {
                eprintln!("  form viols [{}]\n  form pts {}\n  form dp-legs [{}]", vl(&f.2), pl(&f.0), dl(&f.0));
            }
        }
        if !forms.is_empty() {
            let j = forced_form_pick(&keys);
            if j > 0 {
                (*pts, *items, *vs) = forms.swap_remove(j - 1);
                self.stats.octi_ok += 1;
                self.stats.forced_octi += 1;
                ftag = "ok";
            } else {
                ftag = "rejected";
                if dbg {
                    eprintln!("OCTIFORCE wire {w} rejected: keys {keys:?}");
                }
                self.stats.octi_rejected += 1;
            }
        } else if dbg {
            eprintln!("OCTIFORCE wire {w} none");
        }
        self.stats.octi_s += t_o.elapsed().as_secs_f64();
        ftag
    }

    /// The plan's necks on a forced run `pts` (its candidates draw the necked zones at the floor):
    /// legal, the widest width the checker accepts, each zone trimmed; with violations, the widest
    /// that adds none (`neck_trim`). `items` takes the chosen width; the narrowed stretches
    /// (centre, width, length) are returned either way. O(neck widths x checker query).
    pub(super) fn forced_necks(&mut self, w: WireId, run: &Run, pts: &[Vec2], items: &mut Vec<Item>, vs: &[Viol]) -> Vec<(Vec2, f64, f64)> {
        let wi = &self.st.wires[w];
        let Run { lid, pneck, .. } = *run;
        let mut fnecks: Vec<(Vec2, f64, f64)> = Vec::new();
        if let Some(pn) = &pneck {
            let narrow = items.iter().filter_map(|i| match i {
                Item::Track(t) if (t.width as f64) < wi.w - 0.5 => Some(t.width as f64),
                _ => None,
            }).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |y| y.min(x))));
            if let Some(wmin) = narrow {
                let mut zones = (*pn, wmin, self.neck_items(w, lid, pts, pn, pn.min_w).1);
                let mut how = "forced run: the plan's neck zones at the forced candidate's narrowest width";
                if vs.is_empty() {
                    if let Some((wn, _, _)) = self.plan_neck_run(w, lid, pts, pn) {
                        let (tz, its, ls) = self.trim_checked(w, lid, pts, pn, wn);
                        if self.track_own_pad_ok(w, &its) {
                            *items = its;
                            zones = (tz, wn, ls);
                            how = "forced run without violations: the widest plan-neck width the checker accepts (plan_neck_run), each zone trimmed";
                        }
                    }
                } else if self.opts.neck_trim {
                    // draw-via-neck B: a forced run keeps its violations, but at the
                    // widest width that adds none to the floor's
                    // (`plan_neck_widest`) and necked only where narrowing adds
                    // nothing to them (`fit_neck` against the plan zones' count).
                    let wn = if wmin <= pn.min_w + 0.5 { self.plan_neck_widest(w, lid, pts, pn) } else { wmin };
                    let nk = self.fit_neck(w, lid, pts, pn, wn);
                    let (its, ls) = self.neck_items(w, lid, pts, &nk, wn);
                    let n_old = self.checker.check_against(&self.idx, items, &[]).violations.len();
                    if self.track_own_pad_ok(w, &its) && self.checker.check_against(&self.idx, &its, &[]).violations.len() <= n_old {
                        *items = its;
                        zones = (nk, wn, ls);
                        how = "forced run with violations: the widest width that adds none to the floor's (plan_neck_widest), necked where narrowing adds nothing (fit_neck)";
                    }
                }
                let (z, wn, ls) = zones;
                if wn < wi.w - 0.5 {
                    for (e, l) in z.ends.iter().zip(ls) {
                        if let (Some((c, _)), true) = (e, l > 0.0) {
                            fnecks.push((*c, wn, l));
                            self.neck_why.entry(w).or_default().push(serde_json::json!({"kind": "forced run neck", "zone_centre": super::super::trace::pt(*c), "w_mm": wn / 1e6, "len_mm": l / 1e6, "violations_of_the_run": vs.len(), "how": how}));
                        }
                    }
                }
            }
        }
        fnecks
    }

    /// DR-5: a drawn wire's finish: its necks made monotone, the leads of continued dangling ends,
    /// its vias and their forced violations, its handles and length. O(items).
    pub(super) fn finish_wire(&mut self, w: WireId, vias: &[(usize, Vec2, ViaSize)], mut out: WireOut, mut committed: Vec<usize>, ids: &mut Vec<usize>) -> WireOut {
        let st = self.st;
        let wi = &st.wires[w];
        // neck-regrow r6: never wider again after a neck, along the whole wire (its runs and vias).
        self.monotone_necks(w, &mut out, &committed);
        // exist-term: the planned leads of continued dangling ends (the wire's terminal is the
        // lead's end; the lead joins it to the hand-started track along its direction).
        let bd = self.b;
        for (end, ob) in [(0usize, wi.pa), (1, wi.pb)] {
            let Some(k) = bd.kept_ends.iter().find(|k| k.obs == ob && ob != super::super::state::NO_OBS) else { continue };
            let Some((q, d)) = k.lead else { continue };
            // tw4 T3 (`dangling_lead_choice`): up to the start point the plan chose on the lead
            // (its end without the option).
            let q = if k.choices.is_empty() { q } else { k.lead_point_t(&bd.proj, bd.proj.pos[if end == 0 { wi.a } else { wi.b }]).map_or(q, |t| k.at + d * t) };
            // r4: up to the via the plan's layer change put on the lead (none: it is the hand
            // end itself). r5: when another wire starts at the same end, the full lead (the
            // other wire's lead goes on to `q`; two collinear leads from one end, one shorter,
            // are copper KiCad's Cleanup merges, badge I2C_SDA); the via sits on it. T3: the
            // farthest of the sharing wires' start points.
            let shared = self.st.wires.iter().enumerate().any(|(x, o)| x != w && o.alive && (o.pa == ob || o.pb == ob));
            let q = if shared && !k.choices.is_empty() {
                let far = self.st.wires.iter().filter(|o| o.alive).flat_map(|o| [(o.pa, o.a), (o.pb, o.b)]).filter(|&(x, _)| x == ob).filter_map(|(_, v)| k.lead_point_t(&bd.proj, bd.proj.pos[v])).fold(0.0, f64::max);
                k.at + d * far.max((q - k.at).len())
            } else if shared {
                q
            } else {
                self.lead_via.get(&(w, end)).copied().unwrap_or(q)
            };
            if (q - k.at).len() < super::super::board::LEAD_MIN_NM {
                continue;
            }
            let Some(layer) = bd.proj.obstacles[ob].layers.single() else { continue };
            let it = track_item(wi.net, self.layer_id(layer), k.w, k.at, q, Some(w));
            let id = self.commit(&it);
            committed.push(id);
            ids.push(id);
            out.items.push(it);
            out.lead_nm += (q - k.at).len();
        }
        for &(_, p, sz) in vias.iter().filter(|v| v.2.d > 0) {
            out.items.push(via_item(wi.net, p, sz, Some(w)));
            out.vias.push((p, sz));
        }
        // The violations of its vias placed by force (only those it still has).
        if let Some(vv) = self.via_viol.get(&w) {
            out.viol.extend(vv.iter().filter(|x| vias.iter().any(|v| (v.1 - x.at).len() < 2.0)).cloned());
        }
        out.handles = committed;
        self.drawn_once[w] = true;
        out.length_nm = out.runs.iter().map(|(_, p)| p.windows(2).map(|x| (x[1] - x[0]).len()).sum::<f64>()).sum::<f64>() + out.lead_nm;
        out.ok = true;
        out
    }

    /// The preconditions of [`Drawer::refit_run`] / [`Drawer::refit_legal`], which read only the
    /// wire's own drawing (never the copper around it): run `r` exists, the wire has no
    /// violations (a wire drawn with violations, never drop, keeps its copper: its violations
    /// belong to it) and no necks, and its track items are exactly the plain
    /// [`Drawer::run_items`] of its runs. Then the track item count per run, else `None`: every
    /// re-fit of this wire is refused, whatever the polyline (bundle-turn r3: the straightening
    /// skips such a run, 78 % of its trials on qmtech-bh26 were these). O(wire segments).
    pub fn refit_counts(&self, wo: &WireOut, r: usize) -> Option<Vec<usize>> {
        let w = wo.wire;
        let counts: Vec<usize> = wo.runs.iter().map(|(l, p)| self.run_items(w, *l, p).len()).collect();
        let n_tracks = wo.items.iter().filter(|i| matches!(i, Item::Track(_))).count();
        if r >= wo.runs.len() || !wo.viol.is_empty() || counts.iter().sum::<usize>() != n_tracks || n_tracks != wo.handles.len() || !wo.necks.is_empty() || !wo.items[..n_tracks].iter().all(|i| matches!(i, Item::Track(_))) {
            return None;
        }
        Some(counts)
    }

    /// Replace run `r` of the drawn wire `wo` by the polyline `pts` (same layer, math frame) when
    /// its tracks pass the checker against everything else drawn and graze no pad of the wire's
    /// own net; else the old tracks stay. Only for wires whose track items are exactly the plain
    /// [`Drawer::run_items`] of their runs (no necked or split widths) and no violations: returns
    /// `false` for any other. O(run segments x checker query).
    pub fn refit_run(&mut self, wo: &mut WireOut, r: usize, pts: Vec<Vec2>) -> bool {
        let w = wo.wire;
        let Some(counts) = self.refit_counts(wo, r) else { return false };
        let off: usize = counts[..r].iter().sum();
        let (lo, hi) = (off, off + counts[r]);
        // draw-bound (bornhack 2026-12-02, 19+ GB): the run's own tracks are skipped in the check,
        // not taken out and committed again: a refused trial (most of the straightening's) left
        // dead objects behind, `ents` and `handles` grew without bound. The same query as
        // [`Drawer::refit_legal`]; a refused trial now changes nothing.
        let mut skip: Vec<usize> = wo.handles[lo..hi].iter().map(|&h| self.handles[h].0).collect();
        skip.sort_unstable();
        let layer = wo.runs[r].0;
        let new_items = self.run_items(w, layer, &pts);
        let ok = !new_items.is_empty() && self.checker.check_against(&self.idx, &new_items, &skip).violations.is_empty() && self.track_own_pad_ok(w, &new_items);
        if !ok {
            return false;
        }
        for &h in &wo.handles[lo..hi] {
            self.uncommit(h);
        }
        let hs: Vec<usize> = new_items.iter().map(|it| self.commit(it)).collect();
        wo.handles.splice(lo..hi, hs);
        wo.items.splice(lo..hi, new_items);
        wo.runs[r].1 = pts;
        wo.length_nm = wo.runs.iter().map(|(_, p)| p.windows(2).map(|x| (x[1] - x[0]).len()).sum::<f64>()).sum();
        true
    }

    /// Whether [`Drawer::refit_run`]`(wo, r, pts)` would be accepted, changing nothing (fuse-octi r4,
    /// M1: the fuse ranks its ends by their best LEGAL gain): the same preconditions and the same
    /// checker query, with the run's own tracks skipped instead of taken out. O(run segments x
    /// checker query).
    pub fn refit_legal(&self, wo: &WireOut, r: usize, pts: &[Vec2]) -> bool {
        let w = wo.wire;
        let Some(counts) = self.refit_counts(wo, r) else { return false };
        let off: usize = counts[..r].iter().sum();
        let mut skip: Vec<usize> = wo.handles[off..off + counts[r]].iter().map(|&h| self.handles[h].0).collect();
        skip.sort_unstable();
        let new_items = self.run_items(w, wo.runs[r].0, pts);
        !new_items.is_empty() && self.checker.check_against(&self.idx, &new_items, &skip).violations.is_empty() && self.track_own_pad_ok(w, &new_items)
    }

    /// The best LEGAL fuse of run `r` of `wo` onto one trunk (fuse-octi r4, M1): the candidates of
    /// [`fuse_candidates`] of the [`FUSE_VERTEX_CAP`] best vertices ([`fuse_cap`]) in gain order, the
    /// first one that `skip` lets through (`skip(gain, i, points)`: the caller's rules, an anchor on
    /// the cut part, `junction_pad_mm`, a step refused before) and that [`Drawer::refit_legal`]
    /// accepts. `run` starts at the end that fuses (`rev`: the run is drawn the other way, end 1);
    /// `trunk` = the trunk's polylines on the run's layer; `ws_mm`, `jw`, `style` as for
    /// [`fuse_candidates`]. Returns `(price gain, length gain mm, i, new run as drawn)`.
    /// O(candidates x checker query).
    #[allow(clippy::too_many_arguments)]
    pub fn fuse_best_legal(&self, wo: &WireOut, r: usize, run: &[Vec2], rev: bool, trunk: &[&[Vec2]], ws_mm: f64, jw: f64, style: Option<(&super::super::octi::OctiCfg, f64)>, end_mm: EndPrice, skip: &mut dyn FnMut(f64, usize, &[Vec2]) -> bool) -> Option<(f64, f64, usize, Vec<Vec2>)> {
        for (gain, len_gain, i, mut pts) in fuse_cap(fuse_candidates(run, trunk, ws_mm, jw, style, end_mm), FUSE_VERTEX_CAP) {
            if skip(gain, i, &pts) {
                continue;
            }
            if rev {
                pts.reverse();
            }
            if self.refit_legal(wo, r, &pts) {
                return Some((gain, len_gain, i, pts));
            }
        }
        None
    }

    /// The rule violations of the tracks of `wo` (committed, plain tracks first in its items)
    /// against the board and the rest of the drawing (its own tracks skipped): the re-check of
    /// the moves kept after a partial undo of the fuse pour check compares it before and after
    /// the undo (verify V3). A wire's own forced violations (never drop) are in both counts, so they
    /// undo nothing while they stay; one that an undone move had cleared and the undo brings back
    /// raises the count, and that counts as a clash (the kept move is undone too: safe, it goes
    /// back toward the drawing's own copper).
    /// O(tracks x query).
    pub fn wire_viols(&self, wo: &WireOut) -> usize {
        let n = wo.handles.len();
        let mut skip: Vec<usize> = wo.handles.iter().map(|&h| self.handles[h].0).collect();
        skip.sort_unstable();
        self.checker.check_against(&self.idx, &wo.items[..n], &skip).violations.len()
    }

    /// Whether the tracks of `wo` keep every rule against the rest of the drawing
    /// ([`Self::wire_viols`] is 0). O(tracks x query).
    pub fn wire_clear(&self, wo: &WireOut) -> bool {
        self.wire_viols(wo) == 0
    }

    /// Whether every handle of `wo` names a live item of the drawing's index, one per track
    /// (the self-check after the fuse pour check's undo). O(handles).
    pub fn handles_hold(&self, wo: &WireOut) -> bool {
        wo.handles.iter().all(|&h| self.is_live(h))
    }

    /// Whether the copper behind `handle` is in the drawing's index.
    pub fn is_live(&self, handle: usize) -> bool {
        self.handles.get(handle).is_some_and(|&(_, e)| self.ents.get(e).is_some_and(|en| en.live))
    }

    /// Undo of [`Drawer::refit_run`]s (the fuse pour check, [`super::super::fusepour`]): the tracks of
    /// `cur` leave the drawn copper and those of `saved` (the same wire before the refits) come
    /// back; returns `saved` with its new handles. Both have plain tracks behind their handles,
    /// first in their items (what `refit_run` accepts and keeps). O(tracks x index update).
    pub fn restore_wire(&mut self, cur: &WireOut, saved: &WireOut) -> WireOut {
        for &h in &cur.handles {
            self.uncommit(h);
        }
        let mut wo = saved.clone();
        wo.handles = saved.items[..saved.handles.len()].iter().map(|it| self.commit(it)).collect();
        wo
    }

    /// The reference paths of the round-i class test ([`ClassRef`]). O(passes of all wires).
    pub(super) fn build_class_ref(&self) -> ClassRef {
        let st = self.st;
        let mut paths: Vec<(WireId, usize, Vec<Vec2>)> = Vec::new();
        for (o, oi) in st.wires.iter().enumerate() {
            if !oi.alive {
                continue;
            }
            let runs = self.erbs.get(&o).map_or(&[][..], |v| v.as_slice());
            for rb in runs {
                paths.push((o, rb.layer, rb.path.clone()));
            }
            // Its planned path on the layers it has no ERBS on.
            let n = oi.passes.len();
            let lay = |j: usize| -> i32 { oi.passes.get(j).map_or(-2, |&q| self.prov_layer.get(q).copied().unwrap_or(-2)) };
            let plan = self.plan_layers.get(o).map_or(&[][..], |v| v.as_slice());
            let mut cur: BTreeMap<usize, Vec<Vec2>> = BTreeMap::new();
            for ok in 0..=n {
                let ls: Vec<usize> = ref_trav_layers(n, ok, &lay, plan).into_iter().filter(|l| !runs.iter().any(|rb| rb.layer == *l)).collect();
                for l in cur.keys().copied().collect::<Vec<_>>() {
                    if !ls.contains(&l) {
                        if let Some(p) = cur.remove(&l) {
                            paths.push((o, l, p));
                        }
                    }
                }
                for &l in &ls {
                    let e = cur.entry(l).or_default();
                    let c = self.plan_chord(o, ok);
                    let skip = usize::from(!e.is_empty());
                    e.extend_from_slice(&c[skip..]);
                }
            }
            paths.extend(cur.into_iter().map(|(l, p)| (o, l, p)));
        }
        ClassRef::new(paths)
    }

}
