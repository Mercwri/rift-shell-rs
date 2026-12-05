//! Comparing a deck against the card collection.
//!
//! The collection counts copies of each printing. A deck is compared by
//! card name: any printing owned can stand in for the one the deck lists,
//! so owning two standard Fury Runes and one alternate-art covers a deck's
//! three.

use std::collections::HashMap;

use super::Deck;

/// One card name a deck uses: copies needed, and copies owned of any
/// printing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub name: String,
    pub needed: i32,
    pub owned: i32,
}

impl Need {
    /// Copies still to get.
    pub fn short(&self) -> i32 {
        (self.needed - self.owned).max(0)
    }
}

/// What a deck needs against what's owned, by card name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Delta {
    /// In deck order: legend, chosen champion, entries, then sideboard.
    pub needs: Vec<Need>,
}

impl Delta {
    /// Compares `deck` (everything it uses: the chosen champion, entries
    /// and sideboard) with `owned` copies by printing code. `name_of` gives
    /// a printing's card name; a code it doesn't know stands for itself.
    pub fn new<'a>(
        deck: &Deck,
        owned: &HashMap<String, i32>,
        name_of: impl Fn(&str) -> Option<&'a str>,
    ) -> Delta {
        let name = |code: &str| name_of(code).unwrap_or(code).to_string();
        let mut needs: Vec<Need> = Vec::new();
        for slot in deck.slots().into_iter().filter(|s| s.quantity > 0) {
            let n = name(&slot.card_code);
            match needs.iter_mut().find(|need| need.name == n) {
                Some(need) => need.needed += slot.quantity,
                None => needs.push(Need {
                    name: n,
                    needed: slot.quantity,
                    owned: 0,
                }),
            }
        }
        for (code, qty) in owned {
            let n = name(code);
            if let Some(need) = needs.iter_mut().find(|need| need.name == n) {
                need.owned += qty;
            }
        }
        Delta { needs }
    }

    pub fn get(&self, name: &str) -> Option<&Need> {
        self.needs.iter().find(|n| n.name == name)
    }

    /// Cards the deck uses in total.
    pub fn needed(&self) -> i32 {
        self.needs.iter().map(|n| n.needed).sum()
    }

    /// Copies still to get, in total.
    pub fn short(&self) -> i32 {
        self.needs.iter().map(Need::short).sum()
    }

    /// Card names with copies still to get.
    pub fn short_names(&self) -> usize {
        self.needs.iter().filter(|n| n.short() > 0).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Board, DeckEntry};

    #[test]
    fn compares_by_name_across_printings() {
        let deck = Deck {
            champion: Some("C".into()),
            entries: vec![
                DeckEntry::new("R", 3),
                DeckEntry::new("C", 2),
                DeckEntry::new("U", 1),
            ],
            sideboard: vec![DeckEntry::new("S", 2)],
            ..Default::default()
        };
        let names: HashMap<&str, &str> = [
            ("R", "Fury Rune"),
            ("Ra", "Fury Rune"),
            ("C", "Jinx"),
            ("Ca", "Jinx"),
            ("S", "Cleave"),
            ("X", "Other"),
        ]
        .into_iter()
        .collect();
        // 2 standard + 1 alternate-art rune; 1 Jinx; a card the deck lacks.
        let owned: HashMap<String, i32> = [("R", 2), ("Ra", 1), ("Ca", 1), ("X", 4)]
            .into_iter()
            .map(|(c, n)| (c.to_string(), n))
            .collect();
        let delta = Delta::new(&deck, &owned, |code| names.get(code).copied());

        let row = |n: &str| {
            let need = delta.get(n).unwrap();
            (need.needed, need.owned, need.short())
        };
        assert_eq!(row("Fury Rune"), (3, 3, 0));
        assert_eq!(row("Jinx"), (3, 1, 2), "the chosen champion counts");
        assert_eq!(row("Cleave"), (2, 0, 2), "so does the sideboard");
        assert_eq!(row("U"), (1, 0, 1), "an unknown code stands for itself");
        assert!(delta.get("Other").is_none());
        let order: Vec<&str> = delta.needs.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(order, ["Jinx", "Fury Rune", "U", "Cleave"]);
        assert_eq!(delta.needed(), 9);
        assert_eq!(delta.short(), 5);
        assert_eq!(delta.short_names(), 3);

        let mut deck = deck;
        deck.remove_from(Board::Sideboard, "S");
        deck.remove_from(Board::Sideboard, "S");
        let delta = Delta::new(&deck, &owned, |code| names.get(code).copied());
        assert!(delta.get("Cleave").is_none());
    }
}
