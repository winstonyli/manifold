//! A page's passkey signals on the jar its host was spawned with (`ViewTab::jar`). Task 3 adds the ask flow.

use super::*;
use manifold_view_protocol::PasskeySignal;

impl App {
    /// Applies `signal` from tab `tab`'s host to its jar's passkeys and saves the jar when something changed (the
    /// host's signal bucket bounds how often). A tab without a jar binding, or a jar that is ephemeral or not
    /// loaded, changes nothing: an ephemeral jar keeps no passkeys.
    pub(crate) fn passkey_signal(&mut self, tab: NodeId, signal: PasskeySignal) {
        let Some(jar) =
            self.nodes.get(&tab).and_then(|n| n.as_tab()).and_then(|t| t.tab.jar.as_ref()).map(|j| j.key.jar)
        else {
            return;
        };
        if self.is_ephemeral(jar) {
            return;
        }
        if self.cookies.jars.get_mut(&jar).is_some_and(|j| j.apply_signal(&signal)) {
            self.save_jar(jar);
        }
    }
}

#[cfg(test)]
mod tests;
