//! The message/command plumbing of the Elm-style UI loop.
//!
//! Components return a [`Cmd`] from their update functions. Immediate
//! messages are processed right after the current update; tasks run on a
//! background thread and deliver their result as a [`Msg`] later.

use std::collections::HashMap;

use crate::models::{Board, Card, CardFilter, CardSet, Deck, StorageBox, ValidationResult};

/// Results are carried as display-ready error strings (`"context: cause"`).
pub type MsgResult<T> = Result<T, String>;

pub fn err_string(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[derive(Debug)]
#[allow(clippy::large_enum_variant)] // short-lived; moved once per update
pub enum Msg {
    // ── Root ────────────────────────────────────────────────────────────
    /// Show a message in the command line.
    Echo(Echo),
    /// Ask for text (or a y/n answer) in the command line.
    Prompt(Prompt),
    /// `:importcards` finished.
    CardsImported(MsgResult<usize>),
    /// `:updateprices` finished.
    PricesUpdated(MsgResult<crate::prices::Updated>),
    /// `:push` (`pulled` false) or `:pull` finished: what moved.
    Synced {
        pulled: bool,
        result: MsgResult<crate::sync::Report>,
    },
    /// Every card tag and champion, for completing `:tag` and `:champion`.
    NamesLoaded {
        tags: Vec<String>,
        champions: Vec<String>,
    },

    // ── Library ─────────────────────────────────────────────────────────
    /// The card list for load number `generation`, plus the active deck's
    /// cards.
    CardsLoaded {
        generation: u64,
        result: MsgResult<(Vec<Card>, HashMap<String, Card>)>,
    },
    FilterApplied(CardFilter),
    SetsLoaded(MsgResult<Vec<CardSet>>),
    /// Add a copy of the card with this code to `board`.
    AddToDeck {
        code: String,
        board: Board,
    },
    /// Remove a copy of the card with this code from `board`.
    RemoveFromDeck {
        code: String,
        board: Board,
    },
    /// A card's art finished downloading (or failed; the placeholder shows).
    ImageReady(String),

    // ── Decks ───────────────────────────────────────────────────────────
    /// Make this the active deck and edit it in the library.
    OpenDeck(Deck),
    /// Close the active deck, leaving no deck selected.
    CloseDeck,
    /// Create a deck with this name and open it.
    NewDeck(String),
    DeckDeleted(MsgResult<String>),
    DecksLoaded(MsgResult<DecksLoaded>),
    Renamed {
        id: String,
        name: String,
        result: MsgResult<()>,
    },
    DeckCloned(MsgResult<Deck>),
    Exported(MsgResult<ExportOutcome>),
    DeckImported(MsgResult<String>),

    // ── Collection ──────────────────────────────────────────────────────
    CollectionLoaded(MsgResult<CollectionData>),

    // ── Assignments ─────────────────────────────────────────────────────
    AssignmentsLoaded(MsgResult<AssignmentsData>),
    /// A box was created, renamed, deleted or linked: what happened.
    BoxesChanged(MsgResult<String>),

    // ── Analysis ────────────────────────────────────────────────────────
    AnalysisCardsLoaded(MsgResult<HashMap<String, Card>>),
}

/// What the collection view shows.
#[derive(Debug)]
pub struct CollectionData {
    /// Every printing.
    pub cards: Vec<Card>,
    /// Copies owned, by printing code.
    pub owned: HashMap<String, i32>,
    /// Copies in storage boxes, by printing code.
    pub boxed: HashMap<String, i32>,
    pub sets: Vec<CardSet>,
    /// The deck chosen with `:compare`, reloaded; `None` if none was
    /// chosen or it's gone.
    pub compared: Option<Deck>,
}

/// What the assignments view shows.
#[derive(Debug)]
pub struct AssignmentsData {
    /// Every printing.
    pub cards: Vec<Card>,
    /// Copies owned, by printing code.
    pub owned: HashMap<String, i32>,
    pub boxes: Vec<StorageBox>,
    pub decks: Vec<Deck>,
    pub sets: Vec<CardSet>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Echo {
    pub text: String,
    pub level: Level,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

/// A question asked in the command line.
#[derive(Debug, Clone)]
pub struct Prompt {
    pub label: String,
    /// The answer's starting text.
    pub text: String,
    pub kind: PromptKind,
}

/// What a prompt's answer is for.
#[derive(Debug, Clone)]
pub enum PromptKind {
    NewDeck,
    Rename {
        id: String,
    },
    Clone {
        deck: Box<Deck>,
    },
    /// A y/n question: answered by a single key.
    ConfirmDelete {
        id: String,
    },
    /// The collection's quick entry: collector numbers to add.
    CollectionEntry,
    NewBox,
    RenameBox {
        id: String,
    },
    ConfirmDeleteBox {
        id: String,
    },
}

impl PromptKind {
    pub fn is_confirm(&self) -> bool {
        matches!(
            self,
            PromptKind::ConfirmDelete { .. } | PromptKind::ConfirmDeleteBox { .. }
        )
    }
}

#[derive(Debug)]
pub struct DecksLoaded {
    pub decks: Vec<Deck>,
    /// Every deck's cards, by code.
    pub cards: HashMap<String, Card>,
    /// Rule check results by deck id.
    pub validation: HashMap<String, ValidationResult>,
    /// From the saved session; empty if none (or not requested).
    pub active_deck_id: String,
}

#[derive(Debug)]
pub enum ExportOutcome {
    /// Written to this file.
    File(String),
    /// Copied somewhere; the note describes where.
    Copied(String),
}

pub type Task = Box<dyn FnOnce() -> Option<Msg> + Send + 'static>;

#[derive(Default)]
#[allow(clippy::large_enum_variant)] // short-lived; moved once per update
pub enum Cmd {
    #[default]
    None,
    Msg(Msg),
    Task(Task),
    Batch(Vec<Cmd>),
    Quit,
}

impl Cmd {
    pub fn msg(msg: Msg) -> Cmd {
        Cmd::Msg(msg)
    }

    pub fn echo(text: impl Into<String>) -> Cmd {
        Cmd::Msg(Msg::Echo(Echo {
            text: text.into(),
            level: Level::Info,
        }))
    }

    pub fn warn(text: impl Into<String>) -> Cmd {
        Cmd::Msg(Msg::Echo(Echo {
            text: text.into(),
            level: Level::Warn,
        }))
    }

    pub fn error(text: impl Into<String>) -> Cmd {
        Cmd::Msg(Msg::Echo(Echo {
            text: text.into(),
            level: Level::Error,
        }))
    }

    pub fn prompt(label: impl Into<String>, text: impl Into<String>, kind: PromptKind) -> Cmd {
        Cmd::Msg(Msg::Prompt(Prompt {
            label: label.into(),
            text: text.into(),
            kind,
        }))
    }

    /// Runs `f` off the UI thread and delivers its message.
    pub fn task(f: impl FnOnce() -> Msg + Send + 'static) -> Cmd {
        Cmd::Task(Box::new(move || Some(f())))
    }

    /// Runs `f` off the UI thread; it produces no message.
    pub fn fire(f: impl FnOnce() + Send + 'static) -> Cmd {
        Cmd::Task(Box::new(move || {
            f();
            None
        }))
    }

    pub fn batch(cmds: impl IntoIterator<Item = Cmd>) -> Cmd {
        let cmds: Vec<Cmd> = cmds
            .into_iter()
            .filter(|c| !matches!(c, Cmd::None))
            .collect();
        match cmds.len() {
            0 => Cmd::None,
            _ => Cmd::Batch(cmds),
        }
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Cmd::None)
    }
}
