//! What a step must leave as it found it: the level, its stored cards (which tabs are live, and each card's document
//! pos and anchor, so which are pinned) and the focused tab. Views share one instance, so a card a view leaves
//! closed, open, moved, pinned or asleep, or a tab it leaves unfocused, changes what every later view finds, and the
//! failure shows up there instead (`cards-f`'s wake click landed on a pinned note that a pinned tab had been pushed
//! under; `settings` found no "Engine" row once `tabview-actions-click` closed the focused tab; a seeded card pinned
//! by `graph-pinned-dense` kept its dense-layout pos; 2026-11-13). `step` puts back the cards a step closed or opened
//! and the pos and anchor of those it moved, pinned or unpinned (`restore`), even after one that failed half-way, and
//! fails on what is still different: a card put to sleep or woken, the focus or the level, which only the view can
//! undo. A step that ends on another level (its body failed inside a group) gets no restore: its cards are another
//! level's. Drawn positions are left out, since the layout moves cards itself. A card is matched by id first; one
//! left over matches a card just like it under a new id, because `missing-file` imports a copy of the session, which
//! gives every card a new id (an import carries pos but never an anchor). The undo history is emptied after each step
//! too (`CLEARUNDO`): no stored state shows it, and a view's steps left there would be a later view's Ctrl+Z.

use std::io;

use super::Shots;
use crate::check::note_failure;
use crate::state::State;

/// A stored card: its type, name, engine state (`loaded`: `Some(true)` for a live tab, `Some(false)` for one asleep
/// and for a card with no engine), document pos and anchor (`place`: `{"pos":..,"anchor":..}` from EXPORTSTATE's
/// `mirror_pos` and `mirror_anchor`, as `SETPLACE` takes them; a pin is an anchor with `"explicit":true`), and id (to
/// reopen or close it by; compared only to pair a card with itself).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Card {
    ty: String,
    name: String,
    loaded: Option<bool>,
    place: String,
    id: String,
}

impl Card {
    fn same(&self, other: &Card) -> bool {
        (&self.ty, &self.name, self.loaded, &self.place) == (&other.ty, &other.name, other.loaded, &other.place)
    }

    fn label(&self) -> String {
        let live = if self.loaded == Some(true) { " live" } else { "" };
        let place = if self.place.is_empty() { String::new() } else { format!(" {}", self.place) };
        format!("{} {}{live}{place}", self.ty, self.name)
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
    /// Runs one step; an I/O error (a timeout, no such card) is a failure of that step and the run goes on, unless
    /// the instance is gone. The cards it closed, opened or moved are put back after it (`restore`) and its undo steps
    /// forgotten (`CLEARUNDO`, so none is left for a later view's Ctrl+Z), and anything else it leaves different (a
    /// sleeping tab, the focus) fails it (`changes`). A step run after the shared instance quit starts its own, so it
    /// has no session to keep.
    pub(super) fn step(&mut self, label: &str, body: impl FnOnce(&mut Self) -> io::Result<()>) -> io::Result<()> {
        let before = if self.inst.is_running() { Some(self.session()?) } else { None };
        if let Err(e) = body(self) {
            println!("FAIL: {label}: {e}");
            note_failure();
            if !self.inst.is_running() {
                return Err(io::Error::other("the instance exited"));
            }
        }
        let Some(before) = before else { return Ok(()) };
        self.restore(&before)?;
        self.inst.send("CLEARUNDO")?;
        let changed = changes(&before, &self.session()?);
        if !changed.is_empty() {
            println!("FAIL: {label}: the session is not as it found it: {}", changed.join(", "));
            note_failure();
        }
        Ok(())
    }

    /// `step` when the view `name` is asked for.
    pub(super) fn view(&mut self, name: &str, body: impl FnOnce(&mut Self) -> io::Result<()>) -> io::Result<()> {
        if self.has(name) {
            self.step(name, body)?;
        }
        Ok(())
    }

    pub(super) fn session(&mut self) -> io::Result<Session> {
        let st = self.state()?;
        let mut cards: Vec<Card> = st
            .all_cards()
            .iter()
            .filter(|c| !State::is_virtual(c))
            .map(|c| {
                let id = c["id"].as_str().unwrap_or_default();
                Card {
                    ty: c["type"].as_str().unwrap_or_default().to_owned(),
                    name: c["name"].as_str().unwrap_or_default().to_owned(),
                    loaded: c["loaded"].as_bool(),
                    place: serde_json::json!({"pos": st.0["mirror_pos"][id], "anchor": st.0["mirror_anchor"][id]})
                        .to_string(),
                    id: id.to_owned(),
                }
            })
            .collect();
        cards.sort();
        let group = st.current_group().map(|g| format!("group {g}"));
        let json = st.0["json_level"].is_object().then(|| "json".to_owned());
        let level = group.into_iter().chain(json).collect::<Vec<_>>().join(" ");
        Ok(Session { level, cards, focused_url: st.focused_url().to_owned() })
    }

    /// Puts the stored cards back to `before`: reopens each one gone, closes each one new, and writes back the place
    /// (`SETPLACE`) of each one reopened or whose place changed, which also undoes a pin or unpin. Any other change in
    /// place (put to sleep or woken) is left alone: reopening or closing the card would not undo it.
    pub(super) fn restore(&mut self, before: &Session) -> io::Result<()> {
        let cmds = restore_cmds(before, &self.session()?);
        if cmds.is_empty() {
            return Ok(());
        }
        println!("restore: {}", cmds.join("; "));
        self.send_all(&cmds)?;
        self.settle()
    }
}

/// The commands `restore` sends to put `now` back to `before`; none when the level moved.
fn restore_cmds(before: &Session, now: &Session) -> Vec<String> {
    if now.level != before.level {
        return Vec::new();
    }
    let (gone, new) = diff(&before.cards, &now.cards);
    let in_place = |c: &&Card| gone.iter().chain(&new).any(|o| o.id == c.id && !o.same(c));
    // A card reopens with the place it had when closed, which a drag before the close moved, so its place follows.
    gone.iter()
        .filter(|c| !in_place(c))
        .flat_map(|c| [format!("REOPENNODE {}", c.id), format!("SETPLACE {} {}", c.id, c.place)])
        .chain(new.iter().filter(|c| !in_place(c)).map(|c| format!("CLOSENODE {}", c.id)))
        .chain(
            gone.iter()
                .filter(|c| new.iter().any(|n| n.id == c.id && n.place != c.place))
                .map(|c| format!("SETPLACE {} {}", c.id, c.place)),
        )
        .collect()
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

/// How `after` differs from `before`: the level alone if it moved; else each card gone or new, marked live, with its
/// place (a card changed in place shows as gone in one state and new in the other), and the focused tab if it moved.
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

    /// A note; `pinned` stands in for a pinned place, which reads as " pinned" in a label.
    fn card(name: &str, pinned: bool, id: &str) -> Card {
        let place = if pinned { "pinned" } else { "" }.into();
        Card { ty: "note".into(), name: name.into(), loaded: None, place, id: id.into() }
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

    /// A card whose document pos moved (a pin writes it, unpin leaves it) is a change, though nothing else differs.
    #[test]
    fn changes_name_a_moved_pos() {
        let after = Card { place: r#"{"pos":[1.0,2.0],"anchor":null}"#.into(), ..card("a", false, "1") };
        assert_eq!(
            changes(&session(vec![card("a", false, "1")]), &session(vec![after])),
            ["note a gone", r#"note a {"pos":[1.0,2.0],"anchor":null} new"#]
        );
    }

    /// A card moved and one pinned get their place written back; one closed is reopened and its place written back
    /// (`mouse-regress` drags the note, then middle-click closes it), one added is closed, and one put to sleep is
    /// left for the guard to name.
    #[test]
    fn restore_writes_back_a_moved_place() {
        let placed = |c: Card, place: &str| Card { place: place.into(), ..c };
        let before = session(vec![
            placed(card("moved", false, "1"), "A"),
            placed(card("pinned", false, "2"), "B"),
            placed(card("closed", false, "3"), "C"),
            Card { loaded: Some(true), ..card("slept", false, "4") },
        ]);
        let now = session(vec![
            placed(card("moved", false, "1"), "A2"),
            placed(card("pinned", true, "2"), "B2"),
            Card { loaded: Some(false), ..card("slept", false, "4") },
            card("added", false, "5"),
        ]);
        assert_eq!(
            restore_cmds(&before, &now),
            ["REOPENNODE 3", "SETPLACE 3 C", "CLOSENODE 5", "SETPLACE 1 A", "SETPLACE 2 B"]
        );
        assert!(restore_cmds(&before, &Session { level: "group g".into(), ..now }).is_empty());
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
