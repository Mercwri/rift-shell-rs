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

/// A constructed deck: the chosen champion, the entries (whose part of the
/// deck follows from their type, see [`Zone`]) and the sideboard.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Deck {
    /// Empty until the deck is first saved (or assigned by [`Deck::new`]).
    pub id: String,
    pub name: String,
    pub description: String,
    /// The chosen champion's code: one copy of a champion unit of the
    /// legend's champion, set aside at the start of a game. It's part of
    /// the main deck (it counts toward its size and the copy limit) but
    /// kept out of `entries`. Other copies of it, and other champion units,
    /// are ordinary entries.
    pub champion: Option<String>,
    /// Ordered as the player arranged them.
    pub entries: Vec<DeckEntry>,
    /// Cards swapped in between games. Not part of the deck's zones.
    pub sideboard: Vec<DeckEntry>,
    /// Tokens the deck's cards make (e.g. Baron Nashor's Baron Pit), kept
    /// with it to play. Not part of the deck: no rules count them.
    pub tokens: Vec<DeckEntry>,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
}

/// A deck's price: see [`Deck::value`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeckValue {
    pub cents: i64,
    /// The same copies at their previous prices (a copy without one at
    /// its latest), for the change since.
    pub previous_cents: i64,
    /// Copies without a price.
    pub unpriced: i32,
}

/// Where in a deck a copy of a card goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Board {
    /// The chosen champion.
    Champion,
    /// The entries: legend, main deck, battlefields and runes.
    Main,
    Sideboard,
    /// Tokens kept with the deck.
    Tokens,
}

/// One row of a deck as it's shown: a card, how many, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub card_code: String,
    pub quantity: i32,
    pub board: Board,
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
/// Cards a sideboard may hold.
pub const SIDEBOARD_MAX: i32 = 10;
/// Cards in an opening hand.
pub const OPENING_HAND: usize = 4;
/// Cards of the opening hand a player may set aside (to the bottom of the
/// deck) and replace by drawing as many.
pub const MULLIGAN: usize = 2;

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

    /// Cards in the deck, the chosen champion included and the sideboard
    /// not.
    pub fn total_cards(&self) -> i32 {
        i32::from(self.champion.is_some()) + self.entries.iter().map(|e| e.quantity).sum::<i32>()
    }

    /// Copies of a card in the deck, the chosen champion included.
    pub fn card_count(&self, card_code: &str) -> i32 {
        i32::from(self.champion.as_deref() == Some(card_code)) + count(&self.entries, card_code)
    }

    /// Copies of a card in the sideboard.
    pub fn sideboard_count(&self, card_code: &str) -> i32 {
        count(&self.sideboard, card_code)
    }

    pub fn sideboard_total(&self) -> i32 {
        self.sideboard.iter().map(|e| e.quantity).sum()
    }

    /// Copies of a token kept with the deck.
    pub fn token_count(&self, card_code: &str) -> i32 {
        count(&self.tokens, card_code)
    }

    pub fn tokens_total(&self) -> i32 {
        self.tokens.iter().map(|e| e.quantity).sum()
    }

    /// The deck's cards outside the sideboard, as entries: the chosen
    /// champion first.
    pub fn main_entries(&self) -> Vec<DeckEntry> {
        let mut out: Vec<DeckEntry> = self
            .champion
            .iter()
            .map(|c| DeckEntry::new(c.clone(), 1))
            .collect();
        out.extend(self.entries.iter().cloned());
        out
    }

    /// Every row of the deck: the chosen champion, the entries, the
    /// sideboard, then the tokens.
    pub fn slots(&self) -> Vec<Slot> {
        let slot = |board: Board| {
            move |e: &DeckEntry| Slot {
                card_code: e.card_code.clone(),
                quantity: e.quantity,
                board,
            }
        };
        let mut out: Vec<Slot> = self
            .champion
            .iter()
            .map(|c| Slot {
                card_code: c.clone(),
                quantity: 1,
                board: Board::Champion,
            })
            .collect();
        out.extend(self.entries.iter().map(slot(Board::Main)));
        out.extend(self.sideboard.iter().map(slot(Board::Sideboard)));
        out.extend(self.tokens.iter().map(slot(Board::Tokens)));
        out
    }

    /// What the deck's printings cost at their latest prices: the chosen
    /// champion, the entries and the sideboard (not the tokens).
    pub fn value(&self, cards: &std::collections::HashMap<String, Card>) -> DeckValue {
        let mut v = DeckValue::default();
        for s in self.slots().iter().filter(|s| s.board != Board::Tokens) {
            match cards.get(&s.card_code).and_then(|c| c.price.as_ref()) {
                Some(p) => {
                    v.cents += p.cents * i64::from(s.quantity);
                    if let Some(prev) = p.previous {
                        v.previous_cents += prev * i64::from(s.quantity);
                    } else {
                        v.previous_cents += p.cents * i64::from(s.quantity);
                    }
                }
                None => v.unpriced += s.quantity,
            }
        }
        v
    }

    /// Cards in `zone`, the chosen champion counting toward the main deck,
    /// given the deck's cards by code. Cards that aren't in `cards` count
    /// toward the main deck.
    pub fn zone_count(&self, zone: Zone, cards: &std::collections::HashMap<String, Card>) -> i32 {
        self.main_entries()
            .iter()
            .filter(|e| cards.get(&e.card_code).map_or(Zone::Main, Zone::of) == zone)
            .map(|e| e.quantity)
            .sum()
    }

    /// Adds one copy to the entries, returning its new quantity there.
    pub fn add_card(&mut self, card_code: &str) -> i32 {
        add(&mut self.entries, card_code)
    }

    /// Removes one copy from the deck: from the entries while there are any
    /// there, then the chosen champion. Returns the copies left in the deck.
    pub fn remove_card(&mut self, card_code: &str) -> i32 {
        if count(&self.entries, card_code) > 0 {
            remove(&mut self.entries, card_code);
        } else if self.champion.as_deref() == Some(card_code) {
            self.champion = None;
        }
        self.card_count(card_code)
    }

    /// Adds one copy to `board`. On [`Board::Champion`], the card becomes
    /// the chosen champion, the old one moving to the entries.
    pub fn add_to(&mut self, board: Board, card_code: &str) {
        match board {
            Board::Main => {
                add(&mut self.entries, card_code);
            }
            Board::Sideboard => {
                add(&mut self.sideboard, card_code);
            }
            Board::Tokens => {
                add(&mut self.tokens, card_code);
            }
            Board::Champion => {
                if let Some(old) = self.champion.replace(card_code.to_string()) {
                    add(&mut self.entries, &old);
                }
            }
        }
    }

    /// Removes one copy from `board`.
    pub fn remove_from(&mut self, board: Board, card_code: &str) {
        match board {
            Board::Main => {
                self.remove_card(card_code);
            }
            Board::Sideboard => remove(&mut self.sideboard, card_code),
            Board::Tokens => remove(&mut self.tokens, card_code),
            Board::Champion => {
                if self.champion.as_deref() == Some(card_code) {
                    self.champion = None;
                }
            }
        }
    }

    /// Codes of the deck's cards, the sideboard's and tokens included, in
    /// deck order,
    /// without duplicates or zero-quantity entries.
    pub fn unique_codes(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        self.slots()
            .into_iter()
            .filter(|s| s.quantity > 0 && seen.insert(s.card_code.clone()))
            .map(|s| s.card_code)
            .collect()
    }
}

fn count(entries: &[DeckEntry], card_code: &str) -> i32 {
    entries
        .iter()
        .filter(|e| e.card_code == card_code)
        .map(|e| e.quantity)
        .sum()
}

fn add(entries: &mut Vec<DeckEntry>, card_code: &str) -> i32 {
    if let Some(e) = entries.iter_mut().find(|e| e.card_code == card_code) {
        e.quantity += 1;
        return e.quantity;
    }
    entries.push(DeckEntry::new(card_code, 1));
    1
}

fn remove(entries: &mut Vec<DeckEntry>, card_code: &str) {
    let Some(i) = entries.iter().position(|e| e.card_code == card_code) else {
        return;
    };
    if entries[i].quantity <= 1 {
        entries.remove(i);
    } else {
        entries[i].quantity -= 1;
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
    fn value_counts_every_copy_but_tokens() {
        use crate::models::Price;
        let priced = |code: &str, cents, previous| {
            (
                code.to_string(),
                Card {
                    public_code: code.into(),
                    price: Some(Price {
                        cents,
                        previous,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
        };
        let cards = std::collections::HashMap::from([
            priced("C", 1000, Some(800)),
            priced("A", 50, None),
            priced("T", 999, None),
        ]);
        let mut d = Deck::default();
        d.add_to(Board::Champion, "C");
        d.add_card("A");
        d.add_card("A");
        d.add_card("X");
        d.add_to(Board::Sideboard, "A");
        d.add_to(Board::Tokens, "T");
        assert_eq!(
            d.value(&cards),
            DeckValue {
                cents: 1150,
                previous_cents: 950,
                unpriced: 1
            }
        );
    }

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

    #[test]
    fn champion_and_sideboard() {
        let mut d = Deck::default();
        d.add_to(Board::Champion, "C");
        d.add_card("C");
        d.add_to(Board::Sideboard, "C");
        d.add_to(Board::Sideboard, "S");
        assert_eq!(d.card_count("C"), 2);
        assert_eq!(d.sideboard_count("C"), 1);
        assert_eq!(d.total_cards(), 2);
        assert_eq!(d.sideboard_total(), 2);
        assert_eq!(d.unique_codes(), ["C", "S"]);
        let boards: Vec<Board> = d.slots().iter().map(|s| s.board).collect();
        assert_eq!(
            boards,
            [
                Board::Champion,
                Board::Main,
                Board::Sideboard,
                Board::Sideboard
            ]
        );
        // Removing takes the entry copy before the chosen champion.
        assert_eq!(d.remove_card("C"), 1);
        assert_eq!(d.champion.as_deref(), Some("C"));
        assert_eq!(d.remove_card("C"), 0);
        assert_eq!(d.champion, None);
        // A new chosen champion sends the old one to the entries.
        d.add_to(Board::Champion, "A");
        d.add_to(Board::Champion, "B");
        assert_eq!(d.champion.as_deref(), Some("B"));
        assert_eq!(d.card_count("A"), 1);
        d.remove_from(Board::Sideboard, "C");
        assert_eq!(d.sideboard_count("C"), 0);
    }
}
