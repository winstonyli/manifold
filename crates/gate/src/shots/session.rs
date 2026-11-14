//! What a step must leave as it found it: the level, its stored cards (which of them are pinned, which tabs are live)
//! and the focused tab. Views share one instance, so a card a view leaves closed, open, pinned or asleep,
//! or a tab it leaves unfocused, changes what every later view finds, and the failure shows up there instead
//! (`cards-f`'s wake click landed on a pinned note that a pinned tab had been pushed under; `settings` found no
//! "Engine" row once `tabview-actions-click` closed the focused tab; 2026-11-13). `step` puts back the cards a step
//! closed or opened (`restore`), even after one that failed half-way, and fails on what is still different: a card
//! changed in place, the focus or the level, which only the view can undo. A step that ends on another level (its body
//! failed inside a group) gets no restore: its cards are another level's. Positions are left out, since the layout moves cards
//! itself. A card is matched by id first; one left over matches a card just like it under a new id, because
//! `missing-file` imports a copy of the session, which gives every card a new id.

use std::io;

use super::Shots;
use crate::state::State;

/// A stored card: its type, name, whether it is pinned, its engine state (`loaded`: `Some(true)` for a live tab,
/// `Some(false)` for one asleep and for a card with no engine), and its id (to reopen or close it by; compared only to pair a card with itself).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Card {
    ty: String,
    name: String,
    pinned: bool,
    loaded: Option<bool>,
    id: String,
}

impl Card {
    fn same(&self, other: &Card) -> bool {
        (&self.ty, &self.name, self.pinned, self.loaded) == (&other.ty, &other.name, other.pinned, other.loaded)
    }

    fn label(&self) -> String {
        let pinned = if self.pinned { " pinned" } else { "" };
        let live = if self.loaded == Some(true) { " live" } else { "" };
        format!("{} {}{pinned}{live}", self.ty, self.name)
    }
}

/// The level (its group, and whether a JSON level is open; empty at the top), its stored cards, sorted, and the
/// focused tab's url (empty when no tab is focused).
#[derive(Clone, Debug, Default)]
pub(super) struct Session {
    level: String,
    cards: Vec<Card>,
    focused_url: String,
}

impl Shots {
    pub(super) fn session(&mut self) -> io::Result<Session> {
        let st = self.state()?;
        let mut cards: Vec<Card> = st
            .all_cards()
            .iter()
            .filter(|c| !State::is_virtual(c))
            .map(|c| Card {
                ty: c["type"].as_str().unwrap_or_default().to_owned(),
                name: c["name"].as_str().unwrap_or_default().to_owned(),
                pinned: c["pinned"] == true,
                loaded: c["loaded"].as_bool(),
                id: c["id"].as_str().unwrap_or_default().to_owned(),
            })
            .collect();
        cards.sort();
        let group = st.current_group().map(|g| format!("group {g}"));
        let json = st.0["json_level"].is_object().then(|| "json".to_owned());
        let level = group.into_iter().chain(json).collect::<Vec<_>>().join(" ");
        Ok(Session { level, cards, focused_url: st.focused_url().to_owned() })
    }

    /// Puts the stored cards back to `before`: reopens each one gone and closes each one new. A card changed in place
    /// (pinned, unpinned, put to sleep or woken) is left alone: reopening or closing it would not undo that.
    pub(super) fn restore(&mut self, before: &Session) -> io::Result<()> {
        let now = self.session()?;
        if now.level != before.level {
            return Ok(());
        }
        let (gone, new) = diff(&before.cards, &now.cards);
        let in_place = |c: &&Card| gone.iter().chain(&new).any(|o| o.id == c.id && !o.same(c));
        let cmds: Vec<String> = gone
            .iter()
            .filter(|c| !in_place(c))
            .map(|c| format!("REOPENNODE {}", c.id))
            .chain(new.iter().filter(|c| !in_place(c)).map(|c| format!("CLOSENODE {}", c.id)))
            .collect();
        if cmds.is_empty() {
            return Ok(());
        }
        self.send_all(&cmds)?;
        self.settle()
    }
}

/// The cards only in `before` and those only in `after`. A card matches itself (same id, unchanged) first; one left
/// over matches a card just like it under an id `before` doesn't have, as an import makes.
fn diff(before: &[Card], after: &[Card]) -> (Vec<Card>, Vec<Card>) {
    let mut rest = after.to_vec();
    // Removes from `rest` the first card `pick` accepts; false when there is none.
    let mut take = |pick: &dyn Fn(&Card) -> bool| rest.iter().position(pick).map(|i| rest.remove(i)).is_some();
    let unmatched: Vec<&Card> = before.iter().filter(|card| !take(&|c| c.id == card.id && c.same(card))).collect();
    let gone = unmatched
        .into_iter()
        .filter(|card| !take(&|c| c.same(card) && !before.iter().any(|b| b.id == c.id)))
        .cloned()
        .collect();
    (gone, rest)
}

/// The ids of the cards in `after` that `before` doesn't have.
pub(super) fn new_ids(before: &Session, after: &Session) -> Vec<String> {
    diff(&before.cards, &after.cards).1.into_iter().map(|c| c.id).collect()
}

/// How `after` differs from `before`: the level alone if it moved; else each card gone or new, marked pinned or live
/// (a card changed in place shows as gone in one state and new in the other), and the focused tab if it moved.
pub(super) fn changes(before: &Session, after: &Session) -> Vec<String> {
    if before.level != after.level {
        return vec![format!("level {:?} -> {:?}", before.level, after.level)];
    }
    let (gone, new) = diff(&before.cards, &after.cards);
    let mut out: Vec<String> = gone
        .iter()
        .map(|c| format!("{} gone", c.label()))
        .chain(new.iter().map(|c| format!("{} new", c.label())))
        .collect();
    if before.focused_url != after.focused_url {
        out.push(format!("focused tab {:?} -> {:?}", before.focused_url, after.focused_url));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, pinned: bool, id: &str) -> Card {
        Card { ty: "note".into(), name: name.into(), pinned, loaded: None, id: id.into() }
    }

    fn session(cards: Vec<Card>) -> Session {
        Session { cards, ..Session::default() }
    }

    /// A step that ends on another level (one whose body failed inside a group) names the level, not every card.
    #[test]
    fn changes_name_the_level_alone() {
        let after = Session { level: "group g".into(), ..session(vec![card("child", false, "7")]) };
        assert_eq!(changes(&session(vec![card("a", false, "1")]), &after), [r#"level "" -> "group g""#]);
    }

    /// A tab's engine state shows as live; a card with no engine shows nothing.
    #[test]
    fn labels_mark_a_live_card() {
        let tab = Card { ty: "tab".into(), loaded: Some(true), ..card("x", false, "1") };
        let asleep = Card { loaded: Some(false), ..tab.clone() };
        assert_eq!(changes(&session(vec![tab]), &session(vec![asleep])), ["tab x live gone", "tab x new"]);
    }

    #[test]
    fn changes_name_each_card_gone_or_new() {
        let before =
            session(vec![card("a", false, "1"), card("b", false, "2"), card("c", true, "3"), card("c", true, "4")]);
        assert!(changes(&before, &before).is_empty());
        let after =
            session(vec![card("b", true, "2"), card("c", true, "3"), card("c", true, "4"), card("d", false, "5")]);
        assert_eq!(changes(&before, &after), ["note a gone", "note b gone", "note b pinned new", "note d new"]);
    }

    /// An import gives every card a new id: the same cards under new ids are no change.
    #[test]
    fn changes_ignore_ids() {
        assert!(changes(&session(vec![card("a", false, "1")]), &session(vec![card("a", false, "9")])).is_empty());
    }

    #[test]
    fn changes_name_the_focus() {
        let after = Session { focused_url: "about:blank".into(), ..session(vec![]) };
        assert_eq!(changes(&session(vec![]), &after), [r#"focused tab "" -> "about:blank""#]);
    }

    /// A card added beside one just like it is the new one, whichever id sorts first: `graph-pinned-dense`'s notes
    /// are named like the seeded note, and closing the seeded one moved every later view's layout.
    #[test]
    fn diff_keeps_the_card_with_the_same_id() {
        let (gone, new) = diff(&[card("", false, "5")], &[card("", false, "0"), card("", false, "5")]);
        assert!(gone.is_empty());
        assert_eq!(new, [card("", false, "0")]);
    }
}
