//! The card library: the card list, the selected card's details, and (with
//! a deck open) the deck window.

pub mod art;
mod detail;
pub mod filter;
mod render;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use ratatui::Frame;
use ratatui::layout::Rect;

use self::filter::{FilterPicker, Picked};
use crate::models::{
    Board, Card, CardFilter, CardQuery, CardSet, Deck, Domain, Slot, SortField, SortOrder,
};
use crate::store::SharedStore;
use crate::ui::deckview::{self, Problems};
use crate::ui::keys::{Key, library as keys, nav};
use crate::ui::msg::{Cmd, Msg, err_string};
use crate::ui::pricechart::{GraphKey, PriceGraph};

/// Which window has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    List,
    Deck,
}

/// A `gd` jump to return to with Ctrl-O.
struct Jump {
    filter: CardFilter,
    active: bool,
    code: Option<String>,
}

pub struct Model {
    store: SharedStore,

    cards: Vec<Card>,
    filter: CardFilter,
    /// `:sort`.
    sort_by: SortField,
    order: SortOrder,
    /// `F` pauses the filter without forgetting it.
    filters_active: bool,
    cursor: usize,
    focus: Focus,

    // Scroll state, updated as the windows render.
    list_offset: Cell<usize>,
    list_height: Cell<usize>,
    deck_offset: Cell<usize>,
    deck_height: Cell<usize>,
    /// Rows the card detail's text is scrolled, and the card it's for.
    detail_scroll: Cell<usize>,
    detail_card: RefCell<String>,

    filter_picker: Option<FilterPicker>,
    sets: Vec<CardSet>,
    /// The `K` art float.
    hover: bool,
    /// The art float lays the card's text over the art (`t` toggles).
    hover_text: bool,
    /// The `gp` price graph float.
    graph: Option<PriceGraph>,

    active_deck: Option<Deck>,
    /// Full card data for the active deck's entries, so the deck window and
    /// detail work for cards filtered out of the list.
    deck_cards: HashMap<String, Card>,
    /// Index into the deck window's display order.
    deck_cursor: usize,
    /// Deck validation errors by card code.
    diagnostics: HashMap<String, String>,
    problems: Problems,

    image_dir: Option<PathBuf>,
    downloading_art: HashSet<String>,

    /// Each load is numbered so results of superseded loads (e.g. while
    /// typing a search) are dropped.
    generation: u64,
    /// After the next load, put the cursor on this card if it's listed.
    restore_code: Option<String>,
    /// The name search before a live `/` search began, restored on cancel.
    search_saved: Option<String>,
    jumplist: Vec<Jump>,

    loaded: bool,
    err: Option<String>,
}

impl Model {
    pub fn new(store: SharedStore, image_dir: Option<PathBuf>) -> Self {
        Self {
            store,
            cards: Vec::new(),
            filter: CardFilter::default(),
            sort_by: SortField::Code,
            order: SortOrder::Asc,
            filters_active: true,
            cursor: 0,
            focus: Focus::List,
            list_offset: Cell::new(0),
            list_height: Cell::new(0),
            deck_offset: Cell::new(0),
            deck_height: Cell::new(0),
            detail_scroll: Cell::new(0),
            detail_card: RefCell::new(String::new()),
            filter_picker: None,
            sets: Vec::new(),
            hover: false,
            hover_text: true,
            graph: None,
            active_deck: None,
            deck_cards: HashMap::new(),
            deck_cursor: 0,
            diagnostics: HashMap::new(),
            problems: Problems::default(),
            image_dir,
            downloading_art: HashSet::new(),
            generation: 0,
            restore_code: None,
            search_saved: None,
            jumplist: Vec::new(),
            loaded: false,
            err: None,
        }
    }

    pub fn init(&mut self) -> Cmd {
        Cmd::batch([self.reload_cards(), self.load_sets()])
    }

    /// Whether a float is taking every key.
    pub fn capturing(&self) -> bool {
        self.filter_picker.is_some() || self.hover || self.graph.is_some()
    }

    pub fn reload_cards(&mut self) -> Cmd {
        self.loaded = false;
        self.err = None;
        self.load_cards(true)
    }

    pub fn sets(&self) -> &[CardSet] {
        &self.sets
    }

    pub fn focus(&self) -> Focus {
        self.focus
    }

    pub fn filter_active(&self) -> bool {
        self.filters_active
    }

    pub fn current_filter(&self) -> &CardFilter {
        &self.filter
    }

    pub fn set_diagnostics(&mut self, diagnostics: HashMap<String, String>, problems: Problems) {
        self.diagnostics = diagnostics;
        self.problems = problems;
    }

    /// Switches the deck being edited (or closes it).
    pub fn set_active_deck(&mut self, deck: Option<Deck>) -> Cmd {
        let switched = self.active_deck.as_ref().map(|d| &d.id) != deck.as_ref().map(|d| &d.id);
        self.active_deck = deck;
        if switched {
            self.deck_cursor = 0;
            self.deck_offset.set(0);
        }
        if self.active_deck.is_none() {
            self.focus = Focus::List;
        }
        self.load_deck_cards()
    }

    /// The active deck changed contents (a card added or removed). Cards
    /// already in the list are reused; anything else is fetched.
    pub fn deck_changed(&mut self, deck: Deck) -> Cmd {
        let mut missing = false;
        for code in deck.unique_codes() {
            if !self.deck_cards.contains_key(&code) {
                match self.cards.iter().find(|c| c.public_code == code) {
                    Some(c) => {
                        self.deck_cards.insert(c.public_code.clone(), c.clone());
                    }
                    None => missing = true,
                }
            }
        }
        // Follow the slot under the deck cursor as the order shifts.
        let slot = self.deck_slot();
        self.active_deck = Some(deck);
        if let Some(slot) = slot {
            self.focus_deck_slot(&slot);
        }
        self.clamp_deck_cursor();
        if missing {
            self.load_deck_cards()
        } else {
            Cmd::None
        }
    }

    /// Replaces the filter and reloads.
    /// The list's order.
    pub fn sort(&self) -> (SortField, SortOrder) {
        (self.sort_by, self.order)
    }

    /// Reorders the list, keeping the cursor on its card.
    pub fn set_sort(&mut self, sort_by: SortField, order: SortOrder) -> Cmd {
        self.sort_by = sort_by;
        self.order = order;
        self.focus = Focus::List;
        self.load_cards(true)
    }

    pub fn apply_filter(&mut self, filter: CardFilter) -> Cmd {
        self.filter = filter;
        self.filters_active = true;
        self.focus = Focus::List;
        self.load_cards(false)
    }

    pub fn open_filter_picker(&mut self) -> Cmd {
        self.filter_picker = Some(FilterPicker::new(&self.filter, self.sets.clone()));
        Cmd::None
    }

    /// Filters by name as a `/` search is typed.
    pub fn search_preview(&mut self, text: &str) -> Cmd {
        if self.search_saved.is_none() {
            self.search_saved = Some(self.filter.name.clone());
        }
        self.filter.name = text.trim().to_string();
        self.filters_active = true;
        self.focus = Focus::List;
        self.load_cards(false)
    }

    /// Keeps the searched-for name.
    pub fn search_commit(&mut self, text: &str) -> Cmd {
        self.search_saved = None;
        if self.filter.name == text.trim() {
            return Cmd::None;
        }
        self.filter.name = text.trim().to_string();
        self.filters_active = true;
        self.focus = Focus::List;
        self.load_cards(false)
    }

    /// Restores the name search from before `/`.
    pub fn search_cancel(&mut self) -> Cmd {
        match self.search_saved.take() {
            Some(name) if name != self.filter.name => {
                self.filter.name = name;
                self.load_cards(false)
            }
            _ => Cmd::None,
        }
    }

    /// Clears the name search, keeping the cursor on the current card.
    pub fn nohlsearch(&mut self) -> Cmd {
        if self.filter.name.is_empty() {
            return Cmd::None;
        }
        self.filter.name.clear();
        self.load_cards(true)
    }

    pub fn clear_filters(&mut self) -> Cmd {
        self.filter = CardFilter::default();
        self.filters_active = true;
        self.load_cards(true)
    }

    /// `gd`: lists the cards of the selected card's champion (its legends,
    /// champion units and signature cards), remembering where to come back
    /// to.
    pub fn links(&mut self) -> Cmd {
        let Some(card) = self.selected_card() else {
            return Cmd::None;
        };
        let Some(filter) = build_link_filter(card) else {
            return Cmd::warn(format!("{} isn't tied to a champion", card.display_name));
        };
        self.jumplist.push(Jump {
            filter: self.filter.clone(),
            active: self.filters_active,
            code: Some(card.public_code.clone()),
        });
        self.apply_filter(filter)
    }

    fn jump_back(&mut self) -> Cmd {
        let Some(j) = self.jumplist.pop() else {
            return Cmd::None;
        };
        self.filter = j.filter;
        self.filters_active = j.active;
        self.focus = Focus::List;
        self.restore_code = j.code;
        self.load_cards_keeping(false)
    }

    // ── Updates ─────────────────────────────────────────────────────────────

    pub fn update(&mut self, msg: Msg) -> Cmd {
        match msg {
            Msg::CardsLoaded { generation, result } => {
                if generation != self.generation {
                    return Cmd::None;
                }
                self.loaded = true;
                match result {
                    Err(e) => {
                        self.err = Some(e);
                        Cmd::None
                    }
                    Ok((cards, deck_cards)) => {
                        self.err = None;
                        self.cards = cards;
                        self.deck_cards = deck_cards;
                        self.cursor = self
                            .restore_code
                            .take()
                            .and_then(|code| self.cards.iter().position(|c| c.public_code == code))
                            .unwrap_or(0);
                        self.list_offset.set(0);
                        self.selection_changed()
                    }
                }
            }
            Msg::ImageReady(code) => {
                self.downloading_art.remove(&code);
                Cmd::None
            }
            Msg::SetsLoaded(Ok(sets)) => {
                self.sets = sets;
                Cmd::None
            }
            Msg::FilterApplied(filter) => self.apply_filter(filter),
            _ => Cmd::None,
        }
    }

    pub fn handle_key(&mut self, key: &Key) -> Cmd {
        if let Some(graph) = &mut self.graph {
            if graph.handle_key(key) == GraphKey::Close {
                self.graph = None;
            }
            return Cmd::None;
        }
        if self.hover {
            if key.is(&keys::HOVER_TEXT) {
                self.hover_text = !self.hover_text;
            } else {
                self.hover = false;
            }
            return Cmd::None;
        }
        if let Some(picker) = &mut self.filter_picker {
            return match picker.handle_key(key) {
                Picked::None => Cmd::None,
                Picked::Close => {
                    self.filter_picker = None;
                    Cmd::None
                }
                Picked::Apply(f) => {
                    self.filter_picker = None;
                    let mut filter = self.filter.clone();
                    filter.domains = f.domains;
                    filter.types = f.types;
                    filter.rarities = f.rarities;
                    filter.set_codes = f.set_codes;
                    self.apply_filter(filter)
                }
            };
        }

        // Window focus.
        if key.is(&keys::FOCUS_LIST) {
            self.focus = Focus::List;
            return self.selection_changed();
        }
        if key.is(&keys::FOCUS_DECK) || key.is(&keys::FOCUS_SWAP) {
            if key.is(&keys::FOCUS_SWAP) && self.focus == Focus::Deck {
                self.focus = Focus::List;
                return self.selection_changed();
            }
            if self
                .active_deck
                .as_ref()
                .is_some_and(|d| !d.slots().is_empty())
            {
                self.focus = Focus::Deck;
                self.clamp_deck_cursor();
                return self.selection_changed();
            }
            return Cmd::None;
        }

        if let Some(cmd) = self.handle_motion(key) {
            return cmd;
        }

        let adding = key.is(&keys::ADD) || key.is(&keys::SIDEBOARD_ADD);
        let removing = key.is(&keys::REMOVE) || key.is(&keys::SIDEBOARD_REMOVE);
        if adding || removing {
            let Some(code) = self.selected_card().map(|c| c.public_code.clone()) else {
                return Cmd::None;
            };
            if self.active_deck.is_none() {
                return Cmd::error("No deck open: :e {deck} opens one, :new creates one");
            }
            let to_sideboard = key.is(&keys::SIDEBOARD_ADD) || key.is(&keys::SIDEBOARD_REMOVE);
            // In the deck window, a/x act on the slot under the cursor; adding
            // to the chosen champion's slot adds another copy to the deck.
            let slot = self
                .deck_slot()
                .filter(|_| self.focus == Focus::Deck)
                .map(|s| s.board);
            let board = match (to_sideboard, slot, adding) {
                (true, _, _) => Board::Sideboard,
                (false, Some(Board::Champion), true) => Board::Main,
                (false, Some(board), _) => board,
                (false, None, _) => Board::Main,
            };
            let msg = |code: String| {
                if adding {
                    Msg::AddToDeck { code, board }
                } else {
                    Msg::RemoveFromDeck { code, board }
                }
            };
            return Cmd::batch((0..key.times()).map(|_| Cmd::msg(msg(code.clone()))));
        }
        if key.is(&keys::SCROLL_DOWN) {
            self.detail_scroll
                .set(self.detail_scroll.get().saturating_add(key.times()));
            return Cmd::None;
        }
        if key.is(&keys::SCROLL_UP) {
            self.detail_scroll
                .set(self.detail_scroll.get().saturating_sub(key.times()));
            return Cmd::None;
        }
        if key.is(&keys::HOVER) {
            if self.selected_card().is_some() {
                self.hover = true;
            }
            return Cmd::None;
        }
        if key.is(&keys::PRICE_GRAPH) {
            let Some(card) = self.selected_card() else {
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
        if key.is(&keys::LINKS) {
            return self.links();
        }
        if key.is(&keys::JUMP_BACK) {
            return self.jump_back();
        }
        if key.is(&keys::CLEAR_SEARCH) {
            return self.nohlsearch();
        }
        if key.is(&keys::FILTER) {
            return self.open_filter_picker();
        }
        if key.is(&keys::CLEAR_FILTERS) {
            let cmd = self.clear_filters();
            return Cmd::batch([cmd, Cmd::echo("Filters cleared")]);
        }
        if key.is(&keys::PRINTINGS) {
            self.filter.all_printings = !self.filter.all_printings;
            self.filters_active = true;
            let note = if self.filter.all_printings {
                "Showing every printing"
            } else {
                "Showing standard printings"
            };
            return Cmd::batch([self.load_cards(true), Cmd::echo(note)]);
        }
        if key.is(&keys::OWNED_ONLY) {
            self.filter.owned = !self.filter.owned;
            self.filters_active = true;
            let note = if self.filter.owned {
                "Showing cards owned"
            } else {
                "Showing every card"
            };
            return Cmd::batch([self.load_cards(true), Cmd::echo(note)]);
        }
        if key.is(&keys::TOGGLE_FILTERS) {
            self.filters_active = !self.filters_active;
            let note = if self.filters_active {
                "Filters on"
            } else {
                "Filters off"
            };
            return Cmd::batch([self.load_cards(true), Cmd::echo(note)]);
        }
        Cmd::None
    }

    /// Cursor motions for whichever window has focus.
    fn handle_motion(&mut self, key: &Key) -> Option<Cmd> {
        let (len, height, offset) = match self.focus {
            Focus::List => (self.cards.len(), self.list_height.get(), &self.list_offset),
            Focus::Deck => (
                self.active_deck.as_ref().map_or(0, |d| d.slots().len()),
                self.deck_height.get(),
                &self.deck_offset,
            ),
        };
        if len == 0 {
            return None;
        }
        let cur = match self.focus {
            Focus::List => self.cursor,
            Focus::Deck => self.deck_cursor,
        };
        let last = len - 1;
        let half = (height / 2).max(1);
        let page = height.saturating_sub(2).max(1);
        let n = key.times();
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
            Focus::List => self.cursor = next,
            Focus::Deck => self.deck_cursor = next,
        }
        Some(self.selection_changed())
    }

    // ── Selection ───────────────────────────────────────────────────────────

    /// The card the detail window shows: the deck entry under the deck
    /// cursor when the deck window has focus, else the list's.
    pub fn selected_card(&self) -> Option<&Card> {
        match self.focus {
            Focus::Deck => self.deck_slot().map(|s| s.card_code).and_then(|code| {
                self.deck_cards
                    .get(&code)
                    .or_else(|| self.cards.iter().find(|c| c.public_code == code))
            }),
            Focus::List => self.cards.get(self.cursor),
        }
    }

    /// The domains the open deck plays.
    pub fn deck_domains(&self) -> Vec<Domain> {
        self.active_deck
            .as_ref()
            .map(|d| deckview::deck_domains(d, &self.deck_cards))
            .unwrap_or_default()
    }

    /// The open deck's cards, by code.
    pub fn deck_cards(&self) -> &HashMap<String, Card> {
        &self.deck_cards
    }

    /// Where `card`'s art is cached, if art is on and its URL names a file.
    fn image_path(&self, card: &Card) -> Option<PathBuf> {
        let dir = self.image_dir.as_ref()?;
        art::local_name(&card.image.url).map(|name| dir.join(name))
    }

    /// (cursor, first visible line, window height, line count) of the
    /// focused window, for the statusline ruler.
    pub fn ruler(&self) -> (usize, usize, usize, usize) {
        match (self.focus, &self.active_deck) {
            (Focus::Deck, Some(d)) => (
                self.deck_cursor,
                self.deck_offset.get(),
                self.deck_height.get(),
                d.slots().len(),
            ),
            _ => (
                self.cursor,
                self.list_offset.get(),
                self.list_height.get(),
                self.cards.len(),
            ),
        }
    }

    /// The deck window's slot under its cursor.
    fn deck_slot(&self) -> Option<Slot> {
        let deck = self.active_deck.as_ref()?;
        deckview::ordered(deck, &self.deck_cards)
            .into_iter()
            .nth(self.deck_cursor)
    }

    /// Puts the deck cursor on `slot`'s card on the same board, else on any
    /// board (e.g. after the chosen champion moved to the entries).
    fn focus_deck_slot(&mut self, slot: &Slot) {
        let pos = self.active_deck.as_ref().and_then(|deck| {
            let order = deckview::ordered(deck, &self.deck_cards);
            order
                .iter()
                .position(|s| s.card_code == slot.card_code && s.board == slot.board)
                .or_else(|| order.iter().position(|s| s.card_code == slot.card_code))
        });
        if let Some(i) = pos {
            self.deck_cursor = i;
        }
    }

    fn clamp_deck_cursor(&mut self) {
        let n = self.active_deck.as_ref().map_or(0, |d| d.slots().len());
        self.deck_cursor = self.deck_cursor.min(n.saturating_sub(1));
        if n == 0 {
            self.focus = Focus::List;
        }
    }

    /// Fetches the selected card's art if it isn't cached.
    fn selection_changed(&mut self) -> Cmd {
        let Some(card) = self.selected_card() else {
            return Cmd::None;
        };
        if self.downloading_art.contains(&card.public_code) {
            return Cmd::None;
        }
        let Some(local_path) = self.image_path(card) else {
            return Cmd::None;
        };
        if local_path.exists() {
            return Cmd::None;
        }
        let code = card.public_code.clone();
        let url = card.image.url.clone();
        self.downloading_art.insert(code.clone());
        Cmd::task(move || {
            // Failure is silent; the placeholder shows instead.
            let _ = art::download_art(&local_path, &url);
            Msg::ImageReady(code)
        })
    }

    // ── Loading ─────────────────────────────────────────────────────────────

    /// Reloads the list. `keep_cursor` keeps the cursor on the current card
    /// when it's still listed; otherwise it goes to the top.
    fn load_cards(&mut self, keep_cursor: bool) -> Cmd {
        self.restore_code = None;
        self.load_cards_keeping(keep_cursor)
    }

    fn load_cards_keeping(&mut self, keep_cursor: bool) -> Cmd {
        if keep_cursor && self.focus == Focus::List {
            self.restore_code = self.cards.get(self.cursor).map(|c| c.public_code.clone());
        }
        self.generation += 1;
        let generation = self.generation;
        let filter = if self.filters_active {
            self.filter.clone()
        } else {
            CardFilter::default()
        };
        let deck_codes = self
            .active_deck
            .as_ref()
            .map(|d| d.unique_codes())
            .unwrap_or_default();
        let store = self.store.clone();
        let (sort_by, order) = (self.sort_by, self.order);
        Cmd::task(move || {
            let store = store.lock();
            let query = CardQuery {
                filter,
                sort_by,
                order,
                ..Default::default()
            };
            let result = store.query_cards(&query).map(|cards| {
                let deck_cards = store.get_cards_by_code_map(&deck_codes).unwrap_or_default();
                (cards, deck_cards)
            });
            Msg::CardsLoaded {
                generation,
                result: result.map_err(err_string),
            }
        })
    }

    /// Loads the active deck's cards (with the list unchanged).
    fn load_deck_cards(&mut self) -> Cmd {
        if self.active_deck.is_none() {
            self.deck_cards.clear();
            return Cmd::None;
        }
        self.load_cards(true)
    }

    fn load_sets(&self) -> Cmd {
        let store = self.store.clone();
        Cmd::task(move || Msg::SetsLoaded(store.lock().get_all_sets().map_err(err_string)))
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        render::render(self, frame, area);
    }
}

/// A filter for the cards of `card`'s champion: its legends, champion units
/// and signature cards. `None` for a card that belongs to no champion.
pub fn build_link_filter(card: &Card) -> Option<CardFilter> {
    let champion = card.champion.clone()?;
    Some(CardFilter {
        description: format!("{champion} cards"),
        champion,
        ..Default::default()
    })
}

/// The statusline's note of a list's order, e.g. "by price ↓"; none for
/// the usual collector-code order.
pub fn sort_crumb(field: SortField, order: SortOrder) -> Option<String> {
    if (field, order) == (SortField::Code, SortOrder::Asc) {
        return None;
    }
    let arrow = match order {
        SortOrder::Asc => "↑",
        SortOrder::Desc => "↓",
    };
    Some(format!("by {} {arrow}", field.name()))
}

/// The statusline's description of a filter, as breadcrumb parts.
pub fn filter_crumbs(f: &CardFilter) -> Vec<String> {
    let join = |parts: Vec<&str>, sep: &str| parts.join(sep);
    let mut parts: Vec<String> = Vec::new();
    // A champion search describes itself.
    if !f.description.is_empty() {
        parts.push(f.description.clone());
    }
    if !f.identity.is_empty() {
        parts.push(format!(
            "in {}",
            join(f.identity.iter().map(Domain::as_str).collect(), "/")
        ));
    }
    if !f.domains.is_empty() {
        parts.push(join(f.domains.iter().map(Domain::as_str).collect(), "+"));
    }
    if !f.types.is_empty() {
        parts.push(join(f.types.iter().map(|t| t.as_str()).collect(), "+"));
    }
    if !f.rarities.is_empty() {
        parts.push(join(f.rarities.iter().map(|r| r.as_str()).collect(), "+"));
    }
    if !f.set_codes.is_empty() {
        parts.push(f.set_codes.join(","));
    }
    if !f.tag.is_empty() {
        parts.push(format!("#{}", f.tag));
    }
    if f.min_price.is_some() || f.max_price.is_some() {
        use crate::prices::dollars;
        parts.push(match (f.min_price, f.max_price) {
            (Some(lo), Some(hi)) => format!("{}–{}", dollars(lo), dollars(hi)),
            (Some(lo), None) => format!("≥{}", dollars(lo)),
            (None, Some(hi)) => format!("≤{}", dollars(hi)),
            (None, None) => unreachable!(),
        });
    }
    if f.all_printings {
        parts.push("all printings".into());
    }
    if f.owned {
        parts.push("owned".into());
    }
    if !f.name.is_empty() {
        parts.push(format!("/{}", f.name));
    }
    parts
}
