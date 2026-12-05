//! The collection view: every printing with the copies owned, in one pane.
//! With a deck open, each card the deck uses also shows how many it needs
//! and how many are still to get (counted by name, so any printing owned
//! counts), and a summary line totals them.

use std::cell::Cell;
use std::collections::HashMap;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use crate::models::{Card, CardFilter, CardQuery, Deck, Delta, SortField};
use crate::store::SharedStore;
use crate::ui::deckview::domain_dots;
use crate::ui::keys::{Key, collection as keys, nav};
use crate::ui::msg::{Cmd, Echo, Level, Msg, err_string};
use crate::ui::text::{fit, pad_left, width};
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

    deck: Option<Deck>,
    delta: Delta,

    /// Name search, as in the library.
    search: String,
    /// The search before a live `/` search began, restored on cancel.
    search_saved: Option<String>,
    /// Only the open deck's cards it's short of.
    short_only: bool,
    /// Only printings owned.
    owned_only: bool,

    /// Indices into `cards` of the rows shown.
    rows: Vec<usize>,
    cursor: usize,
    offset: Cell<usize>,
    height: Cell<usize>,

    loaded: bool,
    err: Option<String>,
}

impl Model {
    pub fn new(store: SharedStore) -> Self {
        Self {
            store,
            cards: Vec::new(),
            owned: HashMap::new(),
            deck: None,
            delta: Delta::default(),
            search: String::new(),
            search_saved: None,
            short_only: false,
            owned_only: false,
            rows: Vec::new(),
            cursor: 0,
            offset: Cell::new(0),
            height: Cell::new(0),
            loaded: false,
            err: None,
        }
    }

    /// Loads every printing and the collection.
    pub fn load(&mut self) -> Cmd {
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
            let result = store
                .query_cards(&query)
                .and_then(|cards| Ok((cards, store.get_collection()?)));
            Msg::CollectionLoaded(result.map_err(err_string))
        })
    }

    pub fn update(&mut self, msg: Msg) -> Cmd {
        if let Msg::CollectionLoaded(result) = msg {
            self.loaded = true;
            match result {
                Err(e) => self.err = Some(e),
                Ok((cards, owned)) => {
                    self.err = None;
                    self.cards = cards;
                    self.owned = owned;
                    self.refresh();
                }
            }
        }
        Cmd::None
    }

    /// Compares the collection with `deck` (or nothing).
    pub fn set_deck(&mut self, deck: Option<Deck>) {
        self.deck = deck;
        if self.deck.is_none() {
            self.short_only = false;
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

    /// The statusline's description of what's listed.
    pub fn crumbs(&self) -> Vec<String> {
        let mut c = Vec::new();
        if self.short_only {
            c.push("short for deck".into());
        }
        if self.owned_only {
            c.push("owned".into());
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
        if let Some(cmd) = self.handle_motion(key) {
            return cmd;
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
                return Cmd::error("No deck open: :e {deck} opens one to compare with");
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

    /// Records owning `n` copies of `card` and saves it.
    fn set_owned(&mut self, card: &Card, n: i32) -> Cmd {
        let code = card.public_code.clone();
        if n > 0 {
            self.owned.insert(code.clone(), n);
        } else {
            self.owned.remove(&code);
        }
        // Keep the cursor on the card if the list changes under it.
        self.refresh_keeping(&code);
        let store = self.store.clone();
        let note = format!("Own {n}× {}", card.display_name);
        Cmd::task(move || {
            let (text, level) = match store.lock().set_owned(&code, n) {
                Ok(()) => (note, Level::Info),
                Err(e) => (format!("Couldn't save the collection: {e:#}"), Level::Error),
            };
            Msg::Echo(Echo { text, level })
        })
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
            .filter(|(_, c)| !self.owned_only || self.owned_count(&c.public_code) > 0)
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
        let cols = Cols::new(w, self.rows.len(), self.deck.is_some());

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
            Span::raw(" "),
            Span::raw(fit("Code", CODE_W + 1)),
            Span::raw(fit("Type", TYPE_W + 1)),
            Span::raw(fit("Name", cols.name)),
            Span::raw(" ".repeat(DOMAIN_W)),
            Span::raw(pad_left("R", RARITY_W)),
        ];
        if cols.deck {
            header.push(Span::raw(pad_left("Deck", DECK_W)));
            header.push(Span::raw(pad_left("Short", SHORT_W)));
        }
        let right = vec![
            Span::styled(copies.to_string(), theme::NUMBER),
            Span::raw(" copies · "),
            Span::styled(names.to_string(), theme::NUMBER),
            Span::raw(" cards "),
        ];
        winbar(frame, area, header, right, true);

        let footer_h = u16::from(self.deck.is_some());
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

        if let Some(deck) = &self.deck {
            let foot = Rect {
                y: area.y + area.height - 1,
                height: 1,
                ..area
            };
            render_lines(frame, foot, vec![self.summary(deck)], theme::NORMAL);
        }
    }

    /// "Vex, Gloomist needs 50 cards: own 42, 8 to get (5 cards)".
    fn summary(&self, deck: &Deck) -> Line<'static> {
        let needed = self.delta.needed();
        let short = self.delta.short();
        let mut spans = vec![
            Span::styled(
                format!(" {} ", deck.name),
                theme::VARIABLE.add_modifier(Modifier::BOLD),
            ),
            Span::styled("needs ", theme::LABEL),
            Span::styled(needed.to_string(), theme::NUMBER),
            Span::styled(" cards: own ", theme::LABEL),
            Span::styled((needed - short).to_string(), theme::NUMBER),
        ];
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
            if !self.short_only {
                spans.push(Span::styled("  m", theme::FUNCTION));
                spans.push(Span::styled(" lists them", theme::COMMENT_STYLE));
            }
        }
        Line::from(spans)
    }

    fn row(&self, card: &Card, cols: &Cols, i: usize) -> Line<'static> {
        let own = self.owned_count(&card.public_code);
        let in_deck = self.deck.as_ref().is_some_and(|d| {
            d.card_count(&card.public_code) + d.sideboard_count(&card.public_code) > 0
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
        if cols.deck {
            // Counted by name: every printing of a card the deck uses shows
            // the deck's need for it.
            match self.delta.get(&card.display_name) {
                Some(need) => {
                    spans.push(Span::styled(
                        pad_left(&need.needed.to_string(), DECK_W),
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
                None => {
                    spans.push(Span::raw(" ".repeat(DECK_W + SHORT_W)));
                }
            }
        }
        Line::from(spans)
    }
}

const OWN_W: usize = 4;
const CODE_W: usize = 12;
const TYPE_W: usize = 5;
const DOMAIN_W: usize = 4;
const RARITY_W: usize = 2;
const DECK_W: usize = 6;
const SHORT_W: usize = 7;
/// Widest the name column gets.
const NAME_MAX: usize = 40;

/// Column layout for the list.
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
            + OWN_W
            + 1
            + CODE_W
            + 1
            + TYPE_W
            + 1
            + DOMAIN_W
            + RARITY_W
            + if deck { DECK_W + SHORT_W } else { 0 };
        Cols {
            num,
            name: w.saturating_sub(fixed).min(NAME_MAX),
            deck,
        }
    }
}
