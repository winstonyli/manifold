use super::*;

const B: i32 = 7;

fn stashed() -> Carries<&'static str> {
    let mut carries = Carries::default();
    carries.stash(B, "carry");
    carries
}

#[test]
fn carry_is_consumed_by_the_first_real_document() {
    let mut carries = stashed();
    let never = || -> i32 { panic!("history is read only for the consuming context") };
    assert_eq!(carries.take(B, Context::MainBlank, never), None, "the initial about:blank keeps it");
    assert_eq!(carries.take(B, Context::Sub, never), None, "a sub-frame never takes it");
    assert_eq!(carries.take(B + 1, Context::Main, never), None, "another browser's context finds nothing");
    assert_eq!(carries.take(B, Context::Main, || 1), Some("carry"), "the first real main-frame document takes it");
    assert_eq!(carries.take(B, Context::Main, || 1), None, "a later one finds nothing");
}

#[test]
fn a_renderer_reached_by_navigating_drops_its_stash_unapplied() {
    let mut carries = stashed();
    assert_eq!(carries.take(B, Context::Main, || 2), None, "history.length > 1: a later renderer for the same browser");
    assert_eq!(carries.take(B, Context::Main, || 1), None, "and the stash is gone");
}
