//! Pane layouts (spec 2026-12-26-panes): which tabs share Tab view, how they split it and where each one goes. Pure:
//! it knows tab ids, sizes and rectangles, nothing of the app.
//!
//! A layout is a tree whose levels alternate direction, so only the root stores one. Every operation leaves the tree
//! sound: a split has two or more children, a layout two or more tabs, and a tab is in at most one place.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::str::FromStr;

use crate::native_host::RectPx;

/// The smallest pane a drag or a split may make, in points.
const MIN_PANE: (f64, f64) = (160.0, 100.0);
/// The strip kept free around two or more panes, where the focused one's outline goes, in points.
const INSET: f64 = 2.0;
/// The strip between two panes, in points.
const GAP: f64 = 6.0;

/// Which way a split's children follow each other: side by side, or one above the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Axis {
    Row,
    Column,
}

impl Axis {
    fn other(self) -> Axis {
        match self {
            Axis::Row => Axis::Column,
            Axis::Column => Axis::Row,
        }
    }

    /// `rect`'s length along the axis.
    fn len(self, rect: RectPx) -> i32 {
        match self {
            Axis::Row => rect.w,
            Axis::Column => rect.h,
        }
    }

    /// The part of `rect` that starts `at` along the axis and is `len` long.
    fn part(self, rect: RectPx, at: i32, len: i32) -> RectPx {
        match self {
            Axis::Row => RectPx { x: rect.x + at, w: len, ..rect },
            Axis::Column => RectPx { y: rect.y + at, h: len, ..rect },
        }
    }

    fn min_pane(self, scale: f64) -> i32 {
        px(if self == Axis::Row { MIN_PANE.0 } else { MIN_PANE.1 }, scale)
    }
}

fn px(points: f64, scale: f64) -> i32 {
    (points * scale).round() as i32
}

/// The arrangements of two or more tabs. The one on screen is the one that holds the focused tab.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub(crate) struct Layouts<K>(Vec<Layout<K>>);

impl<K> Default for Layouts<K> {
    fn default() -> Self {
        Layouts(Vec::new())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct Layout<K> {
    /// The root's direction; each level below turns.
    axis: Axis,
    root: Vec<Share<K>>,
}

/// A child of a split, with its size relative to its siblings'.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct Share<K> {
    size: f32,
    pane: Pane<K>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
enum Pane<K> {
    Tab(K),
    Split(Vec<Share<K>>),
}

/// Layouts as read: whatever does not read as a layout or a pane is dropped on its own, and a size that is no number is
/// 0, which `tidy` replaces. The result is sound only once tidied.
impl<'de, K: FromStr> Deserialize<'de> for Layouts<K> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let layout = |raw: &Value| {
            let axis = Axis::deserialize(&raw["axis"]).ok()?;
            Some(Layout { axis, root: read_shares(raw["root"].as_array()?) })
        };
        Ok(Layouts(Value::deserialize(d)?.as_array().into_iter().flatten().filter_map(layout).collect()))
    }
}

fn read_shares<K: FromStr>(raw: &[Value]) -> Vec<Share<K>> {
    let share = |raw: &Value| {
        let pane = match raw["pane"]["Tab"].as_str() {
            Some(id) => Pane::Tab(id.parse().ok()?),
            None => Pane::Split(read_shares(raw["pane"]["Split"].as_array()?)),
        };
        Some(Share { size: raw["size"].as_f64().unwrap_or(0.0) as f32, pane })
    };
    raw.iter().filter_map(share).collect()
}

/// The gap between children `after` and `after + 1` of the split at `path` (child indices from the root).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Divider {
    pub(crate) path: Vec<usize>,
    pub(crate) after: usize,
    pub(crate) axis: Axis,
    pub(crate) rect: RectPx,
}

/// Where a layout's panes and the gaps between them go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Arranged<K> {
    pub(crate) panes: Vec<(K, RectPx)>,
    pub(crate) dividers: Vec<Divider>,
}

impl<K> Default for Arranged<K> {
    fn default() -> Self {
        Arranged { panes: Vec::new(), dividers: Vec::new() }
    }
}

/// Whether the halves of `pane`, split along `axis`, are both at least the smallest pane.
#[cfg_attr(not(test), expect(dead_code, reason = "asked once the split menu places panes"))]
pub(crate) fn fits_split(pane: RectPx, axis: Axis, scale: f64) -> bool {
    axis.len(pane) >= 2 * axis.min_pane(scale) + px(GAP, scale)
}

/// Splits `rect` along `axis` among `shares`: each child's rect. One running sum is rounded, so the children and the
/// gaps between them meet `rect`'s far edge exactly; gaps shrink when `rect` has no room for them.
fn cells<K>(shares: &[Share<K>], axis: Axis, rect: RectPx, scale: f64) -> Vec<RectPx> {
    let gaps = shares.len().saturating_sub(1) as i32;
    let gap = if gaps == 0 { 0 } else { px(GAP, scale).min(axis.len(rect) / gaps) };
    let room = f64::from(axis.len(rect) - gap * gaps);
    let total: f64 = shares.iter().map(|s| f64::from(s.size)).sum();
    let (mut sum, mut from) = (0.0, 0);
    let place = |(i, share): (usize, &Share<K>)| {
        sum += f64::from(share.size);
        let to = (sum / total * room).round() as i32;
        let cell = axis.part(rect, from + gap * i as i32, to - from);
        from = to;
        cell
    };
    shares.iter().enumerate().map(place).collect()
}

fn inset(body: RectPx, scale: f64) -> RectPx {
    let by = |len: i32| px(INSET, scale).min(len / 2);
    let (x, y) = (by(body.w), by(body.h));
    RectPx { x: body.x + x, y: body.y + y, w: body.w - 2 * x, h: body.h - 2 * y }
}

fn arrange_into<K: Copy>(
    shares: &[Share<K>],
    axis: Axis,
    rect: RectPx,
    scale: f64,
    path: &mut Vec<usize>,
    out: &mut Arranged<K>,
) {
    let cells = cells(shares, axis, rect, scale);
    for (after, pair) in cells.windows(2).enumerate() {
        let from = match axis {
            Axis::Row => pair[0].x + pair[0].w - rect.x,
            Axis::Column => pair[0].y + pair[0].h - rect.y,
        };
        let to = match axis {
            Axis::Row => pair[1].x - rect.x,
            Axis::Column => pair[1].y - rect.y,
        };
        out.dividers.push(Divider { path: path.clone(), after, axis, rect: axis.part(rect, from, to - from) });
    }
    for (i, (share, &cell)) in shares.iter().zip(&cells).enumerate() {
        match &share.pane {
            Pane::Tab(id) => out.panes.push((*id, cell)),
            Pane::Split(inner) => {
                path.push(i);
                arrange_into(inner, axis.other(), cell, scale, path, out);
                path.pop();
            }
        }
    }
}

impl<K: Copy + Eq> Pane<K> {
    fn collect(&self, out: &mut Vec<K>) {
        match self {
            Pane::Tab(id) => out.push(*id),
            Pane::Split(inner) => inner.iter().for_each(|s| s.pane.collect(out)),
        }
    }

    fn tabs(&self) -> Vec<K> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    /// The least length along `axis` that leaves every tab in it the smallest pane; a split in it runs along `own`.
    fn min_len(&self, axis: Axis, own: Axis, scale: f64) -> i32 {
        let Pane::Split(inner) = self else { return axis.min_pane(scale) };
        let each = inner.iter().map(|s| s.pane.min_len(axis, own.other(), scale));
        if own == axis {
            each.sum::<i32>() + px(GAP, scale) * (inner.len() as i32 - 1)
        } else {
            each.max().unwrap_or(0)
        }
    }
}

/// The children list `id` is in, its index there and the list's direction.
fn find<K: Copy + Eq>(shares: &mut Vec<Share<K>>, axis: Axis, id: K) -> Option<(&mut Vec<Share<K>>, usize, Axis)> {
    if let Some(at) = shares.iter().position(|s| s.pane == Pane::Tab(id)) {
        return Some((shares, at, axis));
    }
    shares.iter_mut().find_map(|s| match &mut s.pane {
        Pane::Split(inner) => find(inner, axis.other(), id),
        Pane::Tab(_) => None,
    })
}

/// `shares` without refused or repeated tabs and empty splits, with usable sizes, and folded: a split of one tab is
/// that tab, a split of one split is its children in the parent's own list, at the size they replace.
fn tidied<K: Copy + Eq>(shares: Vec<Share<K>>, keep: &impl Fn(K) -> bool, seen: &mut Vec<K>) -> Vec<Share<K>> {
    let mut kept: Vec<Share<K>> = Vec::new();
    for Share { size, pane } in shares {
        let pane = match pane {
            Pane::Tab(id) if !keep(id) || seen.contains(&id) => continue,
            Pane::Tab(id) => {
                seen.push(id);
                Pane::Tab(id)
            }
            Pane::Split(inner) => match tidied(inner, keep, seen) {
                inner if inner.is_empty() => continue,
                inner => Pane::Split(inner),
            },
        };
        kept.push(Share { size, pane });
    }
    let usable = |size: f32| size.is_normal() && size > 0.0;
    let good: Vec<f64> = kept.iter().map(|s| s.size).filter(|s| usable(*s)).map(f64::from).collect();
    let average = if good.is_empty() { 1.0 } else { good.iter().sum::<f64>() / good.len() as f64 };
    let mut out = Vec::new();
    for Share { size, pane } in kept {
        let size = if usable(size) { size } else { average as f32 };
        match pane {
            Pane::Split(mut inner) if inner.len() == 1 => match inner.remove(0).pane {
                Pane::Split(children) => {
                    let total: f64 = children.iter().map(|s| f64::from(s.size)).sum();
                    out.extend(children.into_iter().map(|child| {
                        let scaled = (f64::from(child.size) / total * f64::from(size)) as f32;
                        Share { size: scaled.max(f32::MIN_POSITIVE), pane: child.pane }
                    }));
                }
                tab => out.push(Share { size, pane: tab }),
            },
            pane => out.push(Share { size, pane }),
        }
    }
    out
}

impl<K> Layouts<K> {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<K: Copy + Eq> Layouts<K> {
    fn of(&self, id: K) -> Option<&Layout<K>> {
        self.0.iter().find(|l| l.root.iter().any(|s| s.pane.tabs().contains(&id)))
    }

    pub(crate) fn contains(&self, id: K) -> bool {
        self.of(id).is_some()
    }

    /// The tabs on screen while `focused` is: those of its layout in order, or itself alone.
    pub(crate) fn shown(&self, focused: K) -> Vec<K> {
        match self.of(focused) {
            Some(layout) => layout.root.iter().flat_map(|s| s.pane.tabs()).collect(),
            None => vec![focused],
        }
    }

    /// Where the tabs of `shown(focused)` go in `body`. A lone tab gets all of it.
    pub(crate) fn arrange(&self, focused: K, body: RectPx, scale: f64) -> Arranged<K> {
        let Some(layout) = self.of(focused) else {
            return Arranged { panes: vec![(focused, body)], dividers: Vec::new() };
        };
        let mut out = Arranged::default();
        arrange_into(&layout.root, layout.axis, inset(body, scale), scale, &mut Vec::new(), &mut out);
        out
    }

    /// Puts `new` after `beside` along `axis`, taking it out of where it was. Along the direction `beside`'s split
    /// already has, the two share `beside`'s size; across it, they split `beside`'s place in half.
    pub(crate) fn place(&mut self, beside: K, axis: Axis, new: K) {
        if new == beside {
            return;
        }
        // Cut first, fold last: folding in between could move `beside`.
        if let Some((list, at, _)) = self.find(new) {
            list.remove(at);
        }
        let tab = |id| Share { size: 1.0, pane: Pane::Tab(id) };
        match self.find(beside) {
            Some((list, at, own)) if own == axis => {
                let size = list[at].size / 2.0;
                list[at].size = size;
                list.insert(at + 1, Share { size, pane: Pane::Tab(new) });
            }
            Some((list, at, _)) => list[at].pane = Pane::Split(vec![tab(beside), tab(new)]),
            None => self.0.push(Layout { axis, root: vec![tab(beside), tab(new)] }),
        }
        self.tidy(|_| true);
    }

    /// Moves `divider` by `delta_px`: only the two children beside it change, down to the smallest pane. One already
    /// under it may grow but not shrink. A divider the shown layout no longer has does nothing.
    #[cfg_attr(not(test), expect(dead_code, reason = "called once a gap can be dragged"))]
    pub(crate) fn resize(&mut self, focused: K, body: RectPx, scale: f64, divider: &Divider, delta_px: i32) {
        let Some(at) = self.0.iter().position(|l| l.root.iter().any(|s| s.pane.tabs().contains(&focused))) else {
            return;
        };
        let layout = &mut self.0[at];
        let (mut list, mut axis, mut rect) = (&mut layout.root, layout.axis, inset(body, scale));
        for &i in &divider.path {
            let Some(&cell) = cells(list, axis, rect, scale).get(i) else { return };
            let Pane::Split(inner) = &mut list[i].pane else { return };
            (list, axis, rect) = (inner, axis.other(), cell);
        }
        let (i, j) = (divider.after, divider.after + 1);
        if j >= list.len() {
            return;
        }
        let cells = cells(list, axis, rect, scale);
        let (a, b) = (axis.len(cells[i]), axis.len(cells[j]));
        let least = |k: usize, now: i32| list[k].pane.min_len(axis, axis.other(), scale).min(now);
        let new = (a + delta_px).clamp(least(i, a), a + b - least(j, b));
        if new == a {
            return;
        }
        let sum = f64::from(list[i].size) + f64::from(list[j].size);
        let first = sum * f64::from(new) / f64::from(a + b);
        (list[i].size, list[j].size) = (first as f32, (sum - first) as f32);
    }

    /// Makes every layout sound: drops the tabs `keep` refuses and repeats of one tab (the first place stays), gives a
    /// size that cannot be used its siblings' average, folds, and drops a layout left with under two tabs.
    pub(crate) fn tidy(&mut self, keep: impl Fn(K) -> bool) {
        let mut seen = Vec::new();
        self.0.retain_mut(|layout| {
            layout.root = tidied(std::mem::take(&mut layout.root), &keep, &mut seen);
            if let [Share { pane: Pane::Split(inner), .. }] = layout.root.as_mut_slice() {
                layout.root = std::mem::take(inner);
                layout.axis = layout.axis.other();
            }
            layout.root.len() > 1
        });
    }

    /// Takes `id` out of its layout. The tab to focus if it was focused: the first of its next sibling, else the last
    /// of its previous one; `None` when it was in no layout.
    pub(crate) fn remove(&mut self, id: K) -> Option<K> {
        let (list, at, _) = self.find(id)?;
        list.remove(at);
        let next = match list.get(at) {
            Some(next) => next.pane.tabs().first().copied(),
            None => list.last().and_then(|previous| previous.pane.tabs().last().copied()),
        };
        self.tidy(|_| true);
        next
    }

    fn find(&mut self, id: K) -> Option<(&mut Vec<Share<K>>, usize, Axis)> {
        self.0.iter_mut().find_map(|l| find(&mut l.root, l.axis, id))
    }
}

impl<K> Layouts<K> {
    /// The same layouts under other ids, less the tabs `f` has none for. Not folded: `tidy` follows.
    pub(crate) fn map<J>(&self, f: &impl Fn(&K) -> Option<J>) -> Layouts<J> {
        fn shares<K, J>(list: &[Share<K>], f: &impl Fn(&K) -> Option<J>) -> Vec<Share<J>> {
            list.iter()
                .filter_map(|s| {
                    let pane = match &s.pane {
                        Pane::Tab(id) => Pane::Tab(f(id)?),
                        Pane::Split(inner) => Pane::Split(shares(inner, f)),
                    };
                    Some(Share { size: s.size, pane })
                })
                .collect()
        }
        Layouts(self.0.iter().map(|l| Layout { axis: l.axis, root: shares(&l.root, f) }).collect())
    }
}

#[cfg(test)]
mod tests;
