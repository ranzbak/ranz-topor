//! RB-2 (code-health CH-10): the drawing's per-wire bookkeeping in one owner. The plans, the
//! placed vias and their handles, the drawn wires, the connections' outcomes and necked stretches
//! used to be separate maps kept in step by hand in every drawing phase; here the fields are
//! private, so a phase changes them only through the methods below, each of which keeps them
//! in step. The Drawer's own maps (`end_at`, `split_at`, `via_viol`) stay the Drawer's: draw.rs
//! reads them while it draws. A child of `core`, so it sees core's private items.

use super::*;

/// The placed vias of one wire: (traversal, centre, size), in path order.
pub(super) type Vias = Vec<(usize, Vec2, crate::vias::ViaSize)>;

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
    /// Handles of a drawn wire's vias.
    via_h: BTreeMap<WireId, Vec<usize>>,
    /// The drawn wires.
    drawn: BTreeMap<WireId, WireOut>,
    /// Per connection: routed or why not, and the drawn copper's facts.
    out: Vec<Outcome>,
    /// Necked stretches and (M-45) the octilinear style's breaks, per connection.
    necking: Vec<(usize, Event)>,
    /// 5.4 `[search] branch_relocate`: the junction points the plan moved (by vertex).
    jpos: BTreeMap<usize, Vec2>,
    /// The wires whose junction the plan moved (the fuse leaves them alone).
    jmoved: BTreeSet<WireId>,
}

impl<'a, 'p> DrawBook<'a, 'p> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(st: &'a State<'p>, b: &'a board::Board, octi: bool, w_def: f64, out: Vec<Outcome>, plans: BTreeMap<WireId, Plan>, jpos: BTreeMap<usize, Vec2>, jmoved: BTreeSet<WireId>) -> Self {
        DrawBook { st, b, octi, w_def, plans, placed: BTreeMap::new(), via_ids: BTreeMap::new(), via_h: BTreeMap::new(), drawn: BTreeMap::new(), out, necking: Vec::new(), jpos, jmoved }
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
        for id in self.take_vias(w) {
            dr.uncommit(id);
        }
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
        self.via_h.entry(w).or_default().push(h);
    }
    /// Drawn wire `w` (connection `ci`) is lost after all (a tree branch off its trunk): its copper
    /// and vias go, the connection fails with `why`.
    pub(super) fn lose(&mut self, dr: &mut Drawer, ci: usize, w: WireId, why: &str) {
        for &h in &self.drawn[&w].handles {
            dr.uncommit(h);
        }
        for h in self.via_h.remove(&w).unwrap_or_default() {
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

    /// The drawing is over: the outcomes, events and drawn wires for the pairs and the result.
    pub(super) fn finish(self) -> (Vec<Outcome>, Vec<(usize, Event)>, BTreeMap<WireId, WireOut>) {
        (self.out, self.necking, self.drawn)
    }
}
