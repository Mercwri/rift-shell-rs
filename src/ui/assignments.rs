//! The assignments view: where owned cards physically are. Storage boxes
//! (deck boxes, binders, any container) on the left, with an "Unassigned"
//! row for copies in no box; the selected one's cards on the right.
//!
//! Boxes draw from the collection: every box together holds no more copies
//! of a printing than are owned. A box can name the deck it holds; it then
//! shows what the deck still needs from it, and `F` fills it from the
//! copies free.

use std::cell::Cell;
use std::collections::HashMap;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use crate::models::{
    Card, CardFilter, CardQuery, Deck, Delta, SortField, StorageBox, boxed_totals, fill_plan,
    free_copies,
};
use crate::store::SharedStore;
use crate::ui::deckview::domain_dots;
use crate::ui::keys::{Key, assignments as keys, nav};
use crate::ui::library::filter::{FilterPicker, Picked};
use crate::ui::library::filter_crumbs;
use crate::ui::msg::{AssignmentsData, Cmd, Msg, PromptKind, err_string};
use crate::ui::session::Added;
use crate::ui::text::{fit, pad_left, width};
use crate::ui::theme;
use crate::ui::widgets::{
    cursor_line, end_of_buffer, line_number, render_lines, scroll, vsep, winbar,
};

/// Which window has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Boxes,
    Cards,
}

pub struct Model {
    store: SharedStore,
    /// Every printing, by set and code.
    cards: Vec<Card>,
    /// Copies owned, by printing code.
    owned: HashMap<String, i32>,
    boxes: Vec<StorageBox>,
    /// Every deck, for boxes' links.
    decks: Vec<Deck>,
    sets: Vec<crate::models::CardSet>,
    /// Copies in any box, by printing code.
    boxed: HashMap<String, i32>,

    focus: Focus,
    /// 0 is "Unassigned"; `i + 1` is `boxes[i]`.
    box_cursor: usize,
    box_offset: Cell<usize>,

    /// What this session has added to the collection: filling a box with
    /// cards not owned yet owns them.
    added: Added,
    /// Every owned printing, not just the selected box's.
    show_owned: bool,
    /// Only the linked deck's cards the box is still short of.
    short_only: bool,
    search: String,
    search_saved: Option<String>,
    filter: CardFilter,
    picker: Option<FilterPicker>,

    /// Indices into `cards` of the rows shown.
    rows: Vec<usize>,
    cursor: usize,
    offset: Cell<usize>,
    height: Cell<usize>,

    loaded: bool,
    err: Option<String>,
}

impl Model {
    pub fn new(store: SharedStore, added: Added) -> Self {
        Self {
            store,
            added,
            cards: Vec::new(),
            owned: HashMap::new(),
            boxes: Vec::new(),
            decks: Vec::new(),
            sets: Vec::new(),
            boxed: HashMap::new(),
            focus: Focus::Boxes,
            box_cursor: 0,
            box_offset: Cell::new(0),
            show_owned: false,
            short_only: false,
            search: String::new(),
            search_saved: None,
            filter: CardFilter::default(),
            picker: None,
            rows: Vec::new(),
            cursor: 0,
            offset: Cell::new(0),
            height: Cell::new(0),
            loaded: false,
            err: None,
        }
    }

    /// Loads the cards, the collection, the boxes and the decks.
    pub fn load(&self) -> Cmd {
        let store = self.store.clone();
        Cmd::task(move || {
            let store = store.lock();
            let query = CardQuery {
                filter: CardFilter {
                    all_printings: true,
                    ..Default::default()
                },
                sort_by: SortField::Code,
                ..Default::default()
            };
            let result = (|| {
                Ok(AssignmentsData {
                    cards: store.query_cards(&query)?,
                    owned: store.get_collection()?,
                    boxes: store.list_boxes()?,
                    decks: store.list_decks()?,
                    sets: store.get_all_sets()?,
                })
            })();
            Msg::AssignmentsLoaded(result.map_err(err_string))
        })
    }

    pub fn update(&mut self, msg: Msg) -> Cmd {
        match msg {
            Msg::AssignmentsLoaded(Err(e)) => {
                self.loaded = true;
                self.err = Some(e);
                Cmd::None
            }
            Msg::AssignmentsLoaded(Ok(data)) => {
                self.loaded = true;
                self.err = None;
                // Stay on the same box when boxes come and go around it.
                let selected = self.selected_box().map(|b| b.id.clone());
                self.cards = data.cards;
                self.owned = data.owned;
                self.boxes = data.boxes;
                self.decks = data.decks;
                self.sets = data.sets;
                self.boxed = boxed_totals(&self.boxes);
                self.box_cursor = match selected {
                    Some(id) => self
                        .boxes
                        .iter()
                        .position(|b| b.id == id)
                        .map_or(self.box_cursor.min(self.boxes.len()), |i| i + 1),
                    None => self.box_cursor.min(self.boxes.len()),
                };
                self.refresh();
                Cmd::None
            }
            Msg::BoxesChanged(result) => {
                let note = match result {
                    Ok(note) => Cmd::echo(note),
                    Err(e) => Cmd::error(e),
                };
                Cmd::batch([note, self.load()])
            }
            _ => Cmd::None,
        }
    }

    /// Whether the filter picker is open, taking every key.
    pub fn capturing(&self) -> bool {
        self.picker.is_some()
    }

    pub fn focus(&self) -> Focus {
        self.focus
    }

    /// (cursor, first visible line, window height, line count), for the
    /// statusline ruler.
    pub fn ruler(&self) -> (usize, usize, usize, usize) {
        match self.focus {
            Focus::Boxes => (
                self.box_cursor,
                self.box_offset.get(),
                self.height.get(),
                self.boxes.len() + 1,
            ),
            Focus::Cards => (
                self.cursor,
                self.offset.get(),
                self.height.get(),
                self.rows.len(),
            ),
        }
    }

    /// The statusline's description of what's listed.
    pub fn crumbs(&self) -> Vec<String> {
        let mut c = vec![match self.selected_box() {
            Some(b) => b.name.clone(),
            None => "unassigned".into(),
        }];
        if self.show_owned {
            c.push("owned".into());
        }
        if self.short_only {
            c.push("short for deck".into());
        }
        c.extend(filter_crumbs(&self.filter));
        if !self.search.is_empty() {
            c.push(format!("/{}", self.search));
        }
        c
    }

    /// The selected box; `None` on "Unassigned".
    pub fn selected_box(&self) -> Option<&StorageBox> {
        self.box_cursor
            .checked_sub(1)
            .and_then(|i| self.boxes.get(i))
    }

    /// How to get a box selected, for when an action needs one.
    pub fn pick_box_hint(&self, action: &str) -> String {
        if self.boxes.is_empty() {
            format!("No boxes yet: n makes one, then {action}")
        } else {
            format!("Pick a box to {action}: ] (or h, then j/k) selects one")
        }
    }

    /// Selects box `i` (0 is "Unassigned").
    fn select_box(&mut self, i: usize) {
        let i = i.min(self.boxes.len());
        if i == self.box_cursor {
            return;
        }
        self.box_cursor = i;
        self.cursor = 0;
        self.offset.set(0);
        if self.selected_box().and_then(|b| self.deck_of(b)).is_none() {
            self.short_only = false;
        }
        self.refresh();
    }

    fn deck_of(&self, b: &StorageBox) -> Option<&Deck> {
        if b.deck_id.is_empty() {
            return None;
        }
        self.decks.iter().find(|d| d.id == b.deck_id)
    }

    // ── Search and filters ──────────────────────────────────────────────────

    pub fn search_preview(&mut self, text: &str) -> Cmd {
        if self.search_saved.is_none() {
            self.search_saved = Some(self.search.clone());
        }
        self.search = text.trim().to_string();
        self.cursor = 0;
        self.focus = Focus::Cards;
        self.refresh();
        Cmd::None
    }

    pub fn search_commit(&mut self, text: &str) -> Cmd {
        self.search_saved = None;
        self.search = text.trim().to_string();
        self.focus = Focus::Cards;
        self.refresh();
        Cmd::None
    }

    pub fn search_cancel(&mut self) -> Cmd {
        if let Some(saved) = self.search_saved.take() {
            self.search = saved;
            self.refresh();
        }
        Cmd::None
    }

    pub fn open_filter_picker(&mut self) -> Cmd {
        self.picker = Some(FilterPicker::new(&self.filter, self.sets.clone()));
        Cmd::None
    }

    pub fn clear_filters(&mut self) -> Cmd {
        self.filter = CardFilter::default();
        self.cursor = 0;
        self.refresh();
        Cmd::None
    }

    // ── Box changes ─────────────────────────────────────────────────────────

    /// Runs a change to the boxes in the background, then reloads.
    fn change(
        &self,
        f: impl FnOnce(&mut crate::store::Store) -> anyhow::Result<String> + Send + 'static,
    ) -> Cmd {
        let store = self.store.clone();
        Cmd::task(move || Msg::BoxesChanged(f(&mut store.lock()).map_err(err_string)))
    }

    pub fn create_box(&mut self, name: String) -> Cmd {
        // Select the new box once it loads.
        self.box_cursor = self.boxes.len() + 1;
        self.focus = Focus::Boxes;
        self.change(move |s| {
            let b = s.create_box(&name)?;
            Ok(format!("Created box \"{}\"", b.name))
        })
    }

    pub fn rename_box(&self, id: String, name: String) -> Cmd {
        self.change(move |s| {
            s.rename_box(&id, &name)?;
            Ok(format!("Renamed to \"{}\"", name.trim()))
        })
    }

    pub fn delete_box(&self, id: String) -> Cmd {
        let name = self
            .boxes
            .iter()
            .find(|b| b.id == id)
            .map(|b| b.name.clone())
            .unwrap_or_default();
        self.change(move |s| {
            s.delete_box(&id)?;
            Ok(format!("Deleted \"{name}\"; its cards are unassigned"))
        })
    }

    /// Links the selected box to `deck` (`None` unlinks it).
    pub fn link(&self, deck: Option<&Deck>) -> Cmd {
        let Some(b) = self.selected_box() else {
            return Cmd::error(self.pick_box_hint("link"));
        };
        let (id, name) = (b.id.clone(), b.name.clone());
        let (deck_id, note) = match deck {
            Some(d) => (d.id.clone(), format!("\"{name}\" holds \"{}\"", d.name)),
            None => (String::new(), format!("\"{name}\" holds no deck")),
        };
        self.change(move |s| {
            s.link_box(&id, &deck_id)?;
            Ok(note)
        })
    }

    /// Moves free copies into the selected box until it holds its deck.
    fn fill(&mut self) -> Cmd {
        let Some(b) = self.selected_box() else {
            return Cmd::error(self.pick_box_hint("fill"));
        };
        let Some(deck) = self.deck_of(b) else {
            return Cmd::error("This box holds no deck: :link {deck} (or L) names one");
        };
        let (id, box_name) = (b.id.clone(), b.name.clone());
        let plan = {
            let names = self.names();
            let free = free_copies(&self.owned, &self.boxed);
            fill_plan(deck, &b.cards, &free, name_of_map(&names))
        };
        if plan.is_empty() {
            let short = self.delta().map_or(0, |d| d.short());
            return if short == 0 {
                Cmd::echo(format!("\"{box_name}\" already holds the whole deck"))
            } else {
                Cmd::warn(format!(
                    "No free copies of the {short} cards still missing: get them, or take them out of other boxes"
                ))
            };
        }
        let moved: i32 = plan.iter().map(|(_, n)| n).sum();
        if let Err(e) = self.store.lock().add_to_box(&id, &plan) {
            return Cmd::batch([Cmd::error(format!("Couldn't fill: {e:#}")), self.load()]);
        }
        if let Some(b) = self.boxes.iter_mut().find(|b| b.id == id) {
            for (code, n) in &plan {
                *b.cards.entry(code.clone()).or_default() += n;
            }
        }
        self.boxed = boxed_totals(&self.boxes);
        self.refresh();
        let short = self.delta().map_or(0, |d| d.short());
        let rest = if short == 0 {
            "it holds the whole deck".to_string()
        } else {
            format!("{short} still missing (not owned, or in other boxes)")
        };
        Cmd::echo(format!("Moved {moved} cards into \"{box_name}\": {rest}"))
    }

    /// Puts `delta` more copies of the selected card in the selected box
    /// (negative takes them out). A card not in the collection at all is
    /// counted owned as it goes in: it's in hand to be boxed. Saved here
    /// rather than in the background so quick changes land in order.
    fn move_cards(&mut self, delta: i32) -> Cmd {
        let Some(card) = self.selected_card().cloned() else {
            return if delta > 0 {
                Cmd::error("No card selected: / finds one to put in")
            } else {
                Cmd::None
            };
        };
        let Some(b) = self.selected_box() else {
            return Cmd::error(self.pick_box_hint("put cards in"));
        };
        let code = card.public_code.clone();
        let have = b.count(&code);
        let owned = self.owned_count(&code);
        let id = b.id.clone();
        let box_name = b.name.clone();
        // Not owned yet: own the copies going in.
        let newly_owned = if delta > 0 && owned == 0 { delta } else { 0 };
        let free = owned + newly_owned - self.boxed_count(&code);
        let want = (have + delta).clamp(0, have + free.max(0));
        if want == have {
            return if delta > 0 {
                Cmd::error(format!(
                    "No free copies of {}: own {owned}, all in {}",
                    card.display_name,
                    self.boxes_holding(&code)
                ))
            } else {
                Cmd::None
            };
        }
        let saved = {
            let mut store = self.store.lock();
            let owned_saved = if newly_owned > 0 {
                store.set_owned(&code, newly_owned)
            } else {
                Ok(())
            };
            owned_saved.and_then(|()| store.set_boxed(&id, &code, want))
        };
        if let Err(e) = saved {
            return Cmd::batch([Cmd::error(format!("{e:#}")), self.load()]);
        }
        if newly_owned > 0 {
            self.owned.insert(code.clone(), newly_owned);
            self.added.record(&code, newly_owned);
        }
        if let Some(b) = self.boxes.iter_mut().find(|b| b.id == id) {
            if want > 0 {
                b.cards.insert(code.clone(), want);
            } else {
                b.cards.remove(&code);
            }
        }
        self.boxed = boxed_totals(&self.boxes);
        self.refresh_keeping(&code);
        let note = if newly_owned > 0 {
            format!(" (now own {newly_owned}, counted in the collection)")
        } else {
            String::new()
        };
        Cmd::echo(format!(
            "{want}× {} in \"{box_name}\"{note}",
            card.display_name
        ))
    }

    /// The names of the boxes holding `code`, for messages.
    fn boxes_holding(&self, code: &str) -> String {
        let names: Vec<String> = self
            .boxes
            .iter()
            .filter(|b| b.count(code) > 0)
            .map(|b| format!("\"{}\"", b.name))
            .collect();
        match names.len() {
            0 => "boxes".into(),
            _ => names.join(", "),
        }
    }

    // ── Keys ────────────────────────────────────────────────────────────────

    pub fn handle_key(&mut self, key: &Key) -> Cmd {
        if let Some(picker) = &mut self.picker {
            match picker.handle_key(key) {
                Picked::None => {}
                Picked::Close => self.picker = None,
                Picked::Apply(f) => {
                    self.picker = None;
                    self.filter = *f;
                    self.cursor = 0;
                    self.focus = Focus::Cards;
                    self.refresh();
                }
            }
            return Cmd::None;
        }

        if key.is(&keys::FOCUS_BOXES) {
            self.focus = Focus::Boxes;
            return Cmd::None;
        }
        if key.is(&keys::FOCUS_CARDS) || (key.is(&keys::OPEN) && self.focus == Focus::Boxes) {
            self.focus = Focus::Cards;
            return Cmd::None;
        }
        if key.is(&keys::FOCUS_SWAP) {
            self.focus = match self.focus {
                Focus::Boxes => Focus::Cards,
                Focus::Cards => Focus::Boxes,
            };
            return Cmd::None;
        }
        if key.is(&keys::PREV_BOX) || key.is(&keys::NEXT_BOX) {
            let n = key.times();
            let i = if key.is(&keys::NEXT_BOX) {
                self.box_cursor + n
            } else {
                self.box_cursor.saturating_sub(n)
            };
            self.select_box(i);
            return Cmd::None;
        }
        if let Some(cmd) = self.handle_motion(key) {
            return cmd;
        }

        if key.is(&keys::NEW) {
            return Cmd::prompt("New box", "", PromptKind::NewBox);
        }
        if key.is(&keys::FILL) {
            return self.fill();
        }
        if key.is(&keys::FILTER) {
            return self.open_filter_picker();
        }
        if key.is(&keys::CLEAR_FILTERS) {
            return Cmd::batch([self.clear_filters(), Cmd::echo("Filters cleared")]);
        }
        if key.is(&keys::OWNED) {
            self.show_owned = !self.show_owned;
            self.cursor = 0;
            // The cards listed are the ones to act on.
            self.focus = Focus::Cards;
            self.refresh();
            return Cmd::echo(match (self.show_owned, self.selected_box().is_some()) {
                (true, _) => "Showing every card owned",
                (false, true) => "Showing the box's cards",
                (false, false) => "Showing cards in no box",
            });
        }
        if key.is(&keys::SHORT_ONLY) {
            if self.selected_box().and_then(|b| self.deck_of(b)).is_none() {
                return Cmd::error("This box holds no deck: :link {deck} (or L) names one");
            }
            self.short_only = !self.short_only;
            self.cursor = 0;
            self.focus = Focus::Cards;
            self.refresh();
            return Cmd::echo(if self.short_only {
                "Showing the deck's cards still missing from the box"
            } else {
                "Showing the box's cards"
            });
        }
        if key.is(&keys::CLEAR_SEARCH) && !self.search.is_empty() {
            self.search.clear();
            self.refresh();
            return Cmd::None;
        }

        match self.focus {
            // a in the box list puts the card under the card cursor in,
            // rather than doing nothing. (x there deletes the box.)
            Focus::Boxes if key.is(&keys::PUT) => {
                self.focus = Focus::Cards;
                self.move_cards(key.times() as i32)
            }
            Focus::Boxes => {
                let Some(b) = self.selected_box() else {
                    if key.is(&keys::RENAME) || key.is(&keys::DELETE) {
                        return Cmd::error(self.pick_box_hint("change"));
                    }
                    return Cmd::None;
                };
                if key.is(&keys::RENAME) {
                    return Cmd::prompt(
                        "Rename box",
                        b.name.clone(),
                        PromptKind::RenameBox { id: b.id.clone() },
                    );
                }
                if key.is(&keys::DELETE) {
                    let note = match b.total() {
                        0 => String::new(),
                        n => format!(" ({n} cards become unassigned)"),
                    };
                    return Cmd::prompt(
                        format!("Delete box \"{}\"{note}?", b.name),
                        "",
                        PromptKind::ConfirmDeleteBox { id: b.id.clone() },
                    );
                }
                Cmd::None
            }
            Focus::Cards => {
                let n = key.times() as i32;
                if key.is(&keys::PUT) {
                    return self.move_cards(n);
                }
                if key.is(&keys::TAKE) {
                    return self.move_cards(-n);
                }
                Cmd::None
            }
        }
    }

    fn handle_motion(&mut self, key: &Key) -> Option<Cmd> {
        let len = match self.focus {
            Focus::Boxes => self.boxes.len() + 1,
            Focus::Cards => self.rows.len(),
        };
        if len == 0 {
            return None;
        }
        let last = len - 1;
        let height = self.height.get();
        let half = (height / 2).max(1);
        let page = height.saturating_sub(2).max(1);
        let n = key.times();
        let (cur, offset) = match self.focus {
            Focus::Boxes => (self.box_cursor, &self.box_offset),
            Focus::Cards => (self.cursor, &self.offset),
        };
        let next = if key.is(&nav::UP) {
            cur.saturating_sub(n)
        } else if key.is(&nav::DOWN) {
            (cur + n).min(last)
        } else if key.is(&nav::TOP) {
            key.count.map_or(0, |c| c.saturating_sub(1).min(last))
        } else if key.is(&nav::BOTTOM) {
            key.count.map_or(last, |c| c.saturating_sub(1).min(last))
        } else if key.is(&nav::HALF_DOWN) {
            offset.set(offset.get() + half);
            (cur + half).min(last)
        } else if key.is(&nav::HALF_UP) {
            offset.set(offset.get().saturating_sub(half));
            cur.saturating_sub(half)
        } else if key.is(&nav::PAGE_DOWN) {
            offset.set(offset.get() + page);
            (cur + page).min(last)
        } else if key.is(&nav::PAGE_UP) {
            offset.set(offset.get().saturating_sub(page));
            cur.saturating_sub(page)
        } else {
            return None;
        };
        match self.focus {
            Focus::Boxes => self.select_box(next),
            Focus::Cards => self.cursor = next,
        }
        Some(Cmd::None)
    }

    // ── State ───────────────────────────────────────────────────────────────

    fn selected_card(&self) -> Option<&Card> {
        self.rows.get(self.cursor).map(|&i| &self.cards[i])
    }

    fn owned_count(&self, code: &str) -> i32 {
        self.owned.get(code).copied().unwrap_or(0)
    }

    fn boxed_count(&self, code: &str) -> i32 {
        self.boxed.get(code).copied().unwrap_or(0)
    }

    fn free_count(&self, code: &str) -> i32 {
        (self.owned_count(code) - self.boxed_count(code)).max(0)
    }

    /// Card names by printing code.
    fn names(&self) -> HashMap<&str, &str> {
        self.cards
            .iter()
            .map(|c| (c.public_code.as_str(), c.display_name.as_str()))
            .collect()
    }

    /// What the selected box's deck still needs from it.
    fn delta(&self) -> Option<Delta> {
        let b = self.selected_box()?;
        let deck = self.deck_of(b)?;
        let names = self.names();
        Some(Delta::new(deck, &b.cards, name_of_map(&names)))
    }

    fn refresh_keeping(&mut self, code: &str) {
        self.refresh();
        if let Some(i) = self
            .rows
            .iter()
            .position(|&i| self.cards[i].public_code == code)
        {
            self.cursor = i;
        }
    }

    /// Recomputes the rows shown.
    fn refresh(&mut self) {
        let delta = self.delta();
        let search = self.search.to_lowercase();
        let b = self.selected_box();
        self.rows = self
            .cards
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                let code = c.public_code.as_str();
                if self.short_only {
                    // Owned printings of the cards the deck still needs.
                    return self.owned_count(code) > 0
                        && delta
                            .as_ref()
                            .and_then(|d| d.get(&c.display_name))
                            .is_some_and(|n| n.short() > 0);
                }
                // A search looks through every card, to find ones to put in.
                if !search.is_empty() {
                    return true;
                }
                match (self.show_owned, b) {
                    (true, _) => self.owned_count(code) > 0,
                    (false, Some(b)) => b.count(code) > 0,
                    (false, None) => self.free_count(code) > 0,
                }
            })
            .filter(|(_, c)| self.filter.picks(c))
            .filter(|(_, c)| {
                search.is_empty()
                    || c.display_name.to_lowercase().contains(&search)
                    || c.public_code.to_lowercase().contains(&search)
            })
            .map(|(i, _)| i)
            .collect();
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
    }

    // ── View ────────────────────────────────────────────────────────────────

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        if area.height == 0 {
            return;
        }
        let list_w = (area.width * 30 / 100).clamp(24.min(area.width), 40);
        let list = Rect {
            width: list_w,
            ..area
        };
        let right = Rect {
            x: area.x + list_w + 1,
            width: area.width.saturating_sub(list_w + 1),
            ..area
        };
        self.render_boxes(frame, list);
        vsep(frame, area.x + list_w, area.y, area.height);
        self.render_cards(frame, right);
        if let Some(picker) = &self.picker {
            picker.render(frame, area);
        }
    }

    fn render_boxes(&self, frame: &mut Frame, area: Rect) {
        let focused = self.focus == Focus::Boxes;
        winbar(
            frame,
            area,
            vec![Span::raw(" Boxes")],
            vec![Span::styled(
                format!("{} ", self.boxes.len()),
                theme::NUMBER,
            )],
            focused,
        );
        let body = Rect {
            y: area.y + 1,
            height: area.height.saturating_sub(1),
            ..area
        };
        let h = body.height as usize;
        let w = body.width as usize;
        if let Some(err) = &self.err {
            let line = Line::styled(format!(" Error: {err}"), theme::MSG_ERROR);
            render_lines(frame, body, vec![line], theme::NORMAL);
            return;
        }
        let len = self.boxes.len() + 1;
        let offset = scroll(self.box_offset.get(), self.box_cursor, h, len);
        self.box_offset.set(offset);
        let free: i32 = self.owned.keys().map(|c| self.free_count(c)).sum();
        let count_w = 5;
        let mut lines: Vec<Line<'static>> = (0..len)
            .skip(offset)
            .take(h)
            .map(|i| {
                let (name, count, deck) = match i.checked_sub(1).map(|j| &self.boxes[j]) {
                    None => ("Unassigned".to_string(), free, None),
                    Some(b) => {
                        let deck = match (b.deck_id.is_empty(), self.deck_of(b)) {
                            (true, _) => None,
                            (false, Some(d)) => Some(d.name.clone()),
                            (false, None) => Some("(deleted deck)".into()),
                        };
                        (b.name.clone(), b.total(), deck)
                    }
                };
                let name_style = if i == 0 {
                    theme::COMMENT_STYLE.add_modifier(Modifier::ITALIC)
                } else {
                    theme::VARIABLE.add_modifier(Modifier::BOLD)
                };
                // The name, then the deck it holds in up to half the room.
                let room = w.saturating_sub(count_w + 1);
                let deck = deck.map(|d| format!(" → {d}")).unwrap_or_default();
                let name_w = width(&name).min(room - width(&deck).min(room / 2));
                // The selected box is marked even while the cards have focus.
                let selected = i == self.box_cursor;
                let line = Line::from(vec![
                    if selected {
                        Span::styled("▶", theme::FUNCTION.add_modifier(Modifier::BOLD))
                    } else {
                        Span::raw(" ")
                    },
                    Span::styled(fit(&name, name_w), name_style),
                    Span::styled(fit(&deck, room - name_w), theme::FUNCTION),
                    Span::styled(pad_left(&count.to_string(), count_w), theme::NUMBER),
                ]);
                if selected && focused {
                    cursor_line(line, w)
                } else {
                    line
                }
            })
            .collect();
        if self.loaded && self.boxes.is_empty() && h > 2 {
            lines.push(Line::default());
            lines.push(Line::styled(" n: new box", theme::COMMENT_STYLE));
        }
        end_of_buffer(&mut lines, h);
        render_lines(frame, body, lines, theme::NORMAL);
    }

    fn render_cards(&self, frame: &mut Frame, area: Rect) {
        let focused = self.focus == Focus::Cards;
        let w = area.width as usize;
        let delta = self.delta();
        let cols = Cols::new(w, self.rows.len(), delta.is_some());
        let b = self.selected_box();

        let mut header = vec![
            Span::raw(" ".repeat(cols.num + 1)),
            Span::raw(pad_left(if b.is_some() { "Box" } else { "" }, NUM_W)),
            Span::raw(pad_left("Free", NUM_W + 1)),
            Span::raw(pad_left("Own", NUM_W + 1)),
            Span::raw(" "),
            Span::raw(fit("Code", CODE_W + 1)),
            Span::raw(fit("Name", cols.name)),
            Span::raw(" ".repeat(DOMAIN_W)),
            Span::raw(pad_left("R", RARITY_W)),
        ];
        if cols.deck {
            header.push(Span::raw(pad_left("Deck", NUM_W + 2)));
            header.push(Span::raw(pad_left("Short", SHORT_W)));
        }
        let right = match b {
            Some(b) => vec![
                Span::styled(b.total().to_string(), theme::NUMBER),
                Span::raw(" in box "),
            ],
            None => Vec::new(),
        };
        winbar(frame, area, header, right, focused);

        let footer_h = 1;
        let body = Rect {
            y: area.y + 1,
            height: area.height.saturating_sub(1 + footer_h),
            ..area
        };
        let h = body.height as usize;
        self.height.set(h);

        let message = if !self.loaded {
            Some(" Loading…".to_string())
        } else if self.cards.is_empty() {
            Some(" No cards yet. Load them with :importcards".to_string())
        } else if self.owned.is_empty() && self.search.is_empty() && b.is_some() {
            Some(" Nothing owned yet: / finds a card to put in (a), or count them in the Collection ($)".to_string())
        } else if self.owned.is_empty() && self.search.is_empty() {
            Some(" Nothing owned yet: count your cards in the Collection ($)".to_string())
        } else if self.rows.is_empty() {
            Some(match (b, self.show_owned || self.short_only) {
                _ if !self.search.is_empty() && !self.short_only => {
                    format!(" No card matches \"{}\"", self.search)
                }
                (Some(_), false) => {
                    " Empty box. / finds a card to put in (a), o lists owned cards, F fills it from its deck".into()
                }
                (None, false) => " Every owned card is in a box".into(),
                (_, true) if self.short_only => {
                    " Nothing to move in: the box holds every deck card owned".into()
                }
                _ => " No cards match".into(),
            })
        } else {
            None
        };
        if let Some(msg) = message {
            render_lines(
                frame,
                body,
                vec![Line::styled(msg, theme::COMMENT_STYLE)],
                theme::NORMAL,
            );
        } else {
            let offset = scroll(self.offset.get(), self.cursor, h, self.rows.len());
            self.offset.set(offset);
            let mut lines: Vec<Line<'static>> = self
                .rows
                .iter()
                .enumerate()
                .skip(offset)
                .take(h)
                .map(|(i, &ci)| {
                    let line = self.row(&self.cards[ci], &cols, i, delta.as_ref(), focused);
                    if focused && i == self.cursor {
                        cursor_line(line, w)
                    } else {
                        line
                    }
                })
                .collect();
            end_of_buffer(&mut lines, h);
            render_lines(frame, body, lines, theme::NORMAL);
        }

        let foot = Rect {
            y: area.y + area.height.saturating_sub(1),
            height: 1,
            ..area
        };
        render_lines(
            frame,
            foot,
            vec![self.summary(delta.as_ref())],
            theme::NORMAL,
        );
    }

    /// The selected box (or the unassigned cards) in a line.
    fn summary(&self, delta: Option<&Delta>) -> Line<'static> {
        let Some(b) = self.selected_box() else {
            let free: i32 = self.owned.keys().map(|c| self.free_count(c)).sum();
            let owned: i32 = self.owned.values().sum();
            return Line::from(vec![
                Span::styled(" Unassigned ", theme::VARIABLE.add_modifier(Modifier::BOLD)),
                Span::styled(free.to_string(), theme::NUMBER),
                Span::styled(" of ", theme::LABEL),
                Span::styled(owned.to_string(), theme::NUMBER),
                Span::styled(" copies owned are in no box", theme::LABEL),
                Span::styled("  ]", theme::FUNCTION),
                Span::styled(
                    if self.boxes.is_empty() {
                        " picks a box (n makes one)"
                    } else {
                        " picks a box"
                    },
                    theme::COMMENT_STYLE,
                ),
            ]);
        };
        let mut spans = vec![Span::styled(
            format!(" {} ", b.name),
            theme::VARIABLE.add_modifier(Modifier::BOLD),
        )];
        match (self.deck_of(b), delta) {
            (Some(deck), Some(delta)) => {
                let needed = delta.needed();
                let short = delta.short();
                spans.push(Span::styled(format!("holds {}: ", deck.name), theme::LABEL));
                spans.push(Span::styled((needed - short).to_string(), theme::NUMBER));
                spans.push(Span::styled(" of ", theme::LABEL));
                spans.push(Span::styled(needed.to_string(), theme::NUMBER));
                spans.push(Span::styled(" cards", theme::LABEL));
                if short == 0 {
                    spans.push(Span::styled("  ✓ all of them", theme::DIAG_OK));
                } else {
                    spans.push(Span::styled(", ", theme::LABEL));
                    spans.push(Span::styled(
                        format!("{short} missing"),
                        theme::DIAG_ERROR.add_modifier(Modifier::BOLD),
                    ));
                    spans.push(Span::styled("  F", theme::FUNCTION));
                    spans.push(Span::styled(
                        " fills from free copies",
                        theme::COMMENT_STYLE,
                    ));
                }
            }
            _ => {
                spans.push(Span::styled(b.total().to_string(), theme::NUMBER));
                spans.push(Span::styled(
                    format!(" cards, {} printings", b.cards.len()),
                    theme::LABEL,
                ));
                spans.push(Span::styled("  L", theme::FUNCTION));
                spans.push(Span::styled(" links a deck", theme::COMMENT_STYLE));
            }
        }
        Line::from(spans)
    }

    fn row(
        &self,
        card: &Card,
        cols: &Cols,
        i: usize,
        delta: Option<&Delta>,
        focused: bool,
    ) -> Line<'static> {
        let code = card.public_code.as_str();
        let count = |n: i32, w: usize, style| {
            if n > 0 {
                Span::styled(pad_left(&n.to_string(), w), style)
            } else {
                Span::styled(pad_left("·", w), theme::NON_TEXT)
            }
        };
        let mut spans = vec![
            line_number(i, self.cursor, cols.num - 1, focused),
            Span::raw(" "),
        ];
        spans.push(match self.selected_box() {
            Some(b) => count(
                b.count(code),
                NUM_W,
                theme::DIAG_OK.add_modifier(Modifier::BOLD),
            ),
            None => Span::raw(" ".repeat(NUM_W)),
        });
        spans.push(count(self.free_count(code), NUM_W + 1, theme::NUMBER));
        spans.push(count(self.owned_count(code), NUM_W + 1, theme::LABEL));
        spans.push(Span::raw(" "));
        spans.push(Span::styled(fit(code, CODE_W + 1), theme::CONSTANT));
        spans.push(Span::styled(
            fit(&card.display_name, cols.name.saturating_sub(1)),
            theme::card(card),
        ));
        spans.push(Span::raw(" "));
        let dots = domain_dots(&card.domains);
        let dots_w: usize = dots.iter().map(|d| width(&d.content)).sum();
        spans.extend(dots);
        spans.push(Span::raw(" ".repeat(DOMAIN_W.saturating_sub(dots_w + 1))));
        spans.push(Span::styled(
            pad_left(theme::rarity_short(&card.rarity), RARITY_W),
            theme::rarity(&card.rarity),
        ));
        if cols.deck {
            match delta.and_then(|d| d.get(&card.display_name)) {
                Some(need) => {
                    spans.push(Span::styled(
                        pad_left(&need.needed.to_string(), NUM_W + 2),
                        theme::NUMBER,
                    ));
                    spans.push(if need.short() > 0 {
                        Span::styled(
                            pad_left(&format!("-{}", need.short()), SHORT_W),
                            theme::DIAG_ERROR.add_modifier(Modifier::BOLD),
                        )
                    } else {
                        Span::styled(pad_left("✓", SHORT_W), theme::DIAG_OK)
                    });
                }
                None => spans.push(Span::raw(" ".repeat(NUM_W + 2 + SHORT_W))),
            }
        }
        Line::from(spans)
    }
}

/// A name lookup for [`Delta`] from a names map.
fn name_of_map<'a>(names: &'a HashMap<&'a str, &'a str>) -> impl Fn(&str) -> Option<&'a str> {
    move |code| names.get(code).copied()
}

const NUM_W: usize = 4;
const CODE_W: usize = 12;
const DOMAIN_W: usize = 4;
const RARITY_W: usize = 2;
const SHORT_W: usize = 7;
/// Widest the name column gets.
const NAME_MAX: usize = 40;

/// Column layout for the card list.
struct Cols {
    num: usize,
    name: usize,
    /// The deck columns show.
    deck: bool,
}

impl Cols {
    fn new(w: usize, len: usize, deck: bool) -> Cols {
        let num = len.max(1).to_string().len().max(3) + 1;
        let fixed = num
            + 1
            + NUM_W * 3
            + 2
            + 1
            + CODE_W
            + 1
            + DOMAIN_W
            + RARITY_W
            + if deck { NUM_W + 2 + SHORT_W } else { 0 };
        Cols {
            num,
            name: w.saturating_sub(fixed).min(NAME_MAX),
            deck,
        }
    }
}
