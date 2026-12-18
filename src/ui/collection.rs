//! The collection view: every printing with the copies owned (and how many
//! of those are in storage boxes), in one pane. With a deck open, each card
//! the deck uses also shows how many it needs and how many are still to get
//! (counted by name, so any printing owned counts), and a summary line
//! totals them.
//!
//! Cards are counted with `a`/`x` on the list, or typed in by collector
//! number with quick entry (`i`), usually with the filter picker narrowed
//! to the set at hand.

use std::cell::Cell;
use std::collections::HashMap;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use crate::models::{
    Card, CardFilter, CardQuery, CardSet, Deck, Delta, SortField, SortOrder, entry_matches,
    parse_entries,
};
use crate::store::SharedStore;
use crate::ui::deckview::domain_dots;
use crate::ui::keys::{Key, collection as keys, nav};
use crate::ui::library::filter::{FilterPicker, Picked};
use crate::ui::library::{filter_crumbs, sort_crumb};
use crate::ui::msg::{Cmd, CollectionData, Msg, PromptKind, err_string};
use crate::ui::pricechart::{GraphKey, PriceGraph};
use crate::ui::session::Added;
use crate::ui::text::{fit, pad_left, split_line, width};
use crate::ui::theme;
use crate::ui::widgets::{cursor_line, end_of_buffer, line_number, render_lines, scroll, winbar};

/// Most copies of a printing that can be recorded.
const MAX_OWNED: i32 = 999;

pub struct Model {
    store: SharedStore,
    /// Every printing, by set and code.
    cards: Vec<Card>,
    /// Copies owned, by printing code.
    owned: HashMap<String, i32>,
    /// Copies in storage boxes, by printing code.
    boxed: HashMap<String, i32>,
    sets: Vec<CardSet>,

    /// The deck compared with: `compared` if one was chosen, else `open`.
    deck: Option<Deck>,
    /// The deck open for editing.
    open: Option<Deck>,
    /// A deck chosen with `:compare` instead of the open one.
    compared: Option<Deck>,
    delta: Delta,

    /// Name search, as in the library.
    search: String,
    /// The search before a live `/` search began, restored on cancel.
    search_saved: Option<String>,
    /// Only the deck's cards it's short of.
    short_only: bool,
    /// Only the deck's cards (every printing of them).
    deck_only: bool,
    /// Only printings owned.
    owned_only: bool,
    /// What this session has added to the collection.
    added: Added,
    /// Only printings added (or taken out) this session: `:session`.
    added_only: bool,
    /// The filter picker's domains, types, rarities and sets.
    filter: CardFilter,
    /// `:sort`.
    sort_by: SortField,
    order: SortOrder,
    picker: Option<FilterPicker>,
    /// The `gp` price graph float.
    graph: Option<PriceGraph>,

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
            cards: Vec::new(),
            owned: HashMap::new(),
            boxed: HashMap::new(),
            sets: Vec::new(),
            deck: None,
            open: None,
            compared: None,
            delta: Delta::default(),
            search: String::new(),
            search_saved: None,
            short_only: false,
            deck_only: false,
            owned_only: false,
            added,
            added_only: false,
            filter: CardFilter::default(),
            picker: None,
            graph: None,
            sort_by: SortField::Code,
            order: SortOrder::Asc,
            rows: Vec::new(),
            cursor: 0,
            offset: Cell::new(0),
            height: Cell::new(0),
            loaded: false,
            err: None,
        }
    }

    /// Loads every printing, the collection and what's boxed.
    pub fn load(&mut self) -> Cmd {
        let store = self.store.clone();
        let (sort_by, order) = (self.sort_by, self.order);
        let compared = self.compared.as_ref().map(|d| d.id.clone());
        Cmd::task(move || {
            let store = store.lock();
            let query = CardQuery {
                filter: CardFilter {
                    all_printings: true,
                    ..Default::default()
                },
                sort_by,
                order,
                ..Default::default()
            };
            let result = (|| {
                Ok(CollectionData {
                    cards: store.query_cards(&query)?,
                    owned: store.get_collection()?,
                    boxed: store.boxed_totals()?,
                    sets: store.get_all_sets()?,
                    compared: match &compared {
                        Some(id) => store.load_deck(id)?,
                        None => None,
                    },
                })
            })();
            Msg::CollectionLoaded(result.map_err(err_string))
        })
    }

    pub fn update(&mut self, msg: Msg) -> Cmd {
        if let Msg::CollectionLoaded(result) = msg {
            self.loaded = true;
            match result {
                Err(e) => self.err = Some(e),
                Ok(data) => {
                    self.err = None;
                    // The cursor stays on its card, wherever a new order
                    // puts it.
                    let selected = self.selected().map(|c| c.public_code.clone());
                    self.cards = data.cards;
                    self.owned = data.owned;
                    self.boxed = data.boxed;
                    self.sets = data.sets;
                    if self.compared.is_some() {
                        self.compared = data.compared;
                    }
                    self.sync_deck();
                    if let Some(code) = selected {
                        self.refresh_keeping(&code);
                    }
                }
            }
        }
        Cmd::None
    }

    /// Reorders the list (reloading it), keeping the cursor on its card.
    pub fn set_sort(&mut self, sort_by: SortField, order: SortOrder) -> Cmd {
        self.sort_by = sort_by;
        self.order = order;
        self.load()
    }

    /// The deck open for editing, compared with unless `:compare` chose
    /// another.
    pub fn set_deck(&mut self, deck: Option<Deck>) {
        self.open = deck;
        self.sync_deck();
    }

    /// `:compare {deck}`: compares with `deck` rather than the open one,
    /// listing only its cards. `None` goes back to the open deck.
    pub fn compare(&mut self, deck: Option<Deck>) -> Cmd {
        let note = match &deck {
            Some(d) => format!("Showing \"{}\"'s cards: d shows every card", d.name),
            None => match &self.open {
                Some(d) => format!("Comparing with the open deck, \"{}\"", d.name),
                None => "Comparing with no deck".into(),
            },
        };
        self.deck_only = deck.is_some();
        self.compared = deck;
        self.cursor = 0;
        self.sync_deck();
        Cmd::echo(note)
    }

    /// `:session`: lists the printings added this session, and their worth.
    pub fn show_added(&mut self) -> Cmd {
        if self.added.is_empty() {
            self.added_only = false;
            self.refresh();
            return Cmd::echo("Nothing added to the collection this session");
        }
        self.added_only = true;
        self.cursor = 0;
        self.refresh();
        Cmd::echo(format!(
            "Added this session: {} (:session! to start over)",
            self.added.total(&self.cards).describe()
        ))
    }

    /// `:session!`: starts the tally over.
    pub fn reset_added(&mut self) -> Cmd {
        self.added.clear();
        self.added_only = false;
        self.refresh();
        Cmd::echo("Started a new session tally")
    }

    /// Whether there's a deck to compare with.
    pub fn has_deck(&self) -> bool {
        self.deck.is_some()
    }

    fn sync_deck(&mut self) {
        self.deck = self.compared.clone().or_else(|| self.open.clone());
        if self.deck.is_none() {
            self.short_only = false;
            self.deck_only = false;
        }
        self.refresh();
    }

    /// (cursor, first visible line, window height, line count), for the
    /// statusline ruler.
    pub fn ruler(&self) -> (usize, usize, usize, usize) {
        (
            self.cursor,
            self.offset.get(),
            self.height.get(),
            self.rows.len(),
        )
    }

    /// Whether the filter picker or the price graph is open, taking every
    /// key.
    pub fn capturing(&self) -> bool {
        self.picker.is_some() || self.graph.is_some()
    }

    /// Opens the filter picker.
    pub fn open_filter_picker(&mut self) -> Cmd {
        self.picker = Some(FilterPicker::new(&self.filter, self.sets.clone()));
        Cmd::None
    }

    /// Clears the filter picker's choices.
    pub fn clear_filters(&mut self) -> Cmd {
        self.filter = CardFilter::default();
        self.cursor = 0;
        self.refresh();
        Cmd::None
    }

    /// The statusline's description of what's listed.
    pub fn crumbs(&self) -> Vec<String> {
        let mut c = filter_crumbs(&self.filter);
        c.extend(sort_crumb(self.sort_by, self.order));
        if let Some(d) = &self.compared {
            c.push(format!("vs {}", d.name));
        }
        if self.deck_only {
            c.push("deck cards".into());
        }
        if self.short_only {
            c.push("short for deck".into());
        }
        if self.owned_only {
            c.push("owned".into());
        }
        if self.added_only {
            c.push("added this session".into());
        }
        if !self.search.is_empty() {
            c.push(format!("/{}", self.search));
        }
        c
    }

    // ── Search ──────────────────────────────────────────────────────────────

    pub fn search_preview(&mut self, text: &str) -> Cmd {
        if self.search_saved.is_none() {
            self.search_saved = Some(self.search.clone());
        }
        self.search = text.trim().to_string();
        self.cursor = 0;
        self.refresh();
        Cmd::None
    }

    pub fn search_commit(&mut self, text: &str) -> Cmd {
        self.search_saved = None;
        self.search = text.trim().to_string();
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

    // ── Keys ────────────────────────────────────────────────────────────────

    pub fn handle_key(&mut self, key: &Key) -> Cmd {
        if let Some(graph) = &mut self.graph {
            if graph.handle_key(key) == GraphKey::Close {
                self.graph = None;
            }
            return Cmd::None;
        }
        if let Some(picker) = &mut self.picker {
            match picker.handle_key(key) {
                Picked::None => {}
                Picked::Close => self.picker = None,
                Picked::Apply(f) => {
                    self.picker = None;
                    self.filter = *f;
                    self.cursor = 0;
                    self.refresh();
                }
            }
            return Cmd::None;
        }
        if let Some(cmd) = self.handle_motion(key) {
            return cmd;
        }
        if key.is(&keys::FILTER) {
            return self.open_filter_picker();
        }
        if key.is(&keys::CLEAR_FILTERS) {
            return Cmd::batch([self.clear_filters(), Cmd::echo("Filters cleared")]);
        }
        if key.is(&keys::PRICE_GRAPH) {
            let Some(card) = self.selected() else {
                return Cmd::None;
            };
            let graph = self
                .store
                .lock()
                .price_history(&card.public_code)
                .map(|h| PriceGraph::new(card, h));
            return match graph {
                Ok(g) => {
                    self.graph = Some(g);
                    Cmd::None
                }
                Err(e) => Cmd::error(format!("Price history: {e:#}")),
            };
        }
        if key.is(&keys::QUICK_ENTRY) {
            return self.entry_prompt(String::new(), String::new());
        }
        if key.is(&keys::ADD) || key.is(&keys::REMOVE) {
            let Some(card) = self.selected().cloned() else {
                return Cmd::None;
            };
            let n = key.times() as i32;
            let have = self.owned_count(&card.public_code);
            let want = if key.is(&keys::ADD) {
                (have + n).min(MAX_OWNED)
            } else {
                (have - n).max(0)
            };
            if want == have {
                return Cmd::None;
            }
            return self.set_owned(&card, want);
        }
        if key.is(&keys::SHORT_ONLY) {
            if self.deck.is_none() {
                return Cmd::error("No deck to compare with: d or :compare {deck} picks one");
            }
            self.short_only = !self.short_only;
            self.cursor = 0;
            self.refresh();
            return Cmd::echo(if self.short_only {
                "Showing the open deck's cards still to get"
            } else {
                "Showing every card"
            });
        }
        if key.is(&keys::DECK_ONLY) {
            // With no deck, the app asks for one on the command line.
            if self.deck.is_none() {
                return Cmd::None;
            }
            self.deck_only = !self.deck_only;
            self.cursor = 0;
            self.refresh();
            return Cmd::echo(if self.deck_only {
                "Showing the deck's cards"
            } else {
                "Showing every card"
            });
        }
        if key.is(&keys::OWNED_ONLY) {
            self.owned_only = !self.owned_only;
            self.cursor = 0;
            self.refresh();
            return Cmd::echo(if self.owned_only {
                "Showing cards owned"
            } else {
                "Showing every card"
            });
        }
        if key.is(&keys::CLEAR_SEARCH) && !self.search.is_empty() {
            self.search.clear();
            self.refresh();
        }
        Cmd::None
    }

    fn handle_motion(&mut self, key: &Key) -> Option<Cmd> {
        let len = self.rows.len();
        if len == 0 {
            return None;
        }
        let last = len - 1;
        let height = self.height.get();
        let half = (height / 2).max(1);
        let page = height.saturating_sub(2).max(1);
        let n = key.times();
        let cur = self.cursor;
        let next = if key.is(&nav::UP) {
            cur.saturating_sub(n)
        } else if key.is(&nav::DOWN) {
            (cur + n).min(last)
        } else if key.is(&nav::TOP) {
            key.count.map_or(0, |c| c.saturating_sub(1).min(last))
        } else if key.is(&nav::BOTTOM) {
            key.count.map_or(last, |c| c.saturating_sub(1).min(last))
        } else if key.is(&nav::HALF_DOWN) {
            self.offset.set(self.offset.get() + half);
            (cur + half).min(last)
        } else if key.is(&nav::HALF_UP) {
            self.offset.set(self.offset.get().saturating_sub(half));
            cur.saturating_sub(half)
        } else if key.is(&nav::PAGE_DOWN) {
            self.offset.set(self.offset.get() + page);
            (cur + page).min(last)
        } else if key.is(&nav::PAGE_UP) {
            self.offset.set(self.offset.get().saturating_sub(page));
            cur.saturating_sub(page)
        } else {
            return None;
        };
        self.cursor = next;
        Some(Cmd::None)
    }

    // ── State ───────────────────────────────────────────────────────────────

    fn selected(&self) -> Option<&Card> {
        self.rows.get(self.cursor).map(|&i| &self.cards[i])
    }

    fn owned_count(&self, code: &str) -> i32 {
        self.owned.get(code).copied().unwrap_or(0)
    }

    fn boxed_count(&self, code: &str) -> i32 {
        self.boxed.get(code).copied().unwrap_or(0)
    }

    /// Records owning `n` copies of `card` and saves it, unless that's
    /// fewer than its storage boxes hold.
    fn set_owned(&mut self, card: &Card, n: i32) -> Cmd {
        match self.save_owned(card, n) {
            Ok(()) => Cmd::echo(format!("Own {n}× {}", card.display_name)),
            Err(e) => Cmd::error(e),
        }
    }

    /// Saves owning `n` copies of `card`. Saved here rather than in the
    /// background so quick changes land in order.
    fn save_owned(&mut self, card: &Card, n: i32) -> Result<(), String> {
        let code = card.public_code.clone();
        let boxed = self.boxed_count(&code);
        if n < boxed {
            return Err(format!(
                "{boxed}× {} are in boxes: take them out in Assignments (%) first",
                card.display_name
            ));
        }
        self.store
            .lock()
            .set_owned(&code, n)
            .map_err(|e| format!("Couldn't save the collection: {e:#}"))?;
        self.added.record(&code, n - self.owned_count(&code));
        if n > 0 {
            self.owned.insert(code.clone(), n);
        } else {
            self.owned.remove(&code);
        }
        // Keep the cursor on the card if the list changes under it.
        self.refresh_keeping(&code);
        Ok(())
    }

    // ── Quick entry ─────────────────────────────────────────────────────────

    /// Asks for the next quick entry, after `note` (what the last one did),
    /// starting with `text`.
    fn entry_prompt(&self, note: String, text: String) -> Cmd {
        let sets = match self.filter.set_codes.as_slice() {
            [] => "any set".to_string(),
            codes => codes.join(","),
        };
        let label = if note.is_empty() {
            format!("Add ({sets}; 42 42a 42x3 -42, ⏎ alone ends)")
        } else {
            format!("{note} · Add ({sets})")
        };
        Cmd::prompt(label, text, PromptKind::CollectionEntry)
    }

    /// Applies a quick-entry line and asks for the next; an empty one ends
    /// it. A line with any mistake changes nothing and comes back to fix.
    pub fn enter(&mut self, line: &str) -> Cmd {
        let entries = match parse_entries(line) {
            Ok(e) if e.is_empty() => return Cmd::echo("Quick entry done"),
            Ok(e) => e,
            Err(e) => return self.entry_prompt(e, line.to_string()),
        };
        let codes: Vec<&str> = self.cards.iter().map(|c| c.public_code.as_str()).collect();
        // Resolve and check every item before changing anything.
        let mut want: Vec<(usize, i32)> = Vec::new();
        for (entry, word) in entries
            .iter()
            .zip(line.split([' ', ',']).filter(|w| !w.is_empty()))
        {
            let found = entry_matches(entry, codes.iter().copied(), &self.filter.set_codes);
            let code = match found.as_slice() {
                [code] => *code,
                [] => return self.entry_prompt(format!("No card {word}"), line.to_string()),
                many => {
                    let sets: Vec<&str> = many.iter().filter_map(|c| c.split('-').next()).collect();
                    return self.entry_prompt(
                        format!(
                            "{word} is in {}: pick a set with f, or write {}-{word}",
                            sets.join(", "),
                            sets[0]
                        ),
                        line.to_string(),
                    );
                }
            };
            let i = self
                .cards
                .iter()
                .position(|c| c.public_code == code)
                .expect("matched among the cards");
            let have = match want.iter().find(|(j, _)| *j == i) {
                Some((_, n)) => *n,
                None => self.owned_count(code),
            };
            let n = have + entry.copies;
            let card = &self.cards[i];
            if n < 0 {
                return self.entry_prompt(
                    format!("Only own {have}× {}", card.display_name),
                    line.to_string(),
                );
            }
            if n > MAX_OWNED {
                return self.entry_prompt(format!("At most {MAX_OWNED} copies"), line.to_string());
            }
            if n < self.boxed_count(code) {
                return self.entry_prompt(
                    format!(
                        "{}× {} are in boxes",
                        self.boxed_count(code),
                        card.display_name
                    ),
                    line.to_string(),
                );
            }
            match want.iter_mut().find(|(j, _)| *j == i) {
                Some((_, m)) => *m = n,
                None => want.push((i, n)),
            }
        }
        let mut notes = Vec::new();
        for (i, n) in want {
            let card = self.cards[i].clone();
            if let Err(e) = self.save_owned(&card, n) {
                return Cmd::error(e);
            }
            notes.push(format!("{} ({n})", card.display_name));
        }
        self.entry_prompt(format!("Own {}", notes.join(", ")), String::new())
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

    /// Recomputes the delta and the rows shown.
    fn refresh(&mut self) {
        self.delta = match &self.deck {
            Some(deck) => {
                let names: HashMap<&str, &str> = self
                    .cards
                    .iter()
                    .map(|c| (c.public_code.as_str(), c.display_name.as_str()))
                    .collect();
                Delta::new(deck, &self.owned, |code| names.get(code).copied())
            }
            None => Delta::default(),
        };
        let deck_codes: Vec<String> = self
            .deck
            .as_ref()
            .map(Deck::unique_codes)
            .unwrap_or_default();
        let search = self.search.to_lowercase();
        self.rows = self
            .cards
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                search.is_empty()
                    || c.display_name.to_lowercase().contains(&search)
                    || c.public_code.to_lowercase().contains(&search)
            })
            .filter(|(_, c)| self.filter.picks(c))
            .filter(|(_, c)| !self.owned_only || self.owned_count(&c.public_code) > 0)
            .filter(|(_, c)| !self.added_only || self.added.get(&c.public_code) != 0)
            .filter(|(_, c)| !self.deck_only || self.delta.get(&c.display_name).is_some())
            .filter(|(_, c)| {
                // The deck's own printings of the cards it's short of.
                !self.short_only
                    || (deck_codes.contains(&c.public_code)
                        && self
                            .delta
                            .get(&c.display_name)
                            .is_some_and(|n| n.short() > 0))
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
        let w = area.width as usize;
        let priced = self.cards.iter().any(|c| c.price.is_some());
        let cols = Cols::new(w, self.rows.len(), self.deck.is_some(), priced);

        let copies: i32 = self.owned.values().sum();
        let names = {
            let mut names: Vec<&str> = self
                .cards
                .iter()
                .filter(|c| self.owned.contains_key(&c.public_code))
                .map(|c| c.display_name.as_str())
                .collect();
            names.sort_unstable();
            names.dedup();
            names.len()
        };
        let mut header = vec![
            Span::raw(" ".repeat(cols.num + 1)),
            Span::raw(pad_left("Own", OWN_W)),
            Span::raw(pad_left("Box", BOX_W)),
            Span::raw(" "),
            Span::raw(fit("Code", CODE_W + 1)),
            Span::raw(fit("Type", TYPE_W + 1)),
            Span::raw(fit("Name", cols.name)),
            Span::raw(" ".repeat(DOMAIN_W)),
            Span::raw(pad_left("R", RARITY_W)),
        ];
        if cols.price {
            header.push(Span::raw(pad_left("Price", PRICE_W)));
        }
        if cols.deck {
            header.push(Span::raw(pad_left("Deck", DECK_W)));
            header.push(Span::raw(pad_left("Side", SIDE_W)));
            header.push(Span::raw(pad_left("Short", SHORT_W)));
        }
        let mut right = vec![
            Span::styled(copies.to_string(), theme::NUMBER),
            Span::raw(" copies · "),
            Span::styled(names.to_string(), theme::NUMBER),
            Span::raw(" cards "),
        ];
        if priced {
            right.push(Span::raw("· "));
            right.push(Span::styled(
                crate::prices::dollars(self.value()),
                theme::NUMBER,
            ));
            right.push(Span::raw(" "));
        }
        winbar(frame, area, header, right, true);

        let footer_h = u16::from(self.deck.is_some() || !self.added.is_empty());
        let body = Rect {
            y: area.y + 1,
            height: area.height.saturating_sub(1 + footer_h),
            ..area
        };
        let h = body.height as usize;
        self.height.set(h);

        let message = if let Some(err) = &self.err {
            Some(Line::styled(
                format!(" Error loading the collection: {err}"),
                theme::MSG_ERROR,
            ))
        } else if !self.loaded {
            Some(Line::styled(" Loading…", theme::COMMENT_STYLE))
        } else if self.cards.is_empty() {
            Some(Line::styled(
                " No cards yet. Load them with :importcards",
                theme::COMMENT_STYLE,
            ))
        } else if self.rows.is_empty() {
            Some(Line::styled(
                if self.short_only {
                    " Nothing to get: the collection covers the open deck"
                } else {
                    " No cards match"
                },
                theme::COMMENT_STYLE,
            ))
        } else {
            None
        };
        if let Some(msg) = message {
            render_lines(frame, body, vec![msg], theme::NORMAL);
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
                    let line = self.row(&self.cards[ci], &cols, i);
                    if i == self.cursor {
                        cursor_line(line, w)
                    } else {
                        line
                    }
                })
                .collect();
            end_of_buffer(&mut lines, h);
            render_lines(frame, body, lines, theme::NORMAL);
        }

        if footer_h > 0 {
            let foot = Rect {
                y: area.y + area.height - 1,
                height: 1,
                ..area
            };
            let left = self
                .deck
                .as_ref()
                .map(|d| self.summary(d))
                .unwrap_or_default();
            let line = split_line(left, self.session_spans(), w, theme::NORMAL);
            render_lines(frame, foot, vec![line], theme::NORMAL);
        }
        if let Some(graph) = &self.graph {
            graph.render(frame, area);
        }
        if let Some(picker) = &self.picker {
            picker.render(frame, area);
        }
    }

    /// What the copies owned are worth at their latest prices.
    fn value(&self) -> i64 {
        self.cards
            .iter()
            .filter_map(|c| {
                Some(c.price.as_ref()?.cents * i64::from(*self.owned.get(&c.public_code)?))
            })
            .sum()
    }

    /// What the copies still to get cost, each at its cheapest priced
    /// printing, and how many have no price.
    fn cost_to_get(&self) -> (i64, i32) {
        let mut cheapest: HashMap<&str, i64> = HashMap::new();
        for c in &self.cards {
            if let Some(p) = &c.price {
                cheapest
                    .entry(c.display_name.as_str())
                    .and_modify(|v| *v = (*v).min(p.cents))
                    .or_insert(p.cents);
            }
        }
        let (mut cents, mut unpriced) = (0, 0);
        for need in self.delta.needs.iter().filter(|n| n.short() > 0) {
            match cheapest.get(need.name.as_str()) {
                Some(c) => cents += c * i64::from(need.short()),
                None => unpriced += need.short(),
            }
        }
        (cents, unpriced)
    }

    /// "+9 copies, +$37.20 this session", if anything was added.
    fn session_spans(&self) -> Vec<Span<'static>> {
        if self.added.is_empty() {
            return Vec::new();
        }
        vec![
            Span::styled(self.added.total(&self.cards).describe(), theme::NUMBER),
            Span::styled(" this session ", theme::LABEL),
        ]
    }

    /// "Vex, Gloomist needs 50 cards (42 + 8 sideboard): own 42, 8 to get
    /// (5 cards) ≈ $12.40".
    fn summary(&self, deck: &Deck) -> Vec<Span<'static>> {
        let needed = self.delta.needed();
        let short = self.delta.short();
        let mut spans = vec![
            Span::styled(
                format!(" {} ", deck.name),
                theme::VARIABLE.add_modifier(Modifier::BOLD),
            ),
            Span::styled("needs ", theme::LABEL),
            Span::styled(needed.to_string(), theme::NUMBER),
            Span::styled(" cards", theme::LABEL),
        ];
        let side = self.delta.sideboard();
        if side > 0 {
            spans.push(Span::styled(" (", theme::LABEL));
            spans.push(Span::styled((needed - side).to_string(), theme::NUMBER));
            spans.push(Span::styled(" + ", theme::LABEL));
            spans.push(Span::styled(side.to_string(), theme::NUMBER));
            spans.push(Span::styled(" sideboard)", theme::LABEL));
        }
        spans.extend([
            Span::styled(": own ", theme::LABEL),
            Span::styled((needed - short).to_string(), theme::NUMBER),
        ]);
        if short == 0 {
            spans.push(Span::styled("  ✓ all of them", theme::DIAG_OK));
        } else {
            spans.push(Span::styled(", ", theme::LABEL));
            spans.push(Span::styled(
                format!("{short} to get"),
                theme::DIAG_ERROR.add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled(
                format!(" ({} cards)", self.delta.short_names()),
                theme::LABEL,
            ));
            if self.cards.iter().any(|c| c.price.is_some()) {
                let (cents, unpriced) = self.cost_to_get();
                spans.push(Span::styled(" ≈ ", theme::LABEL));
                spans.push(Span::styled(
                    crate::prices::dollars(cents),
                    theme::NUMBER.add_modifier(Modifier::BOLD),
                ));
                if unpriced > 0 {
                    spans.push(Span::styled(
                        format!(" + {unpriced} unpriced"),
                        theme::LABEL,
                    ));
                }
            }
            if !self.short_only {
                spans.push(Span::styled("  m", theme::FUNCTION));
                spans.push(Span::styled(" lists them", theme::COMMENT_STYLE));
            }
        }
        spans
    }

    fn row(&self, card: &Card, cols: &Cols, i: usize) -> Line<'static> {
        let own = self.owned_count(&card.public_code);
        let in_deck = self.deck.as_ref().is_some_and(|d| {
            d.card_count(&card.public_code)
                + d.sideboard_count(&card.public_code)
                + d.token_count(&card.public_code)
                > 0
        });
        let mut spans = vec![
            line_number(i, self.cursor, cols.num - 1, true),
            Span::raw(" "),
        ];
        spans.push(if own > 0 {
            Span::styled(
                pad_left(&own.to_string(), OWN_W),
                theme::DIAG_OK.add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(pad_left("·", OWN_W), theme::NON_TEXT)
        });
        let boxed = self.boxed_count(&card.public_code);
        spans.push(if boxed > 0 {
            Span::styled(pad_left(&boxed.to_string(), BOX_W), theme::NUMBER)
        } else {
            Span::raw(" ".repeat(BOX_W))
        });
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            fit(&card.public_code, CODE_W + 1),
            theme::CONSTANT,
        ));
        spans.push(Span::styled(
            fit(theme::card_short(card), TYPE_W + 1),
            theme::card(card),
        ));
        // The deck's own printings stand out.
        let name_style = if in_deck {
            theme::VARIABLE.add_modifier(Modifier::BOLD)
        } else {
            theme::VARIABLE
        };
        spans.push(Span::styled(
            fit(&card.display_name, cols.name.saturating_sub(1)),
            name_style,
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
        if cols.price {
            spans.push(match &card.price {
                Some(p) => Span::styled(
                    pad_left(&crate::prices::dollars(p.cents), PRICE_W),
                    theme::NUMBER,
                ),
                None => Span::styled(pad_left("·", PRICE_W), theme::NON_TEXT),
            });
        }
        if cols.deck {
            // Counted by name: every printing of a card the deck uses shows
            // the deck's need for it.
            match self.delta.get(&card.display_name) {
                Some(need) => {
                    // The main deck's copies and the sideboard's apart;
                    // the copies short cover both.
                    let count = |n: i32, w: usize| {
                        if n > 0 {
                            Span::styled(pad_left(&n.to_string(), w), theme::NUMBER)
                        } else {
                            Span::styled(pad_left("·", w), theme::NON_TEXT)
                        }
                    };
                    spans.push(count(need.main(), DECK_W));
                    spans.push(count(need.sideboard, SIDE_W));
                    spans.push(if need.short() > 0 {
                        Span::styled(
                            pad_left(&format!("-{}", need.short()), SHORT_W),
                            theme::DIAG_ERROR.add_modifier(Modifier::BOLD),
                        )
                    } else {
                        Span::styled(pad_left("✓", SHORT_W), theme::DIAG_OK)
                    });
                }
                None => {
                    spans.push(Span::raw(" ".repeat(DECK_W + SIDE_W + SHORT_W)));
                }
            }
        }
        Line::from(spans)
    }
}

const OWN_W: usize = 4;
const BOX_W: usize = 4;
const CODE_W: usize = 12;
const TYPE_W: usize = 5;
const DOMAIN_W: usize = 4;
const RARITY_W: usize = 2;
const PRICE_W: usize = 10;
const DECK_W: usize = 6;
const SIDE_W: usize = 6;
const SHORT_W: usize = 7;
/// Widest the name column gets.
const NAME_MAX: usize = 40;

/// Column layout for the list.
struct Cols {
    num: usize,
    name: usize,
    /// The deck columns show.
    deck: bool,
    /// The price column shows.
    price: bool,
}

impl Cols {
    fn new(w: usize, len: usize, deck: bool, price: bool) -> Cols {
        let num = len.max(1).to_string().len().max(3) + 1;
        let fixed = num
            + 1
            + OWN_W
            + BOX_W
            + 1
            + CODE_W
            + 1
            + TYPE_W
            + 1
            + DOMAIN_W
            + RARITY_W
            + if deck { DECK_W + SIDE_W + SHORT_W } else { 0 }
            + if price { PRICE_W } else { 0 };
        Cols {
            num,
            name: w.saturating_sub(fixed).min(NAME_MAX),
            deck,
            price,
        }
    }
}
