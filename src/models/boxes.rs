//! Storage boxes: where owned copies physically are.
//!
//! A box holds copies of printings, any number of them (an empty box is
//! fine). Every box together holds no more copies of a printing than the
//! collection owns; the rest are unassigned ("free"). A box may name the
//! deck it holds, and can then be filled from the decklist.

use std::collections::HashMap;

use super::{Deck, Delta};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StorageBox {
    pub id: String,
    pub name: String,
    /// The deck this box holds; empty for none.
    pub deck_id: String,
    pub created_at: String,
    /// Copies in the box, by printing code.
    pub cards: HashMap<String, i32>,
}

impl StorageBox {
    /// Copies of `code` in the box.
    pub fn count(&self, code: &str) -> i32 {
        self.cards.get(code).copied().unwrap_or(0)
    }

    /// Copies in the box, in total.
    pub fn total(&self) -> i32 {
        self.cards.values().sum()
    }
}

/// Copies in any box, by printing code.
pub fn boxed_totals(boxes: &[StorageBox]) -> HashMap<String, i32> {
    let mut totals: HashMap<String, i32> = HashMap::new();
    for b in boxes {
        for (code, n) in &b.cards {
            *totals.entry(code.clone()).or_default() += n;
        }
    }
    totals
}

/// Copies owned but in no box, by printing code (only printings with some).
pub fn free_copies(
    owned: &HashMap<String, i32>,
    boxed: &HashMap<String, i32>,
) -> HashMap<String, i32> {
    owned
        .iter()
        .filter_map(|(code, &n)| {
            let free = n - boxed.get(code).copied().unwrap_or(0);
            (free > 0).then(|| (code.clone(), free))
        })
        .collect()
}

/// The copies to move into `held` (a box's contents) so it holds what
/// `deck` uses, taken from `free` copies. Cards count by name, as in
/// [`Delta`]: the deck's own printings are taken first, then any other
/// printing of the same card. Returns (printing code, copies), in deck
/// order; whatever the free copies can't cover is left short.
pub fn fill_plan<'a>(
    deck: &Deck,
    held: &HashMap<String, i32>,
    free: &HashMap<String, i32>,
    name_of: impl Fn(&str) -> Option<&'a str>,
) -> Vec<(String, i32)> {
    let name = |code: &str| name_of(code).unwrap_or(code).to_string();
    let delta = Delta::new(deck, held, &name_of);
    let deck_codes = deck.unique_codes();
    let mut others: Vec<&String> = free.keys().filter(|c| !deck_codes.contains(c)).collect();
    others.sort();
    let mut left = free.clone();
    let mut plan: Vec<(String, i32)> = Vec::new();
    for need in delta.needs.iter().filter(|n| n.short() > 0) {
        let mut short = need.short();
        let candidates = deck_codes.iter().chain(others.iter().copied());
        for code in candidates.filter(|c| name(c) == need.name) {
            let take = left.get(code).copied().unwrap_or(0).min(short);
            if take == 0 {
                continue;
            }
            *left.get_mut(code).expect("took from it") -= take;
            match plan.iter_mut().find(|(c, _)| c == code) {
                Some((_, n)) => *n += take,
                None => plan.push((code.clone(), take)),
            }
            short -= take;
            if short == 0 {
                break;
            }
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::DeckEntry;

    fn map(pairs: &[(&str, i32)]) -> HashMap<String, i32> {
        pairs.iter().map(|(c, n)| (c.to_string(), *n)).collect()
    }

    #[test]
    fn free_is_owned_less_boxed() {
        let boxes = vec![
            StorageBox {
                cards: map(&[("A", 2), ("B", 1)]),
                ..Default::default()
            },
            StorageBox {
                cards: map(&[("A", 1)]),
                ..Default::default()
            },
        ];
        let boxed = boxed_totals(&boxes);
        assert_eq!(boxed, map(&[("A", 3), ("B", 1)]));
        let free = free_copies(&map(&[("A", 3), ("B", 4), ("C", 1)]), &boxed);
        assert_eq!(free, map(&[("B", 3), ("C", 1)]));
        assert_eq!(boxes[0].total(), 3);
        assert_eq!(boxes[1].count("B"), 0);
    }

    #[test]
    fn fills_from_the_decks_printings_then_others() {
        let deck = Deck {
            entries: vec![DeckEntry::new("R", 3), DeckEntry::new("U", 2)],
            ..Default::default()
        };
        let names: HashMap<&str, &str> =
            [("R", "Rune"), ("Ra", "Rune"), ("U", "Unit"), ("X", "Other")]
                .into_iter()
                .collect();
        let name_of = |c: &str| names.get(c).copied();

        // One Rune already in the box; one standard and three alternate
        // Runes free; one of the two Units free.
        let held = map(&[("R", 1)]);
        let free = map(&[("R", 1), ("Ra", 3), ("U", 1), ("X", 5)]);
        let plan = fill_plan(&deck, &held, &free, name_of);
        assert_eq!(
            plan,
            vec![("R".into(), 1), ("Ra".into(), 1), ("U".into(), 1)]
        );

        // A full box needs nothing.
        let held = map(&[("R", 2), ("Ra", 1), ("U", 2)]);
        assert!(fill_plan(&deck, &held, &free, name_of).is_empty());
    }
}
