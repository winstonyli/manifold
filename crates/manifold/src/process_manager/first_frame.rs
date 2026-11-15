//! A tab's first settled frame after its page loads: what decides when a background tab may stop rendering.

/// No new frame for this long after the loaded page's last one: the page has settled. Hosts send only changed frames,
/// so a static page goes quiet; its first frame after load can still be an unsettled first paint (2026-10-27, run
/// `2026-10-27-shots-frame-probe`).
const FRAME_QUIET: std::time::Duration = std::time::Duration::from_millis(300);
/// A page that keeps changing settles this long after its first loaded frame anyway.
const FRAME_CAP: std::time::Duration = std::time::Duration::from_secs(3);

/// A tab's way to its settled first frame: waiting for a frame of its loaded page, settling while frames still come,
/// then framed for good.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum FirstFrame {
    #[default]
    Waiting,
    Settling {
        first: std::time::Instant,
        last: std::time::Instant,
    },
    Framed,
}

impl FirstFrame {
    /// A frame of the loaded page came in at `now`.
    pub(crate) fn note(&mut self, now: std::time::Instant) {
        *self = match *self {
            FirstFrame::Waiting => FirstFrame::Settling { first: now, last: now },
            FirstFrame::Settling { first, .. } => FirstFrame::Settling { first, last: now },
            FirstFrame::Framed => FirstFrame::Framed,
        };
    }

    /// Framed once quiet for `FRAME_QUIET` or `FRAME_CAP` after the first frame. `paused` (the host is hidden, so its
    /// frames stopped for another reason) starts over.
    pub(crate) fn settle(&mut self, now: std::time::Instant, paused: bool) {
        if let FirstFrame::Settling { first, last } = *self {
            if paused {
                *self = FirstFrame::Waiting;
            } else if now.saturating_duration_since(last) >= FRAME_QUIET
                || now.saturating_duration_since(first) >= FRAME_CAP
            {
                *self = FirstFrame::Framed;
            }
        }
    }

    pub(crate) fn framed(self) -> bool {
        self == FirstFrame::Framed
    }
}
