//! Domain types: cards, the card data and its corrections, decks, filters,
//! deck rules, and decks against the collection.

mod card;
mod collection;
mod corrections;
mod deck;
mod filter;
mod rules;

pub use card::*;
pub use collection::*;
pub use corrections::{Correction, corrections};
pub use deck::*;
pub use filter::*;
pub use rules::*;
