//! EXPORTSTATE as the checks read it: a thin wrapper over the JSON with accessors for the cards, tabs, groups,
//! positions, labels and the bbox. The producer is `App::export_state` (debug/export.rs, doc comment on `ExportState`).

use serde_json::Value;

pub const TAB: &str = "application/vnd.manifold.tab";
pub const GROUP: &str = "application/vnd.manifold.group";
pub const JAR: &str = "application/vnd.manifold.jar";
pub const NOTE: &str = "text/markdown";
pub const IMAGE: &str = "image/png";
pub const PDF: &str = "application/pdf";
pub const JSON: &str = "application/json";
/// The names (tooltips) of the chrome controls the gate clicks, as the state export's `controls` lists them.
pub const FIT_VIEW: &str = "Reset View (fit all)";
pub const ZOOM_OUT: &str = "Zoom out (Ctrl+-)";
pub const ZOOM_IN: &str = "Zoom in (Ctrl+=)";
pub const BACK: &str = "Back one level";
/// The Graph search field, named by its hint (`identity::controls_in` falls back to a field's placeholder). The quick
/// switcher's field (omnibar/ui.rs:~221) has the same hint, so with it open (Ctrl+K) `State::control` finds the
/// popup's field, not the toolbar's: the export lists the frontmost layer first.
pub const SEARCH: &str = "Search cards, history, settings...";
/// The JSON bar's Copy value button (enabled only with a row selected) and the Tab-view toolbar's two right-hand
/// buttons, with the Tab actions popup's rows (each row's name ends in its shortcut, `Button::shortcut_text`).
pub const COPY_VALUE: &str = "Copy value";
pub const TAB_ACTIONS: &str = "Tab actions";
pub const SPLIT_VIEW: &str = "Split view";
pub const TAB_ACTIONS_PIN: &str = "Pin";
pub const TAB_ACTIONS_DUPLICATE: &str = "Duplicate Ctrl+D";
pub const TAB_ACTIONS_CLOSE_TAB: &str = "Close Tab Ctrl+W";
pub const DOWNLOAD: &str = "application/octet-stream";

/// The headless window the smoke test sizes with RESIZE, and the toolbar band above the page: `W, H, TOP`. `xy`/`lt`
/// warn on stderr about a point outside it, as the python did.
pub const W: f64 = 816.0;
pub const H: f64 = 639.0;
/// The app's `CHROME_HEIGHT_POINTS` (`manifold/src/theme.rs`; `limits.rs` checks the copy): where the page starts.
pub const CHROME_HEIGHT: f64 = 38.0;
/// The toolbar band, `CHROME_HEIGHT` and 2 points of slack for a control's stroke: a control ending within it is on
/// the bar, and a point below it is on the canvas.
pub const TOP: f64 = CHROME_HEIGHT + 2.0;

/// A float rounded to the nearest integer, ties to the even one (0.5 -> 0, 1.5 -> 2, 2.5 -> 2), as python's `round`.
pub fn round_i(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// Reproduces python's `"%.0f" % x`, which is what the scripts put in command lines (`CLICK 407 332`): the value
/// rounded half to even, printed without a fraction. Python prints a negative value that rounds to zero as `-0`
/// (`"%.0f" % -0.4`); this prints `0`. The commands parse both the same, so command lines stay identical to the
/// scripts' except where the script would have printed `-0`.
pub fn fmt0(x: f64) -> String {
    // `-0.0 as i64` is 0, so no "-0"; coordinates are far inside i64.
    round_i(x).to_string()
}

/// `"%.0f %.0f"`.
pub fn fmt_pair(x: f64, y: f64) -> String {
    format!("{} {}", fmt0(x), fmt0(y))
}

/// One pane of the export's `panes`.
#[derive(Debug, Clone, PartialEq)]
pub struct Pane {
    pub id: String,
    /// `[x, y, w, h]` in window px.
    pub rect: [i64; 4],
}

/// One entry of the export's `controls`: a widget with a name, as a screen reader hears it.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub name: String,
    /// `[left, top, right, bottom]` on screen.
    pub rect: [f64; 4],
    /// Toggled on, highlighted, or holding keyboard focus.
    pub selected: bool,
    /// A Tab stop: enabled and sensing focus (egui's own rule). A disabled button is named but is not one.
    pub focusable: bool,
}

impl Control {
    /// Whether `other` is the same control. Name and rect together: the same name can sit in two places (two
    /// glyph-only buttons with one glyph), and the same place can hold different names over time.
    pub fn is(&self, other: &Control) -> bool {
        self.name == other.name && self.rect == other.rect
    }
}

/// The Tab stops of the top bar in `rest` (the export before a walk): the controls that are focusable and lie within
/// `TOP` px of the window's top edge. A disabled button is named but is not one.
pub fn bar_stops(rest: &[Control]) -> Vec<&Control> {
    rest.iter().filter(|c| c.focusable && c.rect[3] <= TOP).collect()
}

/// The `bar_stops` of `rest` that no control of `stops` is (same control: `Control::is`). Count-free: a walk that ends
/// early, or skips a stop, leaves the controls it did not reach in the result.
pub fn unvisited_bar_stops<'a>(rest: &'a [Control], stops: &[Control]) -> Vec<&'a Control> {
    bar_stops(rest).into_iter().filter(|c| !stops.iter().any(|s| s.is(c))).collect()
}

/// One EXPORTSTATE file, parsed.
#[derive(Debug, Clone)]
pub struct State(pub Value);

impl State {
    pub fn parse(text: &str) -> Result<State, serde_json::Error> {
        serde_json::from_str(text).map(State)
    }

    /// The theme color `name` ("danger", "accent") as `[r, g, b]`, from EXPORTSTATE's `theme`.
    pub fn theme_color(&self, name: &str) -> Option<[u8; 3]> {
        let c = self.0.get("theme")?.get(name)?.as_array()?;
        let channel = |i: usize| c.get(i)?.as_u64().and_then(|v| u8::try_from(v).ok());
        Some([channel(0)?, channel(1)?, channel(2)?])
    }

    /// Every card of the current level in draw order, jar cards included (empty if the key is missing): what is on
    /// screen, for hit tests and layout.
    pub fn all_cards(&self) -> &[Value] {
        self.0.get("cards").and_then(Value::as_array).map_or(&[], Vec::as_slice)
    }

    /// Whether `card` is a virtual card (a source's, no node behind it): EXPORTSTATE gives it a `"virtual"` key.
    pub fn is_virtual(card: &Value) -> bool {
        card.get("virtual").is_some()
    }

    /// The cards a stage means by "the cards": `all_cards` without the jar cards (the Default jar card exists in every
    /// session and is no part of what the tab, sleep and spawn stages count) and without virtual cards (a stage that
    /// means them reads `all_cards`).
    pub fn cards(&self) -> Vec<&Value> {
        self.all_cards().iter().filter(|c| c["type"] != JAR && !Self::is_virtual(c)).collect()
    }

    /// A point on the canvas of a `w` by `h` window under no card, clear of the toolbar.
    pub fn empty_point(&self, w: f64, h: f64) -> Option<(f64, f64)> {
        let cards: Vec<[f64; 4]> = self.all_cards().iter().filter_map(|c| Self::rect_from(&c["rect"])).collect();
        [0.85, 0.75, 0.65, 0.55].iter().flat_map(|fy| [0.5, 0.3, 0.7, 0.15, 0.85].map(|fx| (w * fx, h * fy))).find(
            |&(x, y)| y > 80.0 && !cards.iter().any(|r| Self::overlaps(*r, [x - 12.0, y - 12.0, x + 12.0, y + 12.0])),
        )
    }

    /// Any card by id, jar cards included.
    pub fn card(&self, id: &str) -> Option<&Value> {
        self.all_cards().iter().find(|c| c["id"] == id)
    }

    /// A card the probe needs: `card`, or an error naming the id and the ids on screen, so a stale or hand-built id
    /// reads as that and not as a failed check.
    pub fn require_card(&self, id: &str) -> Result<&Value, String> {
        self.card(id).ok_or_else(|| {
            let present: Vec<&str> = self.all_cards().iter().filter_map(|c| c["id"].as_str()).collect();
            format!("no card {id}; cards present: {}", present.join(", "))
        })
    }

    /// Why each card here that failed to start its engine did, `failed` on a stored card.
    pub fn failed_tabs(&self) -> Vec<&str> {
        self.all_cards().iter().filter_map(|c| c["failed"].as_str()).collect()
    }

    /// `card_is`: a stored node of type `ty` (a JSON level's card and a virtual card are never one); `loaded` also
    /// requires that engine state (`Some(true)` a live tab, `Some(false)` a sleeping/waking/failed one).
    pub fn card_is(card: &Value, ty: &str, loaded: Option<bool>) -> bool {
        if card["json_card"].as_bool().unwrap_or(false) || Self::is_virtual(card) || card["type"] != ty {
            return false;
        }
        loaded.is_none_or(|want| card["loaded"].as_bool() == Some(want))
    }

    fn ids_of(&self, ty: &str) -> Vec<String> {
        let mut ids: Vec<String> = self
            .cards()
            .iter()
            .filter(|c| Self::card_is(c, ty, None))
            .filter_map(|c| c["id"].as_str().map(str::to_string))
            .collect();
        ids.sort();
        ids
    }

    /// Sorted ids of the tab cards.
    pub fn tabs(&self) -> Vec<String> {
        self.ids_of(TAB)
    }

    /// Sorted ids of the group cards.
    pub fn groups(&self) -> Vec<String> {
        self.ids_of(GROUP)
    }

    /// `pt`: `"%.0f %.0f"`, after a stderr warning if the point is off the graph canvas.
    fn pt(&self, id: &str, x: f64, y: f64) -> String {
        if !((0.0..W).contains(&x) && (TOP..H).contains(&y)) {
            eprintln!("query: {x:.0},{y:.0} ({} {id}) is off the graph canvas", self.label(id));
        }
        fmt_pair(x, y)
    }

    /// `label`: the card's type, `;loaded` for a live tab, `json-card` for a JSON level's card.
    pub fn label(&self, id: &str) -> String {
        match self.card(id) {
            None => "missing".to_string(),
            Some(c) if c["json_card"].as_bool().unwrap_or(false) => "json-card".to_string(),
            Some(c) => {
                let live = if c["loaded"].as_bool() == Some(true) { ";loaded" } else { "" };
                format!("{}{live}", c["type"].as_str().unwrap_or("?"))
            }
        }
    }

    /// A card's `rect` (`[left, top, right, bottom]`), the one reader every stage uses.
    pub fn rect(&self, id: &str) -> Option<[f64; 4]> {
        Self::floats::<4>(self.card(id)?, "rect")
    }

    /// The first four numbers of a JSON array as a rect (a popup's or a card's `rect` value).
    pub fn rect_from(v: &Value) -> Option<[f64; 4]> {
        let a = v.as_array()?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?, a.get(3)?.as_f64()?])
    }

    pub fn overlaps(a: [f64; 4], b: [f64; 4]) -> bool {
        a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
    }

    fn floats<const N: usize>(card: &Value, key: &str) -> Option<[f64; N]> {
        let a = card.get(key)?.as_array()?;
        if a.len() < N {
            return None;
        }
        let mut out = [0.0; N];
        for (slot, v) in out.iter_mut().zip(a) {
            *slot = v.as_f64()?;
        }
        Some(out)
    }

    /// The center of the named control (`controls` in the export), `"x y"`, or `None` when the last frame drew none
    /// of that name.
    pub fn control(&self, name: &str) -> Option<String> {
        Self::center(self.0["controls"].as_array()?.iter().find(|c| c["name"] == name)?)
    }

    /// The name of the Recently Closed button: it carries the count of the `closed` entries, which earlier views
    /// change.
    pub fn recently_closed_name(&self) -> String {
        format!("Recently Closed ({})", self.0["closed"].as_array().map_or(0, Vec::len))
    }

    /// Every entry of `controls` that has a name and a rect, frontmost first as the export lists them.
    pub fn controls(&self) -> Vec<Control> {
        let list = self.0["controls"].as_array().map_or(&[][..], Vec::as_slice);
        list.iter()
            .filter_map(|c| {
                Some(Control {
                    name: c["name"].as_str()?.to_owned(),
                    rect: Self::floats::<4>(c, "rect")?,
                    selected: c["selected"] == true,
                    focusable: c["focusable"] == true,
                })
            })
            .collect()
    }

    /// The `controls` marked `selected`, in order: a toggled button, a highlighted row, or the control with keyboard
    /// focus (which is how a Tab walk finds where it is).
    pub fn selected_controls(&self) -> Vec<Control> {
        self.controls().into_iter().filter(|c| c.selected).collect()
    }

    /// The widget holding keyboard focus, named in `controls` or not.
    pub fn focus(&self) -> Option<u64> {
        self.0["focus"].as_u64()
    }

    /// The center of a `controls` entry, `"x y"`.
    pub fn center(control: &Value) -> Option<String> {
        let [l, t, r, b] = Self::floats::<4>(control, "rect")?;
        Some(fmt_pair((l + r) / 2.0, (t + b) / 2.0))
    }

    /// The rects of the popups showing (`popups`), `[left, top, right, bottom]`; the key hint beside a
    /// keyboard-focused card is not one.
    pub fn popup_rects(&self) -> Vec<[f64; 4]> {
        let list = self.0["popups"].as_array().map_or(&[][..], Vec::as_slice);
        list.iter()
            .filter(|p| p["id"].as_str().is_some_and(|id| !id.contains("card_key_hint")))
            .filter_map(|p| Self::rect_from(&p["rect"]))
            .collect()
    }

    /// The `controls` that lie inside a popup: a dropdown's or a list popup's rows (`selected` marks the highlighted
    /// or focused one), and any button of the popup's own. Frontmost first, in paint order.
    pub fn popup_controls(&self) -> Vec<&Value> {
        let popups = self.popup_rects();
        let list = self.0["controls"].as_array().map_or(&[][..], Vec::as_slice);
        list.iter()
            .filter(|c| {
                Self::rect_from(&c["rect"])
                    .is_some_and(|[l, t, r, b]| popups.iter().any(|p| l >= p[0] && t >= p[1] && r <= p[2] && b <= p[3]))
            })
            .collect()
    }

    /// A point on the card, `"x y"` rounded as python's `%.0f` (`xy(id)`): its center, or when that is off the canvas
    /// (a card past the window's edge) or another card (a virtual trail page, say) is drawn over it, the first of a few
    /// other points that are on the canvas and that no card covers.
    pub fn xy(&self, id: &str) -> Option<String> {
        let card = self.card(id)?;
        let [x, y] = Self::floats::<2>(card, "screen")?;
        let covered = |x: f64, y: f64| {
            self.all_cards()
                .iter()
                .filter(|c| c["id"] != id)
                .filter_map(|c| Self::rect_from(&c["rect"]))
                .any(|r| (r[0]..=r[2]).contains(&x) && (r[1]..=r[3]).contains(&y))
        };
        let usable = |x: f64, y: f64| (0.0..W).contains(&x) && (TOP..H).contains(&y) && !covered(x, y);
        if !usable(x, y) {
            if let Some([l, t, r, b]) = Self::floats::<4>(card, "rect") {
                let grid = [0.5, 0.25, 0.75, 0.1, 0.9]
                    .into_iter()
                    .flat_map(|fy| [0.5, 0.25, 0.75, 0.1, 0.9].map(|fx| (l + (r - l) * fx, t + (b - t) * fy)));
                // The card's visible part first: a point of its rect clamped to the canvas.
                let visible = (l.max(0.0), t.max(TOP), r.min(W - 1.0), b.min(H - 1.0));
                let inside = [0.5, 0.25, 0.75, 0.1, 0.9].into_iter().flat_map(|fy| {
                    [0.5, 0.25, 0.75, 0.1, 0.9]
                        .map(|fx| (visible.0 + (visible.2 - visible.0) * fx, visible.1 + (visible.3 - visible.1) * fy))
                });
                if let Some((x, y)) = inside.chain(grid).find(|&(x, y)| usable(x, y)) {
                    return Some(self.pt(id, x, y));
                }
            }
        }
        Some(self.pt(id, x, y))
    }

    /// 3 points inside the card's top-left corner (`lt(id)`), clear of anything drawn at the center.
    pub fn lt(&self, id: &str) -> Option<String> {
        let [left, top, _, _] = Self::floats::<4>(self.card(id)?, "rect")?;
        Some(self.pt(id, left + 3.0, top + 3.0))
    }

    /// `"x0 y0 x1 y1"`: the tab cards' bounding box grown by 20, clamped to the canvas, or `""` with no tab
    /// (`bbox`).
    pub fn bbox(&self) -> String {
        let rects: Vec<[f64; 4]> =
            self.tabs().iter().filter_map(|id| Self::floats::<4>(self.card(id)?, "rect")).collect();
        if rects.is_empty() {
            return String::new();
        }
        let min = |i: usize| rects.iter().map(|r| r[i]).fold(f64::INFINITY, f64::min);
        let max = |i: usize| rects.iter().map(|r| r[i]).fold(f64::NEG_INFINITY, f64::max);
        format!(
            "{} {} {} {}",
            fmt0((min(0) - 20.0).max(0.0)),
            fmt0((min(1) - 20.0).max(TOP)),
            fmt0((max(2) + 20.0).min(W - 1.0)),
            fmt0((max(3) + 20.0).min(H - 1.0)),
        )
    }

    /// The window's size in points (`window`), when the export has one.
    pub fn window(&self) -> Option<[f64; 2]> {
        let size = self.0["window"].as_array()?;
        Some([size.first()?.as_f64()?, size.get(1)?.as_f64()?])
    }

    /// The app's scale, `native.ppp` (egui points to window pixels), 1 when the export has none.
    pub fn ppp(&self) -> f64 {
        self.native()["ppp"].as_f64().unwrap_or(1.0)
    }

    /// `panes`, the tabs on screen in Tab view and their rectangles, in the layout's order.
    pub fn panes(&self) -> Vec<Pane> {
        let pane = |v: &Value| {
            let rect = v["rect"].as_array()?.iter().map(Value::as_i64).collect::<Option<Vec<_>>>()?;
            Some(Pane { id: v["id"].as_str()?.to_owned(), rect: rect.try_into().ok()? })
        };
        self.0["panes"].as_array().into_iter().flatten().filter_map(pane).collect()
    }

    /// `focused`, the focused tab's id; `""` with no focused tab.
    pub fn focused_id(&self) -> &str {
        self.0["focused"].as_str().unwrap_or("")
    }

    /// `focused_url`, `""` when null (the python's `s["focused_url"] or ""`).
    pub fn focused_url(&self) -> &str {
        self.0["focused_url"].as_str().unwrap_or("")
    }

    /// The focused tab's page cursor as a css name (`page_cursor`), `None` when no tab is focused.
    pub fn page_cursor(&self) -> Option<&str> {
        self.0["page_cursor"].as_str()
    }

    /// `native`, the lifted host window and who holds the keyboard (`native_host`).
    pub fn native(&self) -> &Value {
        &self.0["native"]
    }

    /// The shown page ask (`page_ask`: `{tab, kind, message}`, a list's `items` and `row`), `None` when none is shown.
    pub fn page_ask(&self) -> Option<&Value> {
        self.0.get("page_ask").filter(|a| !a.is_null())
    }

    /// `opened`: what the app recorded instead of opening in another program (`pdf:<path>`, `link:<url>`), oldest
    /// first.
    pub fn opened(&self) -> Vec<&str> {
        self.0["opened"].as_array().map_or(vec![], |a| a.iter().filter_map(Value::as_str).collect())
    }

    /// Whether a tab's trail has its cursor on the focused url: a Back or Forward has arrived, not only been sent (the
    /// tab's url changes when a plain move is sent).
    pub fn trail_at_focus(&self) -> bool {
        let url = self.focused_url();
        self.0["trail"].as_object().is_some_and(|t| t.values().any(|e| e["url"].as_str() == Some(url)))
    }

    /// Whether card `id` is a tab whose engine reports a load under way.
    pub fn loading(&self, id: &str) -> bool {
        self.card(id).is_some_and(|c| c["loading"] == true)
    }

    /// The bottom-left toast's text, if one is showing.
    pub fn toast(&self) -> Option<&str> {
        self.0["toast"].as_str()
    }

    /// Whether a tooltip is up (`popups`, in egui's Tooltip layer).
    pub fn tooltip_showing(&self) -> bool {
        self.0["popups"].as_array().is_some_and(|list| list.iter().any(|p| p["order"] == "Tooltip"))
    }

    /// The `download` object (url, path, bytes, total, completed, failed, failure) of each download card fetched from
    /// `url`, in draw order.
    pub fn downloads_from(&self, url: &str) -> Vec<&Value> {
        self.all_cards().iter().filter_map(|c| c.get("download").filter(|d| d["url"] == url)).collect()
    }

    /// Whether the Tab view (one page full screen) is showing rather than the Graph.
    pub fn tab_view(&self) -> bool {
        self.0["tab_view"].as_bool().unwrap_or(false)
    }

    /// The Graph view level's group id, or `None` at the top.
    pub fn current_group(&self) -> Option<&str> {
        self.0["current_group"].as_str()
    }
}

#[cfg(test)]
mod tests;
