//! The root UI model: owns the views, the open deck, the command line and
//! the statusline, and routes keys and messages between them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use super::analysis;
use super::cmdline::{self, CmdLine};
use super::commands::{self, Command, CompletionSource, Stat, ViewName};
use super::deckview::{self, Problems, domain_dots, summary};
use super::keys::{
    CHORD_PREFIXES, Key, assignments as assign_keys, collection as coll_keys, global,
    library as lib_keys,
};
use super::msg::{Cmd, Echo, Level, Msg, PromptKind, err_string};
use super::session::Added;
use super::text::{split_line, width};
use super::theme::{self, Mode};
use super::widgets::{fill, render_lines};
use super::{assignments, collection, decks, help, library};
use crate::models::{
    Board, CARDS_PATH, Card, CardFilter, CardQuery, Catalog, Deck, Snapshot, SortField,
    ValidationResult, Zone, domain_identity, settle_champion, settle_tokens, tokens_made,
    validate_deck,
};
use crate::store::SharedStore;

/// The session key remembering the last card data imported.
const CARDS_PATH_KEY: &str = "cards_path";

/// Name for a deck created without one.
const UNTITLED: &str = "Untitled";

/// How many deck states `u` can step back through.
const UNDO_LEVELS: usize = 100;

/// The views, in tabline order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Library,
    Decks,
    Analysis,
    Collection,
    Assignments,
}

const VIEWS: [View; 5] = [
    View::Library,
    View::Decks,
    View::Analysis,
    View::Collection,
    View::Assignments,
];

impl View {
    fn label(self) -> &'static str {
        match self {
            View::Library => "Library",
            View::Decks => "Decks",
            View::Analysis => "Analysis",
            View::Collection => "Collection",
            View::Assignments => "Assignments",
        }
    }
}

pub struct App {
    store: SharedStore,
    width: u16,
    height: u16,

    view: View,
    library: library::Model,
    decks: decks::Model,
    analysis: analysis::Model,
    collection: collection::Model,
    assignments: assignments::Model,

    active_deck: Option<Deck>,
    /// The rule check of the open deck.
    validation: ValidationResult,
    undo: Vec<Deck>,
    redo: Vec<Deck>,

    cmdline: Option<CmdLine>,
    cmd_history: Vec<String>,
    search_history: Vec<String>,
    /// The last message, shown in the command line row until a key press.
    message: Option<Echo>,
    help: bool,
    /// A chord's first key, e.g. the "g" of "gg".
    pending: Option<String>,
    count: Option<usize>,
    /// Every card tag and champion, for `:tag` and `:champion`.
    tags: Vec<String>,
    champions: Vec<String>,
}

impl App {
    /// `image_dir` caches card art; `None` disables art (and its downloads).
    pub fn new(store: SharedStore, image_dir: Option<PathBuf>) -> Self {
        let library = library::Model::new(store.clone(), image_dir.clone());
        let decks = decks::Model::new(store.clone(), image_dir);
        let analysis = analysis::Model::new(store.clone());
        // Shared, so a box filled with new cards counts as added too.
        let added = Added::default();
        let collection = collection::Model::new(store.clone(), added.clone());
        let assignments = assignments::Model::new(store.clone(), added);
        Self {
            store,
            width: 0,
            height: 0,
            view: View::Library,
            library,
            decks,
            analysis,
            collection,
            assignments,
            active_deck: None,
            validation: ValidationResult::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            cmdline: None,
            cmd_history: Vec::new(),
            search_history: Vec::new(),
            message: None,
            help: false,
            pending: None,
            count: None,
            tags: Vec::new(),
            champions: Vec::new(),
        }
    }

    pub fn init(&mut self) -> Cmd {
        Cmd::batch([
            self.library.init(),
            self.decks.init(),
            self.collection.load(),
            self.load_names(),
        ])
    }

    pub fn active_view(&self) -> View {
        self.view
    }

    pub fn active_deck(&self) -> Option<&Deck> {
        self.active_deck.as_ref()
    }

    /// The command-line message, if one is showing.
    pub fn message(&self) -> Option<&Echo> {
        self.message.as_ref()
    }

    pub fn resize(&mut self, w: u16, h: u16) {
        self.width = w;
        self.height = h;
    }

    // ── Messages ────────────────────────────────────────────────────────────

    /// Handles an async or component message. Each is delivered to the
    /// component that owns it, whichever view is showing.
    pub fn update(&mut self, msg: Msg) -> Cmd {
        match msg {
            Msg::Echo(e) => {
                self.message = Some(e);
                Cmd::None
            }
            Msg::Prompt(p) => {
                self.cmdline = Some(CmdLine::new(cmdline::Kind::Prompt(p), Vec::new()));
                Cmd::None
            }
            Msg::CardsImported(Err(e)) => Cmd::error(format!("Card import failed: {e}")),
            Msg::CardsImported(Ok(n)) => Cmd::batch([
                Cmd::echo(format!("{n} cards imported")),
                self.library.init(),
                self.load_names(),
                self.decks.reload(),
                self.collection.load(),
                self.assignments.load(),
            ]),
            Msg::PricesUpdated(Err(e)) => Cmd::error(format!("Price update failed: {e}")),
            Msg::PricesUpdated(Ok(u)) => Cmd::batch([
                Cmd::echo(format!(
                    "Prices of {} of {} printings saved for {}",
                    u.priced, u.cards, u.date
                )),
                self.library.reload_cards(),
                self.collection.load(),
                self.analysis.reload(),
            ]),
            Msg::Synced { result: Err(e), .. } => Cmd::error(format!("Sync failed: {e}")),
            Msg::Synced {
                pulled: false,
                result: Ok(report),
            } => Cmd::echo(format!("Pushed {report}")),
            Msg::Synced {
                pulled: true,
                result: Ok(report),
            } => {
                // The open deck may have changed or gone: drop it and its
                // undo history, then reopen it from the pulled decks.
                self.active_deck = None;
                self.validation = ValidationResult::default();
                self.undo.clear();
                self.redo.clear();
                self.decks.set_active(None);
                self.collection.set_deck(None);
                self.library
                    .set_diagnostics(Default::default(), Problems::default());
                Cmd::batch([
                    Cmd::echo(format!("Pulled {report}")),
                    self.collection.load(),
                    self.assignments.load(),
                    self.library.set_active_deck(None),
                    self.analysis.set_deck(None),
                    self.decks.reload_session(),
                ])
            }
            Msg::NamesLoaded { tags, champions } => {
                self.tags = tags;
                self.champions = champions;
                Cmd::None
            }

            Msg::OpenDeck(deck) => self.open_deck(deck, true),
            Msg::CloseDeck => self.close_deck_cmd(),
            Msg::NewDeck(name) => self.new_deck(name),
            Msg::AddToDeck { code, board } => self.add_to_deck(&code, board),
            Msg::RemoveFromDeck { code, board } => self.remove_from_deck(&code, board),

            Msg::DeckDeleted(Ok(id)) => {
                let mut cmds = vec![Cmd::echo("Deck deleted")];
                if self.active_deck.as_ref().is_some_and(|d| d.id == id) {
                    cmds.push(self.close_deck());
                }
                cmds.push(self.decks.update(Msg::DeckDeleted(Ok(id))));
                Cmd::batch(cmds)
            }
            Msg::Renamed { id, name, result } => {
                if result.is_ok()
                    && let Some(deck) = self.active_deck.as_mut().filter(|d| d.id == id)
                {
                    deck.name = name.clone();
                    let deck = deck.clone();
                    let _ = self.library.deck_changed(deck);
                }
                self.decks.update(Msg::Renamed { id, name, result })
            }

            msg @ (Msg::CardsLoaded { .. }
            | Msg::FilterApplied(_)
            | Msg::SetsLoaded(_)
            | Msg::ImageReady(_)) => self.library.update(msg),

            msg @ (Msg::DecksLoaded(_)
            | Msg::DeckDeleted(Err(_))
            | Msg::DeckCloned(_)
            | Msg::Exported(_)
            | Msg::DeckImported(_)) => self.decks.update(msg),

            msg @ Msg::AnalysisCardsLoaded(_) => self.analysis.update(msg),
            msg @ Msg::CollectionLoaded(_) => self.collection.update(msg),
            msg @ (Msg::AssignmentsLoaded(_) | Msg::BoxesChanged(_)) => {
                self.assignments.update(msg)
            }
        }
    }

    // ── Decks ───────────────────────────────────────────────────────────────

    /// Opens `deck` for editing in the library. `filter_playable` narrows
    /// the library to the cards its legend allows.
    fn open_deck(&mut self, mut deck: Deck, filter_playable: bool) -> Cmd {
        let switched = self.active_deck.as_ref().map(|d| &d.id) != Some(&deck.id);
        if switched {
            self.undo.clear();
            self.redo.clear();
        }
        self.view = View::Library;
        self.decks.set_active(Some(deck.id.clone()));
        let mut cmds = vec![self.save_session_cmd(deck.id.clone())];
        // A deck saved before its chosen champion was tracked gets one.
        let cards = self.deck_cards(&deck);
        // Tokens saved in the deck before they were kept apart move aside.
        let tokens = settle_tokens(&mut deck, &cards);
        if settle_champion(&mut deck, &cards) || tokens {
            cmds.push(self.save_deck_cmd(&deck));
        }
        let identity = self.decks.identity(&deck);
        if filter_playable && !identity.is_empty() {
            cmds.push(self.library.apply_filter(CardFilter {
                identity,
                // Building from what you own carries over to the next deck.
                owned: self.library.current_filter().owned,
                ..Default::default()
            }));
        }
        cmds.push(self.set_deck(deck));
        Cmd::batch(cmds)
    }

    fn close_deck(&mut self) -> Cmd {
        self.active_deck = None;
        self.validation = ValidationResult::default();
        self.undo.clear();
        self.redo.clear();
        self.decks.set_active(None);
        self.library
            .set_diagnostics(Default::default(), Problems::default());
        self.collection.set_deck(None);
        Cmd::batch([
            self.library.set_active_deck(None),
            self.analysis.set_deck(None),
            self.save_session_cmd(String::new()),
        ])
    }

    /// `:close`, or ⏎ on the open deck in the deck list: unselects the deck.
    fn close_deck_cmd(&mut self) -> Cmd {
        let Some(name) = self.active_deck.as_ref().map(|d| d.name.clone()) else {
            return Cmd::echo("No deck open");
        };
        Cmd::batch([self.close_deck(), Cmd::echo(format!("Closed \"{name}\""))])
    }

    fn new_deck(&mut self, name: String) -> Cmd {
        let name = if name.trim().is_empty() {
            UNTITLED.to_string()
        } else {
            name.trim().to_string()
        };
        let deck = Deck::new(&name);
        let store = self.store.clone();
        let mut saved = deck.clone();
        let save = Cmd::fire(move || {
            let _ = store.lock().save_deck(&mut saved);
        });
        let open = self.open_deck(deck, false);
        Cmd::batch([
            save,
            open,
            self.decks.reload(),
            Cmd::echo(format!("Created \"{name}\"")),
        ])
    }

    /// Makes `deck` the open deck's contents everywhere it shows.
    fn set_deck(&mut self, deck: Deck) -> Cmd {
        let validation = self.validate(&deck);
        self.library.set_diagnostics(
            deckview::diagnostics(&validation),
            Problems::of(&validation),
        );
        self.validation = validation;
        let same = self.active_deck.as_ref().map(|d| &d.id) == Some(&deck.id);
        self.active_deck = Some(deck.clone());
        let mut cmds = vec![if same {
            self.library.deck_changed(deck.clone())
        } else {
            self.library.set_active_deck(Some(deck.clone()))
        }];
        if self.view == View::Analysis {
            cmds.push(self.analysis.set_deck(Some(deck.clone())));
        }
        self.collection.set_deck(Some(deck));
        Cmd::batch(cmds)
    }

    /// The card data for `deck`'s cards.
    fn deck_cards(&self, deck: &Deck) -> HashMap<String, Card> {
        self.store
            .lock()
            .get_cards_by_code_map(&deck.unique_codes())
            .unwrap_or_default()
    }

    fn validate(&self, deck: &Deck) -> ValidationResult {
        validate_deck(Some(deck), &self.deck_cards(deck))
    }

    /// Records the open deck's state for `u`.
    fn checkpoint(&mut self) {
        if let Some(d) = &self.active_deck {
            self.undo.push(d.clone());
            if self.undo.len() > UNDO_LEVELS {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }

    fn add_to_deck(&mut self, code: &str, board: Board) -> Cmd {
        let Some(deck) = &self.active_deck else {
            return Cmd::None;
        };
        let mut proposed = deck.clone();
        proposed.add_to(board, code);
        // A matching champion unit, or a legend for one already in the deck,
        // fills the chosen champion's place.
        let cards = self.deck_cards(&proposed);
        settle_champion(&mut proposed, &cards);
        // A token is kept with the deck, not in it.
        let token = board != Board::Tokens && settle_tokens(&mut proposed, &cards);
        // Refuse a card that would itself break a rule. Problems it causes
        // elsewhere (e.g. a new legend putting other cards off-domain) are
        // allowed, and show as diagnostics.
        let validation = validate_deck(Some(&proposed), &cards);
        if let Some(err) = validation
            .new_errors(&self.validation)
            .into_iter()
            .find(|e| e.cards.iter().any(|c| c == code))
        {
            return Cmd::error(format!("Not added: {}", err.message));
        }
        self.checkpoint();
        let note = match cards.get(code).filter(|_| token) {
            Some(c) => Cmd::echo(format!(
                "{}× {} kept with the deck's tokens",
                proposed.token_count(code),
                c.display_name
            )),
            None => Cmd::None,
        };
        Cmd::batch([self.save_deck_cmd(&proposed), self.set_deck(proposed), note])
    }

    fn remove_from_deck(&mut self, code: &str, board: Board) -> Cmd {
        let Some(deck) = &self.active_deck else {
            return Cmd::None;
        };
        let mut proposed = deck.clone();
        // A token comes out of the tokens, wherever x was pressed.
        let board = if board != Board::Tokens && deck.token_count(code) > 0 {
            Board::Tokens
        } else {
            board
        };
        proposed.remove_from(board, code);
        if proposed == *deck {
            return Cmd::None;
        }
        // Another matching champion unit takes the chosen champion's place.
        let cards = self.deck_cards(&proposed);
        settle_champion(&mut proposed, &cards);
        self.checkpoint();
        Cmd::batch([self.save_deck_cmd(&proposed), self.set_deck(proposed)])
    }

    /// `:tokens`: keeps one of each token the open deck's cards make with
    /// it.
    fn add_tokens_made(&mut self) -> Cmd {
        let Some(deck) = &self.active_deck else {
            return Self::no_deck();
        };
        let query = CardQuery {
            filter: CardFilter {
                all_printings: true,
                ..Default::default()
            },
            sort_by: SortField::Code,
            ..Default::default()
        };
        let all = match self.store.lock().query_cards(&query) {
            Ok(cards) => cards,
            Err(e) => return Cmd::error(format!("{e:#}")),
        };
        let tokens: Vec<Card> = all.into_iter().filter(Card::is_token).collect();
        let cards = self.deck_cards(deck);
        let made = tokens_made(deck, &cards, &tokens);
        if made.is_empty() {
            return Cmd::echo(if deck.tokens.is_empty() {
                "No tokens to add: the deck's cards make none"
            } else {
                "The deck already keeps every token its cards make"
            });
        }
        let mut proposed = deck.clone();
        for t in &made {
            proposed.add_to(Board::Tokens, &t.public_code);
        }
        let names: Vec<String> = made
            .iter()
            .map(|t| format!("{} ({})", t.display_name, t.public_code))
            .collect();
        self.checkpoint();
        Cmd::batch([
            self.save_deck_cmd(&proposed),
            self.set_deck(proposed),
            Cmd::echo(format!("Tokens added: {}", names.join(", "))),
        ])
    }

    fn undo_redo(&mut self, redo: bool) -> Cmd {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(deck) = from.pop() else {
            return Cmd::echo(if redo {
                "Already at newest change"
            } else {
                "Already at oldest change"
            });
        };
        if let Some(current) = &self.active_deck {
            to.push(current.clone());
        }
        let note = format!(
            "{}: {} cards",
            if redo { "Redo" } else { "Undo" },
            deck.total_cards()
        );
        Cmd::batch([
            self.save_deck_cmd(&deck),
            self.set_deck(deck),
            Cmd::echo(note),
        ])
    }

    fn save_session_cmd(&self, deck_id: String) -> Cmd {
        let store = self.store.clone();
        Cmd::fire(move || {
            let _ = store.lock().set_session_value("active_deck_id", &deck_id);
        })
    }

    fn save_deck_cmd(&self, deck: &Deck) -> Cmd {
        let store = self.store.clone();
        let mut deck = deck.clone();
        Cmd::fire(move || {
            let _ = store.lock().save_deck(&mut deck);
        })
    }

    fn quit(&self) -> Cmd {
        if let Some(deck) = &self.active_deck {
            let _ = self
                .store
                .lock()
                .set_session_value("active_deck_id", &deck.id);
        }
        Cmd::Quit
    }

    fn load_names(&self) -> Cmd {
        let store = self.store.clone();
        Cmd::task(move || {
            let store = store.lock();
            Msg::NamesLoaded {
                tags: store.get_all_tags().unwrap_or_default(),
                champions: store.get_all_champions().unwrap_or_default(),
            }
        })
    }

    // ── Keys ────────────────────────────────────────────────────────────────

    pub fn handle_key(&mut self, key: &Key) -> Cmd {
        if self.cmdline.is_some() {
            return self.handle_cmdline_key(key);
        }
        self.message = None;
        if self.help {
            self.help = false;
            return Cmd::None;
        }
        if key.name == "ctrl+c" {
            return self.quit();
        }
        // Floats take every key.
        match self.view {
            View::Library if self.library.capturing() => return self.library.handle_key(key),
            View::Decks if self.decks.capturing() => return self.decks.handle_key(key),
            View::Collection if self.collection.capturing() => {
                return self.collection.handle_key(key);
            }
            View::Assignments if self.assignments.capturing() => {
                return self.assignments.handle_key(key);
            }
            _ => {}
        }

        // Assemble counts and chords.
        let mut key = match self.pending.take() {
            Some(prefix) => Key::chord(&prefix, key),
            None => {
                if CHORD_PREFIXES.contains(&key.name.as_str()) {
                    self.pending = Some(key.name.clone());
                    return Cmd::None;
                }
                if let Some(n) = key.count_digit(self.count) {
                    self.count = Some(n);
                    return Cmd::None;
                }
                key.clone()
            }
        };
        if key.name == "esc" && self.count.is_some() {
            self.count = None;
            return Cmd::None;
        }
        key.count = self.count.take();

        if key.is(&global::QUIT) {
            return self.quit();
        }
        if key.is(&global::CMDLINE) {
            self.cmdline = Some(CmdLine::new(
                cmdline::Kind::Command,
                self.cmd_history.clone(),
            ));
            return Cmd::None;
        }
        if key.is(&global::HELP) {
            self.help = true;
            return Cmd::None;
        }
        if key.is(&global::NEXT_VIEW) || key.is(&global::PREV_VIEW) {
            let i = VIEWS.iter().position(|v| *v == self.view).unwrap_or(0);
            let step = if key.is(&global::NEXT_VIEW) {
                1
            } else {
                VIEWS.len() - 1
            };
            return self.switch_view(VIEWS[(i + step * key.times()) % VIEWS.len()]);
        }
        for (binding, view) in [
            (global::VIEW_LIBRARY, View::Library),
            (global::VIEW_DECKS, View::Decks),
            (global::VIEW_ANALYSIS, View::Analysis),
            (global::VIEW_COLLECTION, View::Collection),
            (global::VIEW_ASSIGNMENTS, View::Assignments),
        ] {
            if key.is(&binding) {
                return self.switch_view(view);
            }
        }
        if key.is(&global::UNDO) {
            return self.undo_redo(false);
        }
        if key.is(&global::REDO) {
            return self.undo_redo(true);
        }
        if self.view == View::Assignments && key.is(&assign_keys::LINK) {
            if self.assignments.selected_box().is_none() {
                return Cmd::error(self.assignments.pick_box_hint("link"));
            }
            self.cmdline = Some(
                CmdLine::new(cmdline::Kind::Command, self.cmd_history.clone()).with_text("link "),
            );
            return Cmd::None;
        }
        // d with no deck to compare with: name one.
        if self.view == View::Collection
            && key.is(&coll_keys::DECK_ONLY)
            && !self.collection.has_deck()
        {
            self.cmdline = Some(
                CmdLine::new(cmdline::Kind::Command, self.cmd_history.clone())
                    .with_text("compare "),
            );
            return Cmd::None;
        }
        if matches!(
            self.view,
            View::Library | View::Collection | View::Assignments
        ) && key.is(&lib_keys::SEARCH)
        {
            self.cmdline = Some(CmdLine::new(
                cmdline::Kind::Search,
                self.search_history.clone(),
            ));
            return Cmd::None;
        }

        match self.view {
            View::Library => self.library.handle_key(&key),
            View::Decks => self.decks.handle_key(&key),
            View::Analysis => self.analysis.handle_key(&key),
            View::Collection => self.collection.handle_key(&key),
            View::Assignments => self.assignments.handle_key(&key),
        }
    }

    fn switch_view(&mut self, view: View) -> Cmd {
        self.view = view;
        match view {
            View::Library => Cmd::None,
            View::Decks => self.decks.reload(),
            View::Analysis => self.analysis.set_deck(self.active_deck.clone()),
            // Boxes and the collection change each other: reload.
            View::Collection => {
                self.collection.set_deck(self.active_deck.clone());
                self.collection.load()
            }
            View::Assignments => self.assignments.load(),
        }
    }

    fn handle_cmdline_key(&mut self, key: &Key) -> Cmd {
        let Some(line) = &mut self.cmdline else {
            return Cmd::None;
        };
        match line.handle_key(key) {
            cmdline::Action::None => Cmd::None,
            cmdline::Action::Changed => match line.kind {
                cmdline::Kind::Search => {
                    let text = line.text();
                    match self.view {
                        View::Collection => self.collection.search_preview(&text),
                        View::Assignments => self.assignments.search_preview(&text),
                        _ => self.library.search_preview(&text),
                    }
                }
                _ => Cmd::None,
            },
            cmdline::Action::Complete => {
                let before = line.before_cursor();
                let src = CompletionSource {
                    decks: self.decks.deck_names(),
                    sets: self.library.sets().iter().map(|s| s.code.clone()).collect(),
                    tags: self.tags.clone(),
                    champions: self.champions.clone(),
                    files: decks::txt_files(),
                    json_files: decks::json_files(),
                };
                let (start, items) = commands::complete(&before, &src);
                if let Some(line) = &mut self.cmdline {
                    line.set_completions(start, items);
                }
                Cmd::None
            }
            cmdline::Action::Cancel => {
                let line = self.cmdline.take().expect("checked above");
                match line.kind {
                    cmdline::Kind::Search => match self.view {
                        View::Collection => self.collection.search_cancel(),
                        View::Assignments => self.assignments.search_cancel(),
                        _ => self.library.search_cancel(),
                    },
                    _ => Cmd::None,
                }
            }
            cmdline::Action::Submit(text) => {
                let line = self.cmdline.take().expect("checked above");
                match line.kind {
                    cmdline::Kind::Command => {
                        remember(&mut self.cmd_history, &text);
                        self.run_command(&text)
                    }
                    cmdline::Kind::Search => {
                        remember(&mut self.search_history, &text);
                        match self.view {
                            View::Collection => self.collection.search_commit(&text),
                            View::Assignments => self.assignments.search_commit(&text),
                            _ => self.library.search_commit(&text),
                        }
                    }
                    cmdline::Kind::Prompt(p) => self.answer_prompt(p.kind, text),
                }
            }
        }
    }

    fn answer_prompt(&mut self, kind: PromptKind, text: String) -> Cmd {
        let text = text.trim().to_string();
        match kind {
            PromptKind::NewDeck => self.new_deck(text),
            PromptKind::Rename { id } if !text.is_empty() => self.decks.rename(id, text),
            PromptKind::Rename { .. } => Cmd::None,
            PromptKind::Clone { deck } => {
                let name = if text.is_empty() {
                    format!("{} (copy)", deck.name)
                } else {
                    text
                };
                self.decks.clone_deck(*deck, name)
            }
            PromptKind::ConfirmDelete { id } => self.decks.delete(id),
            PromptKind::CollectionEntry => self.collection.enter(&text),
            PromptKind::NewBox if !text.is_empty() => self.assignments.create_box(text),
            PromptKind::RenameBox { id } if !text.is_empty() => {
                self.assignments.rename_box(id, text)
            }
            PromptKind::NewBox | PromptKind::RenameBox { .. } => Cmd::None,
            PromptKind::ConfirmDeleteBox { id } => self.assignments.delete_box(id),
        }
    }

    /// `:push` and `:pull`.
    fn sync(&self, pull: bool, force: bool) -> Cmd {
        use crate::sync;
        let config = match sync::Config::require() {
            Ok(c) => c,
            Err(e) => return Cmd::error(format!("Sync failed: {e:#}")),
        };
        let store = self.store.clone();
        let name = config.database_name.clone();
        Cmd::batch([
            Cmd::echo(if pull {
                format!("Pulling decks and collection from \"{name}\"…")
            } else {
                format!("Pushing decks and collection to \"{name}\"…")
            }),
            Cmd::task(move || {
                let mut remote = config.remote();
                let result = if pull {
                    sync::pull(&store, &mut remote, force, sync::backup_path().as_deref())
                } else {
                    sync::push(&store, &mut remote, force)
                };
                let result = result.map_err(|e| {
                    let hint = match e.downcast_ref::<sync::Conflict>() {
                        Some(_) if pull => " (:pull! to overwrite them)",
                        Some(_) => " (:push! to overwrite it)",
                        None => "",
                    };
                    format!("{}{hint}", err_string(e))
                });
                Msg::Synced {
                    pulled: pull,
                    result,
                }
            }),
        ])
    }

    fn no_deck() -> Cmd {
        Cmd::error("No deck open: :e {deck} opens one, :new creates one")
    }

    fn run_command(&mut self, line: &str) -> Cmd {
        let cmd = match commands::parse(line) {
            Ok(c) => c,
            Err(e) if e.is_empty() => return Cmd::None,
            Err(e) => return Cmd::error(e),
        };
        self.run(cmd)
    }

    fn run(&mut self, cmd: Command) -> Cmd {
        match cmd {
            Command::Quit => self.quit(),
            Command::Write => {
                let Some(deck) = self.active_deck.clone() else {
                    return Self::no_deck();
                };
                Cmd::batch([
                    self.save_deck_cmd(&deck),
                    Cmd::echo(format!(
                        "\"{}\" {} cards written",
                        deck.name,
                        deck.total_cards()
                    )),
                ])
            }
            Command::WriteQuit => {
                if let Some(deck) = &self.active_deck {
                    let _ = self.store.lock().save_deck(&mut deck.clone());
                }
                self.quit()
            }
            Command::Edit(name) => match self.decks.find(&name) {
                Ok(deck) => self.open_deck(deck, true),
                Err(e) => Cmd::error(e),
            },
            Command::Close => self.close_deck_cmd(),
            Command::New(name) => self.new_deck(name),
            Command::Rename(name) => {
                let Some(deck) = self.active_deck.clone() else {
                    return Self::no_deck();
                };
                self.decks.rename(deck.id, name)
            }
            Command::Clone(name) => {
                let Some(deck) = self.active_deck.clone() else {
                    return Self::no_deck();
                };
                let name = if name.is_empty() {
                    format!("{} (copy)", deck.name)
                } else {
                    name
                };
                self.decks.clone_deck(deck, name)
            }
            Command::Import(arg) if arg.is_empty() => {
                self.view = View::Decks;
                self.decks.open_import_menu();
                self.decks.reload()
            }
            Command::Import(arg) => self.decks.import(&arg),
            Command::Export(kind) => {
                let Some(deck) = self.active_deck.clone() else {
                    return Self::no_deck();
                };
                match kind {
                    Some(k) => self.decks.export(&deck, k),
                    None => {
                        self.view = View::Decks;
                        self.decks.open_export_menu(deck);
                        self.decks.reload()
                    }
                }
            }
            Command::ImportCards(arg) => {
                let remembered = self
                    .store
                    .lock()
                    .get_session_value(CARDS_PATH_KEY)
                    .unwrap_or_default();
                let cwd = std::env::current_dir().unwrap_or_default();
                let data_dir = crate::store::data_dir().ok();
                let path = match cards_path(&arg, &remembered, &cwd, data_dir.as_deref()) {
                    Ok(p) => p,
                    Err(e) => return Cmd::error(e),
                };
                let store = self.store.clone();
                Cmd::batch([
                    Cmd::echo(format!("Importing {}…", path.display())),
                    Cmd::task(move || {
                        let mut store = store.lock();
                        let result = store.import_cards_from_json(&path);
                        if result.is_ok() {
                            // Re-imports find it again from any directory.
                            let _ =
                                store.set_session_value(CARDS_PATH_KEY, &path.to_string_lossy());
                        }
                        Msg::CardsImported(result.map_err(err_string))
                    }),
                ])
            }
            Command::UpdateCards => {
                let Ok(dir) = crate::store::data_dir() else {
                    return Cmd::error("Can't find the app's data directory");
                };
                let store = self.store.clone();
                Cmd::batch([
                    Cmd::echo("Fetching card data from Riot's card gallery…"),
                    Cmd::task(move || {
                        let result = update_cards(&store, &dir.join("cards.json"));
                        Msg::CardsImported(result.map_err(err_string))
                    }),
                ])
            }
            Command::UpdatePrices => {
                let store = self.store.clone();
                Cmd::batch([
                    Cmd::echo("Fetching card prices…"),
                    Cmd::task(move || {
                        let result =
                            crate::prices::update(&store, &mut crate::gallery::Http::default());
                        Msg::PricesUpdated(result.map_err(err_string))
                    }),
                ])
            }
            Command::Push { force } => self.sync(false, force),
            Command::Session { reset } => {
                let load = if self.view == View::Collection {
                    Cmd::None
                } else {
                    self.switch_view(View::Collection)
                };
                let note = if reset {
                    self.collection.reset_added()
                } else {
                    self.collection.show_added()
                };
                Cmd::batch([load, note])
            }
            Command::Pull { force } => self.sync(true, force),
            Command::View(v) => self.switch_view(match v {
                ViewName::Library => View::Library,
                ViewName::Decks => View::Decks,
                ViewName::Analysis => View::Analysis,
                ViewName::Collection => View::Collection,
                ViewName::Assignments => View::Assignments,
            }),
            Command::Link(_) | Command::Unlink if self.view != View::Assignments => {
                Cmd::error("Pick a box in Assignments (%) first, then :link {deck}")
            }
            Command::Link(name) => match self.decks.find(&name) {
                Ok(deck) => self.assignments.link(Some(&deck)),
                Err(e) => Cmd::error(e),
            },
            Command::Unlink => self.assignments.link(None),
            Command::Compare(name) => {
                let deck = match name.as_str() {
                    "" => None,
                    name => match self.decks.find(name) {
                        Ok(deck) => Some(deck),
                        Err(e) => return Cmd::error(e),
                    },
                };
                // Chosen first, so the reload a view switch starts keeps it.
                let note = self.collection.compare(deck);
                let load = if self.view == View::Collection {
                    Cmd::None
                } else {
                    self.switch_view(View::Collection)
                };
                Cmd::batch([note, load])
            }
            Command::Search(text) => {
                self.view = View::Library;
                self.library.search_commit(&text)
            }
            Command::NoHlSearch => self.library.nohlsearch(),
            Command::Filter if self.view == View::Collection => {
                self.collection.open_filter_picker()
            }
            Command::Filter if self.view == View::Assignments => {
                self.assignments.open_filter_picker()
            }
            Command::Filter => {
                self.view = View::Library;
                self.library.open_filter_picker()
            }
            Command::NoFilter if self.view == View::Collection => self.collection.clear_filters(),
            Command::NoFilter if self.view == View::Assignments => self.assignments.clear_filters(),
            Command::NoFilter => {
                self.view = View::Library;
                self.library.clear_filters()
            }
            Command::Domains(domains) => self.refine(|f| f.domains = domains),
            Command::Playable => {
                let Some(deck) = self.active_deck.clone() else {
                    return Self::no_deck();
                };
                let identity = domain_identity(&deck, self.library.deck_cards());
                if identity.is_empty() {
                    return Cmd::error("The open deck has no legend yet");
                }
                self.refine(|f| f.identity = identity)
            }
            Command::Rarities(rarities) => self.refine(|f| f.rarities = rarities),
            Command::Type(t) => self.refine(|f| f.types = t.into_iter().collect()),
            Command::Sets(codes) => {
                let known: Vec<String> =
                    self.library.sets().iter().map(|s| s.code.clone()).collect();
                if let Some(bad) = codes.iter().find(|c| !known.contains(c)) {
                    return Cmd::error(format!("Unknown set: {bad}"));
                }
                self.refine(|f| f.set_codes = codes)
            }
            Command::Tag(name) => match find_name(&self.tags, &name) {
                Ok(tag) => self.refine(|f| f.tag = tag),
                Err(()) => Cmd::error(format!("Unknown tag: {name}")),
            },
            Command::Champion(name) => match find_name(&self.champions, &name) {
                Ok(champion) => self.refine(|f| {
                    f.description = if champion.is_empty() {
                        String::new()
                    } else {
                        format!("{champion} cards")
                    };
                    f.champion = champion;
                }),
                Err(()) => Cmd::error(format!("Unknown champion: {name}")),
            },
            Command::Range(stat, lo, hi) => self.refine(|f| match stat {
                Stat::Energy => (f.min_energy, f.max_energy) = (lo, hi),
                Stat::Power => (f.min_power, f.max_power) = (lo, hi),
                Stat::Might => (f.min_might, f.max_might) = (lo, hi),
            }),
            Command::PriceRange(lo, hi) => self.refine(|f| (f.min_price, f.max_price) = (lo, hi)),
            Command::Sort(field, order) if self.view == View::Collection => {
                self.collection.set_sort(field, order)
            }
            Command::Sort(field, order) => {
                self.view = View::Library;
                self.library.set_sort(field, order)
            }
            Command::Printings => self.refine(|f| f.all_printings = !f.all_printings),
            Command::Links => {
                self.view = View::Library;
                self.library.links()
            }
            Command::Draw => {
                if self.active_deck.is_none() {
                    return Self::no_deck();
                }
                let load = if self.view == View::Analysis {
                    Cmd::None
                } else {
                    self.switch_view(View::Analysis)
                };
                Cmd::batch([load, self.analysis.draw()])
            }
            Command::Tokens => self.add_tokens_made(),
            Command::Undo => self.undo_redo(false),
            Command::Redo => self.undo_redo(true),
            Command::Help => {
                self.help = true;
                Cmd::None
            }
        }
    }

    /// Changes part of the library filter and shows the library.
    fn refine(&mut self, change: impl FnOnce(&mut CardFilter)) -> Cmd {
        self.view = View::Library;
        let mut f = self.library.current_filter().clone();
        change(&mut f);
        self.library.apply_filter(f)
    }

    // ── View ────────────────────────────────────────────────────────────────

    fn mode(&self) -> Mode {
        match &self.cmdline {
            Some(c) => match c.kind {
                cmdline::Kind::Prompt(_) => Mode::Insert,
                _ => Mode::Command,
            },
            None if (self.view == View::Library && self.library.capturing())
                || (self.view == View::Decks && self.decks.capturing())
                || (self.view == View::Collection && self.collection.capturing())
                || (self.view == View::Assignments && self.assignments.capturing()) =>
            {
                Mode::Picker
            }
            None => Mode::Normal,
        }
    }

    pub fn render(&self, frame: &mut Frame) {
        let area = frame.area();
        fill(frame, area, theme::NORMAL);
        if area.height < 4 {
            return;
        }
        let tab = Rect { height: 1, ..area };
        let body = Rect {
            y: area.y + 1,
            height: area.height - 3,
            ..area
        };
        let status = Rect {
            y: area.y + area.height - 2,
            height: 1,
            ..area
        };
        let cmd = Rect {
            y: area.y + area.height - 1,
            height: 1,
            ..area
        };

        self.render_tabline(frame, tab);
        match self.view {
            View::Library => self.library.render(frame, body),
            View::Decks => self.decks.render(frame, body),
            View::Analysis => self.analysis.render(frame, body),
            View::Collection => self.collection.render(frame, body),
            View::Assignments => self.assignments.render(frame, body),
        }
        self.render_statusline(frame, status);

        match (&self.cmdline, &self.message) {
            (Some(line), _) => {
                line.render(frame, cmd);
                line.render_menu(frame, area, cmd.y);
            }
            (None, Some(m)) => {
                let style = match m.level {
                    Level::Info => theme::NORMAL,
                    Level::Warn => theme::MSG_WARN,
                    Level::Error => theme::MSG_ERROR,
                };
                render_lines(
                    frame,
                    cmd,
                    vec![Line::styled(m.text.clone(), style)],
                    theme::NORMAL,
                );
            }
            (None, None) => {}
        }
        if self.help {
            help::render(frame, body, self.view);
        }
    }

    /// The views as tabs, and the open deck on the right.
    fn render_tabline(&self, frame: &mut Frame, area: Rect) {
        let mut left = Vec::new();
        for v in VIEWS {
            if v == self.view {
                left.push(Span::styled("▎", theme::TABLINE_INDICATOR));
                left.push(Span::styled(format!("{} ", v.label()), theme::TABLINE_SEL));
            } else {
                left.push(Span::styled(format!(" {} ", v.label()), theme::TABLINE));
            }
        }
        let mut right = Vec::new();
        match &self.active_deck {
            Some(deck) => {
                let domains = self.library.deck_domains();
                right.extend(
                    domain_dots(&domains)
                        .into_iter()
                        .map(|s| s.patch_style(ratatui::style::Style::new().bg(theme::BG_DARK))),
                );
                if !domains.is_empty() {
                    right.push(Span::styled(" ", theme::TABLINE));
                }
                right.push(Span::styled(
                    deck.name.clone(),
                    theme::TABLINE.fg(theme::FG),
                ));
                right.push(Span::styled(" ", theme::TABLINE));
                let main = deck.zone_count(Zone::Main, self.library.deck_cards());
                right.extend(
                    summary(main, Problems::of(&self.validation))
                        .into_iter()
                        .map(|s| s.patch_style(theme::TABLINE)),
                );
            }
            None => right.push(Span::styled("no deck open", theme::TABLINE)),
        }
        right.push(Span::styled(
            "  RIFT SHELL ",
            theme::TABLINE.fg(theme::FG).add_modifier(Modifier::BOLD),
        ));
        let line = split_line(left, right, area.width.into(), theme::TABLINE);
        render_lines(frame, area, vec![line], theme::TABLINE);
    }

    /// Lualine-style: mode, view and filter on the left; pending keys and
    /// position on the right.
    fn render_statusline(&self, frame: &mut Frame, area: Rect) {
        let mode = self.mode();
        let mut left = vec![
            Span::styled(format!(" {} ", mode.label()), mode.style()),
            Span::styled(format!(" {} ", self.view.label()), theme::STATUS_B),
        ];
        let crumbs: Vec<String> = match self.view {
            View::Library => {
                let mut c = library::filter_crumbs(self.library.current_filter());
                if !self.library.filter_active() {
                    c = vec!["filters off".into()];
                } else if self.library.focus() == library::Focus::Deck {
                    c.insert(0, "deck".into());
                }
                let (field, order) = self.library.sort();
                c.extend(library::sort_crumb(field, order));
                c
            }
            View::Decks if self.decks.preview_focused() => vec!["preview".into()],
            View::Decks => Vec::new(),
            View::Analysis => self.active_deck.iter().map(|d| d.name.clone()).collect(),
            View::Collection => self.collection.crumbs(),
            View::Assignments => {
                let mut c = self.assignments.crumbs();
                if self.assignments.focus() == assignments::Focus::Boxes {
                    c.insert(0, "boxes".into());
                }
                c
            }
        };
        for (i, c) in crumbs.into_iter().enumerate() {
            let sep = if i == 0 { "  " } else { " › " };
            left.push(Span::styled(sep, theme::STATUS_DIM));
            left.push(Span::styled(c, theme::STATUS_LINE));
        }

        let mut right = Vec::new();
        let showcmd: String = self
            .count
            .map(|c| c.to_string())
            .into_iter()
            .chain(self.pending.clone())
            .collect();
        if !showcmd.is_empty() {
            right.push(Span::styled(format!("{showcmd}  "), theme::STATUS_LINE));
        }
        let ruler = match self.view {
            View::Library => Some(self.library.ruler()),
            View::Decks => Some(self.decks.ruler()),
            View::Analysis => None,
            View::Collection => Some(self.collection.ruler()),
            View::Assignments => Some(self.assignments.ruler()),
        };
        if let Some((cursor, top, height, total)) = ruler.filter(|r| r.3 > 0) {
            right.push(Span::styled(
                format!(" {} ", scroll_percent(top, height, total)),
                theme::STATUS_B,
            ));
            right.push(Span::styled(
                format!(" {}:{total} ", cursor + 1),
                mode.style(),
            ));
        }
        let w = area.width as usize;
        let right_w: usize = right.iter().map(|s| width(&s.content)).sum();
        let line = split_line(left, right, w.max(right_w), theme::STATUS_LINE);
        render_lines(frame, area, vec![line], theme::STATUS_LINE);
    }
}

/// Where the window is in its buffer, as Vim's ruler puts it: "All" when
/// everything shows, "Top"/"Bot" at either end, else how far down the top
/// line is.
fn scroll_percent(top: usize, height: usize, total: usize) -> String {
    let bottom_visible = top + height >= total;
    match (top == 0, bottom_visible) {
        (true, true) => "All".into(),
        (true, false) => "Top".into(),
        (false, true) => "Bot".into(),
        (false, false) => format!("{}%", top * 100 / (total - height).max(1)),
    }
}

/// The card data `:importcards` loads: `arg` if given (with `~` expanded,
/// relative to `cwd`), else the last file imported, else [`CARDS_PATH`]
/// (the repository's snapshot) under `cwd`, else `cards.json` in the app's
/// data directory.
fn cards_path(
    arg: &str,
    remembered: &str,
    cwd: &Path,
    data_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    let arg = arg.trim();
    if !arg.is_empty() {
        let expanded = match arg.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => dirs::home_dir()
                .map(|h| h.join(rest.trim_start_matches('/')))
                .ok_or("Can't find the home directory")?,
            _ => PathBuf::from(arg),
        };
        let path = cwd.join(expanded);
        return if path.is_file() {
            Ok(path)
        } else {
            Err(format!("No such file: {}", path.display()))
        };
    }
    let mut tried = Vec::new();
    let candidates = [
        (!remembered.is_empty()).then(|| PathBuf::from(remembered)),
        Some(cwd.join(CARDS_PATH)),
        data_dir.map(|d| d.join("cards.json")),
    ];
    for path in candidates.into_iter().flatten() {
        if path.is_file() {
            return Ok(path);
        }
        tried.push(path.display().to_string());
    }
    Err(format!(
        "No card data found (tried {}); give a path: :importcards {{file}}",
        tried.join(", ")
    ))
}

/// `:updatecards`: fetches the card data from Riot, checks it against the
/// cards already imported, saves it to `path` (for `:importcards` to reload
/// offline) and imports it. Returns the number of cards imported.
fn update_cards(store: &SharedStore, path: &Path) -> anyhow::Result<usize> {
    use crate::gallery;
    let snapshot = gallery::fetch_snapshot(&mut gallery::Http::default())?;
    let (count, sets) = {
        let store = store.lock();
        let all = CardFilter {
            all_printings: true,
            ..Default::default()
        };
        let sets: Vec<String> = store.get_all_sets()?.into_iter().map(|s| s.code).collect();
        (store.count_cards(&all)?, sets)
    };
    gallery::check_refresh(&snapshot, count, &sets)?;
    // Cards the gallery stopped listing stay in the database regardless
    // (importing never deletes); keep them in the saved file too.
    let mut snapshot = snapshot;
    if let Ok(old) = Snapshot::load(path) {
        gallery::carry_forward(&mut snapshot, &old);
    }
    snapshot.save(path)?;
    let mut store = store.lock();
    let n = store.import_catalog(&Catalog::from(snapshot))?;
    let _ = store.set_session_value(CARDS_PATH_KEY, &path.to_string_lossy());
    Ok(n)
}

/// The entry of `names` equal to `name` ignoring case; "" for "". `Err` if
/// there's none.
fn find_name(names: &[String], name: &str) -> Result<String, ()> {
    if name.is_empty() {
        return Ok(String::new());
    }
    names
        .iter()
        .find(|n| n.eq_ignore_ascii_case(name))
        .cloned()
        .ok_or(())
}

/// Adds a history entry, moving a repeat to the end.
fn remember(history: &mut Vec<String>, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    history.retain(|h| h != text);
    history.push(text.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_card_data() {
        let root = std::env::temp_dir().join(format!("rift-shell-cards-{}", uuid::Uuid::new_v4()));
        let (repo, data, elsewhere) = (
            root.join("repo"),
            root.join("appdata"),
            root.join("elsewhere"),
        );
        let repo_cards = repo.join(CARDS_PATH);
        for d in [
            repo_cards.parent().unwrap().to_path_buf(),
            data.clone(),
            elsewhere.clone(),
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(&repo_cards, "[]").unwrap();

        // From the repo, the conventional relative path.
        assert_eq!(
            cards_path("", "", &repo, Some(&data)),
            Ok(repo_cards.clone())
        );
        // Elsewhere, nothing to find until a path is given or remembered.
        let err = cards_path("", "", &elsewhere, Some(&data)).unwrap_err();
        assert!(err.contains("No card data found"), "{err}");
        let remembered = repo_cards.to_string_lossy();
        assert_eq!(
            cards_path("", &remembered, &elsewhere, Some(&data)),
            Ok(repo_cards.clone())
        );
        // Then the app's data directory.
        std::fs::write(data.join("cards.json"), "[]").unwrap();
        assert_eq!(
            cards_path("", "", &elsewhere, Some(&data)),
            Ok(data.join("cards.json"))
        );
        // Explicit paths resolve against the working directory.
        let relative = format!("../repo/{CARDS_PATH}");
        assert_eq!(
            cards_path(&relative, "", &elsewhere, None),
            Ok(elsewhere.join(&relative))
        );
        assert!(
            cards_path("nope.json", "", &elsewhere, None)
                .unwrap_err()
                .contains("No such file")
        );
        // `~` is the home directory.
        let home = dirs::home_dir().unwrap();
        let err = cards_path("~/no-such-cards.json", "", &elsewhere, None).unwrap_err();
        assert!(
            err.contains(&home.join("no-such-cards.json").display().to_string()),
            "{err}"
        );

        let _ = std::fs::remove_dir_all(root);
    }
}
