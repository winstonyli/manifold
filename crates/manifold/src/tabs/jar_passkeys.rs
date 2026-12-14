//! A page's passkeys on the jar its host was spawned with (`ViewTab::jar`): its signals, and the ask flow that makes a
//! passkey or signs in with one (`PasskeyAsk`, drawn by `page_asks::passkey`, signed by `webauthn`). A press names its
//! ask by the host's id with a `Choice`, never a position.

use super::*;
use crate::hello::{self, Hello, PasskeyVerified};
use crate::jar::Jar;
use crate::page_asks::passkey::{host_label, passkey_origin_current};
use crate::process_manager::{AskOrigin, Choice, PendingAsk, Verifying};
use crate::webauthn;
use manifold_view_protocol::{Answer, Ask, PasskeyAsk, PasskeyOp, PasskeySignal, Uv};

/// What a page gets when its `excludeCredentials` names a passkey the jar holds (WebAuthn L3 §6.3.2 step 3).
const INVALID_STATE: &str = r#"{"error":"InvalidStateError"}"#;
/// The toast for a create in an ephemeral jar, which keeps no passkeys.
const EPHEMERAL_NOTICE: &str = "Passkeys aren't saved in an ephemeral jar";

impl App {
    /// The jar tab `tab`'s host was spawned with, `None` for a tab without a jar binding.
    pub(crate) fn passkey_jar_id(&self, tab: NodeId) -> Option<NodeId> {
        self.nodes.get(&tab)?.as_tab()?.tab.jar.as_ref().map(|j| j.key.jar)
    }

    /// Tab `tab`'s jar, when it has one and it is loaded.
    pub(crate) fn passkey_jar_of(&self, tab: NodeId) -> Option<&Jar> {
        self.cookies.jars.get(&self.passkey_jar_id(tab)?)
    }

    /// Applies `signal` from tab `tab`'s host to its jar's passkeys and saves the jar when something changed (the
    /// host's signal bucket bounds how often). A tab without a jar binding, or a jar that is ephemeral or not
    /// loaded, changes nothing: an ephemeral jar keeps no passkeys.
    pub(crate) fn passkey_signal(&mut self, tab: NodeId, signal: PasskeySignal) {
        let Some(jar) = self.passkey_jar_id(tab) else { return };
        if self.is_ephemeral(jar) {
            return;
        }
        if self.cookies.jars.get_mut(&jar).is_some_and(|j| j.apply_signal(&signal)) {
            self.save_jar(jar);
        }
    }

    /// Answers the host's ask `id` of tab `tab` with `Cancel` before it was ever queued.
    fn refuse_passkey(&mut self, tab: NodeId, id: u32) {
        if let Some(t) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()) {
            t.tab.answer_host(id, Answer::Cancel);
        }
    }

    /// Tab `tab`'s host raised passkey ask `id`. It is refused unseen (answered `Cancel`) when the tab has no loaded
    /// jar, is not in front, or has moved on to another origin since the page posted; and a create is refused, with
    /// a toast, in an ephemeral jar. Otherwise it queues like a dialog.
    pub(crate) fn passkey_arrived(&mut self, tab: NodeId, id: u32, ask: PasskeyAsk) {
        let Some(jar) = self.passkey_jar_id(tab).filter(|j| self.cookies.jars.contains_key(j)) else {
            return self.refuse_passkey(tab, id);
        };
        let url = self.nodes.get(&tab).and_then(|n| n.as_tab()).map(|t| t.url.clone()).unwrap_or_default();
        if !self.tab_in_front(tab) || !passkey_origin_current(&url, &ask.origin) {
            return self.refuse_passkey(tab, id);
        }
        if matches!(ask.op, PasskeyOp::Create { .. }) && self.is_ephemeral(jar) {
            self.queue_toast_once(EPHEMERAL_NOTICE.to_owned());
            return self.refuse_passkey(tab, id);
        }
        if let Some(t) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()) {
            t.tab.receive_ask(id, Ask::Passkey(ask), &url);
        }
    }

    /// The user pressed `choice` on passkey ask `id` of tab `tab` (the draw calls this only for a press the guard
    /// allowed). Nothing happens unless `id` is the front ask. `Cancel` ends the ask even while Windows Hello is
    /// open; `Save` and `Pick` are ignored while it is, and otherwise start Windows Hello unless the page asked for
    /// `discouraged` (or the create names a passkey the jar already holds, which ends `InvalidStateError` unasked).
    pub(crate) fn passkey_chosen(&mut self, tab: NodeId, id: u32, choice: Choice) {
        let front = self.nodes.get(&tab).and_then(|n| n.as_tab()).and_then(|t| t.tab.asks.front());
        let Some(PendingAsk { origin: AskOrigin::Host(front_id), ask: Ask::Passkey(ask), passkey: Some(ui), .. }) =
            front
        else {
            return;
        };
        if *front_id != id {
            return;
        }
        if choice == Choice::Cancel {
            return self.passkey_answer(tab, id, Answer::Cancel);
        }
        if ui.verifying.is_some() {
            return;
        }
        let excluded = match (&choice, &ask.op) {
            (Choice::Save { .. }, PasskeyOp::Create { exclude, .. }) => {
                self.passkey_jar_of(tab).is_some_and(|jar| jar.holds_any(&ask.rp, exclude))
            }
            _ => false,
        };
        if ask.uv == Uv::Discouraged || excluded {
            return self.passkey_finish(tab, id, choice, false);
        }
        let (nonce, message) = (hello::next_nonce(), format!("Confirm it's you to {}", host_label(&ask.rp)));
        let hwnd = self.page_input.native.owner_hwnd(self.headless);
        if let Some(front) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).and_then(|t| t.tab.asks.front_mut())
        {
            if let Some(ui) = front.passkey.as_mut() {
                ui.verifying = Some(Verifying { nonce, choice });
            }
        }
        let proxy = self.event_proxy.clone();
        hello::verify(hwnd, message, move |hello| {
            if let Some(proxy) = proxy {
                let _ = proxy.send_event(crate::event_loop::UserEvent::Passkey(PasskeyVerified { nonce, hello }));
            }
        });
    }

    /// Windows Hello answered the prompt `v.nonce` stood for. Nothing happens when no ask waits on that nonce (it was
    /// cancelled, withdrawn or its page moved on). A verified user finishes the choice with UV set. A refusal (the
    /// user cancelled Hello) cancels the ask (l1, 2026-12-13). Hello that could not ask finishes a `preferred` ask
    /// without UV and cancels a `required` one with a toast.
    pub(crate) fn passkey_verified(&mut self, v: PasskeyVerified) {
        let waiting = self.nodes.iter().filter_map(|(tab, n)| Some((*tab, n.as_tab()?))).find_map(|(tab, t)| {
            t.tab.asks.iter().find_map(|a| {
                match (&a.origin, &a.ask, a.passkey.as_ref().and_then(|u| u.verifying.as_ref())) {
                    (AskOrigin::Host(id), Ask::Passkey(ask), Some(w)) if w.nonce == v.nonce => {
                        Some((tab, *id, w.choice.clone(), ask.uv, ask.rp.clone()))
                    }
                    _ => None,
                }
            })
        });
        let Some((tab, id, choice, uv, rp)) = waiting else { return };
        match (v.hello, uv) {
            (Hello::Verified, _) => self.passkey_finish(tab, id, choice, true),
            (Hello::Refused, _) => self.passkey_answer(tab, id, Answer::Cancel),
            (Hello::Unavailable, Uv::Required) => {
                self.passkey_answer(tab, id, Answer::Cancel);
                let rp = host_label(&rp);
                self.queue_toast_once(format!("Windows Hello isn't available, so {rp} got no passkey"));
            }
            (Hello::Unavailable, _) => self.passkey_finish(tab, id, choice, false),
        }
    }

    /// Takes tab `tab`'s passkey ask `id` out of its queue (wherever it stands) and returns it.
    fn take_passkey_ask(&mut self, tab: NodeId, id: u32) -> Option<PasskeyAsk> {
        let t = self.nodes.get_mut(&tab)?.as_tab_mut()?;
        let at = t.tab.asks.iter().position(|a| a.origin == AskOrigin::Host(id) && matches!(a.ask, Ask::Passkey(_)))?;
        match t.tab.take_ask_at(at)?.ask {
            Ask::Passkey(ask) => Some(ask),
            _ => None,
        }
    }

    /// Takes ask `id` of tab `tab` and sends the host `answer`; nothing when it is gone.
    fn passkey_answer(&mut self, tab: NodeId, id: u32, answer: Answer) {
        if self.take_passkey_ask(tab, id).is_some() {
            if let Some(t) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()) {
                t.tab.answer_host(id, answer);
            }
        }
    }

    /// Ends ask `id` with what the user chose, `uv` being whether Windows Hello confirmed them: signs and saves a
    /// new passkey, or signs in with a picked one. The ask is taken first, so nothing answers it twice.
    fn passkey_finish(&mut self, tab: NodeId, id: u32, choice: Choice, uv: bool) {
        let Some(ask) = self.take_passkey_ask(tab, id) else { return };
        // A navigation message and a Hello result can be handled back to back, before the sweep: the page that asked
        // may no longer be the tab's.
        let url = self.nodes.get(&tab).and_then(|n| n.as_tab()).map(|t| t.url.clone()).unwrap_or_default();
        let answer = match passkey_origin_current(&url, &ask.origin) {
            true => self.passkey_answer_for(tab, &ask, choice, uv),
            false => Answer::Cancel,
        };
        if let Some(t) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()) {
            t.tab.answer_host(id, answer);
        }
    }

    /// The answer for `choice` on `ask`, with the jar changed and saved for a create.
    fn passkey_answer_for(&mut self, tab: NodeId, ask: &PasskeyAsk, choice: Choice, uv: bool) -> Answer {
        let Some(jar_id) = self.passkey_jar_id(tab) else { return Answer::Cancel };
        let Some(jar) = self.cookies.jars.get(&jar_id) else { return Answer::Cancel };
        let rp = host_label(&ask.rp);
        match (choice, &ask.op) {
            (Choice::Save { replaces }, PasskeyOp::Create { user_id, exclude, .. }) => {
                // The jar turned ephemeral while the ask was open: the arrival's refusal, late.
                if self.is_ephemeral(jar_id) {
                    self.queue_toast_once(EPHEMERAL_NOTICE.to_owned());
                    return Answer::Cancel;
                }
                if jar.holds_any(&ask.rp, exclude) {
                    return Answer::Passkey(INVALID_STATE.to_owned());
                }
                if jar.replaced_by(&ask.rp, user_id).map(|p| &p.id) != replaces.as_ref() {
                    self.queue_toast_once(format!("The passkeys for {rp} changed; try again"));
                    return Answer::Cancel;
                }
                let before = jar.passkeys.clone();
                let saved = webauthn::create(ask, uv).and_then(|(passkey, reply)| {
                    self.cookies.jars.get_mut(&jar_id)?.put_passkey(passkey);
                    self.save_jar(jar_id).then_some(reply)
                });
                match saved {
                    Some(reply) => Answer::Passkey(reply),
                    None => {
                        if let Some(jar) = self.cookies.jars.get_mut(&jar_id) {
                            jar.passkeys = before;
                        }
                        self.queue_toast_once(format!("A passkey for {rp} could not be saved"));
                        Answer::Cancel
                    }
                }
            }
            (Choice::Pick(pid), PasskeyOp::Get { allow }) => jar
                .passkeys_for(&ask.rp, allow)
                .find(|p| p.id == pid)
                .and_then(|p| webauthn::get(ask, p, uv))
                .map_or(Answer::Cancel, Answer::Passkey),
            _ => Answer::Cancel,
        }
    }
}

#[cfg(test)]
mod tests;
