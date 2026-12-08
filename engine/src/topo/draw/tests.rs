use super::*;

/// draw-absorb A0: the index id of an `against` label, as the checker and `viols_measured`
/// name routed copper; and each forced candidate's ladder label (a call-site mutant of the
/// labels changes these).
#[test]
fn against_item_and_attempt_labels() {
    assert_eq!(against_item("item:12"), Some(12));
    assert_eq!(against_item("track of SIG (item:7)"), Some(7));
    assert_eq!(against_item("via of GND (item:345)"), Some(345));
    assert_eq!(against_item("pad:U1:3"), None);
    assert_eq!(against_item("kept:abc"), None);
    assert_eq!(against_item("item:"), None);
    let ls: Vec<&str> = (-1..=6).filter(|&a| a != 2).map(attempt_label).collect();
    assert_eq!(ls, ["erbs", "attempt0", "attempt1", "attempt3", "attempt4", "attempt5", "erbs_kept"]);
    // Equality leaves the provenance out (it is a measurement).
    let v = Viol { kind: "clearance", at: Vec2 { x: 1.0, y: 2.0 }, layer: 0, depth_nm: 3.0, len_nm: 4.0, against: "x".into(), via: false, src: ViolSrc::default() };
    let mut w = v.clone();
    w.src.mech = "forced_run";
    assert_eq!(v, w);
    w.depth_nm = 5.0;
    assert_ne!(v, w);
}

/// draw-via-neck r6: a neck at the run's pad end reaches past the pad's outline (no width
/// step inside the pad, whose in-pad narrow piece KiCad's Cleanup would delete); a neck
/// starting inside the pad covers the pad end too; a run that never leaves the pad is necked
/// to its end; zones away from the pad, unbounded zones and runs whose end lies outside the
/// pad are left alone.
#[test]
fn neck_out_of_pad_moves_the_width_step_outside_the_pad() {
    let v = |x: f64, y: f64| Vec2 { x, y };
    let pad = [v(-500_000.0, -150_000.0), v(500_000.0, -150_000.0), v(500_000.0, 150_000.0), v(-500_000.0, 150_000.0)];
    let run = [v(0.0, 0.0), v(300_000.0, 0.0), v(2_000_000.0, 0.0)];
    let nk = |z: [Option<(Vec2, f64)>; 3]| super::super::exact::Neck { min_w: 100_000.0, ends: [z[0], z[1], z[2], None, None, None] };
    let mut n = nk([Some((v(0.0, 0.0), 100_000.0)), Some((v(300_000.0, 0.0), 50_000.0)), Some((v(1_500_000.0, 0.0), 200_000.0))]);
    neck_out_of_pad(&mut n, &run, &pad);
    let r = |n: &super::super::exact::Neck, i: usize| n.ends[i].unwrap().1;
    assert!((r(&n, 0) - (500_000.0 + NECK_PAD_OUT + 1.0)).abs() < 2.0, "end zone past the outline: {}", r(&n, 0));
    assert!((r(&n, 1) - 300_001.0).abs() < 2.0, "inner zone covers the pad end: {}", r(&n, 1));
    assert_eq!(r(&n, 2), 200_000.0, "a zone away from the pad stays");
    let mut inf = nk([Some((v(0.0, 0.0), f64::INFINITY)), None, None]);
    neck_out_of_pad(&mut inf, &run, &pad);
    assert!(r(&inf, 0).is_infinite());
    let mut outside = nk([Some((v(600_000.0, 0.0), 100_000.0)), None, None]);
    neck_out_of_pad(&mut outside, &[v(600_000.0, 0.0), v(2_000_000.0, 0.0)], &pad);
    assert_eq!(r(&outside, 0), 100_000.0, "run end outside the pad");
    let mut inside = nk([Some((v(0.0, 0.0), 100_000.0)), None, None]);
    neck_out_of_pad(&mut inside, &[v(0.0, 0.0), v(300_000.0, 0.0)], &pad);
    assert!((r(&inside, 0) - 300_001.0).abs() < 2.0, "a run that never leaves the pad (via in pad) is necked to its end: {}", r(&inside, 0));
    let mut apart = nk([Some((v(1_500_000.0, 0.0), 100_000.0)), None, None]);
    neck_out_of_pad(&mut apart, &[v(0.0, 0.0), v(300_000.0, 0.0)], &pad);
    assert_eq!(r(&apart, 0), 100_000.0, "a zone off a run inside the pad stays");
}

fn v(x: f64, y: f64) -> Vec2 {
    Vec2 { x, y }
}

/// grid-snap r3: the DRC class by the checker's drill flag: a via's copper deficit at a rule
/// equal to the hole clearance is `clearance` (or `short`), its drill's is `hole_clearance`.
#[test]
fn viol_kind_reads_the_drill_flag() {
    let v = |against: &str, gap: i64, drill: bool| Violation { item: 0, against: against.into(), layer: 0, gap, required: 127_000, drill };
    assert_eq!(viol_kind(&v("item:3", 20_000, false), true), "clearance");
    assert_eq!(viol_kind(&v("item:3", -5_000, false), true), "short");
    assert_eq!(viol_kind(&v("item:3", 0, false), true), "short", "touching copper is KiCad's shorting_items");
    assert_eq!(viol_kind(&v("item:3", 120_000, true), true), "hole_clearance");
    assert_eq!(viol_kind(&v("viahole:u", 120_000, false), true), "hole_clearance");
    assert_eq!(viol_kind(&v("item:3", 120_000, true), false), "clearance");
    assert_eq!(viol_kind(&v("edge", 0, false), true), "edge_clearance");
}

/// grid-snap r2: a forced via site on foreign copper (a short, here with its drill's hole
/// clearance) loses to a site with deep clearance deficits only; between shorts the smaller
/// short wins; the extra price adds to the second term only.
#[test]
fn force_via_key_puts_shorts_first() {
    const MM: f64 = 1e6;
    let viol = |kind: &'static str, depth_mm: f64| Viol { kind, at: v(0.0, 0.0), layer: 0, depth_nm: depth_mm * MM, len_nm: 0.6 * MM, against: "x".into(), via: true, src: ViolSrc::default() };
    let on_track = [viol("short", 0.05), viol("hole_clearance", 0.02)];
    let tight = [viol("clearance", 0.12), viol("clearance", 0.12), viol("hole_clearance", 0.1)];
    let (a, b) = (force_via_key(&on_track, 0.0, 0.0), force_via_key(&tight, 0.0, 0.0));
    assert!(a[2] < b[2], "the short site is cheaper on amounts alone: {a:?} {b:?}");
    assert!(force_via_better(b, a) && !force_via_better(a, b), "{a:?} {b:?}");
    let deeper = [viol("short", 0.3)];
    assert!(force_via_better(force_via_key(&on_track, 5.0, 0.0), force_via_key(&deeper, 0.0, 0.0)));
    assert_eq!(force_via_key(&tight, 1.0, 0.0)[2], b[2] + 1.0);
    assert_eq!(force_via_key(&tight, 1.0, 0.0)[0], 0.0);
    // r3: the drill tier: a shallow drill deficit (KiCad's 0.007 mm) loses to deep copper
    // clearance deficits only; with the margin subtracted a drill deficit inside the margin is
    // no KiCad violation (tier 0)
    let drill = [viol("hole_clearance", 0.007)];
    let copper = [viol("clearance", 0.1), viol("clearance", 0.1)];
    let (d, c) = (force_via_key(&drill, 0.0, 0.0), force_via_key(&copper, 0.0, 0.0));
    assert!(d[2] < c[2] && d[1] > 0.0 && c[1] == 0.0, "{d:?} {c:?}");
    assert!(force_via_better(c, d) && !force_via_better(d, c));
    assert_eq!(force_via_key(&[viol("hole_clearance", 0.05)], 0.0, 0.05e6)[1], 0.0);
    assert!(force_via_key(&[viol("hole_clearance", 0.15)], 0.0, 0.05e6)[1] > 0.0);
    assert!(!force_via_better(c, c));
}

/// draw-loss-shorts r7/r9: the class's forced via gives way only when it shorts and the other
/// site is strictly better: a clearance-only site out of the class beats an in-class short; a
/// smaller short out of the class wins (r9: its key carries its way's crossing,
/// [`way_cross_short`]); a short-free in-class site, a deeper short, a tie and no site keep the
/// class's.
#[test]
fn a_shorting_class_via_gives_way_to_a_clearance_site() {
    let viol = |kind: &'static str, depth_mm: f64| Viol { kind, at: v(0.0, 0.0), layer: 0, depth_nm: depth_mm * 1e6, len_nm: 0.56e6, against: "x".into(), via: true, src: ViolSrc::default() };
    let k = |vs: &[Viol]| force_via_key(vs, 0.0, 0.0);
    let (short, clear) = (k(&[viol("short", 0.15)]), k(&[viol("clearance", 0.055), viol("clearance", 0.055), viol("hole_clearance", 0.025)]));
    assert!(class_short_gives_way(short, Some(clear)), "{short:?} {clear:?}");
    assert!(!class_short_gives_way(clear, Some(k(&[]))), "a short-free class site stays");
    assert!(!class_short_gives_way(short, Some(k(&[viol("short", 0.3)]))), "a deeper short does not win");
    assert!(class_short_gives_way(short, Some(k(&[viol("short", 0.05)]))), "a smaller short wins");
    assert!(!class_short_gives_way(short, Some(short)), "a tie keeps the class's site");
    assert!(!class_short_gives_way(short, None), "no other site");
    // r9: the same smaller short with its way across a drawn 0.25 mm track loses
    let mut way = k(&[viol("short", 0.05)]);
    way[0] += way_cross_short(0.25e6, 0.25e6);
    assert!(!class_short_gives_way(short, Some(way)), "{short:?} {way:?}");
}

/// draw-loss-shorts r9: the way across a drawn track is graded (0 at no overlap, continuous,
/// growing with depth) and very high: [`WAY_CROSS_WEIGHT`] x a via short of the same area.
#[test]
fn way_cross_short_is_graded_and_very_high() {
    assert_eq!(way_cross_short(0.0, 0.25e6), 0.0);
    let (a, b, c) = (way_cross_short(1.0, 0.25e6), way_cross_short(0.05e6, 0.25e6), way_cross_short(0.25e6, 0.25e6));
    assert!(0.0 < a && a < 0.01 * c && a < b && b < c, "{a} {b} {c}");
    let via_short = super::super::factors::violation_amount(0.25e6, 0.25e6);
    assert!((c - WAY_CROSS_WEIGHT * via_short).abs() < 1e-6 * c && c > 10.0 * via_short, "{c} vs {via_short}");
}

/// draw-loss-shorts r7: the forced via's sites hold the wire's own terminal centres when its
/// interval reaches them, also without the plan's traversal there (`at` None: no chord sites).
/// r8: a forced site in a later wire's planned room pays it as a short (option on), so a
/// clearance-only site wins over it; off: main's key; free room adds nothing.
#[test]
fn force_site_key_prices_planned_room_as_a_short() {
    let clear = vec![Viol { kind: "clearance", at: Vec2::default(), layer: 0, depth_nm: 50_000.0, len_nm: 500_000.0, against: "x".into(), via: true, src: ViolSrc::default() }];
    let dv = 600_000.0;
    let in_room = force_site_key(&[], 0.0, 0.0, Some(-100_000.0), dv);
    assert!(in_room[0] > 0.0, "{in_room:?}");
    assert!(force_via_better(force_site_key(&clear, 0.0, 0.0, Some(2e5), dv), in_room), "a clearance-only site beats one in planned room");
    assert_eq!(force_site_key(&[], 0.0, 0.0, None, dv), force_via_key(&[], 0.0, 0.0), "option off");
    assert_eq!(force_site_key(&clear, 1.0, 0.0, Some(2e5), dv), force_via_key(&clear, 1.0, 0.0), "free room");
}

/// r8: the power via rule as a price on a forced via: 0 for the class via, a carrying drill or
/// the rule off; graded in the drill's shortfall, at most 2 (below a short).
#[test]
fn carry_price_is_graded_below_a_short() {
    assert_eq!(carry_price(1_000_000.0, 400_000.0, true), 0.0);
    assert_eq!(carry_price(1_000_000.0, 400_000.0, false), 0.0, "pi x 0.4 mm carries 1 mm");
    assert_eq!(carry_price(0.0, 100_000.0, false), 0.0, "rule off");
    let (a, b) = (carry_price(1_200_000.0, 300_000.0, false), carry_price(1_200_000.0, 200_000.0, false));
    assert!(a > 0.0 && b > a && b < 2.0, "{a} {b}");
    let short = vec![Viol { kind: "short", at: Vec2::default(), layer: 0, depth_nm: 10_000.0, len_nm: 100_000.0, against: "x".into(), via: true, src: ViolSrc::default() }];
    assert!(force_via_better(force_via_key(&[], b, 0.0), force_via_key(&short, 0.0, 0.0)), "a non-carrying via beats a short");
}

#[test]
fn force_sites_hold_the_terminal_centres() {
    let m = BoardModel::from_json(&fx_json(&[(1, 5.0, 15.0), (1, 35.0, 15.0)], false).to_string()).unwrap();
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let pr = &b.proj;
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let obs = |x: f64, y: f64| (0..pr.obstacles.len()).find(|&i| (pr.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let w = fx_wire(&mut st, &b, obs(5.0, 15.0), obs(35.0, 15.0));
    let dr = Drawer::new(&m, &o, &b, &st, &ck);
    let sites = dr.force_sites(w, 0, 0, 0.0, None);
    for c in [fp(5.0, 15.0), fp(35.0, 15.0)] {
        assert!(sites.iter().any(|x| (x.1 - c).len() < 1.0), "terminal {c:?} missing: {sites:?}");
    }
}

/// forced-draw (T4): the graded choice of a forced run's form ([`forced_form_key`],
/// [`forced_form_better`]): every term on one mm scale, shorts first, ties keep the taut form.
#[test]
fn forced_form_key_is_one_graded_scale_with_shorts_first() {
    const MM: f64 = 1e6;
    let cfg = super::super::octi::OctiCfg::default(); // violation 1000, any_angle 15, acute 50 (mm)
    let viol = |kind: &'static str, depth_mm: f64, len_mm: f64| Viol { kind, at: v(0.0, 0.0), layer: 0, depth_nm: depth_mm * MM, len_nm: len_mm * MM, against: "x".into(), via: false, src: ViolSrc::default() };
    // taut: one 10 mm free-angle stretch (8 x 6), then 10 mm straight; octi: 45 deg + straight, a bit longer
    let taut = [v(0.0, 0.0), v(8.0 * MM, 6.0 * MM), v(18.0 * MM, 6.0 * MM)];
    let octi = [v(0.0, 0.0), v(2.0 * MM, 0.0), v(8.0 * MM, 6.0 * MM), v(18.0 * MM, 6.0 * MM)];
    let lt = poly_len(&taut);
    let lo = poly_len(&octi);
    let base = vec![viol("clearance", 0.05, 0.2)];
    let (kt, ko) = (forced_form_key(&base, &taut, &cfg), forced_form_key(&base, &octi, &cfg));
    // the exact price: 1000 x (1 + 0.05 x 0.2 / 0.01) + 15 x (1 + 10 x 2/15) + length
    let want_t = 1000.0 * MM * 2.0 + 15.0 * MM * (1.0 + 10.0 * 2.0 / 15.0) + lt;
    assert!((kt.1 - want_t).abs() < 1.0 && kt.0 == 0.0, "{kt:?} vs {want_t}");
    assert!((ko.1 - (1000.0 * MM * 2.0 + lo)).abs() < 1.0, "{ko:?}");
    // the same violations, no free angle: the octilinear form wins although longer
    assert!(lo > lt && forced_form_better(ko, kt) && !forced_form_better(kt, ko));
    // one more violation unit (1000 mm) outweighs one 10 mm free-angle stretch (35 mm)
    let more = vec![viol("clearance", 0.05, 0.2), viol("clearance", 0.001, 0.1)];
    assert!(!forced_form_better(forced_form_key(&more, &octi, &cfg), kt));
    // shorts first: less short amount wins whatever the clearance price
    let short_t = vec![viol("short", 0.1, 0.3)];
    let many = (0..20).map(|_| viol("clearance", 0.1, 1.0)).collect::<Vec<_>>();
    assert!(forced_form_better(forced_form_key(&many, &octi, &cfg), forced_form_key(&short_t, &taut, &cfg)));
    assert!(!forced_form_better(forced_form_key(&short_t, &octi, &cfg), forced_form_key(&many, &taut, &cfg)));
    // a tie keeps the taut form (strictly cheaper only)
    assert!(!forced_form_better(kt, kt));
    // an acute bend (interior 45 deg: turn 135) pays acute_bend x 1.5
    let acute = [v(0.0, 0.0), v(10.0 * MM, 0.0), v(0.0, 10.0 * MM)];
    let ka = forced_form_key(&[], &acute, &cfg);
    assert!((ka.1 - (50.0 * MM * 1.5 + poly_len(&acute))).abs() < 1.0, "{ka:?}");
    // the weights are the registry's: a zero violation weight leaves style and length
    let free = super::super::octi::OctiCfg { viol_nm: 0.0, ..cfg };
    assert!((forced_form_key(&base, &taut, &free).1 - (want_t - 2000.0 * MM)).abs() < 1.0);
}

/// forced-draw (T7): [`forced_form_pick`] takes the strictly cheapest form by
/// [`forced_form_better`] (shorts first, then the price), the first on ties: the taut run
/// (index 0) stays unless a form is strictly cheaper, the earlier variant wins a tie.
#[test]
fn forced_form_pick_takes_the_strictly_cheapest_first_on_ties() {
    assert_eq!(forced_form_pick(&[(0.0, 5.0)]), 0);
    assert_eq!(forced_form_pick(&[(0.0, 5.0), (0.0, 5.0), (0.0, 5.0)]), 0, "ties keep the taut run");
    assert_eq!(forced_form_pick(&[(0.0, 5.0), (0.0, 4.0), (0.0, 4.0)]), 1, "ties keep the earlier variant");
    assert_eq!(forced_form_pick(&[(0.0, 5.0), (0.0, 4.0), (0.0, 3.0)]), 2);
    assert_eq!(forced_form_pick(&[(0.0, 5.0), (0.0, 3.0), (0.0, 4.0)]), 1);
    assert_eq!(forced_form_pick(&[(2.0, 5.0), (1.0, 9.0), (1.5, 1.0)]), 1, "shorts first");
    assert_eq!(forced_form_pick(&[(0.0, 5.0), (1.0, 1.0), (0.0, 6.0)]), 0, "a short never wins over none");
    assert_eq!(forced_form_pick(&[(3.0, 50.0), (2.0, 60.0), (1.0, 70.0)]), 2);
}

/// nd-perf F1: [`pick_by_bound`] returns what `min_by` over the exact keys returns (the least
/// key, the first index on ties) for random candidate sets with many equal keys and bounds at
/// or below the exact keys; it prices each candidate at most once, and never one whose bound
/// is above the winner's exact key.
#[test]
fn pick_by_bound_is_the_exhaustive_choice() {
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = |m: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x % m
    };
    let (mut pruned, mut ties) = (0usize, 0usize);
    for _ in 0..20_000 {
        let n = next(12) as usize;
        let exact: Vec<ForcedKey> = (0..n)
            .map(|_| {
                let (s, t) = (next(3) as f64, next(6) as f64);
                (s, s + t, s + t + [0.0, 0.0, 0.5][next(3) as usize])
            })
            .collect();
        let lbs: Vec<ForcedKey> = exact
            .iter()
            .map(|k| match next(4) {
                0 => *k,
                1 => (k.0, k.1 - next(2) as f64, k.2 - next(3) as f64),
                2 => (k.0 - next(2) as f64, k.1 - next(4) as f64, k.2 - next(5) as f64),
                _ => (0.0, 0.0, 0.0),
            })
            .map(|k| (k.0.max(0.0), k.1.max(0.0), k.2.max(0.0)))
            .collect();
        for j in 0..n {
            assert!(lbs[j].0 <= exact[j].0 && lbs[j].1 <= exact[j].1 && lbs[j].2 <= exact[j].2);
        }
        let want = (0..n).min_by(|&a, &b| forced_key_cmp(&exact[a], &exact[b]));
        let mut priced = vec![0usize; n];
        let got = pick_by_bound(&lbs, |j| {
            priced[j] += 1;
            exact[j]
        });
        assert_eq!(got, want, "exact {exact:?} bounds {lbs:?}");
        assert!(priced.iter().all(|&c| c <= 1));
        if let Some(w) = want {
            for j in 0..n {
                if forced_key_cmp(&lbs[j], &exact[w]).is_gt() {
                    assert_eq!(priced[j], 0, "candidate {j} priced although its bound is above the winner");
                    pruned += 1;
                }
            }
            ties += (0..n).filter(|&j| j != w && forced_key_cmp(&exact[j], &exact[w]).is_eq()).count();
        }
    }
    assert!(pruned > 1000 && ties > 1000, "the sets exercise pruning ({pruned}) and ties ({ties})");
}

/// nd-perf F2: `via_reach` prices its reach exactly when `[vias] reach_price` reads the price.
#[test]
fn via_reach_is_priced_only_when_the_price_is_read() {
    if crate::dbg::on("TOPO_VIADBG") {
        return;
    }
    let mut o = Options::default();
    assert!(!o.via_reach_price);
    assert!(!reach_priced(&o));
    o.via_reach_price = true;
    assert!(reach_priced(&o));
}

/// M3 length factor: the price is the length up to the band and grows smoothly (quadratic
/// in the excess) past it; a sequential run is drawn only past `B (1 + g)` and replaces the
/// ERBS only when its length priced at `1 + g` is below the ERBS's price.
#[test]
fn erbs_length_price_and_competition() {
    assert_eq!(erbs_length_price(9.0, 10.0, 1.0), 9.0);
    assert_eq!(erbs_length_price(10.0, 10.0, 1.0), 10.0);
    assert!((erbs_length_price(12.0, 10.0, 1.0) - 12.0 * 1.04).abs() < 1e-9);
    assert!((erbs_length_price(30.0, 10.0, 1.0) - 30.0 * 5.0).abs() < 1e-9);
    assert!((erbs_length_price(12.0, 10.0, 2.0) - 12.0 * 1.08).abs() < 1e-9);
    assert_eq!(erbs_length_price(12.0, 10.0, 0.0), 12.0);
    assert_eq!(erbs_length_price(12.0, 0.0, 1.0), 12.0);
    // smooth: no step anywhere past the band
    let mut last = erbs_length_price(10.0, 10.0, 1.0);
    for k in 1..400 {
        let p = erbs_length_price(10.0 + k as f64 * 0.05, 10.0, 1.0);
        assert!(p > last && p - last < 1.0, "{k}: {last} -> {p}");
        last = p;
    }
    // below B (1 + g) no sequential run is drawn
    assert_eq!(erbs_vs_sequential(10.4, 10.0, 0.05, None), None);
    assert_eq!(erbs_vs_sequential(10.5, 10.0, 0.05, Some(1.0)), None);
    // past it: drawn; replaced only when ls (1 + g) < pe
    assert_eq!(erbs_vs_sequential(10.6, 10.0, 0.05, None), Some(false));
    assert_eq!(erbs_vs_sequential(10.6, 10.0, 0.05, Some(10.0)), Some(true));
    assert_eq!(erbs_vs_sequential(10.6, 10.0, 0.05, Some(10.2)), Some(false));
    assert_eq!(erbs_vs_sequential(31.5, 10.0, 0.05, Some(30.0)), Some(false));
    assert_eq!(erbs_vs_sequential(31.6, 10.0, 0.05, Some(30.0)), Some(true));
    // no band: always compared
    assert_eq!(erbs_vs_sequential(1.0, 0.0, 0.05, Some(0.9)), Some(true));
}

/// Round i: crossings are counted by orientation signs (proper crossings), per wire; touching
/// or collinear runs are no crossing, a path outside the run's box is not looked at; the
/// competitor keeps the class only if it crosses every wire with the ERBS's parity.
#[test]
fn class_test_counts_proper_crossings_per_wire() {
    let run = [v(0.0, 0.0), v(10.0, 0.0)];
    let zig = [v(2.0, -1.0), v(3.0, 1.0), v(4.0, -1.0)];
    // Round j: a path that ends on the run counts by the side the run's translation (e, e^2)
    // puts it on: from above 1, from below 0 (one consistent answer for both compared runs).
    let touch = [v(5.0, 0.0), v(5.0, 3.0)];
    let touch_below = [v(5.5, 0.0), v(5.5, -3.0)];
    let along = [v(6.0, 0.0), v(8.0, 0.0)];
    let near = [v(1.0, 1e-6), v(9.0, 1e-6)];
    let far = [v(20.0, -1.0), v(20.0, 1.0)];
    let xs = crossings_per_wire(&run, &[(1, &zig[..]), (2, &touch), (3, &along), (4, &near), (5, &far), (6, &touch_below)]);
    assert_eq!(xs, BTreeMap::from([(1, 2), (2, 1)]));
    assert!(crossings_per_wire(&run[..1], &[(1, &zig)]).is_empty());
    let m = |v: &[(WireId, usize)]| v.iter().copied().collect::<BTreeMap<_, _>>();
    assert!(competitor_keeps_class(&m(&[]), &m(&[])));
    assert!(competitor_keeps_class(&m(&[(1, 2)]), &m(&[(1, 2)])));
    // qmtech HDMI5V / ADV_SCL: 4 against 2 is one class (a bigon), the competitor may win
    assert!(competitor_keeps_class(&m(&[(1, 4)]), &m(&[(1, 2)])));
    assert!(competitor_keeps_class(&m(&[(1, 2)]), &m(&[])));
    assert!(competitor_keeps_class(&m(&[(1, 1), (2, 2)]), &m(&[(1, 3)])));
    // the other parity on any wire, on either side: another class
    assert!(!competitor_keeps_class(&m(&[(1, 1)]), &m(&[])));
    assert!(!competitor_keeps_class(&m(&[]), &m(&[(3, 1)])));
    assert!(!competitor_keeps_class(&m(&[(1, 3)]), &m(&[(1, 2)])));
    assert!(!competitor_keeps_class(&m(&[(1, 1), (2, 1)]), &m(&[(1, 1)])));
}

/// Round i, the bigon (qmtech HDMI5V / ADV_SCL): A's ERBS dips across B's undrawn path and back
/// (2 crossings), A's sequential competitor zigzags across it 4 times. Both bound a disc free
/// of B's terminals with B's path: one class, the competitor may win. A competitor that ends on
/// B's other side of A's terminals' line, crossing once (the qmtech ADV_CLK shortcut), may not.
#[test]
fn class_test_bigon_is_one_class() {
    let b = [v(0.0, 0.0), v(10.0, 0.0)];
    let erbs = [v(2.0, -3.0), v(3.0, 1.0), v(5.0, 1.0), v(6.0, -3.0)];
    let seq = [v(2.0, -3.0), v(3.0, 1.0), v(3.5, -1.0), v(4.5, 1.0), v(6.0, -3.0)];
    let (xe, xs) = (crossings_per_wire(&erbs, &[(7, &b)]), crossings_per_wire(&seq, &[(7, &b)]));
    assert_eq!((xe.get(&7), xs.get(&7)), (Some(&2), Some(&4)));
    assert!(competitor_keeps_class(&xs, &xe));
    let straight = [v(2.0, -3.0), v(6.0, -3.0)];
    assert!(competitor_keeps_class(&crossings_per_wire(&straight, &[(7, &b)]), &xe));
    // the ADV_CLK shortcut: B's path ends between A's ERBS and the shortcut (fixture shortcut_across)
    let b2 = [v(0.0, 0.0), v(4.0, 0.0)];
    let wrap = [v(5.0, -3.0), v(-1.0, -1.0), v(-1.0, 1.0), v(5.0, 3.0)];
    let short = [v(5.0, -3.0), v(2.0, 3.0)];
    let (xw, xc) = (crossings_per_wire(&wrap, &[(7, &b2)]), crossings_per_wire(&short, &[(7, &b2)]));
    assert_eq!((xw.get(&7), xc.get(&7)), (None, Some(&1)));
    assert!(!competitor_keeps_class(&xc, &xw));
}

/// Round j (verifier round i): the degenerate contacts of the crossing count. A crossing through
/// a vertex of the reference path, at the run's own vertex, or vertex on vertex counts once
/// (the tolerance window of `seg_proper` counted 0: the parity flipped); a touch-and-return and
/// a collinear stretch that leaves on the side it came from count an even number, one that
/// leaves on the other side an odd one. The same at nm coordinates (exact signs, no tolerance).
#[test]
fn crossing_count_degenerate_cases() {
    let par = |run: &[Vec2], path: &[Vec2]| path.windows(2).map(|b| proper_crossings(run, b[0], b[1])).sum::<usize>() % 2;
    let old = |run: &[Vec2], path: &[Vec2]| path.windows(2).map(|b| run.windows(2).filter(|x| seg_proper(x[0], x[1], b[0], b[1])).count()).sum::<usize>() % 2;
    let run = [v(0.0, 0.0), v(10.0, 0.0)];
    let bent = [v(0.0, -1.0), v(5.0, 0.0), v(10.0, 1.0)];
    let kinked = [v(0.0, 0.0), v(5.0, 0.0), v(10.0, 0.0)];
    let cases: [(&str, &[Vec2], Vec<Vec2>, usize); 9] = [
        ("through a path vertex", &run, vec![v(4.0, -1.0), v(5.0, 0.0), v(6.0, 1.0)], 1),
        ("through a path vertex, square", &run, vec![v(5.0, -1.0), v(5.0, 0.0), v(5.0, 1.0)], 1),
        ("at the run's own vertex", &bent, vec![v(5.0, -5.0), v(5.0, 5.0)], 1),
        ("vertex on vertex", &kinked, vec![v(5.0, -1.0), v(5.0, 0.0), v(5.0, 1.0)], 1),
        ("touch and return (path)", &run, vec![v(4.0, 1.0), v(5.0, 0.0), v(6.0, 1.0)], 0),
        ("touch and return (run)", &[v(4.0, 1.0), v(5.0, 0.0), v(6.0, 1.0)], vec![v(0.0, 0.0), v(10.0, 0.0)], 0),
        ("along and back", &run, vec![v(-1.0, 1.0), v(2.0, 0.0), v(6.0, 0.0), v(11.0, 1.0)], 0),
        ("along and across", &run, vec![v(-1.0, 1.0), v(2.0, 0.0), v(6.0, 0.0), v(11.0, -1.0)], 1),
        ("generic", &run, vec![v(3.0, -1.0), v(3.5, 1.0)], 1),
    ];
    let mut old_wrong = 0;
    for (name, r, path, want) in &cases {
        assert_eq!(par(r, path), *want, "{name}");
        // nm coordinates, off the origin: exact signs, the same answer
        let nm = |p: &[Vec2]| p.iter().map(|q| v(12_345_678.0 + q.x * 1e6, -98_765_432.0 + q.y * 1e6)).collect::<Vec<_>>();
        assert_eq!(par(&nm(r), &nm(path)), *want, "{name} at nm");
        // and with the roles swapped (the path translated instead): the parity of a crossing is symmetric
        if !name.starts_with("touch") && !name.starts_with("along") {
            assert_eq!(par(path, r), *want, "{name} swapped");
        }
        old_wrong += usize::from(old(r, path) != *want);
    }
    assert!(old_wrong >= 4, "the old predicate dropped the vertex crossings: {old_wrong}");
    // exact signs: three nm points the plain f64 cross product calls collinear (0) lie right
    // of the line (Shewchuk 1997, section 1: roundoff in the naive determinant)
    let (a, b, c) = (v(12345678.613484412, -9876542.838622024), v(12377094.539984412, -9849360.020622024), v(12401723.373432381, -9828049.775413485));
    assert_eq!((b - a).cross(c - a), 0.0, "the naive determinant rounds to 0");
    assert_eq!(orient_sign(a, b, c), -1);
    // zero-length segments never cross; a run of one point crosses nothing
    assert!(!seg_cross_sos(v(5.0, 0.0), v(5.0, 0.0), v(5.0, -1.0), v(5.0, 1.0)));
    assert!(!seg_cross_sos(v(0.0, 0.0), v(10.0, 0.0), v(5.0, 0.0), v(5.0, 0.0)));
}

/// Round j, DoD 2: the crossing parity against an exact integer reference. Two runs with the
/// same ends make a closed loop L; a path Q whose ends are off L crosses L an odd number of
/// times iff exactly one end is inside L (even-odd rule, computed in i128). Modes: a 5 x 5
/// lattice (vertex hits, collinear stretches everywhere), octilinear walks on it (the drawing's
/// 0/45/90 runs), the lattice at nm scale off the origin, generic integers up to 1e9. The new
/// count has no mismatch in any mode; the old `seg_proper` count's mismatches are printed.
#[test]
fn crossing_parity_fuzz_against_exact_reference() {
    use rand::{Rng, SeedableRng};
    type P = (i64, i64);
    let on_seg = |a: P, b: P, q: P| {
        let c = (b.0 - a.0) as i128 * (q.1 - a.1) as i128 - (b.1 - a.1) as i128 * (q.0 - a.0) as i128;
        c == 0 && q.0 >= a.0.min(b.0) && q.0 <= a.0.max(b.0) && q.1 >= a.1.min(b.1) && q.1 <= a.1.max(b.1)
    };
    let inside = |l: &[P], q: P| {
        let mut c = false;
        for e in l.windows(2) {
            let (a, b) = (e[0], e[1]);
            if (a.1 > q.1) != (b.1 > q.1) {
                // x of the edge at height q.1 > q.x, without division
                let lhs = (b.0 - a.0) as i128 * (q.1 - a.1) as i128;
                let rhs = (q.0 - a.0) as i128 * (b.1 - a.1) as i128;
                if (b.1 > a.1 && lhs > rhs) || (b.1 < a.1 && lhs < rhs) {
                    c = !c;
                }
            }
        }
        c
    };
    let walk = |rng: &mut rand_chacha::ChaCha8Rng, s: P, n: usize, octi: bool, m: i64| -> Vec<P> {
        let mut out = vec![s];
        for _ in 0..n {
            let q = if octi {
                let d = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)][rng.gen_range(0..8)];
                let k = rng.gen_range(1..3);
                let p = *out.last().unwrap();
                ((p.0 + d.0 * k).clamp(0, m), (p.1 + d.1 * k).clamp(0, m))
            } else {
                (rng.gen_range(0..=m), rng.gen_range(0..=m))
            };
            out.push(q);
        }
        out
    };
    let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(20261117);
    for (mode, m, scale, off, octi) in [("lattice", 4i64, 1.0, (0.0, 0.0), false), ("octilinear", 6, 1.0, (0.0, 0.0), true), ("lattice-nm", 4, 1e6, (12_345_678.0, -98_765_432.0), false), ("generic", 1_000_000_000, 1.0, (0.0, 0.0), false)] {
        let (mut cases, mut new_bad, mut old_bad) = (0usize, 0usize, 0usize);
        while cases < 20_000 {
            let (s, n1, n2) = ((rng.gen_range(0..=m), rng.gen_range(0..=m)), rng.gen_range(1..4), rng.gen_range(0..3));
            let (q0, nq) = ((rng.gen_range(0..=m), rng.gen_range(0..=m)), rng.gen_range(1..4));
            let r1 = walk(&mut rng, s, n1, octi, m);
            let t = *r1.last().unwrap();
            let mut r2 = walk(&mut rng, s, n2, false, m);
            r2.push(t);
            let q = walk(&mut rng, q0, nq, octi, m);
            let lp: Vec<P> = r1.iter().copied().chain(r2.iter().rev().copied().skip(1)).collect();
            let (q0, q1) = (q[0], *q.last().unwrap());
            if lp.windows(2).any(|e| on_seg(e[0], e[1], q0) || on_seg(e[0], e[1], q1)) {
                continue;
            }
            cases += 1;
            let want = usize::from(inside(&lp, q0) != inside(&lp, q1));
            let f = |p: &[P]| p.iter().map(|&(x, y)| v(x as f64 * scale + off.0, y as f64 * scale + off.1)).collect::<Vec<_>>();
            let (a, b, qf) = (f(&r1), f(&r2), f(&q));
            let k = |r: &[Vec2]| crossings_per_wire(r, &[(0usize, &qf[..])]).get(&0).copied().unwrap_or(0);
            new_bad += usize::from((k(&a) + k(&b)) % 2 != want);
            // the class decision: the two runs keep the class iff Q's ends are on one side of L
            let (xa, xb) = (crossings_per_wire(&a, &[(0usize, &qf[..])]), crossings_per_wire(&b, &[(0usize, &qf[..])]));
            assert_eq!(competitor_keeps_class(&xa, &xb), want == 0, "{mode}: {r1:?} {r2:?} {q:?}");
            let ko = |r: &[Vec2]| qf.windows(2).map(|c| r.windows(2).filter(|x| seg_proper(x[0], x[1], c[0], c[1])).count()).sum::<usize>();
            old_bad += usize::from((ko(&a) + ko(&b)) % 2 != want);
        }
        eprintln!("crossing parity fuzz {mode}: {cases} cases, new mismatches {new_bad}, old (seg_proper) mismatches {old_bad}");
        assert_eq!(new_bad, 0, "{mode}");
    }
}

/// Round j (verifier round i, mutants x_no_net_filter / x_drawn_too / x_any_layer): the class
/// test looks at undrawn, alive, other-net wires only, and at their paths on the run's layer.
/// Each path's parity counts on its own: two odd paths of one wire do not cancel.
#[test]
fn class_test_filters_and_per_path_parity() {
    // (w, net_w, o, alive, net_o, drawn)
    assert!(class_test_wire(0, 1, 1, true, 2, false));
    assert!(!class_test_wire(0, 1, 1, true, 1, false), "same net");
    assert!(!class_test_wire(0, 1, 1, true, 2, true), "drawn");
    assert!(!class_test_wire(0, 1, 1, false, 2, false), "dead");
    assert!(!class_test_wire(1, 1, 1, true, 2, false), "itself");
    let run = vec![v(0.0, 0.0), v(10.0e6, 0.0)];
    let across = |x: f64| vec![v(x * 1e6, -1.0e6), v(x * 1e6, 1.0e6)];
    let cr = ClassRef::new(vec![(1, 1, across(2.0)), (2, 0, across(3.0)), (3, 0, across(5.0)), (3, 0, across(7.0))]);
    let all = |_: WireId| true;
    assert_eq!(cr.crossings(&run, 0, &all), BTreeMap::from([((2, 1), 1), ((3, 2), 1), ((3, 3), 1)]), "layer 0 only");
    assert_eq!(cr.crossings(&run, 1, &all), BTreeMap::from([((1, 0), 1)]), "layer 1 only");
    assert!(cr.crossings(&run, 0, &|o| o == 1).is_empty(), "keep filters");
    // wire 3 crossed once on each of its two paths by the competitor, not at all by the ERBS:
    // another class (summed per wire it would be 2, even, and pass)
    let none = vec![v(0.0, 5.0e6), v(10.0e6, 5.0e6)];
    let xs = cr.crossings(&run, 0, &|o| o == 3);
    let xe = cr.crossings(&none, 0, &|o| o == 3);
    assert!(!competitor_keeps_class(&xs, &xe));
    let per_wire = |m: &BTreeMap<(WireId, usize), usize>| m.iter().fold(BTreeMap::<WireId, usize>::new(), |mut a, (k, n)| {
        *a.entry(k.0).or_insert(0) += n;
        a
    });
    assert!(competitor_keeps_class(&per_wire(&xs), &per_wire(&xe)), "summed per wire the two odd paths cancel");
}

/// Round j (verifier round i): the layers of a traversal's planned chord in the class test; a
/// passless wire (its sleeve failed) gets its plan's layers, so it is never skipped.
#[test]
fn class_ref_layers_of_a_traversal() {
    let none = |_: usize| -2;
    assert_eq!(ref_trav_layers(0, 0, &none, &[1]), vec![1], "passless: its plan's layer");
    assert_eq!(ref_trav_layers(0, 0, &none, &[1, 0]), vec![0, 1]);
    assert!(ref_trav_layers(0, 0, &none, &[]).is_empty(), "no plan known");
    let lay = |j: usize| [0, 1, -1, 1][j];
    assert_eq!(ref_trav_layers(4, 0, &lay, &[0]), vec![0], "start: the first pass's layer");
    assert_eq!(ref_trav_layers(4, 1, &lay, &[0]), vec![0, 1], "a via between: both");
    assert_eq!(ref_trav_layers(4, 2, &lay, &[0]), vec![1], "an open pass is no layer");
    assert_eq!(ref_trav_layers(4, 4, &lay, &[0]), vec![1], "end: the last pass's layer");
    let same = |_: usize| 0;
    assert_eq!(ref_trav_layers(2, 1, &same, &[0]), vec![0], "one layer once");
}

#[test]
fn funnel_is_straight_in_a_corridor() {
    // Travel along +x through two vertical portals: left = +y side, right = -y side.
    let p = [(v(10.0, 5.0), v(10.0, -5.0)), (v(20.0, 5.0), v(20.0, -5.0))];
    let pts = funnel(v(0.0, 0.0), v(30.0, 0.0), &p);
    assert_eq!(pts.len(), 2, "{pts:?}");
}

#[test]
fn funnel_bends_at_the_gap_corner() {
    // Start low, go through a gap that is entirely high: the path touches the near corner.
    let p = [(v(10.0, 12.0), v(10.0, 10.0))];
    let pts = funnel(v(0.0, 0.0), v(20.0, 0.0), &p);
    assert_eq!(pts.len(), 3, "{pts:?}");
    assert!((pts[1] - v(10.0, 10.0)).len() < 1e-9, "{pts:?}");
}

/// The path wraps (5, 2) on its left, runs east to (6, 2) and turns up to the end: after
/// the first corner the funnel opens past 180 degrees (right end (3, 0) south-west, the end
/// north-east). The previous drawing funnel went (5, 2) -> end straight (`pack` test
/// `funnel_past_180_degrees_both_sides`).
#[test]
fn funnel_past_180_degrees_keeps_the_corner() {
    let p = [(v(5.0, 2.0), v(3.0, 0.0)), (v(6.0, 2.0), v(3.0, 0.0))];
    let pts = funnel(v(3.2, 3.3), v(6.9, 4.4), &p);
    assert_eq!(pts, vec![v(3.2, 3.3), v(5.0, 2.0), v(6.0, 2.0), v(6.9, 4.4)]);
}

/// The drawing keeps the corners of the taut path however small the features: a gap 0.1 pm
/// high, 0.5 pm from the start, keeps its corner (an absolute 1e-3 nm dedup dropped it, and
/// the run then missed the gap). The same corners as [`super::super::funnel::funnel`].
#[test]
fn funnel_keeps_the_corners_of_tiny_features() {
    let p = [(v(5e-4, 3e-4), v(5e-4, 2e-4))];
    let pts = funnel(v(0.0, 0.0), v(1e-3, 0.0), &p);
    assert_eq!(pts, vec![v(0.0, 0.0), v(5e-4, 2e-4), v(1e-3, 0.0)]);
    let ports = [(v(0.0, 0.0), v(0.0, 0.0)), p[0], (v(1e-3, 0.0), v(1e-3, 0.0))];
    assert_eq!(pts, super::super::funnel::funnel(&ports).into_iter().map(|c| c.0).collect::<Vec<_>>());
}

#[test]
fn fuse_leaves_the_trunk_where_the_branch_parts() {
    // A branch that leaves the trunk (y = 0) at x = 0 and runs beside it at 0.5 mm up to
    // x = 5 before it turns away: the cheapest shortcut leaves the trunk under the last
    // vertex, (6, 0) -> (6, 3), and the run beside the trunk is gone (D6b fuse).
    let mm = 1e6;
    let trunk = [v(-10.0 * mm, 0.0), v(10.0 * mm, 0.0)];
    let run = [v(0.0, 0.0), v(1.0 * mm, 0.5 * mm), v(5.0 * mm, 0.5 * mm), v(6.0 * mm, 3.0 * mm)];
    let c = fuse_candidates(&run, &[&trunk], 0.45, 10.0, None, None);
    assert!(!c.is_empty());
    let (gain, len_gain, i, pts) = &c[0];
    assert_eq!(*i, 3);
    // The length part alone: 1.118 + 4 + 2.693 - 3 = 4.81 mm.
    assert!((*len_gain - 4.81).abs() < 0.01, "{len_gain}");
    assert_eq!(pts.len(), 2, "{pts:?}");
    assert!((pts[0] - v(6.0 * mm, 0.0)).len() < 1.0 && (pts[1] - v(6.0 * mm, 3.0 * mm)).len() < 1.0, "{pts:?}");
    // Length 1.118 + 4 + 2.693 - 3 = 4.81 mm, plus the junction angle 10 x 0.45 x psi:
    // psi(26.6 deg) = 1.73 before, psi(90 deg) = 0.04 after: 12.39 mm.
    assert!((*gain - 12.39).abs() < 0.02, "{gain}");
    // A branch that leaves straight away has nothing to gain.
    assert!(fuse_candidates(&[v(0.0, 0.0), v(0.0, 3.0 * mm)], &[&trunk], 0.45, 10.0, None, None).is_empty());
}

/// pad-centre-price: the fuse's pad-end price takes `end_mm(new) - end_mm(old)` off a
/// candidate's gain: a shortcut whose T point lands inside a pad off its centre loses its
/// gain by that price (gone once the price beats it), and None leaves the gains as they were.
#[test]
fn fuse_end_price_takes_the_pad_end_price_off_the_gain() {
    let mm = 1e6;
    let trunk = [v(-10.0 * mm, 0.0), v(10.0 * mm, 0.0)];
    let run = [v(0.0, 0.0), v(1.0 * mm, 0.5 * mm), v(5.0 * mm, 0.5 * mm), v(6.0 * mm, 3.0 * mm)];
    let base = fuse_candidates(&run, &[&trunk], 0.45, 10.0, None, None);
    let zero = |_: &[Vec2]| 0.0;
    let same = fuse_candidates(&run, &[&trunk], 0.45, 10.0, None, Some(&zero));
    assert_eq!(base.iter().map(|c| c.0.to_bits()).collect::<Vec<_>>(), same.iter().map(|c| c.0.to_bits()).collect::<Vec<_>>());
    // a pad round (6, 0): a T point inside it, 1 mm or less from (6, 0.4) as its centre, costs
    let pad = move |p: &[Vec2]| if (p[0] - v(6.0 * mm, 0.4 * mm)).len() < 1.0 * mm { 3.0 } else { 0.0 };
    let c = fuse_candidates(&run, &[&trunk], 0.45, 10.0, None, Some(&pad));
    let g0 = base.iter().find(|x| x.2 == 3).map(|x| x.0).unwrap();
    let g1 = c.iter().find(|x| x.2 == 3).map(|x| x.0).unwrap();
    assert!((g0 - g1 - 3.0).abs() < 1e-9, "{g0} {g1}");
    let big = move |p: &[Vec2]| if (p[0] - v(6.0 * mm, 0.4 * mm)).len() < 1.0 * mm { 1e3 } else { 0.0 };
    assert!(fuse_candidates(&run, &[&trunk], 0.45, 10.0, None, Some(&big)).iter().all(|x| x.2 != 3), "priced out");
}

/// octi-bundle r2 (A1c: the fuse prices on the first draw's scale): a 45/90 staircase branch
/// that starts at the end of a vertical trunk (the wiccon GPIO14 shape: the chord leaves the
/// trunk arm at 149 degrees, psi = 0, so the junction angle gains nothing). Without the style
/// the cheapest fuse is the straight free-angle chord (length only); with it the chord pays
/// `any_angle` (15 + 2 x 6.71 = 28.4 mm) and loses, and the cheapest link is the DP's elbow
/// (vertical then 45 degrees, as long as the staircase, 5 bends fewer).
#[test]
fn fuse_prices_the_link_on_the_octilinear_dp_scale() {
    let mm = 1e6;
    let p = |x: f64, y: f64| v(x * mm, y * mm);
    let trunk = [p(0.0, 5.0), p(0.0, 0.0)];
    let run = [p(0.0, 0.0), p(0.0, -1.0), p(1.0, -2.0), p(1.0, -3.0), p(2.0, -4.0), p(2.0, -5.0), p(3.0, -6.0)];
    let plain = fuse_candidates(&run, &[&trunk], 0.45, 10.0, None, None);
    assert!(super::super::octi::any_price(&plain[0].3) > 0.0, "length only: the free-angle chord first {:?}", plain[0]);
    let cfg = super::super::octi::OctiCfg { on: true, ..Default::default() };
    let pitch = 0.45 * mm;
    let c = fuse_candidates(&run, &[&trunk], 0.45, 10.0, Some((&cfg, pitch)), None);
    assert!(!c.is_empty());
    let (gain, len_gain, _, pts) = &c[0];
    assert_eq!(super::super::octi::any_price(pts), 0.0, "{pts:?}");
    // One elbow: a single bend (at i = 5 the elbow's leg goes on through the last vertex).
    let bends = pts.windows(3).filter(|x| super::super::octi::turn_deg(x[1] - x[0], x[2] - x[1]) > 0.5).count();
    assert_eq!(bends, 1, "one elbow {pts:?}");
    // Same length as the staircase (both monotone in the same two directions).
    assert!(len_gain.abs() < 1e-6, "{len_gain}");
    // The price gain is the style price gain alone, on the DP's scale (bends and jogs).
    let st = |x: &[Vec2]| super::super::octi::style_price(&cfg, pitch, x) / 1e6;
    assert!((*gain - (st(&run) - st(pts))).abs() < 1e-9 && *gain > 0.9, "{gain}");
    // Every free-angle link that is offered pays `any_angle`: none gains here (graded, not
    // cut off: see the next case).
    assert!(c.iter().all(|x| super::super::octi::any_price(&x.3) == 0.0), "{c:?}");
    // A long octilinear detour (20 out, 3 across, 14 back) against its free-angle chord from
    // the trunk end (6.71 mm, any_angle 15 + 13.4): the chord still gains 2.9 and is offered,
    // far below the elbow (3 + 4.24 mm, gain 30.5).
    let run = [p(0.0, 0.0), p(0.0, -20.0), p(3.0, -20.0), p(3.0, -6.0)];
    let c = fuse_candidates(&run, &[&trunk], 0.45, 10.0, Some((&cfg, pitch)), None);
    let chord = c.iter().find(|x| x.2 == 3 && x.3.len() == 2).expect("the free-angle chord is offered");
    let elbow = c.iter().position(|x| x.2 == 3 && x.3.len() == 3 && super::super::octi::any_price(&x.3) == 0.0).expect("elbow");
    assert!(c[elbow].0 > chord.0, "{c:?}");
    let any_mm = 15.0 * super::super::octi::any_angle_amount((p(3.0, -6.0) - p(0.0, 0.0)).len());
    assert!((chord.0 - (chord.1 + st(&run) - any_mm)).abs() < 1e-6, "{chord:?}");
}

/// fuse-octi r2: the junction price of a link candidate is the one of its FIRST LEG (not of the
/// chord), and a run that holds a piece the style forbids is priced with the bans lifted.
#[test]
fn fuse_prices_the_first_leg_and_lifts_the_bans_of_the_old_run() {
    let mm = 1e6;
    let p = |x: f64, y: f64| v(x * mm, y * mm);
    let trunk = [p(0.0, 5.0), p(0.0, 0.0)];
    let (ws, jw) = (0.45, 10.0);
    let cfg = super::super::octi::OctiCfg { on: true, ..Default::default() };
    let pitch = 0.45 * mm;
    let st = |c: &super::super::octi::OctiCfg, x: &[Vec2]| super::super::octi::style_price(c, pitch, x) / 1e6;
    let len = |x: &[Vec2]| x.windows(2).map(|w| (w[1] - w[0]).len()).sum::<f64>() / 1e6;
    let psi = |first: Vec2| {
        let deg = first.unit().unwrap().dot(p(0.0, 1.0)).clamp(-1.0, 1.0).acos().to_degrees();
        jw * ws * super::super::factors::junction_psi(deg)
    };
    // A staircase run leaving the trunk end straight down.
    let run = [p(0.0, 0.0), p(0.0, -1.0), p(1.0, -2.0), p(1.0, -3.0), p(2.0, -4.0), p(2.0, -5.0), p(3.0, -6.0)];
    let c = fuse_candidates(&run, &[&trunk], ws, jw, Some((&cfg, pitch)), None);
    let mut checked = 0;
    for (gain, _, i, pts) in &c {
        // pts = foot, link legs (ending at run[i]), run[i+1..]
        let tail = run.len() - 1 - i;
        let link = &pts[..pts.len() - tail];
        let want = len(&run[..=*i]) + psi(run[1] - run[0]) - len(link) - psi(pts[1] - pts[0]) + st(&cfg, &run) - st(&cfg, pts);
        assert!((gain - want).abs() < 1e-9, "i {i} {pts:?}: gain {gain} want {want}");
        checked += 1;
    }
    assert!(checked >= 4, "{c:?}");
    // The first legs differ (vertical or 45 degrees), so the junction prices differ: the test
    // fails if the chord's direction were used for all.
    let firsts: std::collections::HashSet<i64> = c.iter().map(|x| ((x.3[1] - x.3[0]).y / mm * 100.0).round() as i64).collect();
    assert!(firsts.len() >= 2, "{firsts:?}");
    // A run that leaves the trunk sideways: the first legs of the links are 90 and 135 degrees
    // from the trunk arm, the chord 112 degrees (psi 0.04 / 0 / 0.0003), so a junction price
    // taken from the chord instead of the first leg gives a different gain.
    let side = [p(0.0, 0.0), p(3.0, 0.0), p(3.0, -2.0), p(5.0, -2.0)];
    let c = fuse_candidates(&side, &[&trunk], ws, jw, Some((&cfg, pitch)), None);
    let mut legs: Vec<i64> = Vec::new();
    for (gain, _, i, pts) in c.iter().filter(|x| x.2 == 3) {
        let link = &pts[..pts.len()];
        let want = len(&side[..=*i]) + psi(side[1] - side[0]) - len(link) - psi(pts[1] - pts[0]) + st(&cfg, &side) - st(&cfg, pts);
        assert!((gain - want).abs() < 1e-9, "i {i} {pts:?}: gain {gain} want {want}");
        legs.push(((pts[1] - pts[0]).y / mm * 10.0).round() as i64);
    }
    legs.sort();
    legs.dedup();
    assert!(legs.len() >= 2 && psi(p(3.0, 0.0)) > psi(p(1.0, -1.0)), "first legs {legs:?}");
    // `any_angle = "forbidden"`: the old run holds a free-angle piece; it is priced with the ban
    // lifted (finite), so the octilinear links still gain by the style price.
    let free = [p(0.0, 0.0), p(1.0, -4.0), p(1.0, -5.0), p(3.0, -6.0)];
    let fcfg = super::super::octi::OctiCfg { any_forbidden: true, ..cfg };
    let soft = super::super::octi::OctiCfg { any_forbidden: false, ..cfg };
    let c = fuse_candidates(&free, &[&trunk], ws, jw, Some((&fcfg, pitch)), None);
    assert!(!c.is_empty());
    for (gain, _, i, pts) in &c {
        assert!(st(&fcfg, pts).is_finite(), "forbidden pieces are never offered");
        let tail = free.len() - 1 - i;
        let link = &pts[..pts.len() - tail];
        let want = len(&free[..=*i]) + psi(free[1] - free[0]) - len(link) - psi(pts[1] - pts[0]) + st(&soft, &free) - st(&fcfg, pts);
        assert!((gain - want).abs() < 1e-9, "i {i} {pts:?}: gain {gain} want {want}");
    }
}

#[test]
fn fuse_style_is_off_in_the_smooth_style_and_carries_the_pitch() {
    let cfg = super::super::octi::OctiCfg { on: true, ..Default::default() };
    assert!(fuse_style(false, &cfg, 450_000.0).is_none());
    let (c, pitch) = fuse_style(true, &cfg, 450_000.0).expect("octilinear");
    assert!(c.on && (pitch - 450_000.0).abs() < 1e-9);
}

/// The fuse queue run to its end with `gain(i, taken)` as the evaluation (the key of item `i`
/// on the copper after the fuses `taken`; `None`: no legal candidate): the order taken.
fn lazy_run(items: &[(WireId, usize, i32)], gain: &dyn Fn(usize, &[usize]) -> Option<f64>) -> (Vec<usize>, usize) {
    let mut taken: Vec<usize> = Vec::new();
    let mut idx: Vec<usize> = (0..items.len()).collect();
    let mut pool: Vec<FuseKey> = items.iter().enumerate().map(|(i, &(w, end, net))| FuseKey { key: gain(i, &taken).unwrap_or(f64::NEG_INFINITY), stamp: 0, w, end, net }).collect();
    let (mut version, mut evals) = (0, 0);
    loop {
        match lazy_next(&pool, version) {
            LazyStep::Done => break,
            LazyStep::Reeval(k) => {
                evals += 1;
                pool[k].key = gain(idx[k], &taken).unwrap_or(f64::NEG_INFINITY);
                pool[k].stamp = version;
            }
            LazyStep::Take(k) => {
                taken.push(idx[k]);
                let net = pool[k].net;
                pool.swap_remove(k);
                idx.swap_remove(k);
                version = lazy_taken(&mut pool, version, net);
            }
        }
        assert!(evals < 100, "the queue does not end");
    }
    (taken, evals)
}

/// fuse-octi r4 (M1): best legal gain first, a stale key made again before its end is taken.
#[test]
fn the_fuse_queue_takes_the_best_fresh_gain_first() {
    // qmtech JS1_2: wire 383 (2.67) and wire 480 (43.3) share a pad; whichever fuses there takes
    // it from the other. The large one goes first whatever the ids, both ways round.
    for (a, b) in [(383, 480), (480, 383)] {
        let items = [(a, 0, 78), (b, 1, 78)];
        let g = |i: usize, t: &[usize]| if !t.is_empty() { None } else { Some(if items[i].0 == 480 { 43.3 } else { 2.67 }) };
        let (t, _) = lazy_run(&items, &g);
        assert_eq!(t.iter().map(|&i| items[i].0).collect::<Vec<_>>(), vec![480], "ids {a} {b}");
    }
    // D (net 1, 12) first; it drops C (net 1) from 10 to 1, so E (net 2, 5) goes before C; F (net 1)
    // had no candidate until D fused and then gets one (3): order D, E, F, C.
    let items = [(1, 0, 1), (2, 0, 1), (3, 0, 2), (4, 0, 1)]; // C, D, E, F
    let g = |i: usize, t: &[usize]| -> Option<f64> {
        let d = t.contains(&1);
        match i {
            0 => Some(if d { 1.0 } else { 10.0 }),
            1 => Some(12.0),
            2 => Some(5.0),
            _ => d.then_some(3.0),
        }
    };
    let (t, evals) = lazy_run(&items, &g);
    assert_eq!(t, vec![1, 2, 3, 0]);
    // Lazy: C and F made again after D (same net), C again after F; E never (other net), nothing after E.
    assert_eq!(evals, 3);
    // Ties: by wire id, then end; an end without a candidate is never taken.
    let items = [(9, 1, 1), (9, 0, 2), (5, 1, 3), (7, 0, 4)];
    let g = |i: usize, _: &[usize]| if i == 3 { None } else { Some(2.0) };
    assert_eq!(lazy_run(&items, &g).0, vec![2, 1, 0]);
    // A fresh best is taken at once; any stale key (also a low or `-inf` one) is made again first.
    let k = |key: f64, stamp: usize, w: WireId| FuseKey { key, stamp, w, end: 0, net: 1 };
    assert_eq!(lazy_next(&[k(1.0, 3, 1), k(5.0, 3, 2)], 3), LazyStep::Take(1));
    assert_eq!(lazy_next(&[k(1.0, 3, 1), k(5.0, 2, 2)], 3), LazyStep::Reeval(1));
    assert_eq!(lazy_next(&[k(1.0, 2, 1), k(5.0, 3, 2)], 3), LazyStep::Reeval(0));
    assert_eq!(lazy_next(&[k(f64::NEG_INFINITY, 3, 1)], 3), LazyStep::Done);
    assert_eq!(lazy_next(&[k(9.0, 3, 1), k(f64::NEG_INFINITY, 1, 2)], 3), LazyStep::Reeval(1));
    assert_eq!(lazy_next(&[], 0), LazyStep::Done);
    // A fuse keeps the other nets' fresh keys fresh, its own net's stale; an older stale one stays stale.
    let mut p = [FuseKey { net: 1, ..k(1.0, 4, 1) }, FuseKey { net: 2, ..k(1.0, 4, 2) }, FuseKey { net: 2, ..k(1.0, 3, 3) }];
    assert_eq!(lazy_taken(&mut p, 4, 1), 5);
    assert_eq!(p.map(|x| x.stamp), [4, 5, 3]);
}

#[test]
fn the_fuse_cap_counts_vertices_and_keeps_every_shape_of_them() {
    let c = |g: f64, i: usize| (g, 0.0, i, vec![v(0.0, 0.0)]);
    // vertex 1 has shapes at gain 9 and 1 (the second after vertices 2, 3 appeared); cap 2 keeps vertices 1 and 2.
    let all = vec![c(9.0, 1), c(8.0, 2), c(7.0, 3), c(1.0, 1), c(0.5, 4), c(0.4, 2)];
    let got = fuse_cap(all.clone(), 2);
    assert_eq!(got.iter().map(|x| (x.2, x.0)).collect::<Vec<_>>(), vec![(1, 9.0), (2, 8.0), (1, 1.0), (2, 0.4)]);
    // a cap above the vertex count keeps everything; cap 0 nothing.
    assert_eq!(fuse_cap(all.clone(), 99).len(), 6);
    assert!(fuse_cap(all, 0).is_empty());
    assert_eq!(FUSE_VERTEX_CAP, 8);
}

#[test]
fn a_run_that_drew_nothing_never_fails_blank() {
    // M6 F-1: no attempt produced copper (empty reason): the wire fails as a drawing failure
    // naming its layer, so the never-drop pass (key "drawing:") draws it; an attempt's own
    // reason stays as it was.
    let m = BoardModel::from_json(include_str!("../../../tests/fixtures/fx-narrow-gap.json")).expect("fixture parses");
    let l = &m.layers[0];
    let r = failed_run_reason(String::new(), &m, l.id);
    assert!(r.starts_with("drawing: no run found on layer "), "{r}");
    assert!(r.contains(&l.name), "{r}");
    assert_eq!(failed_run_reason("drawing: blocked by GND".into(), &m, l.id), "drawing: blocked by GND");
    // A layer id the model does not have is named by its number.
    assert!(failed_run_reason(String::new(), &m, 9999).starts_with("drawing: no run found on layer 9999 "));
}

#[test]
fn plan_splits_runs_at_label_changes() {
    let p = plan(&[(0, 0.0, 0), (2, 0.5, 0), (4, 0.2, 1), (6, 1.0, 1)], 2);
    assert_eq!(p.layers, vec![0, 1]);
    assert_eq!(p.vias, vec![(2, 4)]);
    assert_eq!(plan(&[], 2), Plan { layers: vec![1], vias: vec![], at: vec![] });
}

// ---- fuse-octi r4: Drawer-level tests of the polish's split guard and the fuse's best legal candidate.

const FMM: f64 = 1e6;

/// A 40 x 30 mm board, F.Cu only (B.Cu a keepout), 1 mm square SMD pads `(net, x, y)` in the
/// KiCad frame; clearance 0.2 mm, width 0.25 mm.
fn fx_model(pads: &[(i32, f64, f64)]) -> BoardModel {
    fx_model_with(pads, true)
}

/// [`fx_model`]; `keepout` false: B.Cu open for vias (the forced via fixture).
fn fx_model_with(pads: &[(i32, f64, f64)], keepout: bool) -> BoardModel {
    BoardModel::from_json(&fx_json(pads, keepout).to_string()).unwrap()
}

/// The board JSON of [`fx_model_with`] (a fixture edits it before it is read).
fn fx_json(pads: &[(i32, f64, f64)], keepout: bool) -> serde_json::Value {
    let n = |v: f64| (v * FMM).round() as i64;
    let (w, h) = (n(40.0), n(30.0));
    let pj: Vec<serde_json::Value> = pads
        .iter()
        .enumerate()
        .map(|(i, &(net, x, y))| {
            serde_json::json!({"uuid": format!("00000000-0000-4000-8000-{i:012}"), "ref": format!("P{i}"), "number": "1", "net": net, "attr": "smd",
                "center": [n(x), n(y)], "rotation_deg": 0.0, "layers": [0], "shapes": {"0": {"kind": "rect", "w": n(1.0), "h": n(1.0)}},
                "drill": null, "local_clearance": null, "net_tie_group": null, "spoke_angle_deg": 45.0})
        })
        .collect();
    let cls = serde_json::json!({"clearance": 200000, "width": 250000, "via_d": 600000, "via_drill": 300000, "netclass": "Default", "width_source": "default", "min_width": 0});
    let j = serde_json::json!({
        "units": "nm", "board": "fx",
        "layers": [{"id": 0, "name": "F.Cu", "kind": "signal", "routable": true}, {"id": 2, "name": "B.Cu", "kind": "signal", "routable": true}],
        "nets": [{"code": 1, "name": "N"}, {"code": 2, "name": "M"}], "pads": pj,
        "vias": [], "kept": [], "copper_shapes": [], "holes": [],
        "outline": [{"kind": "seg", "a": [0, 0], "b": [w, 0]}, {"kind": "seg", "a": [w, 0], "b": [w, h]}, {"kind": "seg", "a": [w, h], "b": [0, h]}, {"kind": "seg", "a": [0, h], "b": [0, 0]}],
        "keepouts": if keepout { serde_json::json!([{"name": "", "layers": [2], "poly": [[0, 0], [w, 0], [w, h], [0, h]], "no_tracks": true, "no_vias": true, "no_pour": false, "no_pads": false, "no_footprints": false}]) } else { serde_json::json!([]) },
        "net_ties": [], "pours": [], "teardrops": [], "dangling_ends": [],
        "rules": {"min_clearance": 200000, "min_track_width": 250000, "min_via_diameter": 400000, "min_via_drill": 300000, "min_annular": 50000, "hole_clearance": 250000, "via_hole_clearance": 250000, "hole_to_hole": 250000, "edge_clearance": 500000, "max_error": 5000, "min_connection": 0, "profile": "board", "predefined_vias": [], "default": cls, "per_net": {"1": cls, "2": cls}, "floors_applied": [], "fallbacks": [], "warnings": [], "ignored_checks": [], "clearance_regions": [], "outline_half_stroke": 25000}
    });
    j
}

/// grid-snap r4 (verifier F7, mutant V3): [`Drawer::force_via`] ranks its sites by
/// [`force_via_key`] (shorts first, then the drill, then the rest), not by one sum of amounts.
/// Fixture: wire A (5, 15) - B (35, 15) of net 1, no passes; its sites are the chord's
/// (fractions 0, 0.1, ..., 1 of A-B, [`Drawer::chord_sites`]) and those of A's triangle. A thin
/// net-3 track grazes the chord's middle (20, 15): a short and a drill deficit, about 22 units.
/// Two net-2 tracks 1.5 mm off the chord cover every other site with net 2's clearance (set to
/// 2 mm): one deep clearance deficit each, about 52 units, no short. The forced via takes a
/// clearance-only site; by one sum it would take the short.
#[test]
fn force_via_takes_a_clearance_site_over_a_cheaper_short() {
    let mut j = fx_json(&[(1, 5.0, 15.0), (1, 35.0, 15.0)], false);
    j["nets"] = serde_json::json!([{"code": 1, "name": "N"}, {"code": 2, "name": "M"}, {"code": 3, "name": "S"}]);
    j["rules"]["per_net"]["2"]["clearance"] = serde_json::json!(2_000_000);
    let m = BoardModel::from_json(&j.to_string()).unwrap();
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let pr = &b.proj;
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let obs = |x: f64, y: f64| (0..pr.obstacles.len()).find(|&i| (pr.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let w = fx_wire(&mut st, &b, obs(5.0, 15.0), obs(35.0, 15.0));
    let sz = ViaSize { d: 600_000, drill: 300_000 };
    let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
    let s0 = fp(20.0, 15.0);
    // The short: a 0.1 mm net-3 track 0.02 mm into the via's copper (0.3 + 0.05 - 0.02 off s0).
    dr.commit(&track_item(3, 0, 0.1 * FMM, fp(20.33, 14.8), fp(20.33, 15.2), None));
    // Net 2, 1.5 mm below the chord, clear of s0 by more than its 2 mm clearance.
    dr.commit(&track_item(2, 0, 0.1 * FMM, fp(2.0, 16.5), fp(16.0, 16.5), None));
    dr.commit(&track_item(2, 0, 0.1 * FMM, fp(24.0, 16.5), fp(38.0, 16.5), None));
    let sites: Vec<Vec2> = dr.chord_sites(w, 0).into_iter().chain(dr.via_candidates(w, 0, 0, 0.0, Some(0))).map(|x| x.1).collect();
    let t = st.wires[w].tris[0];
    let [ta, tb, tc] = pr.tris[t].map(|v| pr.pos[v]);
    let sites: Vec<Vec2> = sites.into_iter().chain(super::super::pack::tri_site_points(ta, tb, tc)).collect();
    assert!(sites.iter().any(|p| (*p - s0).len() < 1.0), "the chord's middle is a site: {sites:?}");
    let viols_at = |p: Vec2| {
        let item = via_item(1, p, sz, Some(w));
        let rep = dr.checker.check_against(&dr.idx, std::slice::from_ref(&item), &[]);
        dr.viols_of(std::slice::from_ref(&item), &rep)
    };
    // Precondition: the short site has a lower sum than every other site, none of which shorts.
    let sum = |vs: &[Viol]| vs.iter().map(Viol::amount).sum::<f64>();
    let v0 = viols_at(s0);
    assert!(v0.iter().any(|v| v.kind == "short"), "{v0:?}");
    for &p in sites.iter().filter(|p| (**p - s0).len() > 1.0) {
        let vs = viols_at(p);
        assert!(!vs.iter().any(|v| v.kind == "short") && sum(&vs) > sum(&v0) + 2.0, "site {p:?}: {vs:?} vs {v0:?}");
    }
    let plan = Plan { layers: vec![0, 1], vias: vec![(0, 0)], at: vec![0] };
    let (_, p, _, vs, _) = dr.force_via(w, &plan, 0, 0, 0, &[sz], &ClassCrossings::new(), false, (fp(5.0, 15.0), Some(fp(35.0, 15.0)))).expect("a forced site");
    assert!((p - s0).len() > 1.0 && !vs.is_empty() && !vs.iter().any(|v| v.kind == "short"), "took {p:?}: {vs:?}");
}

/// draw-loss-shorts r9 (verifier mutant H2): a forced via's planned room
/// ([`Drawer::chord_room`] with `undrawn`) leaves out the wires drawn already (their copper is
/// in the via's violations); the plain room counts every wire's chord.
#[test]
fn chord_room_of_undrawn_wires_skips_the_drawn_ones() {
    let j = fx_json(&[(1, 5.0, 15.0), (1, 35.0, 15.0), (2, 20.0, 5.0), (2, 20.0, 25.0)], false);
    let m = BoardModel::from_json(&j.to_string()).unwrap();
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let pr = &b.proj;
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let obs = |x: f64, y: f64| (0..pr.obstacles.len()).find(|&i| (pr.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let w = fx_wire(&mut st, &b, obs(5.0, 15.0), obs(35.0, 15.0));
    // A net-2 wire through w's one triangle, its chord through (20, 15).
    let (a, z) = (b.centre[obs(20.0, 5.0)].unwrap(), b.centre[obs(20.0, 25.0)].unwrap());
    let t = st.wires[w].tris[0];
    let o2 = st.insert(super::super::state::Wire { net: 2, w: 0.25 * FMM, s: 0.2 * FMM, a, b: z, pa: obs(20.0, 5.0), pb: obs(20.0, 25.0), turns: vec![], passes: vec![], tris: vec![], alive: true }, &[], vec![t]);
    let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
    let p = fp(20.0, 15.0);
    let r = dr.chord_room(w, 0, p, 0.6 * FMM, true);
    assert!(r < 0.0, "undrawn: the chord through the site takes room: {r}");
    assert_eq!(dr.chord_room(w, 0, p, 0.6 * FMM, false), r);
    dr.drawn_once[o2] = true;
    assert_eq!(dr.chord_room(w, 0, p, 0.6 * FMM, true), f64::INFINITY, "drawn: not planned room");
    assert_eq!(dr.chord_room(w, 0, p, 0.6 * FMM, false), r, "the plain room still sees it");
}

/// plan-via-overlap (reserve planned room, qm R_EXT / ADV_HPD): the planned room of a wire not
/// drawn yet whose corridor runs through a triangle sharing a vertex with the via's own counts
/// too; once that wire is drawn its copper speaks for it (no chord, either mode).
#[test]
fn chord_room_sees_undrawn_corridors_of_the_vertex_star() {
    let j = fx_json(&[(1, 5.0, 15.0), (1, 35.0, 15.0), (2, 20.0, 5.0), (2, 20.0, 25.0)], false);
    let m = BoardModel::from_json(&j.to_string()).unwrap();
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let pr = &b.proj;
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let obs = |x: f64, y: f64| (0..pr.obstacles.len()).find(|&i| (pr.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let w = fx_wire(&mut st, &b, obs(5.0, 15.0), obs(35.0, 15.0));
    let (a, z) = (b.centre[obs(20.0, 5.0)].unwrap(), b.centre[obs(20.0, 25.0)].unwrap());
    let t = st.wires[w].tris[0];
    // A net-2 wire through a triangle of w's triangle's vertex star only, its chord through (20, 15).
    let t2 = pr.tris[t].iter().flat_map(|&v| pr.vert_tris[v].iter().copied()).find(|&u| u != t).expect("a neighbour");
    let o2 = st.insert(super::super::state::Wire { net: 2, w: 0.25 * FMM, s: 0.2 * FMM, a, b: z, pa: obs(20.0, 5.0), pb: obs(20.0, 25.0), turns: vec![], passes: vec![], tris: vec![], alive: true }, &[], vec![t2]);
    let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
    let p = fp(20.0, 15.0);
    let r = dr.chord_room(w, 0, p, 0.6 * FMM, true);
    assert!(r < 0.0, "undrawn: the neighbour triangle's chord through the site takes room: {r}");
    assert_eq!(dr.chord_room(w, 0, p, 0.6 * FMM, false), r);
    dr.drawn_once[o2] = true;
    assert_eq!(dr.chord_room(w, 0, p, 0.6 * FMM, true), f64::INFINITY, "drawn: not planned room");
    assert_eq!(dr.chord_room(w, 0, p, 0.6 * FMM, false), f64::INFINITY, "drawn: its copper, not its chord");
}

/// CB-2 (via-room-one, verifier mutant chordreach): the room a via takes of the chords through
/// its triangle is its reach disc, not its copper disc: a hole-dominated via (0.45 / 0.3 mm,
/// 0.3 mm hole clearance: the drill's clearance reaches past the copper's) next to a net-2
/// chord has the chord room of its reach diameter ([`Drawer::via_room`]), less than its copper
/// diameter's.
#[test]
fn a_hole_dominated_via_takes_chord_room_by_its_reach() {
    let mut j = fx_json(&[(1, 5.0, 15.0), (1, 35.0, 15.0), (2, 20.0, 5.0), (2, 20.0, 25.0)], false);
    j["rules"]["via_hole_clearance"] = serde_json::json!(300_000);
    let m = BoardModel::from_json(&j.to_string()).unwrap();
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let pr = &b.proj;
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let obs = |x: f64, y: f64| (0..pr.obstacles.len()).find(|&i| (pr.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let w = fx_wire(&mut st, &b, obs(5.0, 15.0), obs(35.0, 15.0));
    let (a, z) = (b.centre[obs(20.0, 5.0)].unwrap(), b.centre[obs(20.0, 25.0)].unwrap());
    let t = st.wires[w].tris[0];
    st.insert(super::super::state::Wire { net: 2, w: 0.25 * FMM, s: 0.2 * FMM, a, b: z, pa: obs(20.0, 5.0), pb: obs(20.0, 25.0), turns: vec![], passes: vec![], tris: vec![], alive: true }, &[], vec![t]);
    let dr = Drawer::new(&m, &o, &b, &st, &ck);
    let sz = ViaSize { d: 450_000, drill: 300_000 };
    let reach = crate::vias::via_reach(&m.rules, 1, sz);
    assert!(reach > 0.5 * sz.d as f64 + 1e4, "hole-dominated: reach {reach}");
    // 1 mm beside the chord: the reach disc's room is the copper disc's less the difference
    let p = fp(21.0, 15.0);
    let (by_reach, by_d) = (dr.chord_room(w, 0, p, 2.0 * reach, false), dr.chord_room(w, 0, p, sz.d as f64, false));
    assert!(by_reach < by_d - 1e4 && by_reach < dr.point_room(p, sz, 1), "reach {by_reach} copper {by_d}");
    assert_eq!(dr.via_room(w, 0, p, sz), by_reach);
}

/// draw-loss-shorts r10 (mutant W5, det qm DDCSCL via 1): the way to a site off the plan's
/// chord is the lower of the reach from the chord and the straight run from the previous
/// anchor: a net-3 track between the chord and the site crosses the reach only, so a run
/// beside it is free, a run through it is not.
#[test]
fn the_way_to_a_site_is_the_run_from_the_previous_anchor_when_that_is_clear() {
    let j = fx_json(&[(1, 5.0, 15.0), (1, 35.0, 15.0)], false);
    let m = BoardModel::from_json(&j.to_string()).unwrap();
    let b = super::super::board::build(&m, &super::super::board::BuildOpts { steiner_mm: 0.0, ..super::super::board::BuildOpts::default() }).unwrap();
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let conns = b.connections(&m);
    let c = conns.iter().find(|c| c.net == 1).unwrap();
    st.route_conn(c, &super::super::init::InitWeights::default(), (c.w + c.s) / 400_000.0).expect("routes");
    let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
    dr.commit(&track_item(3, 0, 0.25 * FMM, fp(18.0, 16.5), fp(22.0, 16.5), None));
    let (k, p) = (st.wires[0].passes.len() / 2, fp(20.0, 18.0));
    assert!(dr.run_cross_depth(0, 0, &[dr.chord_foot(0, k, p).unwrap(), p]) > 0.0, "the reach from the chord crosses the track");
    assert_eq!(dr.way_depth(0, k, p, 0, 1, fp(5.0, 18.0), None), 0.0, "the run from (5, 18) passes beside it");
    assert!(dr.way_depth(0, k, p, 0, 1, fp(20.0, 12.0), None) > 0.0, "a run through the track pays");
}

/// draw-loss-shorts r11 (verifier mutant V4): the way counts the layer AFTER the via too: a
/// track on that layer only crosses the reach (and a run through it pays, a clear next anchor
/// frees it), while the layer before the via stays clear.
#[test]
fn the_way_counts_the_layer_after_the_via() {
    let j = fx_json(&[(1, 5.0, 15.0), (1, 35.0, 15.0)], false);
    let m = BoardModel::from_json(&j.to_string()).unwrap();
    let b = super::super::board::build(&m, &super::super::board::BuildOpts { steiner_mm: 0.0, ..super::super::board::BuildOpts::default() }).unwrap();
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let conns = b.connections(&m);
    let c = conns.iter().find(|c| c.net == 1).unwrap();
    st.route_conn(c, &super::super::init::InitWeights::default(), (c.w + c.s) / 400_000.0).expect("routes");
    let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
    dr.commit(&track_item(3, 2, 0.25 * FMM, fp(18.0, 16.5), fp(22.0, 16.5), None));
    let (k, p) = (st.wires[0].passes.len() / 2, fp(20.0, 18.0));
    let prev = fp(5.0, 18.0);
    assert!(dr.run_cross_depth(0, 1, &[dr.chord_foot(0, k, p).unwrap(), p]) > 0.0, "the reach crosses the track on layer 1");
    assert_eq!(dr.way_depth(0, k, p, 0, 1, prev, Some(fp(35.0, 18.0))), 0.0, "a clear run to the next anchor frees layer 1");
    assert!(dr.way_depth(0, k, p, 0, 1, prev, None) > 0.0, "no next anchor: the reach on the layer after the via");
    assert!(dr.way_depth(0, k, p, 0, 1, prev, Some(fp(20.0, 12.0))) > 0.0, "a run to the next anchor through the track");
}

/// draw-loss-shorts r9 (verifier mutant H4): never drop's forced via in the plan's class takes
/// the smaller sizes that do not carry the trace, priced ([`carry_price`], below a violation):
/// a 0.8 mm trace whose class via (0.6/0.3) has a clearance deficit at every site in the class
/// (net-3 tracks 0.5 mm either side of the chord) gets the legal 0.4/0.2 via (pi x 0.2 < 0.8).
#[test]
fn a_forced_class_via_takes_a_non_carrying_size_over_a_deficit() {
    let mut j = fx_json(&[(1, 5.0, 15.0), (1, 35.0, 15.0)], false);
    j["nets"] = serde_json::json!([{"code": 1, "name": "N"}, {"code": 2, "name": "M"}, {"code": 3, "name": "S"}]);
    j["rules"]["predefined_vias"] = serde_json::json!([[400_000, 200_000]]);
    j["rules"]["min_via_drill"] = serde_json::json!(200_000);
    j["rules"]["per_net"]["1"]["width"] = serde_json::json!(800_000);
    let m = BoardModel::from_json(&j.to_string()).unwrap();
    let b = super::super::board::build(&m, &super::super::board::BuildOpts { steiner_mm: 0.0, ..super::super::board::BuildOpts::default() }).unwrap();
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let conns = b.connections(&m);
    let c = conns.iter().find(|c| c.net == 1).unwrap();
    st.route_conn(c, &super::super::init::InitWeights::default(), (c.w + c.s) / 400_000.0).expect("routes");
    let w = 0;
    assert_eq!(st.wires[w].w, 0.8 * FMM);
    let sizes = crate::vias::via_sizes(&m.rules, 1, &o);
    assert_eq!(sizes.iter().map(|z| (z.d, z.drill)).collect::<Vec<_>>(), [(600_000, 300_000), (400_000, 200_000)]);
    let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
    dr.force = true;
    for y in [14.5, 15.5] {
        dr.commit(&track_item(3, 0, 0.1 * FMM, fp(1.0, y), fp(39.0, y), None));
    }
    let k = st.wires[w].passes.len() / 2;
    let plan = Plan { layers: vec![0, 1], vias: vec![(k, k)], at: vec![k] };
    let mut ids = Vec::new();
    let vias = dr.place_vias(w, &plan, &mut ids).expect("never drop: a via");
    assert_eq!((vias.len(), vias[0].2.d), (1, 400_000), "{vias:?} {:?}", dr.stats);
    assert_eq!((dr.stats.via_forced, dr.stats.via_out_of_class), (1, 0), "{:?}", dr.stats);
}

/// CB-2 (via-room-one) board: [`fx_json`] with clearance 0.1 mm, hole clearance / hole to hole
/// 0.25 mm, and one static neighbour of each kind a via site sees (KiCad frame, mm): a round
/// net-2 SMD pad at (10, 8) (its polygon inside the copper by its sagitta), a net-2 SMD pad at
/// (30, 8) under a 0.3 mm clearance region, a net-2 THT pad at (10, 22) and a net-1 THT pad at
/// (20, 22) (1.2 mm, drill 0.6 mm, holes listed), an NPTH hole at (30, 22) (1 mm) and a via-only
/// keepout at (19..21, 7..9); the board edge at y = 0.
fn one_room_board() -> BoardModel {
    let mut j = fx_json(&[(1, 5.0, 15.0), (1, 35.0, 15.0)], false);
    let n = |v: f64| (v * FMM).round() as i64;
    let pad = |r: &str, net: i32, x: f64, y: f64, shape: serde_json::Value, drill: Option<f64>| {
        let layers = if drill.is_some() { serde_json::json!([0, 2]) } else { serde_json::json!([0]) };
        let shapes = if drill.is_some() { serde_json::json!({"0": shape.clone(), "2": shape}) } else { serde_json::json!({"0": shape}) };
        serde_json::json!({"uuid": r, "ref": r, "number": "1", "net": net, "attr": if drill.is_some() { "pth" } else { "smd" }, "center": [n(x), n(y)], "rotation_deg": 0.0,
            "layers": layers, "shapes": shapes, "drill": drill.map(|d| serde_json::json!({"w": n(d), "h": n(d)})), "local_clearance": null, "net_tie_group": null, "spoke_angle_deg": 45.0})
    };
    let round = serde_json::json!({"kind": "circle", "d": n(1.2)});
    let pads = j["pads"].as_array_mut().unwrap();
    pads.push(pad("A", 2, 10.0, 8.0, round.clone(), None));
    pads.push(pad("R", 2, 30.0, 8.0, serde_json::json!({"kind": "rect", "w": n(1.0), "h": n(1.0)}), None));
    pads.push(pad("T", 2, 10.0, 22.0, round.clone(), Some(0.6)));
    pads.push(pad("U", 1, 20.0, 22.0, round, Some(0.6)));
    j["holes"] = serde_json::json!([{"at": [n(10.0), n(22.0)], "d": n(0.6), "kind": "pth"}, {"at": [n(20.0), n(22.0)], "d": n(0.6), "kind": "pth"}, {"at": [n(30.0), n(22.0)], "d": n(1.0), "kind": "npth"}]);
    j["keepouts"] = serde_json::json!([{"name": "", "layers": [0, 2], "poly": [[n(19.0), n(7.0)], [n(21.0), n(7.0)], [n(21.0), n(9.0)], [n(19.0), n(9.0)]], "no_tracks": false, "no_vias": true, "no_pour": false, "no_pads": false, "no_footprints": false}]);
    j["rules"]["default"]["clearance"] = serde_json::json!(100_000);
    let cls = j["rules"]["default"].clone();
    j["rules"]["per_net"] = serde_json::json!({"1": cls, "2": cls});
    j["rules"]["min_clearance"] = serde_json::json!(100_000);
    j["rules"]["clearance_regions"] = serde_json::json!([{"name": "r", "ref": "R", "poly": [[n(29.0), n(7.0)], [n(31.0), n(7.0)], [n(31.0), n(9.0)], [n(29.0), n(9.0)]], "clearance": 300_000, "enclosed": false, "layers": []}]);
    BoardModel::from_json(&j.to_string()).unwrap()
}

/// CB-2 (via-room-one, docs/dev/design/via-room.md "Static room"): one via site, one room. Round every
/// static neighbour of [`one_room_board`] (and along the board edge), for a hole-dominated
/// (0.45 / 0.3 mm: its drill's hole clearance reaches past its copper's clearance) and a
/// copper-dominated via (0.8 / 0.4 mm): the plan's room ([`super::super::pack::via_free_at`]
/// less the reach) equals the drawing's ([`Drawer::point_room`]) to 1 nm; the plan is never
/// optimistic against the checker (room > 1 um: the via is legal there; next to the NPTH see
/// [`the_plan_keeps_hole_clearance_to_a_foreign_drill`]); for the
/// copper-dominated via it is tight too (room < -15 um, the sagitta of a 1.2 mm round pad's
/// polygon included: the checker refuses it).
#[test]
fn one_site_one_room() {
    let bad = room_mismatches(false);
    assert!(bad.is_empty(), "{} mismatches, first: {:#?}", bad.len(), &bad[..bad.len().min(12)]);
}

/// CB-2 follow-up (not built, lead 2026-12-04 scope: unification only): the one static term
/// ([`super::super::pack::static_free`], `Nb::Hole`) keeps `hole_to_hole` drill to drill but
/// not KiCad's `hole_clearance` from the via's copper to a foreign drill (the checker's
/// `Kind::Hole`): next to [`one_room_board`]'s NPTH the plan is optimistic.
#[test]
#[ignore = "CB-2 follow-up: the plan's hole term lacks hole_clearance to a foreign drill"]
fn the_plan_keeps_hole_clearance_to_a_foreign_drill() {
    let bad = room_mismatches(true);
    assert!(bad.is_empty(), "{} mismatches, first: {:#?}", bad.len(), &bad[..bad.len().min(12)]);
}

/// [`one_site_one_room`]'s scan; `npth`: only the sites within the via's copper reach plus
/// `hole_clearance` of the NPTH's drill (else every other site).
fn room_mismatches(npth: bool) -> Vec<String> {
    let m = one_room_board();
    let opts = super::super::board::BuildOpts { keepouts: true, ..super::super::board::BuildOpts::default() };
    let b = super::super::board::build(&m, &opts).unwrap();
    let pr = &b.proj;
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let st = State::new(&b.proj);
    let dr = Drawer::new(&m, &o, &b, &st, &ck);
    let r = &m.rules;
    let s = r.clearance_of(1) as f64;
    let centres = [(10.0, 8.0), (30.0, 8.0), (10.0, 22.0), (20.0, 22.0), (30.0, 22.0), (20.0, 8.0)];
    let mut sites: Vec<Vec2> = Vec::new();
    for &(x, y) in &centres {
        for a in 0..12 {
            let (dx, dy) = ((a as f64 * 30.0 + 7.0).to_radians().cos(), (a as f64 * 30.0 + 7.0).to_radians().sin());
            sites.extend((0..120).map(|i| fp(x + dx * (0.3 + 0.02 * i as f64), y + dy * (0.3 + 0.02 * i as f64))));
        }
    }
    sites.extend((0..120).map(|i| fp(20.0, 0.2 + 0.02 * i as f64)));
    let mut bad: Vec<String> = Vec::new();
    for sz in [ViaSize { d: 450_000, drill: 300_000 }, ViaSize { d: 800_000, drill: 400_000 }] {
        let rv = crate::vias::via_reach(r, 1, sz);
        let hk = crate::vias::via_hole_need(r, sz, 0.0) - rv;
        let copper = rv <= 0.5 * sz.d as f64;
        for &q in &sites {
            if npth != ((q - fp(30.0, 22.0)).len() - 0.5 * FMM < 0.5 * sz.d as f64 + r.hole_clearance as f64) {
                continue;
            }
            let plan = super::super::pack::via_free_at(pr, 0.0, &[q], 1, s, hk, rv, true)[0] - rv;
            let draw = dr.point_room(q, sz, 1);
            let ok = dr.check_ok(&via_item(1, q, sz, None)) && dr.via_hole_ok(q, sz, 1);
            let at = format!("d {} at ({:.2}, {:.2}): plan {:.1} um draw {:.1} um legal {ok}", sz.d, q.x / FMM, -q.y / FMM, plan / 1e3, draw / 1e3);
            if (plan - draw).abs() > 1.0 && plan < 1.0 * FMM {
                bad.push(format!("plan != draw: {at}"));
            }
            if plan > 1_000.0 && !ok {
                bad.push(format!("plan optimistic: {at}"));
            }
            if copper && plan < -15_000.0 && ok {
                bad.push(format!("plan not tight: {at}"));
            }
        }
    }
    bad
}

/// CB-2 (DR-3.4, user 2026-11-30: hole_to_hole for own-net vias too): a via placed by the
/// drawing bounds the room of a later via of its own net by `hole_to_hole` (0.3 mm drills,
/// 0.25 mm rule: 0.55 mm centre to centre), not by its copper (the discs may touch); for
/// another net by the copper rule (0.6 + 0.2 = 0.8 mm).
#[test]
fn a_drawn_via_prices_own_net_hole_to_hole() {
    let m = fx_model_with(&[(1, 5.0, 15.0), (1, 35.0, 15.0)], false);
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let st = State::new(&b.proj);
    let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
    let sz = ViaSize { d: 600_000, drill: 300_000 };
    dr.commit(&via_item(1, fp(20.0, 10.0), sz, None));
    let own = dr.point_room(fp(20.5, 10.0), sz, 1);
    let other = dr.point_room(fp(20.5, 10.0), sz, 2);
    assert!((own + 0.05 * FMM).abs() < 1.0, "own net: 0.05 mm short of hole_to_hole ({own})");
    assert!((other + 0.3 * FMM).abs() < 1.0, "another net: 0.3 mm short of the copper rule ({other})");
}

/// CB-6: the drawing's via room ([`Drawer::point_room`], the via search's room term) reads the
/// net's own clearance, also below the Board Setup minimum (KiCad: a custom rule wins there,
/// fixture `clearance_floor`): a net-2 via 0.5 mm beside net 1's pad has the same room with a
/// 0.3 mm board minimum as with 0.2 mm (both nets 0.2 mm), not 0.1 mm less.
#[test]
fn point_room_reads_a_net_clearance_below_the_board_minimum() {
    let room = |min: i64| {
        let mut j = fx_json(&[(1, 5.0, 15.0), (1, 35.0, 15.0)], false);
        j["rules"]["min_clearance"] = serde_json::json!(min);
        let m = BoardModel::from_json(&j.to_string()).unwrap();
        let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
        let o = Options::default();
        let ck = Checker::new(&m, &o);
        let st = State::new(&b.proj);
        let dr = Drawer::new(&m, &o, &b, &st, &ck);
        dr.point_room(fp(6.0, 15.0), ViaSize { d: 600_000, drill: 300_000 }, 2)
    };
    let (at, raised) = (room(200_000), room(300_000));
    assert!(at.is_finite() && (at - raised).abs() < 1.0, "room {at} vs {raised} with the 0.3 mm minimum");
}

/// Math-frame point of the KiCad-frame mm coordinates.
fn fp(x: f64, y: f64) -> Vec2 {
    Vec2 { x: x * FMM, y: -y * FMM }
}

/// A wire of net 1 between the pads `pa` and `pb` (obstacle ids), no passes.
fn fx_wire(st: &mut State, b: &Board, pa: usize, pb: usize) -> WireId {
    let (a, z) = (b.centre[pa].unwrap(), b.centre[pb].unwrap());
    let t = b.proj.vert_tris[a][0];
    st.insert(super::super::state::Wire { net: 1, w: 0.25 * FMM, s: 0.2 * FMM, a, b: z, pa, pb, turns: vec![], passes: vec![], tris: vec![], alive: true }, &[], vec![t])
}

/// The drawn wire `w` with the one run `pts` on F.Cu, committed.
fn fx_drawn(dr: &mut Drawer, w: WireId, pts: Vec<Vec2>) -> WireOut {
    let items = dr.run_items(w, 0, &pts);
    let handles = items.iter().map(|it| dr.commit(it)).collect();
    WireOut { wire: w, ok: true, items, runs: vec![(0, pts)], handles, ..WireOut::default() }
}

fn pieces_of(model: &BoardModel, b: &Board, wires: &[&WireOut]) -> super::super::netconn::Conn {
    let _ = model;
    let pcs: Vec<super::super::netconn::Piece> = wires.iter().map(|wo| super::super::netconn::Piece { runs: &wo.runs, vias: vec![], half_w: 0.125 * FMM }).collect();
    let ts: Vec<super::super::netconn::Term> = b.proj.obstacles.iter().filter(|o| o.net == Some(1)).map(|o| super::super::netconn::Term { poly: &o.poly, layers: o.layers, center: o.center }).collect();
    super::super::netconn::conn(&pcs, &ts)
}

fn octilinear(pts: &[Vec2]) -> bool {
    pts.windows(2).all(|p| (p[1] - p[0]).len2() <= 1.0 || super::super::octi::octi_dir(p[1] - p[0]).is_some())
}

/// fuse-octi r4, H1 (qmtech JS2_9, main's JS1_2): a trunk A-B drawn as one free-angle segment
/// with a branch from C whose foot F lies on it (no elbow or Z of A-B passes F). Part 1: the
/// polish keeps F as a vertex, so both pieces end on it and the net stays one piece. Part 2: the
/// split guard: without F as a vertex every shape drops the foot, and the guard refuses them all.
#[test]
fn the_polish_keeps_a_branch_foot_on_the_trunk_or_refuses_the_step() {
    let m = fx_model(&[(1, 5.0, 5.0), (1, 25.0, 15.0), (1, 11.0, 25.0)]);
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let obs = |x: f64, y: f64| (0..b.proj.obstacles.len()).find(|&i| (b.proj.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let (oa, ob, oc) = (obs(5.0, 5.0), obs(25.0, 15.0), obs(11.0, 25.0));
    let wt = fx_wire(&mut st, &b, oa, ob);
    let wb = fx_wire(&mut st, &b, oc, oa);
    let (a, z, c, f) = (fp(5.0, 5.0), fp(25.0, 15.0), fp(11.0, 25.0), fp(11.0, 8.0));
    let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
    let branch = fx_drawn(&mut dr, wb, vec![c, f]);
    let trunk0 = fx_drawn(&mut dr, wt, vec![a, z]);
    let c0 = pieces_of(&m, &b, &[&trunk0, &branch]);
    assert!(c0.n() == 1 && c0.dangling.is_empty(), "{c0:?}");
    // Part 1: the foot kept as a vertex.
    let mut t = trunk0.clone();
    let k = dr.octi_polish(&mut t, &[f], &mut |_, _| true);
    assert!(k >= 2 && octilinear(&t.runs[0].1), "{k} {:?}", t.runs[0].1);
    // The foot stays on the centre line (a vertex while the two halves are redrawn; r6: merged
    // into one straight segment where both halves leave it in one direction, as KiCad Cleanup would).
    assert!(t.runs[0].1.windows(2).any(|s| crate::geom::point_seg(f, &crate::geom::Seg { a: s[0], b: s[1] }) < 1.0), "the foot is on the trunk: {:?}", t.runs[0].1);
    assert_eq!(t.runs[0].1, crate::topo::octi::drop_collinear(&t.runs[0].1), "no collinear vertex left");
    assert!(!super::super::netconn::worse(&c0, &pieces_of(&m, &b, &[&t, &branch])));
    // Part 2: the guard (netconn: partition and dangling ends) refuses every shape that drops the
    // foot (each elbow / Z either leaves the branch apart or crossing it with its foot dangling).
    let back = dr.restore_wire(&t, &trunk0);
    let mut t = back.clone();
    let mut refused = 0;
    let mut guard = |_: &WireOut, now: &WireOut| {
        let ok = !super::super::netconn::worse(&c0, &pieces_of(&m, &b, &[now, &branch]));
        refused += usize::from(!ok);
        ok
    };
    let k = dr.octi_polish(&mut t, &[], &mut guard);
    assert_eq!(k, 0, "{:?}", t.runs[0].1);
    assert!(refused >= 4, "both elbows and both Zs tried: {refused}");
    assert_eq!(t.runs[0].1, vec![a, z]);
    assert!(dr.handles_hold(&t), "the refused shapes leave the drawing's index as it was");
    // Without the guard the same polish leaves the foot dangling (the r3 bug).
    let mut t2 = t.clone();
    assert!(dr.octi_polish(&mut t2, &[], &mut |_, _| true) >= 1);
    let c2 = pieces_of(&m, &b, &[&t2, &branch]);
    assert!(super::super::netconn::worse(&c0, &c2) && !c2.dangling.is_empty(), "{c2:?}");
}

/// fuse-octi r4 (M1, F1/L1): the fuse's best LEGAL candidate onto one trunk: a branch from the
/// trunk's pad A that runs 2 mm beside the trunk past twelve vertices; the further along, the
/// larger the gain. The best legal one is taken; a vertex whose link a foreign pad blocks is
/// passed over; only the 8 best vertices are tried ([`FUSE_VERTEX_CAP`], every shape of them).
#[test]
fn the_fuse_takes_the_best_legal_candidate_of_the_capped_vertices() {
    for blocked in [false, true] {
        // The foreign pad (net 2) on the straight link of the best vertex (x = 31): (31, 19).
        let mut pads = vec![(1, 3.0, 20.0), (1, 37.0, 20.0), (1, 33.0, 18.0)];
        if blocked {
            pads.push((2, 31.0, 19.0));
        }
        let m = fx_model(&pads);
        let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
        let o = Options::default();
        let ck = Checker::new(&m, &o);
        let mut st = State::new(&b.proj);
        let obs = |x: f64, y: f64| (0..b.proj.obstacles.len()).find(|&i| (b.proj.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
        let (oa, ob, oc) = (obs(3.0, 20.0), obs(37.0, 20.0), obs(33.0, 18.0));
        let wt = fx_wire(&mut st, &b, oa, ob);
        let wb = fx_wire(&mut st, &b, oa, oc);
        let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
        let trunk = vec![fp(3.0, 20.0), fp(37.0, 20.0)];
        let _t = fx_drawn(&mut dr, wt, trunk.clone());
        // Branch: A, 45 degrees up to y = 18, east past x = 9, 11, ..., 31 (vertices 2..=13) to the
        // pad C at (33, 18) (i 14). The gain of vertex i (2 mm link) grows with i.
        let mut run = vec![fp(3.0, 20.0), fp(5.0, 18.0)];
        run.extend((0..12).map(|k| fp(9.0 + 2.0 * k as f64, 18.0)));
        run.push(fp(33.0, 18.0));
        let wo = fx_drawn(&mut dr, wb, run.clone());
        let tr: Vec<&[Vec2]> = vec![trunk.as_slice()];
        let best = |skip: &mut dyn FnMut(f64, usize, &[Vec2]) -> bool| dr.fuse_best_legal(&wo, 0, &run, false, &tr, 0.45, 0.0, None, None, skip);
        // Unblocked: the vertex furthest along, the pad C (i 14: its foot (33, 20), a 2 mm link).
        let (gain, _, i, pts) = best(&mut |_, _, _| false).expect("a legal fuse");
        if !blocked {
            assert_eq!(i, 14, "{gain} {pts:?}");
            assert!((pts[0] - fp(33.0, 20.0)).len() < 1.0);
            // The legal test is refit_run's: taken there too.
            let mut w2 = wo.clone();
            assert!(dr.refit_run(&mut w2, 0, pts.clone()));
            let back = dr.restore_wire(&w2, &wo);
            assert!(dr.handles_hold(&back));
            continue;
        }
        // Blocked: the foreign pad at (31, 19) sits on the straight link of x = 31 (i 13) only;
        // x = 33's stays legal and is still the best.
        assert_eq!(i, 14, "{gain} {pts:?}");
        // Skip the best (i 14): the next legal one is i 12 (x = 29), not the blocked i 13.
        let (_, _, i, _) = best(&mut |_, i, _| i == 14).unwrap();
        assert_eq!(i, 12);
        // The cap: with the 7 best vertices skipped the 8th best (i 7) is still tried; with the 8
        // best skipped nothing is (the 9th best, i 6, would be legal).
        let (_, _, i, _) = best(&mut |_, i, _| i >= 8).unwrap();
        assert_eq!(i, 7);
        assert!(best(&mut |_, i, _| i >= 7).is_none());
        let p13: Vec<Vec2> = std::iter::once(fp(31.0, 20.0)).chain(run[13..].iter().copied()).collect();
        let mut w2 = wo.clone();
        assert!(!dr.refit_legal(&wo, 0, &p13) && !dr.refit_run(&mut w2, 0, p13), "the blocked link is illegal for both");
    }
}

/// first-draw-45 r9 (esp runtime, 53 s -> 650 s at r8): a refit the checker refuses commits the
/// run's old tracks again as new objects; the dead ones must leave the spatial grid, or every
/// grid query near the run (the repair, the exact search, the octilinear DP) scans a pile that
/// grows with each refused refit (esp: the straightening's refused forms, then 22 via
/// reduction tries of 3-55 s each). A run from pad A (3, 20) to pad B (13, 20) and a foreign
/// track across y = 17; 200 refused refits (a run through that track) leave the grid as large
/// as after the first, its queries return no dead object, and the run's copper is the same.
#[test]
fn refused_refits_leave_no_dead_objects_in_the_grid() {
    let m = fx_model(&[(1, 3.0, 20.0), (1, 13.0, 20.0)]);
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let obs = |x: f64, y: f64| (0..b.proj.obstacles.len()).find(|&i| (b.proj.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let w = fx_wire(&mut st, &b, obs(3.0, 20.0), obs(13.0, 20.0));
    let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
    dr.commit(&track_item(2, 0, 0.25 * FMM, fp(5.0, 17.0), fp(11.0, 17.0), None));
    let run = vec![fp(3.0, 20.0), fp(13.0, 20.0)];
    let mut wo = fx_drawn(&mut dr, w, run.clone());
    let bad = vec![fp(3.0, 20.0), fp(8.0, 15.0), fp(13.0, 20.0)];
    assert!(!dr.refit_run(&mut wo, 0, bad.clone()), "the run through the foreign track is refused");
    let n1 = dr.grid.len();
    // draw-bound (bornhack 19+ GB): a refused refit changes nothing at all, no object, handle
    // or index slot is added (it committed the old tracks again as new objects, 2 per trial)
    let (e1, h1, i1, hs1) = (dr.ents.len(), dr.handles.len(), dr.idx.len(), wo.handles.clone());
    for _ in 0..200 {
        assert!(!dr.refit_run(&mut wo, 0, bad.clone()));
    }
    assert_eq!(dr.grid.len(), n1, "refused refits piled dead objects into the grid");
    assert_eq!((dr.ents.len(), dr.handles.len(), dr.idx.len()), (e1, h1, i1), "refused refits grew the drawing's objects");
    assert_eq!(wo.handles, hs1, "a refused refit gave the run new handles");
    let ids = dr.grid.query(bbox_of(&run).grow(5.0 * FMM));
    assert!(ids.iter().all(|&i| dr.ents[i].live), "a grid query returned a dead object");
    assert_eq!(wo.runs[0].1, run, "the run keeps its copper");
    assert!(wo.handles.iter().all(|&h| dr.ents[dr.handles[h].1].live), "the run's tracks are live");
}

/// first-draw-45 r7 (kills the r6 survivor "no end-leg rule"): the straightening keeps the
/// direction and length of a run's end legs (the pad exit or via leg the DP chose,
/// [`Drawer::octi_straighten`]). A run from pad A (3, 20) to pad B (13, 16), both legs east
/// (a 1 mm exit leg out of A, a 3 mm leg into B), a staircase of four bends between. The whole
/// stretch A..B has a one-bend elbow (45 degrees out of A, then east into B: same length, one
/// bend fewer than the Z), cheaper on the price, but it turns A's exit leg; the rule takes
/// the Z east-45-east instead, both end legs east and at least their length or the jog leg.
#[test]
fn straightening_keeps_the_end_legs() {
    let m = fx_model(&[(1, 3.0, 20.0), (1, 13.0, 16.0)]);
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let obs = |x: f64, y: f64| (0..b.proj.obstacles.len()).find(|&i| (b.proj.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let w = fx_wire(&mut st, &b, obs(3.0, 20.0), obs(13.0, 16.0));
    let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
    dr.octi = super::super::octi::OctiCfg { on: true, ..dr.octi };
    let run = vec![fp(3.0, 20.0), fp(4.0, 20.0), fp(6.0, 18.0), fp(8.0, 18.0), fp(10.0, 16.0), fp(13.0, 16.0)];
    let mut wo = fx_drawn(&mut dr, w, run.clone());
    // octi-tighten: a via in pad A leaves A a pad exit (its leg stays hard, not a via's price)
    wo.vias.push((fp(3.0, 20.0), ViaSize { d: 600_000, drill: 300_000 }));
    let k = dr.octi_straighten(&mut wo, &[], &mut |_, _| true, &|| false);
    let got = super::super::octi::drop_collinear(&wo.runs[0].1);
    assert!(k >= 1 && got.len() < run.len(), "straightened: {k} {got:?}");
    let east = |a: Vec2, b: Vec2| super::super::octi::octi_dir(b - a) == Some(0);
    let n = got.len();
    assert!(east(got[0], got[1]) && (got[1] - got[0]).len() + 1e3 >= 1.0 * FMM, "A's exit leg turned or cut: {got:?}");
    assert!(east(got[n - 2], got[n - 1]) && (got[n - 1] - got[n - 2]).len() + 1e3 >= super::super::octi::jog_leg(&dr.octi, 0.45 * FMM).min(3.0 * FMM), "B's leg turned or cut: {got:?}");
    assert!(octilinear(&got), "{got:?}");
    // Part 2, the length half of the rule: pad B at (7.4, 16), a 0.3 mm exit leg east out of A,
    // then 45 degrees, 0.05 mm east, 45 degrees, 0.05 mm east into B (four bends). The whole
    // stretch's centred Z keeps both end legs east but only 0.2 mm long: refused (below the
    // exit leg's 0.3 mm, under the jog leg); a form that keeps A's leg at 0.3 mm or more is
    // taken instead.
    let m = fx_model(&[(1, 3.0, 20.0), (1, 7.4, 16.0)]);
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let obs = |x: f64, y: f64| (0..b.proj.obstacles.len()).find(|&i| (b.proj.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let w = fx_wire(&mut st, &b, obs(3.0, 20.0), obs(7.4, 16.0));
    let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
    dr.octi = super::super::octi::OctiCfg { on: true, ..dr.octi };
    let leff = super::super::octi::jog_leg(&dr.octi, 0.45 * FMM);
    assert!(leff > 0.3 * FMM, "the fixture needs the jog leg above the exit leg: {leff}");
    let run = vec![fp(3.0, 20.0), fp(3.3, 20.0), fp(5.3, 18.0), fp(5.35, 18.0), fp(7.35, 16.0), fp(7.4, 16.0)];
    let mut wo = fx_drawn(&mut dr, w, run.clone());
    let k = dr.octi_straighten(&mut wo, &[], &mut |_, _| true, &|| false);
    let got = super::super::octi::drop_collinear(&wo.runs[0].1);
    assert!(k >= 1 && got.len() < run.len(), "part 2 straightened: {k} {got:?}");
    assert!(east(got[0], got[1]) && (got[1] - got[0]).len() + 1e3 >= 0.3 * FMM, "part 2: A's exit leg turned or cut: {got:?}");
    assert!(octilinear(&got), "{got:?}");
}

/// octi-tighten (user 2026-12-02, drc pattern qfn_ep_via_stub_multi S3): at a via the end
/// leg's direction is a graded price (half a bend per 45 degrees of turn against the drawn
/// leg), not kept. Part 1, S3's twist: from pad A (7.9, 25) north, then NE, N, and a 0.37 mm
/// leg west into the via V (8, 20). The elbow (north, then 45 degrees into V) turns V's leg and
/// is taken: two bends fewer; run backwards (V first) the twist goes too. Part 2: the same run
/// whose end is no via (and no pad) keeps its end leg (the hard rule stays for every end but a
/// via). Part 3, the price is graded: a run between two vias with a short jog; of its two
/// equally long elbows the one that keeps the drawn via legs is taken although only the other
/// avoids a short leg's jog penalty. Part 4: a 45 degree turn of a via leg that saves one 45
/// degree bend is taken at the default `via_turn_share` 0.5, not at 1. Part 5: not on a coupled
/// pair's envelope (`pair_disc`): its via legs stay hard.
#[test]
fn straightening_turns_a_via_leg_at_a_graded_price() {
    let m = fx_model(&[(1, 7.9, 25.0), (1, 30.0, 5.0)]);
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let obs = |x: f64, y: f64| (0..b.proj.obstacles.len()).find(|&i| (b.proj.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let w = fx_wire(&mut st, &b, obs(7.9, 25.0), obs(30.0, 5.0));
    let via = ViaSize { d: 600_000, drill: 300_000 };
    let run_share = |vias: &[Vec2], pts: &[Vec2], share: f64| -> (Vec<Vec2>, usize) {
        let mut o = o.clone();
        o.via_turn_share = share;
        let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
        dr.octi = super::super::octi::OctiCfg { on: true, ..dr.octi };
        let mut wo = fx_drawn(&mut dr, w, pts.to_vec());
        wo.vias = vias.iter().map(|&p| (p, via)).collect();
        let k = dr.octi_straighten(&mut wo, &[], &mut |_, _| true, &|| false);
        (super::super::octi::drop_collinear(&wo.runs[0].1), k)
    };
    let run_of = |vias: &[Vec2], pts: &[Vec2]| run_share(vias, pts, Options::default().via_turn_share);
    let dir = |a: Vec2, b: Vec2| super::super::octi::octi_dir(b - a);
    let (n, ne, w_) = (Some(2), Some(1), Some(4));
    let v = fp(8.0, 20.0);
    let twist = [fp(7.9, 25.0), fp(7.9, 20.58), fp(8.37, 20.11), fp(8.37, 20.0), v];
    let (got, k) = run_of(&[v], &twist);
    let l = got.len();
    assert!(k >= 1 && l == 3, "part 1: the twist at the via stays: {k} {got:?}");
    assert_eq!((dir(got[0], got[1]), dir(got[1], got[2])), (n, ne), "part 1: north out of A, 45 degrees into V: {got:?}");
    let back: Vec<Vec2> = twist.iter().rev().copied().collect();
    let (got, k) = run_of(&[v], &back);
    assert!(k >= 1 && got.len() == 3, "part 1, V first: the twist at the via stays: {k} {got:?}");
    let (got, _) = run_of(&[], &twist);
    assert_eq!(dir(got[got.len() - 2], got[got.len() - 1]), w_, "part 2: an end that is no via kept its leg: {got:?}");
    // part 3: U (12.9, 25) -> V (13.2, 20) (off pad A): NE 0.28 mm, a 0.1 mm jog east, north into V. The
    // elbow that keeps the drawn legs (NE 0.42 mm, then north) pays the jog penalty of its short
    // first leg (11 um); the other (north, then NE) none, but it turns both via legs by 45
    // degrees (2 x half a bend): the drawn legs are kept.
    let (u, v) = (fp(12.9, 25.0), fp(13.2, 20.0));
    let jog = [u, fp(13.1, 24.8), fp(13.2, 24.8), v];
    let (got, k) = run_of(&[u, v], &jog);
    assert!(k >= 1 && got.len() == 3, "part 3: {got:?}");
    assert_eq!((dir(got[0], got[1]), dir(got[1], got[2])), (ne, n), "part 3: the drawn via legs kept: {got:?}");
    // part 4 (S2 there): from via U (8.142, 2.27) SW 0.57 mm, south, SW to the end E (5.874, 7):
    // south out of U, then SW to E is as long with one bend fewer. It turns U's leg by 45
    // degrees: at half a bend's price it is taken (at a full bend's price it would be a tie).
    let (u, e) = (fp(8.142, 2.27), fp(5.874, 7.0));
    let (got, k) = run_of(&[u], &[u, fp(7.741, 2.671), fp(7.741, 5.133), e]);
    assert!(k >= 1 && got.len() == 3, "part 4: the extra bend at the via stays: {k} {got:?}");
    assert_eq!(dir(got[0], got[1]), Some(6), "part 4: south out of U: {got:?}");
    // `[drawing] via_turn_share` = 1 (a full bend): the swap is a tie, the drawn leg stays
    let (got, _) = run_share(&[u], &[u, fp(7.741, 2.671), fp(7.741, 5.133), e], 1.0);
    assert_eq!((got.len(), dir(got[0], got[1])), (4, Some(5)), "part 4, share 1: {got:?}");
    // part 5 (r2, esp USB_D+/D-): the same run on a coupled pair's envelope (`pair_disc`) keeps
    // its via leg hard: the pair's via disc stays square to the drawn legs on both layers
    let mut mp = m.clone();
    mp.rules.per_net.insert(1, crate::model::NetRule { pair_disc: true, ..Default::default() });
    let mut dr = Drawer::new(&mp, &o, &b, &st, &ck);
    dr.octi = super::super::octi::OctiCfg { on: true, ..dr.octi };
    let mut wo = fx_drawn(&mut dr, w, vec![u, fp(7.741, 2.671), fp(7.741, 5.133), e]);
    wo.vias = vec![(u, via)];
    dr.octi_straighten(&mut wo, &[], &mut |_, _| true, &|| false);
    let got = super::super::octi::drop_collinear(&wo.runs[0].1);
    assert_eq!(dir(got[0], got[1]), Some(5), "part 5: a pair's via leg turned: {got:?}");
}


/// bundle-turn r3 (cpu, bit-identical): the straightening skips a run [`Drawer::refit_run`]
/// refuses whatever the form, here a wire with a neck ([`Drawer::refit_counts`] is `None`):
/// no form is tried, nothing changes. The same staircase without the neck is straightened
/// (so the skip is what kept the trials at 0). On qmtech-bh26 78 % of the straightening's
/// trials were on such wires (the forced JS2 bundle), each priced and then refused.
#[test]
fn straightening_skips_a_run_the_refit_refuses() {
    let m = fx_model(&[(1, 3.0, 20.0), (1, 13.0, 16.0)]);
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let o = Options::default();
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let obs = |x: f64, y: f64| (0..b.proj.obstacles.len()).find(|&i| (b.proj.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let w = fx_wire(&mut st, &b, obs(3.0, 20.0), obs(13.0, 16.0));
    let run = vec![fp(3.0, 20.0), fp(4.0, 20.0), fp(6.0, 18.0), fp(8.0, 18.0), fp(10.0, 16.0), fp(13.0, 16.0)];
    for necked in [true, false] {
        let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
        dr.octi = super::super::octi::OctiCfg { on: true, ..dr.octi };
        let mut wo = fx_drawn(&mut dr, w, run.clone());
        if necked {
            wo.necks.push((fp(5.0, 19.0), 0.5 * FMM, 0.1 * FMM));
        }
        let before = wo.runs[0].1.clone();
        let k = dr.octi_straighten(&mut wo, &[], &mut |_, _| true, &|| false);
        if necked {
            assert_eq!((k, dr.stats.straighten_trials), (0, 0), "a run the re-fit refuses is skipped");
            assert_eq!(wo.runs[0].1, before, "unchanged");
        } else {
            assert!(k >= 1 && dr.stats.straighten_trials >= 1, "without the neck it is straightened: {k} {}", dr.stats.straighten_trials);
        }
    }
}

/// neck-regrow r6: the fixture of the whole-wire neck tests: wire A (5, 15) - B (35, 15) of
/// net 1 at 0.25 mm and net-2 tracks (0.1 mm) 0.33 mm above and below y = 15 over `xs`:
/// the wire's 0.25 mm breaks their 0.2 mm clearance there (0.375 needed), 0.1 mm passes
/// (0.3 needed). The whole-wire zone of `plan_neck` (both ends necked, option a), floor 0.1.
fn fx_whole_neck(m: &BoardModel, xs: &[(f64, f64)], f: impl FnOnce(&mut Drawer, WireId, super::super::exact::Neck)) {
    let b = super::super::board::build(m, &super::super::board::BuildOpts::default()).unwrap();
    let pr = &b.proj;
    let o = Options::default();
    let ck = Checker::new(m, &o);
    let mut st = State::new(&b.proj);
    let obs = |x: f64, y: f64| (0..pr.obstacles.len()).find(|&i| (pr.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let w = fx_wire(&mut st, &b, obs(5.0, 15.0), obs(35.0, 15.0));
    let mut dr = Drawer::new(m, &o, &b, &st, &ck);
    for &(x0, x1) in xs {
        for y in [15.0 - 0.33, 15.0 + 0.33] {
            dr.commit(&track_item(2, 0, 0.1 * FMM, fp(x0, y), fp(x1, y), None));
        }
    }
    let mut ends = [None; super::super::exact::NECK_ZONES];
    ends[0] = Some((pr.pos[st.wires[w].a], f64::INFINITY));
    f(&mut dr, w, super::super::exact::Neck { min_w: 0.1 * FMM, ends });
}

/// Track pieces `(width mm, x0 mm, x1 mm)` of horizontal items.
fn widths_along(items: &[Item]) -> Vec<(f64, f64, f64)> {
    items
        .iter()
        .filter_map(|it| match it {
            Item::Track(TrackItem { width, prim: TrackPrim::Seg { a, b }, .. }) => Some((*width as f64 / FMM, f64::from(a.x.min(b.x)) / FMM, f64::from(a.x.max(b.x)) / FMM)),
            _ => None,
        })
        .collect()
}

/// neck-regrow r6 (verifier r5 finding 1, esp USB_D- U4.20 -> U3.26): the last run of a via
/// wire (from its via at (20, 15) to end B) with the plan's whole-wire zone and the bottleneck
/// at B. `fit_neck` trims the zone from B as a suffix of the run (zone 1): legal copper,
/// narrow only near B. r5 put the candidate from B in zone 0 (a prefix from A, which this run
/// does not touch): nothing narrowed, the zone dropped, the run drawn at full width with its
/// violations and no neck recorded. Kills the mutant `nrg_fitslot` (then the plan's whole
/// run is necked, the fit check's fallback) and, with it, `nrg_fitcheck` (silent violations).
#[test]
fn a_whole_wire_neck_on_the_last_run_of_a_via_wire_is_trimmed_from_its_end() {
    let m = fx_model(&[(1, 5.0, 15.0), (1, 35.0, 15.0)]);
    fx_whole_neck(&m, &[(31.0, 34.0)], |dr, w, neck| {
        let pts = vec![fp(20.0, 15.0), fp(35.0, 15.0)];
        assert!(!dr.checker.check_against(&dr.idx, &dr.run_items(w, 0, &pts), &[]).violations.is_empty(), "precondition: full width breaks a rule");
        let (wn, items, lens) = dr.plan_neck_run(w, 0, &pts, &neck).expect("the floor passes");
        assert!(dr.checker.check_against(&dr.idx, &items, &[]).violations.is_empty(), "legal: {:?}", widths_along(&items));
        assert!(wn < 0.25 * FMM - 0.5, "necked: {wn}");
        let pcs = widths_along(&items);
        assert!(pcs.iter().filter(|p| p.0 < 0.25 - 1e-6).all(|p| p.1 > 29.0), "narrow only near B: {pcs:?}");
        assert!(pcs.iter().any(|p| p.0 > 0.25 - 1e-6 && p.1 < 25.0), "full width from the via: {pcs:?}");
        assert!(lens[1] > 0.0 && lens[0] == 0.0, "the neck is zone 1's (end B): {lens:?}");
    });
}

/// neck-regrow r6: a middle run of a via wire (via (10, 15) to via (30, 15)) with the
/// whole-wire zone and a bottleneck in its middle: neither end's trim narrows it (the run
/// touches neither end), so the fitted zones would draw it at full width through the
/// bottleneck. `plan_neck_run` checks the fitted copper and draws the plan's zones instead:
/// the whole run necked, legal; so does `trim_checked` (the forced path's trim). Kills
/// mutants `nrg_fitcheck` and `nrg_trimcheck`.
#[test]
fn a_fitted_neck_that_breaks_a_rule_falls_back_to_the_plan_zones() {
    let m = fx_model(&[(1, 5.0, 15.0), (1, 35.0, 15.0)]);
    fx_whole_neck(&m, &[(18.0, 22.0)], |dr, w, neck| {
        let pts = vec![fp(10.0, 15.0), fp(30.0, 15.0)];
        let (wn, items, _) = dr.plan_neck_run(w, 0, &pts, &neck).expect("the floor passes");
        assert!(dr.checker.check_against(&dr.idx, &items, &[]).violations.is_empty(), "legal: {:?}", widths_along(&items));
        assert!(widths_along(&items).iter().all(|p| (p.0 - wn / FMM).abs() < 1e-6), "the whole run at the neck width: {:?}", widths_along(&items));
        // The forced runs' trim (`trim_checked`, a forced run that came out legal) likewise.
        let (_, its, _) = dr.trim_checked(w, 0, &pts, &neck, wn);
        assert!(dr.checker.check_against(&dr.idx, &its, &[]).violations.is_empty(), "trim_checked legal: {:?}", widths_along(&its));
    });
}

/// neck-regrow r6: monotone width profiles by narrowing only, the cheaper end first.
#[test]
fn monotone_widths_narrows_the_valley_from_the_cheaper_end() {
    let l1 = [1.0; 4];
    // narrow | full | full | narrow: the running minimum from B narrows less (260 < 320).
    assert_eq!(monotone_widths(&[100.0, 250.0, 250.0, 120.0], &l1), Some(vec![100.0, 120.0, 120.0, 120.0]));
    assert_eq!(monotone_widths(&[120.0, 250.0, 250.0, 100.0], &l1), Some(vec![120.0, 120.0, 120.0, 100.0]));
    // Lengths weigh: a long first track narrowed costs more.
    assert_eq!(monotone_widths(&[100.0, 250.0, 120.0], &[1.0, 1.0, 10.0]), Some(vec![100.0, 120.0, 120.0]));
    assert_eq!(monotone_widths(&[100.0, 250.0, 90.0], &[1.0, 10.0, 1.0]), Some(vec![100.0, 100.0, 90.0]));
    // Monotone already (a pad-end neck, the whole wire, full width): nothing.
    assert_eq!(monotone_widths(&[100.0, 250.0, 250.0], &[1.0; 3]), None);
    assert_eq!(monotone_widths(&[250.0, 250.0, 100.0], &[1.0; 3]), None);
    assert_eq!(monotone_widths(&[100.0, 100.0], &[1.0; 2]), None);
    assert_eq!(monotone_widths(&[250.0, 100.4, 100.0, 250.0, 100.2], &[1.0; 5]), Some(vec![250.0, 100.4, 100.0, 100.0, 100.0]));
    assert_eq!(monotone_widths(&[250.0, 100.0, 100.4], &[1.0; 3]), None, "within 0.5 nm");
    assert_eq!(monotone_widths(&[], &[]), None);
    // wide | narrow | wide (equal price both ways): from the start (the tie).
    assert_eq!(monotone_widths(&[250.0, 100.0, 250.0], &[1.0; 3]), Some(vec![250.0, 100.0, 100.0]));
}

/// neck-regrow r6: necked stretches are the maximal runs of tracks below the nominal width.
#[test]
fn neck_stretches_are_the_maximal_narrow_runs() {
    let ls = [1.0, 2.0, 3.0, 4.0, 5.0];
    assert_eq!(neck_stretches(&[100.0, 120.0, 250.0, 110.0, 250.0], &ls, 250.0), vec![(0, 1, 100.0, 3.0), (3, 3, 110.0, 4.0)]);
    assert_eq!(neck_stretches(&[249.6, 250.0, 250.0, 250.0, 249.4], &ls, 250.0), vec![(4, 4, 249.4, 5.0)], "within 0.5 nm is full width");
    assert_eq!(neck_stretches(&[100.0; 5], &ls, 250.0), vec![(0, 4, 100.0, 15.0)]);
    assert!(neck_stretches(&[250.0; 5], &ls, 250.0).is_empty());
}

/// The tracks `(width mm, x0, x1)` of a drawn wire along y = 15 from A (5) to B (35), committed.
fn fx_profile(dr: &mut Drawer, w: WireId, pcs: &[(f64, f64, f64)]) -> (WireOut, Vec<usize>) {
    let items: Vec<Item> = pcs.iter().map(|&(wd, x0, x1)| track_item(1, 0, wd * FMM, fp(x0, 15.0), fp(x1, 15.0), Some(w))).collect();
    let handles: Vec<usize> = items.iter().map(|it| dr.commit(it)).collect();
    (WireOut { wire: w, ok: true, items, handles: handles.clone(), ..WireOut::default() }, handles)
}

/// neck-regrow r6 (lead r6 brief 2, verifier r5 finding 4): a via wire drawn narrow | full |
/// narrow across its vias (each run fitted on its own) is narrowed to one monotone neck; its
/// copper in the index is the narrowed copper; the necks are read off the copper (one stretch,
/// the whole wire, so the whole-supply warning can see it). A wire narrow at one end only, or
/// a pair envelope, is left alone; per-run neck entries of one contiguous stretch are merged.
#[test]
fn monotone_necks_joins_the_end_necks_of_a_via_wire() {
    let m = fx_model(&[(1, 5.0, 15.0), (1, 35.0, 15.0)]);
    fx_whole_neck(&m, &[], |dr, w, _| {
        let (mut out, hs) = fx_profile(dr, w, &[(0.12, 5.0, 8.0), (0.25, 8.0, 20.0), (0.25, 20.0, 31.0), (0.1, 31.0, 35.0)]);
        out.necks = vec![(fp(5.0, 15.0), 0.12 * FMM, 3.0 * FMM), (fp(35.0, 15.0), 0.1 * FMM, 4.0 * FMM)];
        dr.monotone_necks(w, &mut out, &hs);
        let ws: Vec<f64> = widths_along(&out.items).iter().map(|p| p.0).collect();
        assert_eq!(ws, vec![0.12, 0.12, 0.12, 0.1], "running minimum from A (cheaper): {ws:?}");
        assert_eq!(out.necks.len(), 1, "{:?}", out.necks);
        assert!((out.necks[0].1 - 0.1 * FMM).abs() < 0.5 && (out.necks[0].2 - 30.0 * FMM).abs() < 2.0, "{:?}", out.necks);
        assert_eq!(dr.stats.mono_wires, 1);
        assert!((dr.stats.mono_mm - 23.0).abs() < 1e-3, "{}", dr.stats.mono_mm);
        // copper-trace: the neck decision names the monotone profile
        assert_eq!(dr.neck_why[&w].last().map(|v| v["kind"].clone()), Some(serde_json::json!("monotone profile")));
        // The index holds the narrowed copper: a 0.1 mm net-2 probe 0.3 mm off the centre line
        // clears 0.12 mm copper (0.3 - 0.06 - 0.05 = 0.19 < 0.2: no; at 0.32: 0.21) but not 0.25.
        let probe = track_item(2, 0, 0.1 * FMM, fp(12.0, 15.32), fp(16.0, 15.32), None);
        assert!(dr.checker.check_against(&dr.idx, std::slice::from_ref(&probe), &[]).violations.is_empty(), "the old 0.25 copper is gone");
        // A pad-end neck only: monotone, kept; its one entry stays.
        let (mut o2, h2) = fx_profile(dr, w, &[(0.1, 5.0, 8.0), (0.25, 8.0, 35.0)]);
        o2.necks = vec![(fp(5.0, 15.0), 0.1 * FMM, 3.0 * FMM)];
        let before = o2.necks.clone();
        dr.monotone_necks(w, &mut o2, &h2);
        assert_eq!(widths_along(&o2.items).iter().map(|p| p.0).collect::<Vec<_>>(), vec![0.1, 0.25]);
        assert_eq!(o2.necks, before);
        // One stretch over two runs recorded per run: one entry, the whole wire.
        let (mut o3, h3) = fx_profile(dr, w, &[(0.1, 5.0, 20.0), (0.1, 20.0, 35.0)]);
        o3.necks = vec![(fp(5.0, 15.0), 0.1 * FMM, 15.0 * FMM), (fp(5.0, 15.0), 0.1 * FMM, 15.0 * FMM)];
        dr.monotone_necks(w, &mut o3, &h3);
        assert_eq!(o3.necks.len(), 1);
        assert!((o3.necks[0].2 - 30.0 * FMM).abs() < 2.0);
        // A narrowed stretch nobody recorded gets its entry (never silent).
        let (mut o4, h4) = fx_profile(dr, w, &[(0.25, 5.0, 30.0), (0.1, 30.0, 35.0)]);
        dr.monotone_necks(w, &mut o4, &h4);
        assert_eq!(o4.necks.len(), 1);
        assert!((o4.necks[0].0 - fp(35.0, 15.0)).len() < 2.0, "the stretch's end B: {:?}", o4.necks);
        // copper-trace: such a stretch (esp wire 156: its whole run drawn at 0.136 of 0.152) is
        // named as drawn narrower
        assert_eq!(dr.neck_why[&w].last().map(|v| v["kind"].clone()), Some(serde_json::json!("drawn narrower")));
        assert_eq!(dr.stats.mono_wires, 1, "no narrowing in these three");
    });
}

/// defaults-flip-a1 (the stub step of the one never-widen implementation): a full-width pad-end
/// stub that `monotone_necks` narrows (a mid-run neck reached on to the cheaper end A) and that
/// would then lie wholly inside its 1 mm pad (KiCad's Cleanup deletes such a track, tidy 2a)
/// has its joint moved out by half the width difference; the trace keeps its pad-centre end.
/// Mutant `mono_stub` (no stub joint move) fails it (the joint stays at x 5.4, inside the pad).
#[test]
fn monotone_necks_moves_a_narrowed_pad_stub_out_of_the_pad() {
    let m = fx_model(&[(1, 5.0, 15.0), (1, 35.0, 15.0)]);
    fx_whole_neck(&m, &[], |dr, w, _| {
        // 0.25 to x 5.4 (its round end reaches 5.525, out of the pad's 5.5 edge: kept by
        // KiCad), a 0.1 neck in mid-run, 0.25 again: the cheaper profile narrows the 0.4 mm stub.
        let (mut out, hs) = fx_profile(dr, w, &[(0.25, 5.0, 5.4), (0.1, 5.4, 20.0), (0.25, 20.0, 35.0)]);
        dr.monotone_necks(w, &mut out, &hs);
        let pcs = widths_along(&out.items);
        assert_eq!(pcs.iter().map(|p| p.0).collect::<Vec<_>>(), vec![0.1, 0.1, 0.25], "{pcs:?}");
        assert_eq!(dr.stats.mono_stubs, 1, "{pcs:?}");
        assert!((pcs[0].1 - 5.0).abs() < 1e-6, "the trace still ends at the pad centre: {pcs:?}");
        assert!((pcs[0].2 - 5.475).abs() < 1e-3 && (pcs[1].1 - 5.475).abs() < 1e-3, "joint moved out by 0.075 mm: {pcs:?}");
        let pad = 0; // P0, the pad at (5, 15)
        let Item::Track(t) = &out.items[0] else { panic!("track") };
        assert!(!super::super::tidy::track_in_pad(&m, pad, 0, t.prim.start(), t.prim.end(), t.width as f64), "the moved stub leaves the pad");
    });
}

/// neck-regrow r6: a coupled pair's envelope keeps its end necks (the fan-out zones), and
/// `neck_from_pad = false` keeps its necks in the middle.
#[test]
fn monotone_necks_leaves_pair_envelopes_and_mid_necks_alone() {
    let mut j = fx_json(&[(1, 5.0, 15.0), (1, 35.0, 15.0)], true);
    j["rules"]["per_net"]["1"]["pair_disc"] = serde_json::json!(true);
    let m = BoardModel::from_json(&j.to_string()).unwrap();
    assert!(m.rules.pair_disc(1), "fixture: net 1 is a coupled pair's envelope");
    fx_whole_neck(&m, &[], |dr, w, _| {
        let (mut out, hs) = fx_profile(dr, w, &[(0.12, 5.0, 8.0), (0.25, 8.0, 31.0), (0.1, 31.0, 35.0)]);
        dr.monotone_necks(w, &mut out, &hs);
        assert_eq!(widths_along(&out.items).iter().map(|p| p.0).collect::<Vec<_>>(), vec![0.12, 0.25, 0.1]);
    });
    let m = fx_model(&[(1, 5.0, 15.0), (1, 35.0, 15.0)]);
    let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).unwrap();
    let o = Options { neck_from_pad: false, ..Options::default() };
    let ck = Checker::new(&m, &o);
    let mut st = State::new(&b.proj);
    let pr = &b.proj;
    let obs = |x: f64, y: f64| (0..pr.obstacles.len()).find(|&i| (pr.obstacles[i].center - fp(x, y)).len() < 1e3).unwrap();
    let w = fx_wire(&mut st, &b, obs(5.0, 15.0), obs(35.0, 15.0));
    let mut dr = Drawer::new(&m, &o, &b, &st, &ck);
    let (mut out, hs) = fx_profile(&mut dr, w, &[(0.25, 5.0, 15.0), (0.1, 15.0, 20.0), (0.25, 20.0, 35.0)]);
    dr.monotone_necks(w, &mut out, &hs);
    assert_eq!(widths_along(&out.items).iter().map(|p| p.0).collect::<Vec<_>>(), vec![0.25, 0.1, 0.25]);
}


/// neck-regrow r6 (verifier r5 finding 3): the approved pattern neck_both_ends' plan (both
/// channel ends necked, full-width room between) gives `plan_neck` the whole-wire zone for a
/// single track (option a), but not for a coupled pair's envelope (`NetRule::pair_disc`): its
/// end necks are the pair's fan-out zones (qmtech ADV_TXC+/-: the whole envelope necked put
/// ADV_TXC- over ADV_TXC+'s pad 33, KiCad's Cleanup deleted both tracks). Kills
/// the mutants `nrg_pairjoin` (and `nrg_join`).
#[test]
fn plan_neck_joins_both_end_necks_of_a_single_track_but_not_of_a_pair_envelope() {
    let path = format!("{}/tests/fixtures/neckrg/model-neck_both_ends.json", env!("CARGO_MANIFEST_DIR"));
    let mut j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for pair in [false, true] {
        j["rules"]["per_net"]["1"]["pair_disc"] = serde_json::json!(pair);
        let m = BoardModel::from_json(&j.to_string()).unwrap();
        assert_eq!(m.rules.pair_disc(1), pair);
        let b = super::super::board::build(&m, &super::super::board::BuildOpts { existing_vias: true, keepouts: true, copper_shapes: true, ..Default::default() }).unwrap();
        let ob = |r: &str| {
            let i = m.pads.iter().position(|p| p.ref_ == r).unwrap();
            b.pad_of.iter().position(|&x| x == i).unwrap()
        };
        let (pa, pb) = (ob("P1"), ob("P2"));
        let mut st = State::new(&b.proj);
        st.floors.insert(1, 0.2 * FMM);
        let c = super::super::init::Conn { net: 1, pa, pb, a: b.centre[pa].unwrap(), b: b.centre[pb].unwrap(), w: 0.5 * FMM, s: 0.2 * FMM };
        let w = st.route_conn(&c, &super::super::init::InitWeights::default(), 1.0).expect("routed").0;
        st.refit_wire(w);
        let (na, nb, mid) = st.neck_runs(w);
        assert!(na > 0 && nb > 0 && na + nb < st.wires[w].passes.len() && mid.is_empty(), "precondition: a neck at each end, full width between ({na}, {nb})");
        let o = Options::default();
        let ck = Checker::new(&m, &o);
        let dr = Drawer::new(&m, &o, &b, &st, &ck);
        let nk = dr.plan_neck(w).expect("necked");
        let whole = nk.ends.iter().flatten().any(|z| !z.1.is_finite());
        if pair {
            assert!(!whole && nk.ends[0].is_some() && nk.ends[1].is_some(), "a pair envelope keeps its two end zones (fan-out)");
        } else {
            assert!(whole && nk.ends.iter().flatten().count() == 1, "one zone over the whole wire");
        }
    }
}
/// draw-loss-shorts r3 (`via_search_room`, qm SW_OSD x VIN5V: the search took a 0.9 mm site
/// 4 um inside SW_OSD's planned chord, SW_OSD was then drawn across the via): a site taking
/// planned room costs a short, ramped (continuous at room 0, near the full price a few um in);
/// the search goes on to the smaller via sizes while its best takes planned room; a carried
/// site is taken at the last size or when it is the cheaper; equal prices keep the larger via.
#[test]
fn via_search_room_prices_and_carries_a_site_in_planned_room() {
    let (dv, c, w) = (0.9e6, 0.2e6, 5.0);
    assert_eq!(search_short_price(0.0, dv, c, w), 0.0);
    assert_eq!(search_short_price(1e5, dv, c, w), 0.0);
    let x = 2.0 + c / dv;
    let full = w * dv * (x + x * x);
    assert!(search_short_price(-4164.0, dv, c, w) > 0.7 * full);
    assert!(search_short_price(-1e5, dv, c, w) <= full && search_short_price(-1e5, dv, c, w) > 0.99 * full);
    assert!(search_short_price(-1.0, dv, c, w) < 0.001 * full);
    // the option: on adds the short to the site's price, off keeps main's price.
    assert_eq!(search_site_price(false, 3.0, -1e5, dv, c, w), 3.0);
    assert!((search_site_price(true, 3.0, -1e5, dv, c, w) - 3.0 - search_short_price(-1e5, dv, c, w)).abs() < 1e-9);
    assert_eq!(search_site_price(true, 3.0, 1e5, dv, c, w), 3.0);
    // r4 (`via_reach_short`): the reach's overlap depth is the same short, one per site
    // (the deeper of planned room and reach); each option alone prices its own part.
    assert_eq!(search_short_room(2e5, 0.0, true, true), 2e5);
    assert_eq!(search_short_room(2e5, 0.0, false, true), f64::INFINITY);
    assert_eq!(search_short_room(2e5, 5e4, true, true), -5e4);
    assert_eq!(search_short_room(-7e4, 5e4, true, true), -7e4);
    assert_eq!(search_short_room(-7e4, 5e4, false, true), -5e4);
    assert_eq!(search_short_room(-7e4, 5e4, true, false), -7e4);
    assert_eq!(search_short_room(-7e4, 5e4, false, false), f64::INFINITY);
    assert!(search_site_price(true, 3.0, search_short_room(2e5, 5e4, false, true), dv, c, w) > 3.0 + 0.99 * full);
    // sizes: a room < 0 best is carried until the last size, a legal smaller one wins.
    assert_eq!(search_size_pick(None, Some((5.0, -1.0, 'a')), false), (None, Some((5.0, -1.0, 'a'))));
    assert_eq!(search_size_pick(None, Some((5.0, -1.0, 'a')), true), (Some((5.0, -1.0, 'a')), None));
    assert_eq!(search_size_pick(Some((50.0, -1.0, 'a')), Some((7.0, 2.0, 'b')), false), (Some((7.0, 2.0, 'b')), None));
    assert_eq!(search_size_pick(Some((5.0, -1.0, 'a')), Some((7.0, -2.0, 'b')), true), (Some((5.0, -1.0, 'a')), None));
    assert_eq!(search_size_pick(Some((5.0, -1.0, 'a')), None, false), (None, Some((5.0, -1.0, 'a'))));
    assert_eq!(search_size_pick(Some((5.0, -1.0, 'a')), None, true), (Some((5.0, -1.0, 'a')), None));
    assert_eq!(search_size_pick(Some((5.0, 1.0, 'a')), Some((5.0, 3.0, 'b')), false), (Some((5.0, 1.0, 'a')), None), "equal price: the larger");
    assert_eq!(search_size_pick::<char>(None, None, true), (None, None));
    assert_eq!(search_size_pick(None, Some((5.0, 0.0, 'a')), false), (Some((5.0, 0.0, 'a')), None), "room 0 keeps the planned room");
}

/// draw-loss-shorts r2: the planned-site via size by planned room. The first legal size wins
/// without a later one; a smaller size wins only by taking strictly less of the planned room
/// (a smaller via that takes none beats a larger one that takes some); equal prices keep the
/// larger (earlier) size.
#[test]
fn room_size_prefers_the_larger_via_unless_it_takes_planned_room() {
    assert!(room_size_better(None, 5.0), "the first legal size is taken");
    assert!(room_size_better(Some(5.0), 0.0), "a smaller via that keeps the corridor beats a larger one in it");
    assert!(room_size_better(Some(5.0), 4.0), "less planned room taken wins");
    assert!(!room_size_better(Some(0.0), 0.0), "equal price: the larger via stays");
    assert!(!room_size_better(Some(3.0), 3.0), "equal price: the larger via stays");
    assert!(!room_size_better(Some(2.0), 3.0), "more planned room taken never wins");
}

/// draw-loss-shorts r5 (lead 2026-11-27): the shrink price is 0 for the class via, grows
/// with the shrink (convex), scales with its weight and the planned-room weight, and is 0 at
/// weight 0 (the free choice).
#[test]
fn shrink_price_is_graded_and_zero_for_the_class_via() {
    let f = |k: f64, d: f64| via_shrink_price(k, 5.0, 800_000.0, d);
    assert_eq!(f(0.25, 800_000.0), 0.0, "the class via pays nothing");
    assert_eq!(f(0.25, 900_000.0), 0.0, "a larger via pays nothing");
    assert_eq!(f(0.0, 560_000.0), 0.0, "weight 0: no price");
    // 0.8 -> 0.56 mm: x = 0.3, 0.25 x 5 x 0.8 mm x (0.3 + 0.09)
    assert!((f(0.25, 560_000.0) - 0.25 * 5.0 * 800_000.0 * 0.39).abs() < 1e-6, "{}", f(0.25, 560_000.0));
    assert!((f(0.5, 560_000.0) - 2.0 * f(0.25, 560_000.0)).abs() < 1e-6, "linear in the weight");
    let (a, b, c) = (f(1.0, 700_000.0), f(1.0, 600_000.0), f(1.0, 500_000.0));
    assert!(0.0 < a && a < b && b < c, "grows with the shrink: {a} {b} {c}");
    assert!(c - b > b - a, "convex: {a} {b} {c}");
    assert!((via_shrink_price(1.0, 10.0, 800_000.0, 560_000.0) - 2.0 * f(1.0, 560_000.0)).abs() < 1e-6, "linear in the planned-room weight");
}

/// draw-loss-shorts r5 (power via rule): the class via always stays; a smaller size only where
/// pi x drill carries the trace width.
#[test]
fn carrying_sizes_keep_the_class_via_and_drills_that_carry_the_trace() {
    let z = |d: i64, drill: i64| ViaSize { d, drill };
    let sizes = [z(800_000, 400_000), z(560_000, 300_000), z(450_000, 200_000)];
    assert_eq!(carrying_sizes(&sizes, 250_000.0), sizes.to_vec(), "a 0.25 mm trace: every size");
    // pi x 0.2 = 0.628 mm, pi x 0.3 = 0.942 mm
    assert_eq!(carrying_sizes(&sizes, 700_000.0), vec![sizes[0], sizes[1]], "a 0.7 mm trace: not the 0.2 mm drill");
    assert_eq!(carrying_sizes(&sizes, 942_000.0), vec![sizes[0], sizes[1]], "pi x drill >= w holds at equality (0.9425 mm)");
    assert_eq!(carrying_sizes(&sizes, 1_000_000.0), vec![sizes[0]], "a 1 mm trace: the class via only");
    assert_eq!(carrying_sizes(&sizes, 5_000_000.0), vec![sizes[0]], "the class via stays whatever the width");
}
