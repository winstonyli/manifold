//! Permission asks (`PermissionRequested`) and the refused screen share (`ScreenCaptureStarting`). Every permission
//! request is answered from the host: a kind the app has no ask for is denied unasked, any other is held under a
//! deferral until the app answers; a camera and a microphone request from one page are held together for one ask
//! (`MediaHold`). The engine never saves an answer (`SavesInProfile(false)`): the jar's own record is
//! the only one.

use manifold_view_protocol::{Answer, Ask, PermissionKind, Refusal, ViewToHost};
use webview2_com::take_pwstr;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Deferral, ICoreWebView2PermissionRequestedEventArgs,
    ICoreWebView2PermissionRequestedEventArgs3, ICoreWebView2_27, COREWEBVIEW2_PERMISSION_KIND,
    COREWEBVIEW2_PERMISSION_KIND_CAMERA, COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ,
    COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
    COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS, COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    COREWEBVIEW2_PERMISSION_STATE_DENY,
};
use webview2_com::{PermissionRequestedEventHandler, ScreenCaptureStartingEventHandler};
use windows::core::{Interface, PWSTR};

use super::{Asks, Handle};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// One engine permission request held under its deferral.
pub(super) type Request = (ICoreWebView2PermissionRequestedEventArgs, ICoreWebView2Deferral);

/// The permission hooks. A failed `PermissionRequested` subscription is an error (the engine would prompt itself); a
/// runtime without `ICoreWebView2_27` keeps the engine's own screen-share picker (logged once, parked).
pub(super) fn register(webview: &ICoreWebView2, asks: &Asks) -> Result<Media, webview2_com::Error> {
    let (table, media) = (asks.clone(), Media::default());
    let held = media.clone();
    let handler = PermissionRequestedEventHandler::create(Box::new(move |_sender, args| {
        if let Some(args) = args {
            on_request(&table, &held, args);
        }
        Ok(())
    }));
    let mut token = Default::default();
    unsafe { webview.add_PermissionRequested(&handler, &mut token) }?;
    match webview.cast::<ICoreWebView2_27>() {
        Ok(webview27) => {
            let table = asks.clone();
            let handler = ScreenCaptureStartingEventHandler::create(Box::new(move |_sender, args| {
                if let Some(args) = args {
                    let _ = unsafe { args.SetCancel(true) };
                }
                table.borrow_mut().queue(ViewToHost::Refused(Refusal::ScreenShare));
                Ok(())
            }));
            if unsafe { webview27.add_ScreenCaptureStarting(&handler, &mut token) }.is_err() {
                eprintln!("permission: the screen share refusal could not be registered; the engine's picker stays");
            }
        }
        Err(_) => eprintln!("permission: no ICoreWebView2_27; the engine's screen share picker stays"),
    }
    Ok(media)
}

fn on_request(asks: &Asks, media: &Media, args: ICoreWebView2PermissionRequestedEventArgs) {
    if let Ok(args3) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
        let _ = unsafe { args3.SetSavesInProfile(false) };
    }
    let (mut raw, mut uri) = (COREWEBVIEW2_PERMISSION_KIND::default(), PWSTR::null());
    let read = unsafe { args.PermissionKind(&mut raw).and(args.Uri(&mut uri)) };
    let origin = take_pwstr(uri);
    let kind = read.ok().and_then(|()| permission_kind(raw));
    // A kind with no ask, or a request that cannot be held, is denied here: left `Default` the engine would prompt.
    match (kind, unsafe { args.GetDeferral() }) {
        (Some(kind @ (PermissionKind::Camera | PermissionKind::Microphone)), Ok(deferral)) => {
            let epoch = asks.borrow().epoch();
            let filed = media.borrow_mut().add(epoch, &origin, kind, (args, deferral), Instant::now());
            filed.into_iter().for_each(|held| file(asks, held));
        }
        (Some(kind), Ok(deferral)) => {
            asks.borrow_mut()
                .ask(Handle::Permission(vec![(args, deferral)]), Ask::Permission { origin, kinds: vec![kind] });
        }
        _ => {
            let _ = unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY) };
        }
    }
}

/// How long a camera or microphone request waits for its sibling before it asks alone. One `getUserMedia` for both
/// raises `Microphone` then `Camera` about 1 ms apart, both deferred (run `2026-12-20-p5-wv2-combined-media-timing`).
pub(crate) const MEDIA_HOLD: Duration = Duration::from_millis(30);

/// Camera and microphone requests held to be filed as one ask. `R` is the engine's request (a type parameter so the
/// rules run in tests without COM objects).
pub struct Held<R> {
    /// The table's epoch when the first arrived: a page that ended since gets no ask (`file`).
    epoch: u64,
    origin: String,
    kinds: Vec<PermissionKind>,
    requests: Vec<R>,
    until: Instant,
}

/// At most one `Held` at a time.
pub struct MediaHold<R>(Option<Held<R>>);

impl<R> Default for MediaHold<R> {
    fn default() -> Self {
        Self(None)
    }
}

impl<R> MediaHold<R> {
    /// Holds `request`, joining the held one when it is another kind from the same origin and page. Returns what is to
    /// be filed now: a held one it cannot join (filed first), and the joined pair, which has nothing left to wait for.
    fn add(&mut self, epoch: u64, origin: &str, kind: PermissionKind, request: R, now: Instant) -> Vec<Held<R>> {
        let mut filed = Vec::new();
        if let Some(held) = self.0.take_if(|h| h.epoch != epoch || h.origin != origin || h.kinds.contains(&kind)) {
            filed.push(held);
        }
        let held = self.0.get_or_insert_with(|| Held {
            epoch,
            origin: origin.to_owned(),
            kinds: Vec::new(),
            requests: Vec::new(),
            until: now + MEDIA_HOLD,
        });
        // Camera first, as CEF names a media request's kinds, so the dialog reads the same on both engines.
        held.kinds.insert(usize::from(kind != PermissionKind::Camera).min(held.kinds.len()), kind);
        held.requests.push(request);
        if held.kinds.len() == 2 {
            filed.extend(self.0.take());
        }
        filed
    }

    /// The held requests, once their deadline has passed.
    fn due(&mut self, now: Instant) -> Option<Held<R>> {
        self.0.take_if(|h| h.until <= now)
    }

    /// When the host loop must wake to file a lone request.
    pub fn wake(&self) -> Option<Instant> {
        self.0.as_ref().map(|h| h.until)
    }
}

/// The host's camera and microphone hold (`MediaHold`), shared by the event handler and the host loop.
pub type Media = Rc<RefCell<MediaHold<Request>>>;

/// Files the held requests whose deadline has passed. Called by the host loop before it sends the table's outbox.
pub fn release_due(asks: &Asks, media: &Media, now: Instant) {
    let due = media.borrow_mut().due(now);
    if let Some(held) = due {
        file(asks, held);
    }
}

/// Files `held` as one ask, or denies it when its page has ended since it arrived: then nothing reaches the app.
fn file(asks: &Asks, held: Held<Request>) {
    let mut table = asks.borrow_mut();
    if table.epoch() == held.epoch {
        table.ask(Handle::Permission(held.requests), Ask::Permission { origin: held.origin, kinds: held.kinds });
    } else {
        drop(table);
        complete(held.requests, Answer::Cancel);
    }
}

/// The kind the app asks about, or `None` for one it never grants.
pub(crate) fn permission_kind(raw: COREWEBVIEW2_PERMISSION_KIND) -> Option<PermissionKind> {
    [
        (COREWEBVIEW2_PERMISSION_KIND_CAMERA, PermissionKind::Camera),
        (COREWEBVIEW2_PERMISSION_KIND_MICROPHONE, PermissionKind::Microphone),
        (COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION, PermissionKind::Geolocation),
        (COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS, PermissionKind::Notifications),
        (COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ, PermissionKind::ClipboardRead),
    ]
    .into_iter()
    .find_map(|(k, kind)| (k == raw).then_some(kind))
}

/// Ends the requests: allowed on `Ok`, denied on anything else; each deferral is completed last, always.
pub(super) fn complete(requests: Vec<Request>, answer: Answer) {
    let state =
        if answer == Answer::Ok { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY };
    for (args, deferral) in requests {
        unsafe {
            let _ = args.SetState(state);
            let _ = deferral.Complete();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::permission_kind;
    use manifold_view_protocol::PermissionKind;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;

    use super::{Held, MediaHold, MEDIA_HOLD};
    use std::time::Instant;

    fn kinds<R>(held: &Held<R>) -> Vec<PermissionKind> {
        held.kinds.clone()
    }

    #[test]
    fn camera_and_mic_of_one_origin_are_filed_together_at_once() {
        let (mut hold, t0) = (MediaHold::default(), Instant::now());
        assert!(hold.add(0, "https://a.test", PermissionKind::Microphone, 1, t0).is_empty());
        let filed = hold.add(0, "https://a.test", PermissionKind::Camera, 2, t0);
        assert_eq!(filed.len(), 1);
        assert_eq!(
            kinds(&filed[0]),
            [PermissionKind::Camera, PermissionKind::Microphone],
            "camera first, as CEF names them"
        );
        assert_eq!(filed[0].requests, [1, 2]);
        assert_eq!(hold.wake(), None, "nothing is left held");
    }

    #[test]
    fn a_lone_request_is_filed_at_its_deadline() {
        let (mut hold, t0) = (MediaHold::default(), Instant::now());
        assert!(hold.add(0, "https://a.test", PermissionKind::Camera, 1, t0).is_empty());
        assert_eq!(hold.wake(), Some(t0 + MEDIA_HOLD));
        assert!(hold.due(t0).is_none());
        let filed = hold.due(t0 + MEDIA_HOLD).expect("due at the deadline");
        assert_eq!(kinds(&filed), [PermissionKind::Camera]);
        assert_eq!(hold.wake(), None);
    }

    #[test]
    fn another_origin_the_same_kind_or_a_new_page_files_the_held_one_first() {
        let t0 = Instant::now();
        for (epoch, origin, kind) in [
            (0, "https://b.test", PermissionKind::Microphone),
            (0, "https://a.test", PermissionKind::Camera),
            (1, "https://a.test", PermissionKind::Microphone),
        ] {
            let mut hold = MediaHold::default();
            assert!(hold.add(0, "https://a.test", PermissionKind::Camera, 1, t0).is_empty());
            let filed = hold.add(epoch, origin, kind, 2, t0);
            assert_eq!(filed.len(), 1, "{origin} {kind:?} epoch {epoch}");
            assert_eq!((filed[0].origin.as_str(), filed[0].requests.as_slice()), ("https://a.test", &[1][..]));
            assert_eq!(hold.wake(), Some(t0 + MEDIA_HOLD), "the second waits for its own sibling");
        }
    }

    #[test]
    fn permission_kind_maps_named_kinds() {
        for (raw, kind) in [
            (COREWEBVIEW2_PERMISSION_KIND_CAMERA, PermissionKind::Camera),
            (COREWEBVIEW2_PERMISSION_KIND_MICROPHONE, PermissionKind::Microphone),
            (COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION, PermissionKind::Geolocation),
            (COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS, PermissionKind::Notifications),
            (COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ, PermissionKind::ClipboardRead),
        ] {
            assert_eq!(permission_kind(raw), Some(kind), "{raw:?}");
        }
        for raw in [
            COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS,
            COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES,
        ] {
            assert_eq!(permission_kind(raw), None, "{raw:?}");
        }
    }
}
