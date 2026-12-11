//! A renderer's stash of a seeded tab's storage carry (plan D5): set from the browser-create `extra_info`, and
//! consumed by the browser's first real main-frame document.

use std::collections::HashMap;

/// Which context a renderer just created, as the carry decision sees it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Context {
    /// A sub-frame's: never takes the carry.
    Sub,
    /// The main frame's initial `about:blank` (or a URL-less one): keeps the carry for the real document after it.
    MainBlank,
    /// The main frame's first real document: consumes the carry.
    Main,
}

/// The carries stashed in this renderer, by browser identifier.
pub struct Carries<T> {
    by_browser: HashMap<i32, T>,
}

impl<T> Default for Carries<T> {
    fn default() -> Self {
        Self { by_browser: HashMap::new() }
    }
}

impl<T> Carries<T> {
    pub fn stash(&mut self, browser: i32, carry: T) {
        self.by_browser.insert(browser, carry);
    }

    /// A context of `browser` was created: the carry to apply in it now, if any. The first `Main` context consumes the
    /// stash either way, and applies it only when it is the tab's first session-history entry (`history_length() ==
    /// 1`): CEF hands `extra_info` to every renderer it creates for the browser, and one reached by a later navigation
    /// (or by Back) has a longer history, so its stash is dropped unapplied.
    pub fn take(&mut self, browser: i32, context: Context, history_length: impl FnOnce() -> i32) -> Option<T> {
        if context != Context::Main {
            return None;
        }
        let carry = self.by_browser.remove(&browser)?;
        (history_length() == 1).then_some(carry)
    }
}

#[cfg(test)]
mod tests;
