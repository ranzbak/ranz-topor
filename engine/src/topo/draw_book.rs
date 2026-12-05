//! RB-2 (code-health CH-10): the drawing's per-wire bookkeeping in one owner. The plans, the
//! placed vias and their handles, the drawn wires, the connections' outcomes and necked stretches
//! used to be separate maps kept in step by hand in every drawing phase; here the fields are
//! private, so a phase changes them only through the methods below, each of which keeps them
//! in step. The Drawer's own maps (`end_at`, `split_at`, `via_viol`) stay the Drawer's: draw.rs
//! reads them while it draws. A child of `core`, so it sees core's private items.

use super::*;

/// The placed vias of one wire: (traversal, centre, size), in path order.
pub(super) type Vias = Vec<(usize, Vec2, crate::vias::ViaSize)>;

/// Necked stretches and (M-45) the octilinear style's breaks: (connection, event).
pub(super) type Events = Vec<(usize, Event)>;

/// The drawing's per-wire bookkeeping (RB-2). Built once the plans are final (after the via
/// and branch relocation), given up with [`DrawBook::finish`] when the Drawer goes.
pub(super) struct DrawBook<'a, 'p> {
    st: &'a State<'p>,
    b: &'a board::Board,
    octi: bool,
    w_def: f64,
    /// Every alive wire's plan (layers, via intervals, planned via traversals).
    plans: BTreeMap<WireId, Plan>,
    /// The vias placed for a wire (phase 1, or never drop's own placement).
    placed: BTreeMap<WireId, Vias>,
    /// Handles of placed vias whose wire is not drawn yet (phase 1 until the main pass takes them).
    via_ids: BTreeMap<WireId, Vec<usize>>,
    /// Handles of a drawn wire's placed vias, one per via of `placed` (RB-2: kept parallel).
    via_h: BTreeMap<WireId, Vec<usize>>,
    /// Handles of the vias the junction join added to a drawn branch (none of them in `placed`).
    join_h: BTreeMap<WireId, Vec<usize>>,
    /// The drawn wires.
    drawn: BTreeMap<WireId, WireOut>,
    /// Per connection: routed or why not, and the drawn copper's facts.
    out: Vec<Outcome>,
    /// Necked stretches and (M-45) the octilinear style's breaks, per connection.
    necking: Events,
    /// 5.4 `[search] branch_relocate`: the junction points the plan moved (by vertex).
    jpos: BTreeMap<usize, Vec2>,
    /// The wires whose junction the plan moved (the fuse leaves them alone).
    jmoved: BTreeSet<WireId>,
    /// copper-trace: the passes' history of every drawn wire (marked at [`DrawBook::check`]).
    hist: super::super::trace::History,
}

impl<'a, 'p> DrawBook<'a, 'p> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(st: &'a State<'p>, b: &'a board::Board, octi: bool, w_def: f64, out: Vec<Outcome>, plans: BTreeMap<WireId, Plan>, jpos: BTreeMap<usize, Vec2>, jmoved: BTreeSet<WireId>) -> Self {
        DrawBook { st, b, octi, w_def, plans, placed: BTreeMap::new(), via_ids: BTreeMap::new(), via_h: BTreeMap::new(), join_h: BTreeMap::new(), drawn: BTreeMap::new(), out, necking: Vec::new(), jpos, jmoved, hist: Default::default() }
    }

    pub(super) fn plans(&self) -> &BTreeMap<WireId, Plan> {
        &self.plans
    }
    pub(super) fn placed(&self) -> &BTreeMap<WireId, Vias> {
        &self.placed
    }
    pub(super) fn drawn(&self) -> &BTreeMap<WireId, WireOut> {
        &self.drawn
    }
    /// The net of wire `w`.
    pub(super) fn st_net(&self, w: WireId) -> i32 {
        self.st.wires[w].net
    }
    pub(super) fn out(&self) -> &[Outcome] {
        &self.out
    }
    pub(super) fn jpos(&self) -> &BTreeMap<usize, Vec2> {
        &self.jpos
    }
    pub(super) fn jmoved(&self) -> &BTreeSet<WireId> {
        &self.jmoved
    }
    /// One connection's outcome, for a note that keeps the others in step (its cause, its
    /// ghost length, a cut's reason).
    pub(super) fn out_mut(&mut self, ci: usize) -> &mut Outcome {
        &mut self.out[ci]
    }
    pub(super) fn fail(&mut self, ci: usize, why: impl Into<String>) {
        fail(&mut self.out, ci, why);
    }
    pub(super) fn fail_as(&mut self, ci: usize, kind: FailKind, why: impl Into<String>) {
        fail_as(&mut self.out, ci, kind, why);
    }
    /// Sets the connection's cause when it has none yet.
    pub(super) fn note_cause(&mut self, ci: usize, cause: impl Into<String>) {
        if self.out[ci].cause.is_empty() {
            self.out[ci].cause = cause.into();
        }
    }

    /// Phase 1: wire `w`'s vias are placed, `ids` their handles (one per via).
    pub(super) fn place(&mut self, w: WireId, vias: Vias, ids: Vec<usize>) {
        self.placed.insert(w, vias);
        self.via_ids.insert(w, ids);
    }
    /// The handles of `w`'s placed vias, taken for its drawing (empty when it has none).
    pub(super) fn take_vias(&mut self, w: WireId) -> Vec<usize> {
        self.via_ids.remove(&w).unwrap_or_default()
    }
    /// `w` is not drawn (a cut): its placed vias leave the copper.
    pub(super) fn drop_vias(&mut self, dr: &mut Drawer, w: WireId) {
        let ids = self.take_vias(w);
        self.unplace(dr, w, ids);
    }
    /// `w`'s drawing failed: the copper behind `ids` (its vias, taken with
    /// [`DrawBook::take_vias`], and what the drawing left) goes, and its vias are no longer placed.
    pub(super) fn unplace(&mut self, dr: &mut Drawer, w: WireId, ids: Vec<usize>) {
        for id in ids {
            dr.uncommit(id);
        }
        self.placed.remove(&w);
    }

    /// keep-legal-vias: `w`'s drawing failed and never drop will draw it on the vias it has: what
    /// the drawing left (`ids` past its via handles) goes, its placed vias stay in the copper.
    pub(super) fn keep_vias(&mut self, dr: &mut Drawer, w: WireId, mut ids: Vec<usize>) {
        for id in ids.drain(self.placed[&w].len().min(ids.len())..) {
            dr.uncommit(id);
        }
        self.via_ids.insert(w, ids);
    }

    /// `wo` is wire `w`'s drawing (connection `ci`), `vh` the handles of its vias; with `vias`
    /// they are new ones (never drop's own placement).
    pub(super) fn accept(&mut self, ci: usize, w: WireId, wo: WireOut, vias: Option<Vias>, vh: Vec<usize>) {
        if let Some(v) = vias {
            self.placed.insert(w, v);
        }
        self.via_h.insert(w, vh);
        self.drawn.insert(w, wo);
        self.settle(ci, w);
    }
    /// The connection's outcome and events from `w`'s drawing as it is now (RB-1: replaces the
    /// earlier ones).
    pub(super) fn settle(&mut self, ci: usize, w: WireId) {
        settle(self.octi, &mut self.out, &mut self.necking, ci, w, &self.drawn[&w], self.b, self.st, self.w_def);
    }
    /// Takes drawn wire `w` out to change it; [`DrawBook::put`] brings it back.
    pub(super) fn take(&mut self, w: WireId) -> WireOut {
        self.drawn.remove(&w).expect("drawn wire")
    }
    pub(super) fn put(&mut self, w: WireId, wo: WireOut) {
        self.drawn.insert(w, wo);
    }
    /// A via the junction join added to drawn wire `w`.
    pub(super) fn join_via(&mut self, w: WireId, h: usize) {
        self.join_h.entry(w).or_default().push(h);
    }
    /// Drawn wire `w` (connection `ci`) is lost after all (a tree branch off its trunk): its copper
    /// and vias go, the connection fails with `why`.
    pub(super) fn lose(&mut self, dr: &mut Drawer, ci: usize, w: WireId, why: &str) {
        for &h in &self.drawn[&w].handles {
            dr.uncommit(h);
        }
        for h in self.via_h.remove(&w).into_iter().chain(self.join_h.remove(&w)).flatten() {
            dr.uncommit(h);
        }
        self.drawn.remove(&w);
        self.placed.remove(&w);
        unsettle(&mut self.out, &mut self.necking, ci, why);
    }
    /// Drawn wire `w` back to `pre` (a refit the split guard refused): its tracks as they were.
    pub(super) fn unrefit(&mut self, dr: &mut Drawer, w: WireId, pre: &WireOut) {
        let now = self.take(w);
        let back = dr.restore_wire(&now, pre);
        self.put(w, back);
    }
    /// The state a fuse or polish move of `w` replaces (for the fuse pour check's undo).
    pub(super) fn save(&self, ci: usize, w: WireId) -> Saved {
        (self.drawn[&w].clone(), self.out[ci].clone(), self.necking.iter().filter(|(c, _)| *c == ci).cloned().collect())
    }
    /// Undo to a [`DrawBook::save`]: `w`'s tracks, outcome and events as saved.
    pub(super) fn restore(&mut self, dr: &mut Drawer, ci: usize, w: WireId, sv: &Saved) {
        let (wo, o, nk) = sv;
        let now = self.drawn.remove(&w).expect("moved wire is drawn");
        let back = dr.restore_wire(&now, wo);
        self.out[ci] = o.clone();
        self.necking.retain(|(c, _)| *c != ci);
        self.necking.extend(nk.iter().cloned());
        self.drawn.insert(w, back);
    }

    /// RB-2 invariant (debug builds, after every drawing phase; [`DrawBook::broken`]); `phase`
    /// names the phase for the message. copper-trace: the phase's history events (every build).
    pub(super) fn check(&mut self, dr: &Drawer, phase: &str) {
        self.hist.mark(phase, &self.drawn);
        if cfg!(debug_assertions) {
            if let Some(e) = self.broken(dr) {
                panic!("RB-2 after {phase}: {e}");
            }
        }
    }
    /// The first broken RB-2 invariant: `placed` holds exactly the wires with vias in the copper,
    /// the undrawn ones (`via_ids`) and the drawn ones (`via_h`), one handle per placed via; every
    /// drawn wire has its via handles; every handle the book holds is live copper; a connection
    /// with necking events is routed. O(wires + handles + events).
    pub(super) fn broken(&self, dr: &Drawer) -> Option<String> {
        if let Some((w, ids)) = self.via_ids.iter().chain(&self.via_h).find(|(w, ids)| self.placed.get(w).map(|v| v.len()) != Some(ids.len())) {
            return Some(format!("wire {w} has {} via handles for its placed vias", ids.len()));
        }
        if let Some(w) = self.via_ids.keys().find(|w| self.via_h.contains_key(w)) {
            return Some(format!("wire {w} is both drawn and waiting"));
        }
        if let Some(w) = self.placed.keys().find(|w| !self.via_ids.contains_key(w) && !self.via_h.contains_key(w)) {
            return Some(format!("placed vias of wire {w}, which has no copper"));
        }
        if !self.via_h.keys().eq(self.drawn.keys()) {
            return Some("drawn wires and their via handles differ".into());
        }
        if let Some(w) = self.join_h.keys().find(|w| !self.drawn.contains_key(w)) {
            return Some(format!("join vias of undrawn wire {w}"));
        }
        let held = self.via_ids.values().chain(self.via_h.values()).chain(self.join_h.values()).flatten().chain(self.drawn.values().flat_map(|wo| &wo.handles));
        if let Some(h) = held.copied().find(|&h| !dr.is_live(h)) {
            return Some(format!("handle {h} the book holds is not in the copper"));
        }
        if let Some((ci, _)) = self.necking.iter().find(|(ci, _)| !self.out[*ci].routed) {
            return Some(format!("necking events of connection {ci}, which is not routed"));
        }
        None
    }

    /// copper-trace: a trigger of the pass running now for wire `w` (its next history event).
    pub(super) fn note(&mut self, w: WireId, v: serde_json::Value) {
        self.hist.note(w, v);
    }

    /// The drawing is over: the outcomes, events, drawn wires and their history for the pairs and the result.
    pub(super) fn finish(self) -> (Vec<Outcome>, Events, BTreeMap<WireId, WireOut>, super::super::trace::History) {
        (self.out, self.necking, self.drawn, self.hist)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CH-10 RB-2: every change of the book keeps it whole ([`DrawBook::broken`] finds nothing):
    /// placed vias taken by a drawn wire, a via the junction join adds to it (kept apart from
    /// the placed ones: before, it went with them and the placed vias and their handles no
    /// longer matched), the wire lost after all (its placed and its join vias leave the copper),
    /// a failed drawing (`unplace`) and a cut (`drop_vias`) whose placed vias go with their copper.
    #[test]
    fn every_book_change_keeps_vias_handles_and_copper_in_step() {
        let pad = |i: usize, x: i64| format!(r#"{{"uuid":"p{i}","ref":"R{i}","number":"1","net":1,"attr":"smd","center":[{x},6000000],"rotation_deg":0.0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":1000000,"h":1000000}}}}}}"#);
        let s = format!(
            r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal","routable":true}},{{"id":2,"name":"B.Cu","kind":"signal","routable":true}}],
            "nets":[{{"code":1,"name":"N"}}],"pads":[{},{}],"kept":[],"vias":[],
            "outline":[{{"kind":"seg","a":[0,0],"b":[20000000,0]}},{{"kind":"seg","a":[20000000,0],"b":[20000000,12000000]}},{{"kind":"seg","a":[20000000,12000000],"b":[0,12000000]}},{{"kind":"seg","a":[0,12000000],"b":[0,0]}}],
            "rules":{{"default":{{"clearance":200000,"width":250000}},"min_connection":127000,"max_error":5000,"per_net":{{}}}}}}"#,
            pad(0, 3_000_000),
            pad(1, 17_000_000)
        );
        let m = BoardModel::from_json(&s).expect("model");
        let opts = Options::default();
        let b = board::build(&m, &BuildOpts { steiner_mm: 0.0, ..BuildOpts::default() }).expect("board");
        let mut st = State::new(&b.proj);
        let c = b.connections(&m)[0];
        st.route_conn(&c, &InitWeights::default(), 1.0).expect("routes");
        let checker = Checker::new(&m, &opts);
        let mut dr = Drawer::new(&m, &opts, &b, &st, &checker);
        let plans: BTreeMap<WireId, Plan> = [(0, plan(&[], b.n_signal))].into_iter().collect();
        let mut book = DrawBook::new(&st, &b, false, 250_000.0, vec![Outcome::default()], plans, BTreeMap::new(), BTreeSet::new());
        let sz = via_sizes(&m.rules, 1, &opts)[0];
        let via = |dr: &mut Drawer, x: f64| {
            let p = Vec2 { x, y: -6e6 };
            ((0, p, sz), dr.commit(&draw::via_item(1, p, sz, Some(0))))
        };
        // placed, then drawn
        let (v1, h1) = via(&mut dr, 8e6);
        book.place(0, vec![v1], vec![h1]);
        assert_eq!(book.broken(&dr), None, "placed");
        let ids = book.take_vias(0);
        book.accept(0, 0, WireOut { wire: 0, ok: true, ..WireOut::default() }, None, ids);
        assert_eq!(book.broken(&dr), None, "drawn");
        // the junction join adds a via: not one of the placed ones
        let (_, h2) = via(&mut dr, 12e6);
        book.join_via(0, h2);
        assert_eq!(book.broken(&dr), None, "joined");
        // lost after all: placed and join vias leave the copper
        book.lose(&mut dr, 0, 0, "drawing: lost branch");
        assert!(!dr.is_live(h1) && !dr.is_live(h2), "a lost wire's vias go");
        assert!(!book.out()[0].routed && book.placed().is_empty() && book.drawn().is_empty());
        assert_eq!(book.broken(&dr), None, "lost");
        // a failed drawing: its placed vias go with the copper
        let (v3, h3) = via(&mut dr, 9e6);
        book.place(0, vec![v3], vec![h3]);
        let ids = book.take_vias(0);
        book.unplace(&mut dr, 0, ids);
        assert!(!dr.is_live(h3));
        assert_eq!(book.broken(&dr), None, "failed drawing");
        // a cut: the same
        let (v4, h4) = via(&mut dr, 10e6);
        book.place(0, vec![v4], vec![h4]);
        book.drop_vias(&mut dr, 0);
        assert!(!dr.is_live(h4));
        assert_eq!(book.broken(&dr), None, "cut");
        // and the check sees a break: a handle the book holds whose copper went behind its back,
        let (v5, h5) = via(&mut dr, 11e6);
        book.place(0, vec![v5], vec![h5]);
        dr.uncommit(h5);
        assert!(book.broken(&dr).is_some_and(|e| e.contains("not in the copper")), "{:?}", book.broken(&dr));
        // a placed via no handle holds
        book.place(0, vec![v4], Vec::new());
        assert!(book.broken(&dr).is_some_and(|e| e.contains("0 via handles")), "{:?}", book.broken(&dr));
    }
}
