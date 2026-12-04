use chrono::{DateTime, Utc};

use super::{Card, CardType};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckEntry {
    /// The printing's `public_code`, e.g. "OGN-001/298".
    pub card_code: String,
    pub quantity: i32,
}

impl DeckEntry {
    pub fn new(card_code: impl Into<String>, quantity: i32) -> Self {
        Self {
            card_code: card_code.into(),
            quantity,
        }
    }
}

/// A constructed deck. Every card lives in one entry list; which part of the
/// deck it belongs to follows from its type (see [`Zone`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Deck {
    /// Empty until the deck is first saved (or assigned by [`Deck::new`]).
    pub id: String,
    pub name: String,
    pub description: String,
    /// Ordered as the player arranged them.
    pub entries: Vec<DeckEntry>,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
}

/// Cards in the main deck, counting the chosen champion.
pub const MAIN_DECK_MIN: i32 = 40;
/// Copies allowed of one card name (all printings together). Runes are exempt.
pub const MAX_COPIES_PER_CARD: i32 = 3;
pub const LEGEND_COUNT: i32 = 1;
pub const RUNE_DECK_SIZE: i32 = 12;
pub const BATTLEFIELD_COUNT: i32 = 3;
/// Signature cards allowed in total.
pub const MAX_SIGNATURE_CARDS: i32 = 3;
/// Cards in an opening hand.
pub const OPENING_HAND: usize = 4;

/// The part of a deck a card is played from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Zone {
    Legend,
    Main,
    Battlefield,
    Rune,
}

impl Zone {
    pub const ALL: [Zone; 4] = [Zone::Legend, Zone::Main, Zone::Battlefield, Zone::Rune];

    pub fn of(card: &Card) -> Zone {
        if card.has_type(&CardType::Legend) {
            Zone::Legend
        } else if card.has_type(&CardType::Battlefield) {
            Zone::Battlefield
        } else if card.has_type(&CardType::Rune) {
            Zone::Rune
        } else {
            Zone::Main
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Zone::Legend => "Legend",
            Zone::Main => "Main Deck",
            Zone::Battlefield => "Battlefields",
            Zone::Rune => "Runes",
        }
    }

    /// The number of cards this zone holds in a legal deck; `None` for the
    /// main deck, which only has a minimum.
    pub fn required(self) -> Option<i32> {
        match self {
            Zone::Legend => Some(LEGEND_COUNT),
            Zone::Main => None,
            Zone::Battlefield => Some(BATTLEFIELD_COUNT),
            Zone::Rune => Some(RUNE_DECK_SIZE),
        }
    }
}

impl Deck {
    /// A brand-new, empty deck with its identity assigned up front, so every
    /// later save of it updates the same row.
    pub fn new(name: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            created_at: Some(now),
            updated_at: Some(now),
            ..Default::default()
        }
    }

    pub fn total_cards(&self) -> i32 {
        self.entries.iter().map(|e| e.quantity).sum()
    }

    pub fn card_count(&self, card_code: &str) -> i32 {
        self.entries
            .iter()
            .find(|e| e.card_code == card_code)
            .map_or(0, |e| e.quantity)
    }

    /// Cards in `zone`, given the deck's cards by code. Cards that aren't in
    /// `cards` count toward the main deck.
    pub fn zone_count(&self, zone: Zone, cards: &std::collections::HashMap<String, Card>) -> i32 {
        self.entries
            .iter()
            .filter(|e| cards.get(&e.card_code).map_or(Zone::Main, Zone::of) == zone)
            .map(|e| e.quantity)
            .sum()
    }

    /// Adds one copy, returning the new quantity.
    pub fn add_card(&mut self, card_code: &str) -> i32 {
        if let Some(e) = self.entries.iter_mut().find(|e| e.card_code == card_code) {
            e.quantity += 1;
            return e.quantity;
        }
        self.entries.push(DeckEntry::new(card_code, 1));
        1
    }

    /// Removes one copy, returning the new quantity (0 once the entry is gone).
    pub fn remove_card(&mut self, card_code: &str) -> i32 {
        let Some(i) = self.entries.iter().position(|e| e.card_code == card_code) else {
            return 0;
        };
        if self.entries[i].quantity <= 1 {
            self.entries.remove(i);
            return 0;
        }
        self.entries[i].quantity -= 1;
        self.entries[i].quantity
    }

    /// Codes of the deck's cards, in deck order, without duplicates or
    /// zero-quantity entries.
    pub fn unique_codes(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        self.entries
            .iter()
            .filter(|e| e.quantity > 0 && seen.insert(e.card_code.as_str()))
            .map(|e| e.card_code.clone())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    /// machine-readable code, e.g. "too_many_copies"
    pub code: String,
    /// human-readable description
    pub message: String,
    /// The cards the problem is about, for marking them in the deck window.
    /// Empty for whole-deck problems like a short main deck.
    pub cards: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationResult {
    pub valid: bool,
    pub errors: Vec<ValidationError>,
}

impl Default for ValidationResult {
    fn default() -> Self {
        Self {
            valid: true,
            errors: Vec::new(),
        }
    }
}

impl ValidationResult {
    /// Errors in `self` that `before` didn't have, matched by code and
    /// message: what a change to the deck newly broke.
    pub fn new_errors<'a>(&'a self, before: &ValidationResult) -> Vec<&'a ValidationError> {
        self.errors
            .iter()
            .filter(|e| {
                !before
                    .errors
                    .iter()
                    .any(|b| b.code == e.code && b.message == e.message)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_and_remove_cards() {
        let mut d = Deck::default();
        assert_eq!(d.add_card("A"), 1);
        assert_eq!(d.add_card("A"), 2);
        assert_eq!(d.add_card("B"), 1);
        assert_eq!(d.total_cards(), 3);
        assert_eq!(d.remove_card("A"), 1);
        assert_eq!(d.remove_card("A"), 0);
        assert_eq!(d.card_count("A"), 0);
        assert_eq!(d.entries, vec![DeckEntry::new("B", 1)]);
        assert_eq!(d.remove_card("missing"), 0);
    }
}
