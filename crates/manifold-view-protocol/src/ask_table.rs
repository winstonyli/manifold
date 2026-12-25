//! The table every engine host shares to hold its pending page asks (`Ask`) until the app answers or the page goes.

use crate::messages::{Answer, Ask, DialogKind, ViewToHost, URL_CAP};
use crate::passkey::PostLimit;

const MESSAGE_CAP: usize = 10_000;
pub(crate) const ITEMS_CAP: usize = 10_000;
pub(crate) const LABEL_CAP: usize = 1_000;

/// Pending asks, each with the host's handle for answering the engine. A `Vec`, not a map: Servo's
/// `EmbedderControlId` is not `Hash`. The table never sends; `outbox` hands out the queued messages.
pub struct AskTable<H> {
    next_id: u32,
    /// Counts the pages that ended (`withdraw_all`): an ask whose engine work began under an older count belongs to
    /// a page that is gone (`ask_at`).
    epoch: u64,
    entries: Vec<(u32, Ask, H)>,
    outbox: Vec<ViewToHost>,
    /// The host's passkey post buckets, charged by `route_passkey`.
    pub(crate) post_limit: PostLimit,
}

impl<H> Default for AskTable<H> {
    fn default() -> Self {
        Self { next_id: 1, epoch: 0, entries: Vec::new(), outbox: Vec::new(), post_limit: PostLimit::default() }
    }
}

pub(crate) fn cut(s: &mut String, max_chars: usize) {
    if let Some((i, _)) = s.char_indices().nth(max_chars) {
        s.truncate(i);
    }
}

impl<H> AskTable<H> {
    /// Holds `ask` under a new id (from 1) after capping its text, and queues `ViewToHost::Ask`.
    pub fn ask(&mut self, handle: H, mut ask: Ask) -> u32 {
        match &mut ask {
            Ask::Dialog { message, kind, origin } => {
                cut(message, MESSAGE_CAP);
                origin.iter_mut().for_each(|o| cut(o, LABEL_CAP));
                if let DialogKind::Prompt { default } = kind {
                    cut(default, MESSAGE_CAP);
                }
            }
            Ask::Select { items, selected, .. } => {
                items.truncate(ITEMS_CAP);
                items.iter_mut().for_each(|item| cut(&mut item.label, LABEL_CAP));
                if selected.is_some_and(|i| i as usize >= items.len()) {
                    *selected = None;
                }
            }
            // The routing bounds `name` at `LABEL_CAP`; cutting a challenge or an id would break a signature.
            Ask::Passkey(_) => {}
            Ask::File { accept, .. } => {
                accept.truncate(ITEMS_CAP);
                accept.iter_mut().for_each(|t| cut(t, LABEL_CAP));
            }
            Ask::Permission { origin, .. } => cut(origin, LABEL_CAP),
            // `url` is never cut: `Ask::launch` has bounded it, and a cut one would name another link.
            Ask::Launch { origin, .. } => cut(origin, LABEL_CAP),
            // A URL is never cut (a cut one names another page), so one over the cap is left out.
            Ask::Menu { link, image, selection, can, .. } => {
                for url in [link, image] {
                    if url.as_ref().is_some_and(|u| u.chars().count() > URL_CAP) {
                        *url = None;
                    }
                }
                cut(selection, MESSAGE_CAP);
                let mut seen = Vec::new();
                can.retain(|c| {
                    !seen.contains(c) && {
                        seen.push(*c);
                        true
                    }
                });
            }
            Ask::SignIn { origin, realm } => {
                cut(origin, LABEL_CAP);
                cut(realm, LABEL_CAP);
            }
        }
        let id = self.next_id;
        self.next_id += 1;
        self.outbox.push(ViewToHost::Ask { id, ask: ask.clone() });
        self.entries.push((id, ask, handle));
        id
    }

    /// Takes the entry for `id`; an answer its ask does not admit becomes the ask's default. `None` if not held.
    pub fn answer(&mut self, id: u32, answer: Answer) -> Option<(H, Answer)> {
        let at = self.entries.iter().position(|(i, ..)| *i == id)?;
        let (_, ask, handle) = self.entries.remove(at);
        let answer = if ask.admits(&answer) { answer } else { ask.default_answer() };
        Some((handle, answer))
    }

    /// Takes every entry whose handle matches, queues `AskWithdrawn` for each, and returns each handle with its
    /// ask's default answer.
    pub fn withdraw_where(&mut self, pred: impl Fn(&H) -> bool) -> Vec<(H, Answer)> {
        let mut taken = Vec::new();
        let mut kept = Vec::new();
        for entry in std::mem::take(&mut self.entries) {
            if pred(&entry.2) {
                taken.push(entry)
            } else {
                kept.push(entry)
            }
        }
        self.entries = kept;
        taken
            .into_iter()
            .map(|(id, ask, handle)| {
                self.outbox.push(ViewToHost::AskWithdrawn { id });
                (handle, ask.default_answer())
            })
            .collect()
    }

    /// The page ended (a navigation or the engine process going): withdraws every entry, as `withdraw_where`, and
    /// counts a new epoch.
    pub fn withdraw_all(&mut self) -> Vec<(H, Answer)> {
        self.epoch += 1;
        self.withdraw_where(|_| true)
    }

    /// The current epoch, for an ask the host raises only after asynchronous engine work (`ask_at`).
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// `ask`, unless the page ended since `epoch` was read: then `None`, and nothing is held or queued.
    pub fn ask_at(&mut self, epoch: u64, handle: H, ask: Ask) -> Option<u32> {
        (epoch == self.epoch).then(|| self.ask(handle, ask))
    }

    /// Queues `msg` for the host to send, after the messages already queued (a passkey signal, which holds no entry).
    pub fn queue(&mut self, msg: ViewToHost) {
        self.outbox.push(msg);
    }

    /// The queued messages, in order. Lets a host end its `RefCell` borrow before it sends.
    pub fn outbox(&mut self) -> Vec<ViewToHost> {
        std::mem::take(&mut self.outbox)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{PageCommand, Rect, SelectItem};

    fn dbg(v: Vec<ViewToHost>) -> String {
        format!("{v:?}")
    }

    fn alert(message: &str) -> Ask {
        Ask::Dialog { message: message.into(), kind: DialogKind::Alert, origin: None }
    }

    fn item(label: &str) -> SelectItem {
        SelectItem { label: label.into(), group: false, enabled: true }
    }

    #[test]
    fn ids_count_up_from_one_and_asks_queue_in_order() {
        let mut t = AskTable::default();
        assert_eq!(t.ask('a', alert("x")), 1);
        assert_eq!(t.ask('b', alert("y")), 2);
        assert_eq!(
            dbg(t.outbox()),
            dbg(vec![ViewToHost::Ask { id: 1, ask: alert("x") }, ViewToHost::Ask { id: 2, ask: alert("y") }])
        );
        assert!(t.outbox().is_empty());
        assert_eq!(t.ask('c', alert("z")), 3);
    }

    #[test]
    fn a_long_message_and_list_are_cut_to_the_caps() {
        let mut t = AskTable::default();
        t.ask((), alert(&"é".repeat(10_001)));
        let rect = Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
        let mut items = vec![item(&"ü".repeat(1_001))];
        items.resize(10_001, item("i"));
        t.ask((), Ask::Select { rect, items, selected: Some(10_000) });
        let out = t.outbox();
        let ViewToHost::Ask { ask: Ask::Dialog { message, .. }, .. } = &out[0] else { panic!() };
        assert_eq!(message.chars().count(), 10_000);
        let ViewToHost::Ask { ask: Ask::Select { items, selected, .. }, .. } = &out[1] else { panic!() };
        assert_eq!(items.len(), 10_000);
        assert_eq!(items[0].label.chars().count(), 1_000);
        assert_eq!(*selected, None);
    }

    #[test]
    fn a_long_origin_is_cut_to_the_label_cap() {
        let mut t = AskTable::default();
        let origin = Some(format!("https://{}", "ü".repeat(1_001)));
        t.ask((), Ask::Dialog { message: "m".into(), kind: DialogKind::Alert, origin });
        let out = t.outbox();
        let ViewToHost::Ask { ask: Ask::Dialog { origin: Some(origin), .. }, .. } = &out[0] else { panic!() };
        assert_eq!(origin.chars().count(), 1_000);
    }

    #[test]
    fn caps_file_and_signin_text() {
        let mut t = AskTable::default();
        t.ask((), Ask::File { accept: vec!["é".repeat(1_005); ITEMS_CAP + 5], multiple: false, folder: false });
        t.ask((), Ask::SignIn { origin: "o".repeat(LABEL_CAP + 5), realm: "ü".repeat(LABEL_CAP + 5) });
        t.ask((), Ask::Permission { origin: "p".repeat(LABEL_CAP + 5), kinds: vec![] });
        let out = t.outbox();
        let ViewToHost::Ask { ask: Ask::File { accept, .. }, .. } = &out[0] else { panic!() };
        assert_eq!(accept.len(), ITEMS_CAP);
        assert_eq!(accept[0].chars().count(), LABEL_CAP);
        let ViewToHost::Ask { ask: Ask::SignIn { origin, realm }, .. } = &out[1] else { panic!() };
        assert_eq!((origin.chars().count(), realm.chars().count()), (LABEL_CAP, LABEL_CAP));
        let ViewToHost::Ask { ask: Ask::Permission { origin, .. }, .. } = &out[2] else { panic!() };
        assert_eq!(origin.chars().count(), LABEL_CAP);
    }

    fn menu(link: Option<String>, image: Option<String>, selection: String, can: Vec<PageCommand>) -> Ask {
        Ask::Menu { at: (1.0, 2.0), link, image, selection, can }
    }

    #[test]
    fn a_menu_url_over_the_cap_is_left_out() {
        let mut t = AskTable::default();
        let at_cap = "h".repeat(URL_CAP);
        t.ask((), menu(Some(at_cap.clone()), Some("i".repeat(URL_CAP + 1)), String::new(), vec![]));
        t.ask((), menu(Some("l".repeat(URL_CAP + 1)), Some(at_cap.clone()), "é".repeat(10_001), vec![]));
        let out = t.outbox();
        let ViewToHost::Ask { ask: Ask::Menu { link, image, .. }, .. } = &out[0] else { panic!() };
        assert_eq!((link.as_ref(), image.as_ref()), (Some(&at_cap), None), "10,000 stays, 10,001 is dropped");
        let ViewToHost::Ask { ask: Ask::Menu { link, image, selection, .. }, .. } = &out[1] else { panic!() };
        assert_eq!((link.as_ref(), image.as_ref()), (None, Some(&at_cap)));
        assert_eq!(selection.chars().count(), 10_000, "the selection is cut like a message");
    }

    #[test]
    fn a_launch_cuts_its_origin_and_never_its_url() {
        let mut t = AskTable::default();
        let url = format!("mailto:{}", "a".repeat(URL_CAP - 7));
        t.ask((), Ask::Launch { url: url.clone(), origin: "é".repeat(LABEL_CAP + 5) });
        let out = t.outbox();
        let ViewToHost::Ask { ask: Ask::Launch { url: held, origin }, .. } = &out[0] else { panic!() };
        assert_eq!((held, origin.chars().count()), (&url, LABEL_CAP));
    }

    #[test]
    fn a_menu_lists_each_command_once() {
        let mut t = AskTable::default();
        let can = [PageCommand::Copy, PageCommand::Paste, PageCommand::Copy, PageCommand::Paste, PageCommand::Undo];
        t.ask((), menu(None, None, String::new(), can.to_vec()));
        let out = t.outbox();
        let ViewToHost::Ask { ask: Ask::Menu { can, .. }, .. } = &out[0] else { panic!() };
        assert_eq!(can, &[PageCommand::Copy, PageCommand::Paste, PageCommand::Undo]);
    }

    #[test]
    fn an_answer_takes_its_entry_once() {
        let mut t = AskTable::default();
        let id = t.ask('a', alert("x"));
        t.outbox();
        assert_eq!(t.answer(id, Answer::Ok), Some(('a', Answer::Ok)));
        assert_eq!(t.answer(id, Answer::Ok), None);
        assert!(t.withdraw_where(|_| true).is_empty());
        assert!(t.outbox().is_empty());
    }

    #[test]
    fn an_inadmissible_answer_becomes_the_default() {
        let mut t = AskTable::default();
        let id = t.ask('a', alert("x"));
        assert_eq!(t.answer(id, Answer::Pick(0)), Some(('a', Answer::Ok)));
    }

    #[test]
    fn withdrawing_queues_one_message_per_entry_taken() {
        let mut t = AskTable::default();
        let confirm = Ask::Dialog { message: "m".into(), kind: DialogKind::Confirm, origin: None };
        t.ask(1, alert("x"));
        t.ask(2, confirm);
        t.ask(1, alert("y"));
        t.outbox();
        assert_eq!(t.withdraw_where(|h| *h == 1), vec![(1, Answer::Ok), (1, Answer::Ok)]);
        assert_eq!(dbg(t.outbox()), dbg(vec![ViewToHost::AskWithdrawn { id: 1 }, ViewToHost::AskWithdrawn { id: 3 }]));
        assert_eq!(t.withdraw_where(|_| true), vec![(2, Answer::Cancel)]);
        assert_eq!(dbg(t.outbox()), dbg(vec![ViewToHost::AskWithdrawn { id: 2 }]));
    }

    #[test]
    fn an_ask_begun_before_the_page_ended_is_refused() {
        let mut t = AskTable::default();
        let begun = t.epoch();
        t.ask(1, alert("x"));
        assert_eq!(t.withdraw_where(|_| true).len(), 1);
        assert_eq!(t.epoch(), begun, "a partial withdrawal ends no page");
        assert_eq!(t.withdraw_all(), vec![]);
        assert_eq!(t.ask_at(begun, 2, alert("late")), None);
        t.outbox();
        assert_eq!(t.ask_at(t.epoch(), 3, alert("now")), Some(2), "a refused ask uses no id");
        assert_eq!(t.withdraw_all(), vec![(3, Answer::Ok)]);
    }
}
