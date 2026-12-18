//! The terminal UI: an Elm-style loop of keys and messages in, commands out,
//! laid out like Neovim: a tabline, split windows, a global statusline and a
//! command line.

mod analysis;
pub mod app;
mod assignments;
mod cmdline;
mod collection;
pub mod commands;
mod curve;
pub(crate) mod decks;
mod deckview;
mod domain_chart;
mod help;
pub mod keys;
mod library;
pub mod msg;
mod pricechart;
mod session;
mod syntax;
mod text;
mod theme;
mod widgets;

pub use app::{App, View};
pub use keys::Key;
pub use library::art::init_graphics;
pub use msg::{Cmd, Msg};
