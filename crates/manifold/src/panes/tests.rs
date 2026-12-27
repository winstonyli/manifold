use super::*;
use crate::store::testutil::XorShift;

const BODY: RectPx = RectPx { x: 0, y: 40, w: 1000, h: 600 };

fn tab(id: u8) -> Pane<u8> {
    Pane::Tab(id)
}

fn split(shares: &[(f32, Pane<u8>)]) -> Pane<u8> {
    Pane::Split(list(shares))
}

fn list(shares: &[(f32, Pane<u8>)]) -> Vec<Share<u8>> {
    shares.iter().map(|(size, pane)| Share { size: *size, pane: pane.clone() }).collect()
}

fn one(axis: Axis, shares: &[(f32, Pane<u8>)]) -> Layouts<u8> {
    Layouts(vec![Layout { axis, root: list(shares) }])
}

fn all_tabs(layouts: &Layouts<u8>) -> Vec<u8> {
    layouts.0.iter().flat_map(|l| l.root.iter().flat_map(|s| s.pane.tabs())).collect()
}

/// The root sizes and panes' tab ids, for short asserts.
fn root(layouts: &Layouts<u8>) -> Vec<(f32, Vec<u8>)> {
    layouts.0[0].root.iter().map(|s| (s.size, s.pane.tabs())).collect()
}

fn check_shares(shares: &[Share<u8>], why: &str) {
    assert!(shares.len() >= 2, "a split of {}: {why}", shares.len());
    for s in shares {
        assert!(s.size.is_finite() && s.size > 0.0, "size {}: {why}", s.size);
        if let Pane::Split(inner) = &s.pane {
            check_shares(inner, why);
        }
    }
}

fn area(r: RectPx) -> i64 {
    i64::from(r.w) * i64::from(r.h)
}

fn overlap(a: RectPx, b: RectPx) -> bool {
    area(a) > 0 && area(b) > 0 && a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// The panes and gaps of `focused`'s layout tile the inset body exactly.
fn check_tiling(layouts: &Layouts<u8>, focused: u8, body: RectPx, scale: f64, why: &str) {
    let arranged = layouts.arrange(focused, body, scale);
    let mut rects: Vec<RectPx> = arranged.panes.iter().map(|(_, r)| *r).collect();
    rects.extend(arranged.dividers.iter().map(|d| d.rect));
    let whole = if arranged.panes.len() > 1 { inset(body, scale) } else { body };
    assert_eq!(rects.iter().map(|r| area(*r)).sum::<i64>(), area(whole), "area at {scale}: {why}");
    for (i, a) in rects.iter().enumerate() {
        assert!(a.x >= whole.x && a.y >= whole.y, "outside: {why}");
        assert!(a.x + a.w <= whole.x + whole.w && a.y + a.h <= whole.y + whole.h, "outside: {why}");
        assert!(rects[i + 1..].iter().all(|b| !overlap(*a, *b)), "overlap at {scale}: {why}");
    }
}

#[test]
fn any_run_of_operations_keeps_the_layouts_sound() {
    let big = RectPx { x: 0, y: 38, w: 4000, h: 3000 };
    for seed in 1..=500u64 {
        let mut rng = XorShift(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut layouts: Layouts<u8> = Layouts::default();
        for step in 0..40 {
            let (a, b) = (rng.below(8) as u8, rng.below(8) as u8);
            let axis = if rng.below(2) == 0 { Axis::Row } else { Axis::Column };
            let op = rng.below(10);
            let before = layouts.clone();
            match op {
                0..=4 => {
                    layouts.place(a, axis, b);
                    assert!(a == b || layouts.shown(a).contains(&b), "seed {seed} step {step}");
                }
                5..=7 => {
                    let dividers = layouts.arrange(a, big, 1.0).dividers;
                    if !dividers.is_empty() {
                        let divider = &dividers[rng.below(dividers.len() as u64) as usize];
                        layouts.resize(a, big, 1.0, divider, rng.below(3000) as i32 - 1500);
                    }
                }
                8 => {
                    let shown = layouts.shown(a);
                    let next = layouts.remove(a);
                    assert_eq!(next.is_some(), shown.len() > 1, "seed {seed} step {step}");
                    assert!(next.is_none_or(|n| n != a && shown.contains(&n)), "seed {seed} step {step}");
                    assert!(!layouts.contains(a));
                }
                _ => layouts.tidy(|id| id != a),
            }
            let why = format!("seed {seed} step {step} op {op} {a} {axis:?} {b}\nbefore {before:?}\nafter {layouts:?}");
            let mut tabs = all_tabs(&layouts);
            let count = tabs.len();
            tabs.sort_unstable();
            tabs.dedup();
            assert_eq!(tabs.len(), count, "a tab twice: {why}");
            for layout in &layouts.0 {
                check_shares(&layout.root, &why);
            }
            for scale in [1.0, 1.25, 1.5] {
                check_tiling(&layouts, a, big, scale, &why);
            }
        }
    }
}

#[test]
fn resize_changes_only_the_two_neighbours() {
    let mut layouts = one(Axis::Row, &[(1.0, tab(1)), (2.0, tab(2)), (3.0, tab(3)), (2.0, tab(4))]);
    let divider = layouts.arrange(1, BODY, 1.0).dividers[1].clone();
    layouts.resize(1, BODY, 1.0, &divider, 30);
    let sizes: Vec<f32> = root(&layouts).iter().map(|(s, _)| *s).collect();
    assert_eq!((sizes[0], sizes[3]), (1.0, 2.0));
    assert!(sizes[1] > 2.0 && sizes[2] < 3.0, "{sizes:?}");
    assert!((sizes[1] + sizes[2] - 5.0).abs() < 1e-5, "{sizes:?}");
    let moved = layouts.arrange(1, BODY, 1.0).dividers[1].rect.x - divider.rect.x;
    assert!((29..=31).contains(&moved), "moved {moved}");
}

#[test]
fn a_drag_stops_at_the_minimum() {
    let width = |layouts: &Layouts<u8>, id: u8| {
        layouts.arrange(1, BODY, 1.0).panes.iter().find(|(k, _)| *k == id).map(|(_, r)| r.w).unwrap()
    };
    // The right side holds two columns inside a column split, so it needs two minimums and a gap.
    let nested = split(&[(1.0, tab(2)), (1.0, split(&[(1.0, tab(3)), (1.0, tab(4))]))]);
    let mut layouts = one(Axis::Row, &[(1.0, tab(1)), (1.0, nested)]);
    let divider = layouts.arrange(1, BODY, 1.0).dividers[0].clone();
    layouts.resize(1, BODY, 1.0, &divider, 5000);
    assert_eq!(width(&layouts, 2), 2 * 160 + 6);
    layouts.resize(1, BODY, 1.0, &divider, -5000);
    assert_eq!(width(&layouts, 1), 160);

    // Already under it: it may grow, not shrink.
    let mut small = one(Axis::Row, &[(1.0, tab(1)), (9.0, tab(2))]);
    let (divider, before) = (small.arrange(1, BODY, 1.0).dividers[0].clone(), width(&small, 1));
    assert!(before < 160);
    small.resize(1, BODY, 1.0, &divider, -20);
    assert_eq!(width(&small, 1), before);
    small.resize(1, BODY, 1.0, &divider, 20);
    assert_eq!(width(&small, 1), before + 20);
}

#[test]
fn a_divider_the_layout_no_longer_has_moves_nothing() {
    let mut layouts = one(Axis::Row, &[(1.0, tab(1)), (1.0, split(&[(1.0, tab(2)), (1.0, tab(3))]))]);
    let inner = layouts.arrange(1, BODY, 1.0).dividers[1].clone();
    assert_eq!(inner.path, [1]);
    layouts.remove(3);
    let before = layouts.clone();
    layouts.resize(1, BODY, 1.0, &inner, 50);
    assert_eq!(layouts, before);
}

#[test]
fn place_shares_along_and_splits_across() {
    let mut layouts = one(Axis::Row, &[(1.0, tab(1)), (1.0, tab(2))]);
    layouts.place(1, Axis::Row, 3);
    assert_eq!(root(&layouts), [(0.5, vec![1]), (0.5, vec![3]), (1.0, vec![2])]);
    layouts.place(2, Axis::Column, 4);
    assert_eq!(layouts.0[0].root[2], Share { size: 1.0, pane: split(&[(1.0, tab(2)), (1.0, tab(4))]) });
    let mut fresh = Layouts::default();
    fresh.place(1, Axis::Column, 2);
    assert_eq!(fresh, one(Axis::Column, &[(1.0, tab(1)), (1.0, tab(2))]));
}

#[test]
fn placing_a_tab_already_there_moves_it() {
    let mut layouts = one(Axis::Row, &[(1.0, tab(1)), (1.0, tab(2)), (1.0, tab(3))]);
    layouts.place(3, Axis::Row, 1);
    assert_eq!(root(&layouts), [(1.0, vec![2]), (0.5, vec![3]), (0.5, vec![1])]);
    // From another layout, which is left with one tab and goes.
    layouts.place(8, Axis::Row, 9);
    layouts.place(2, Axis::Row, 9);
    assert_eq!((layouts.0.len(), all_tabs(&layouts)), (1, vec![2, 9, 3, 1]));
}

#[test]
fn placing_a_tab_beside_itself_does_nothing() {
    let mut layouts = one(Axis::Row, &[(1.0, tab(1)), (1.0, tab(2))]);
    let before = layouts.clone();
    layouts.place(1, Axis::Column, 1);
    layouts.place(7, Axis::Column, 7);
    assert_eq!(layouts, before);
}

#[test]
fn moving_a_neighbour_keeps_beside_in_place() {
    let mut layouts = one(Axis::Row, &[(1.0, tab(1)), (1.0, split(&[(1.0, tab(2)), (1.0, tab(3))]))]);
    layouts.place(2, Axis::Row, 3);
    assert_eq!(root(&layouts), [(1.0, vec![1]), (0.5, vec![2]), (0.5, vec![3])]);
}

#[test]
fn folding_replaces_a_lone_split_by_its_children() {
    // In the middle: `4` leaves a column split holding one row split, whose children join the root row.
    let inner = split(&[(1.0, tab(2)), (3.0, tab(3))]);
    let mut layouts = one(Axis::Row, &[(1.0, tab(1)), (2.0, split(&[(1.0, inner), (1.0, tab(4))])), (1.0, tab(5))]);
    layouts.remove(4);
    assert_eq!(root(&layouts), [(1.0, vec![1]), (0.5, vec![2]), (1.5, vec![3]), (1.0, vec![5])]);
    // At the root the direction flips.
    let mut layouts = one(Axis::Row, &[(1.0, tab(1)), (1.0, split(&[(1.0, tab(2)), (2.0, tab(3))]))]);
    layouts.remove(1);
    assert_eq!(layouts, one(Axis::Column, &[(1.0, tab(2)), (2.0, tab(3))]));
}

#[test]
fn remove_answers_the_next_sibling_then_the_previous() {
    let nested = |a, b| split(&[(1.0, tab(a)), (1.0, tab(b))]);
    let layouts = one(Axis::Row, &[(1.0, nested(1, 2)), (1.0, tab(3)), (1.0, nested(4, 5))]);
    assert_eq!(layouts.clone().remove(3), Some(4));
    assert_eq!(layouts.clone().remove(5), Some(4));
    let mut last = one(Axis::Row, &[(1.0, nested(1, 2)), (1.0, tab(3))]);
    assert_eq!(last.remove(3), Some(2));
    assert_eq!(last.remove(9), None);
    assert_eq!((last.remove(2), last), (Some(1), Layouts::default()));
}

#[test]
fn tidy_mends_a_damaged_layout() {
    // A repeat, here and in another layout, keeps its first place; a refused tab goes; a layout of one tab goes.
    let mut layouts = one(Axis::Row, &[(1.0, tab(1)), (1.0, tab(2)), (1.0, tab(1)), (1.0, tab(9))]);
    layouts.0.push(Layout { axis: Axis::Row, root: list(&[(1.0, tab(2)), (1.0, tab(3))]) });
    layouts.0.push(Layout { axis: Axis::Row, root: list(&[(1.0, split(&[])), (1.0, split(&[(1.0, tab(4))]))]) });
    layouts.tidy(|id| id != 9);
    assert_eq!(layouts, one(Axis::Row, &[(1.0, tab(1)), (1.0, tab(2))]));

    let mut sizes = one(
        Axis::Row,
        &[(2.0, tab(1)), (0.0, tab(2)), (f32::NAN, tab(3)), (-1.0, tab(4)), (f32::INFINITY, tab(5)), (4.0, tab(6))],
    );
    sizes.tidy(|_| true);
    assert_eq!(root(&sizes).iter().map(|(s, _)| *s).collect::<Vec<_>>(), [2.0, 3.0, 3.0, 3.0, 3.0, 4.0]);
    let mut none = one(Axis::Row, &[(0.0, tab(1)), (f32::NAN, tab(2))]);
    none.tidy(|_| true);
    assert_eq!(none, one(Axis::Row, &[(1.0, tab(1)), (1.0, tab(2))]));
}

#[test]
fn a_lone_tab_gets_the_whole_body() {
    let lone = Layouts::default().arrange(1u8, BODY, 1.5);
    assert_eq!((lone.panes, lone.dividers), (vec![(1, BODY)], vec![]));
}

#[test]
fn arrange_never_goes_negative() {
    let eight: Vec<(f32, Pane<u8>)> = (0..8).map(|i| (1.0, tab(i))).collect();
    let nested: Vec<(f32, Pane<u8>)> =
        (0..4).map(|i| (1.0, split(&[(1.0, tab(2 * i)), (1.0, tab(2 * i + 1))]))).collect();
    for layouts in [one(Axis::Row, &eight), one(Axis::Column, &eight), one(Axis::Row, &nested)] {
        for (w, h) in [(0, 0), (1, 1), (20, 5)] {
            let body = RectPx { x: 0, y: 40, w, h };
            let arranged = layouts.arrange(0, body, 1.5);
            assert_eq!(arranged.panes.len(), 8);
            assert!(arranged.panes.iter().all(|(_, r)| r.w >= 0 && r.h >= 0), "{w}x{h}: {arranged:?}");
            assert!(arranged.dividers.iter().all(|d| d.rect.w >= 0 && d.rect.h >= 0), "{w}x{h}: {arranged:?}");
        }
    }
}

#[test]
fn a_split_must_leave_two_smallest_panes() {
    let pane = |w, h| RectPx { x: 0, y: 0, w, h };
    assert!(fits_split(pane(326, 10), Axis::Row, 1.0) && !fits_split(pane(325, 999), Axis::Row, 1.0));
    assert!(fits_split(pane(10, 206), Axis::Column, 1.0) && !fits_split(pane(999, 205), Axis::Column, 1.0));
    assert!(!fits_split(pane(326, 326), Axis::Row, 1.5));
}

#[test]
fn map_drops_what_it_has_no_id_for() {
    let layouts = one(Axis::Row, &[(1.0, tab(1)), (2.0, split(&[(1.0, tab(2)), (1.0, tab(3))]))]);
    let mut mapped = layouts.map(&|id| (*id != 2).then_some(id * 10));
    mapped.tidy(|_| true);
    assert_eq!(mapped, one(Axis::Row, &[(1.0, tab(10)), (2.0, tab(30))]));
}
