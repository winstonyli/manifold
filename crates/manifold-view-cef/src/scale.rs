//! The CEF view at the display's scale (spec 2026-12-24-menu-print-design, section 4). The app sends a surface size in
//! physical pixels and the scale; CEF is told the size in CSS pixels (`view_size`) and paints at `scale` times that,
//! which rounding can leave a pixel or two over the surface (`cropped`).

/// The size CEF is told, in CSS pixels: `target / scale`, rounded up.
pub fn view_size(target: (u32, u32), scale: f64) -> (u32, u32) {
    let axis = |t: u32| (t as f64 / scale).ceil() as u32;
    (axis(target.0), axis(target.1))
}

/// `target` when `painted` lies between it and the largest size rounding can give,
/// `ceil(ceil(target / scale) * scale)`, plus 1 unless `scale` is 1 (the engine rounds in `f32`), on both axes;
/// else `painted` unchanged.
pub fn cropped(painted: (u32, u32), target: (u32, u32), scale: f64) -> (u32, u32) {
    let slack = u32::from(scale != 1.0);
    let (view_w, view_h) = view_size(target, scale);
    let most = |view: u32| (view as f64 * scale).ceil() as u32 + slack;
    let within = |p: u32, t: u32, view: u32| (t..=most(view).max(t)).contains(&p);
    if within(painted.0, target.0, view_w) && within(painted.1, target.1, view_h) {
        target
    } else {
        painted
    }
}

/// A surface pixel position as CEF's integer view position.
pub fn to_view(at: f64, scale: f64) -> i32 {
    (at / scale) as i32
}

/// A view position CEF reports (a context menu's `xcoord`) as a surface pixel position, `to_view`'s inverse.
pub fn to_surface(at: f64, scale: f64) -> f64 {
    at * scale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rounded_up_paint_is_cropped_to_the_target() {
        for (scale, painted) in [(1.1, (801, 563)), (1.25, (800, 563)), (1.5, (801, 563)), (1.75, (802, 564))] {
            assert_eq!(cropped(painted, (800, 562), scale), (800, 562), "{scale}");
        }
        assert_eq!(cropped((961, 563), (960, 562), 1.2), (960, 562)); // 800 * 1.2 is just over 960 in f32
    }

    #[test]
    fn a_stale_paint_is_not_cropped() {
        assert_eq!(cropped((801, 562), (800, 562), 1.0), (801, 562)); // scale 1 paints exactly
        assert_eq!(cropped((1024, 768), (800, 562), 1.25), (1024, 768));
        assert_eq!(cropped((799, 562), (800, 562), 1.25), (799, 562));
    }

    #[test]
    fn the_view_is_never_smaller_than_the_target() {
        assert_eq!(view_size((800, 562), 1.75), (458, 322));
        assert_eq!(view_size((800, 562), 1.0), (800, 562));
    }

    #[test]
    fn positions_are_divided_by_the_scale() {
        assert_eq!((to_view(125.0, 1.25), to_view(-3.0, 1.0)), (100, -3));
    }

    #[test]
    fn a_view_point_is_multiplied_back_to_surface_pixels() {
        assert_eq!((to_surface(100.0, 1.25), to_surface(40.0, 1.25)), (125.0, 50.0));
        assert_eq!((to_surface(100.0, 1.0), to_surface(-3.0, 1.0)), (100.0, -3.0));
    }
}
