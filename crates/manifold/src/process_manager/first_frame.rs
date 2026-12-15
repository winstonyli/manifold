//! A tab's first settled frame after its page loads: what decides when a background tab may stop rendering.

/// No new frame for this long after the loaded page's last one: the page has settled. Hosts send only changed frames,
/// so a static page goes quiet; its first frame after load can still be an unsettled first paint (2026-10-27, run
/// `2026-10-27-shots-frame-probe`).
const FRAME_QUIET: std::time::Duration = std::time::Duration::from_millis(300);
/// A page that keeps changing settles this long after its first loaded frame anyway, and one that sends no frame at
/// all this long after its host said it stopped loading (a blank page, or an engine that paints nothing hidden).
const FRAME_CAP: std::time::Duration = std::time::Duration::from_secs(3);

/// A tab's way to its settled first frame: waiting for its host to finish loading, then for a frame of the loaded
/// page, settling while frames still come, then framed for good.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum FirstFrame {
    #[default]
    Waiting,
    /// A frame came while the page was loading. It is on screen, so the load's end starts the settling from then:
    /// CEF reports a reloading iframe as the whole tab loading, and a page may send no frame after that.
    Painted,
    /// The host said at `at` that the page stopped loading, and no frame has come since.
    Loaded {
        at: std::time::Instant,
    },
    Settling {
        first: std::time::Instant,
        last: std::time::Instant,
    },
    Framed,
}

impl FirstFrame {
    /// A frame came in at `now`, while the page was `loading` or not.
    pub(crate) fn note(&mut self, now: std::time::Instant, loading: bool) {
        *self = match *self {
            FirstFrame::Waiting | FirstFrame::Painted | FirstFrame::Loaded { .. } if loading => FirstFrame::Painted,
            FirstFrame::Waiting | FirstFrame::Painted | FirstFrame::Loaded { .. } => {
                FirstFrame::Settling { first: now, last: now }
            }
            FirstFrame::Settling { first, .. } => FirstFrame::Settling { first, last: now },
            FirstFrame::Framed => FirstFrame::Framed,
        };
    }

    /// Framed once quiet for `FRAME_QUIET` or `FRAME_CAP` after the first frame, or `FRAME_CAP` after a load ended with
    /// no frame. `paused` (the host is hidden, so its frames stopped for another reason) starts over.
    pub(crate) fn settle(&mut self, now: std::time::Instant, paused: bool) {
        match *self {
            FirstFrame::Settling { .. } | FirstFrame::Painted if paused => *self = FirstFrame::Waiting,
            FirstFrame::Loaded { .. } if paused => *self = FirstFrame::Loaded { at: now },
            FirstFrame::Settling { first, last }
                if now.saturating_duration_since(last) >= FRAME_QUIET
                    || now.saturating_duration_since(first) >= FRAME_CAP =>
            {
                *self = FirstFrame::Framed
            }
            FirstFrame::Loaded { at } if now.saturating_duration_since(at) >= FRAME_CAP => *self = FirstFrame::Framed,
            _ => {}
        }
    }

    /// The host reported at `now` whether the page is loading: the end of a load starts the settling of a frame that
    /// came during it, or else the cap for a page that sends no frame, and a new load before any frame stops the cap.
    pub(crate) fn loading(&mut self, loading: bool, now: std::time::Instant) {
        *self = match (*self, loading) {
            (FirstFrame::Waiting, false) => FirstFrame::Loaded { at: now },
            (FirstFrame::Painted, false) => FirstFrame::Settling { first: now, last: now },
            (FirstFrame::Loaded { .. }, true) => FirstFrame::Waiting,
            (state, _) => state,
        };
    }

    pub(crate) fn framed(self) -> bool {
        self == FirstFrame::Framed
    }
}
