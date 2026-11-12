//! The page's cursor, from the composition controller's `CursorChanged` event (spec 2026-11-11-page-cursor-design,
//! "WebView2"). The event follows the cursor handle, not the id, so repeated reports of one kind only rewrite the slot.

use std::cell::RefCell;
use std::rc::Rc;

use manifold_view_protocol::PageCursor;
use webview2_com::CursorChangedEventHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2CompositionController;
use windows::core::PCWSTR;
use windows::Win32::UI::WindowsAndMessaging::{
    HCURSOR, IDC_APPSTARTING, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_HELP, IDC_IBEAM, IDC_NO, IDC_SIZEALL, IDC_SIZENESW,
    IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_WAIT,
};

pub(crate) type PendingCursor = Rc<RefCell<Option<PageCursor>>>;

/// The named system cursors WebView2 reports, and the kind each is.
const SYSTEM_CURSORS: [(PCWSTR, PageCursor); 13] = [
    (IDC_ARROW, PageCursor::Default),
    (IDC_IBEAM, PageCursor::Text),
    (IDC_WAIT, PageCursor::Wait),
    (IDC_CROSS, PageCursor::Crosshair),
    (IDC_HELP, PageCursor::Help),
    (IDC_HAND, PageCursor::Pointer),
    (IDC_APPSTARTING, PageCursor::Progress),
    (IDC_SIZEALL, PageCursor::Move),
    (IDC_NO, PageCursor::NotAllowed),
    (IDC_SIZEWE, PageCursor::EwResize),
    (IDC_SIZENS, PageCursor::NsResize),
    (IDC_SIZENESW, PageCursor::NeswResize),
    (IDC_SIZENWSE, PageCursor::NwseResize),
];

/// Maps a `SystemCursorId` and whether `Cursor()` gave a handle to a kind: id 0 with no handle is `None` (`cursor:
/// none`), and any id not in the table, id 0 with a handle included, is `Default`.
pub(crate) fn page_cursor(id: u32, has_handle: bool) -> PageCursor {
    if id == 0 && !has_handle {
        return PageCursor::None;
    }
    SYSTEM_CURSORS.iter().find(|(idc, _)| idc.0 as usize as u32 == id).map_or(PageCursor::Default, |&(_, kind)| kind)
}

/// Registers on the composition controller (the event lives there) and returns the slot the loop takes.
pub(crate) fn register(comp: &ICoreWebView2CompositionController) -> windows::core::Result<PendingCursor> {
    let pending: PendingCursor = Rc::new(RefCell::new(None));
    let slot = pending.clone();
    let handler = CursorChangedEventHandler::create(Box::new(move |sender, _args| {
        if let Some(sender) = &sender {
            let mut handle = HCURSOR::default();
            let mut id = 0u32;
            let read = unsafe { sender.Cursor(&mut handle).and_then(|()| sender.SystemCursorId(&mut id)) };
            if read.is_ok() {
                *slot.borrow_mut() = Some(page_cursor(id, !handle.is_invalid()));
            }
        }
        Ok(())
    }));
    let mut token = Default::default();
    unsafe { comp.add_CursorChanged(&handler, &mut token) }?;
    Ok(pending)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_ids_map_to_their_kinds() {
        use PageCursor as C;
        let idc = |r: PCWSTR| r.0 as usize as u32;
        for (id, want) in [
            (idc(IDC_ARROW), C::Default),
            (idc(IDC_IBEAM), C::Text),
            (idc(IDC_WAIT), C::Wait),
            (idc(IDC_CROSS), C::Crosshair),
            (idc(IDC_HELP), C::Help),
            (idc(IDC_HAND), C::Pointer),
            (idc(IDC_APPSTARTING), C::Progress),
            (idc(IDC_SIZEALL), C::Move),
            (idc(IDC_NO), C::NotAllowed),
            (idc(IDC_SIZEWE), C::EwResize),
            (idc(IDC_SIZENS), C::NsResize),
            (idc(IDC_SIZENESW), C::NeswResize),
            (idc(IDC_SIZENWSE), C::NwseResize),
        ] {
            assert_eq!(page_cursor(id, true), want);
        }
    }

    #[test]
    fn id_zero_is_none_without_a_handle_and_default_with_one() {
        assert_eq!(page_cursor(0, false), PageCursor::None);
        assert_eq!(page_cursor(0, true), PageCursor::Default);
        assert_eq!(page_cursor(32_999, true), PageCursor::Default);
    }
}
