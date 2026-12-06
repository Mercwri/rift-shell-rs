//! Domain types: cards, the card data and its corrections, decks, filters,
//! the ban list, deck rules, decks against the collection, and storage boxes.

mod banlist;
mod boxes;
mod card;
mod collection;
mod corrections;
mod deck;
pub mod deckcode;
mod filter;
mod rules;

pub use banlist::{BanList, banlist};
pub use boxes::*;
pub use card::*;
pub use collection::*;
pub use corrections::{Correction, corrections};
pub use deck::*;
pub use filter::*;
pub use rules::*;
