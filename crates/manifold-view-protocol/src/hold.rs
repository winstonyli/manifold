//! A held engine call (a context menu's deferral, a callback) that must be finished exactly once, whichever path ends
//! it: an answer, a withdrawal, a navigation, a crash or the host closing. The host builds a `Hold` over the closure
//! that finishes the engine's call; the closure runs on `complete`, or with `None` when the hold is dropped unfinished,
//! so a menu left in a table that goes away still lets its engine go on.

/// Runs its `finish` closure once: from `complete` with the command chosen (an engine's command id), or from `Drop`
/// with nothing chosen.
pub struct Hold<F: FnMut(Option<i32>)> {
    finish: Option<F>,
}

impl<F: FnMut(Option<i32>)> Hold<F> {
    pub fn new(finish: F) -> Self {
        Self { finish: Some(finish) }
    }

    /// Finishes the held call with `chosen` (`None`: nothing).
    pub fn complete(mut self, chosen: Option<i32>) {
        self.run(chosen);
    }

    fn run(&mut self, chosen: Option<i32>) {
        if let Some(mut finish) = self.finish.take() {
            finish(chosen);
        }
    }
}

impl<F: FnMut(Option<i32>)> Drop for Hold<F> {
    fn drop(&mut self) {
        self.run(None);
    }
}

#[cfg(test)]
mod tests {
    use super::Hold;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn a_hold_finishes_once() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let log = calls.clone();
        Hold::new(move |chosen| log.borrow_mut().push(chosen)).complete(Some(7));
        assert_eq!(*calls.borrow(), [Some(7)], "complete, then the drop, call once");

        calls.borrow_mut().clear();
        let log = calls.clone();
        drop(Hold::new(move |chosen| log.borrow_mut().push(chosen)));
        assert_eq!(*calls.borrow(), [None], "a drop alone finishes with nothing chosen");
    }
}
