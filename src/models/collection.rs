//! Comparing a deck against the card collection.
//!
//! The collection counts copies of each printing. A deck is compared by
//! card name: any printing owned can stand in for the one the deck lists,
//! so owning two standard Fury Runes and one alternate-art covers a deck's
//! three.

use std::collections::HashMap;

use super::{Board, Deck};

/// One card name a deck uses: copies needed, and copies owned of any
/// printing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub name: String,
    /// Copies the deck uses in all, sideboard included.
    pub needed: i32,
    /// Of `needed`, the copies in the sideboard.
    pub sideboard: i32,
    pub owned: i32,
}

impl Need {
    /// Copies outside the sideboard: the chosen champion, the main deck
    /// and the tokens.
    pub fn main(&self) -> i32 {
        self.needed - self.sideboard
    }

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
            let side = if slot.board == Board::Sideboard {
                slot.quantity
            } else {
                0
            };
            match needs.iter_mut().find(|need| need.name == n) {
                Some(need) => {
                    need.needed += slot.quantity;
                    need.sideboard += side;
                }
                None => needs.push(Need {
                    name: n,
                    needed: slot.quantity,
                    sideboard: side,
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

    /// Of those, the cards in the sideboard.
    pub fn sideboard(&self) -> i32 {
        self.needs.iter().map(|n| n.sideboard).sum()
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

// ── Quick entry ─────────────────────────────────────────────────────────────

/// One quick-entry item: copies of the printing with a collector number,
/// as printed on the card ("42", "42a", "300*", "R01", "SP1"), optionally
/// in a set ("OGN-42"). "x3" after it means three copies, and a leading
/// "-" removes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The set code written with it, upper-case.
    pub set: Option<String>,
    /// The number, normalized (see [`number_key`]).
    pub number: String,
    /// Copies to add; negative removes.
    pub copies: i32,
}

/// Most copies one quick-entry item may add or remove.
const MAX_ENTRY_COPIES: i32 = 99;

/// Parses a quick-entry line: items separated by spaces or commas.
pub fn parse_entries(line: &str) -> Result<Vec<Entry>, String> {
    line.split([' ', ','])
        .filter(|w| !w.is_empty())
        .map(parse_entry)
        .collect()
}

fn parse_entry(word: &str) -> Result<Entry, String> {
    let bad = || format!("Not a card number: {word} (e.g. 42, 42a, OGN-42, 42x3, -42)");
    let (sign, rest) = match word.strip_prefix('-') {
        Some(r) => (-1, r),
        None => (1, word.strip_prefix('+').unwrap_or(word)),
    };
    let (number, copies) = match rest.rsplit_once(['x', 'X']) {
        Some((n, c)) if !c.is_empty() && c.bytes().all(|b| b.is_ascii_digit()) => {
            (n, c.parse::<i32>().map_err(|_| bad())?)
        }
        _ => (rest, 1),
    };
    if copies == 0 || copies > MAX_ENTRY_COPIES {
        return Err(format!("Copies must be 1 to {MAX_ENTRY_COPIES}: {word}"));
    }
    let (set, number) = match number.split_once('-') {
        Some((s, n)) => (Some(s.to_uppercase()), n),
        None => (None, number),
    };
    let number = normalize_number(number);
    let valid = |c: char| c.is_ascii_alphanumeric() || c == '*';
    if !number.chars().any(|c| c.is_ascii_digit())
        || !number.chars().all(valid)
        || set.as_ref().is_some_and(|s| s.is_empty())
    {
        return Err(bad());
    }
    Ok(Entry {
        set,
        number,
        copies: sign * copies,
    })
}

/// Lower-case, without the leading zeros of each run of digits: "042a"
/// and "42A" are both "42a", "R01" is "r1".
fn normalize_number(s: &str) -> String {
    let mut out = String::new();
    let mut in_zeros = true;
    let chars: Vec<char> = s.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if c.is_ascii_digit() {
            let next_digit = chars.get(i + 1).is_some_and(char::is_ascii_digit);
            if *c == '0' && in_zeros && next_digit {
                continue;
            }
            in_zeros = false;
        } else {
            in_zeros = true;
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// A printing code's set and normalized collector number:
/// "OGN-042a/298" is ("OGN", "42a"), "RAD-R01" is ("RAD", "r1").
pub fn number_key(code: &str) -> Option<(&str, String)> {
    let (set, rest) = code.split_once('-')?;
    let number = rest.split('/').next().unwrap_or(rest);
    Some((set, normalize_number(number)))
}

/// The printings `entry` names among `codes`: those with its number, in
/// its set if it gives one, else in one of `sets` (every set if empty).
pub fn entry_matches<'a>(
    entry: &Entry,
    codes: impl IntoIterator<Item = &'a str>,
    sets: &[String],
) -> Vec<&'a str> {
    codes
        .into_iter()
        .filter(|code| {
            let Some((set, number)) = number_key(code) else {
                return false;
            };
            let in_set = match &entry.set {
                Some(s) => set.eq_ignore_ascii_case(s),
                None => sets.is_empty() || sets.iter().any(|s| s.eq_ignore_ascii_case(set)),
            };
            in_set && number == entry.number
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::DeckEntry;

    #[test]
    fn parses_quick_entries() {
        let e = |set: Option<&str>, number: &str, copies| Entry {
            set: set.map(str::to_string),
            number: number.into(),
            copies,
        };
        assert_eq!(
            parse_entries("42 042a, 300* R01x2 -7 ogn-12X3").unwrap(),
            vec![
                e(None, "42", 1),
                e(None, "42a", 1),
                e(None, "300*", 1),
                e(None, "r1", 2),
                e(None, "7", -1),
                e(Some("OGN"), "12", 3),
            ]
        );
        assert!(parse_entries("").unwrap().is_empty());
        for bad in ["abc", "42x0", "42x100", "-", "OGN-", "-x3", "4?2"] {
            assert!(parse_entries(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn matches_numbers_within_sets() {
        assert_eq!(number_key("OGN-042a/298"), Some(("OGN", "42a".into())));
        assert_eq!(number_key("RAD-R01"), Some(("RAD", "r1".into())));
        assert_eq!(number_key("OGN-300*/298"), Some(("OGN", "300*".into())));
        assert_eq!(number_key("RAD-SP1/005"), Some(("RAD", "sp1".into())));
        let codes = [
            "OGN-042/298",
            "OGN-042a/298",
            "SFD-042/221",
            "OGN-300/298",
            "OGN-300*/298",
        ];
        let one = |line: &str, sets: &[&str]| {
            let sets: Vec<String> = sets.iter().map(|s| s.to_string()).collect();
            let entry = &parse_entries(line).unwrap()[0];
            entry_matches(entry, codes, &sets)
        };
        assert_eq!(one("42", &["OGN"]), ["OGN-042/298"]);
        assert_eq!(one("42A", &["OGN"]), ["OGN-042a/298"]);
        assert_eq!(one("42", &[]), ["OGN-042/298", "SFD-042/221"]);
        assert_eq!(one("sfd-42", &["OGN"]), ["SFD-042/221"]);
        assert_eq!(one("300*", &["OGN"]), ["OGN-300*/298"]);
        assert!(one("43", &["OGN"]).is_empty());
    }

    #[test]
    fn compares_by_name_across_printings() {
        let deck = Deck {
            champion: Some("C".into()),
            entries: vec![
                DeckEntry::new("R", 3),
                DeckEntry::new("C", 2),
                DeckEntry::new("U", 1),
            ],
            sideboard: vec![DeckEntry::new("S", 2), DeckEntry::new("Ca", 1)],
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
            (need.main(), need.sideboard, need.owned, need.short())
        };
        assert_eq!(row("Fury Rune"), (3, 0, 3, 0));
        assert_eq!(row("Jinx"), (3, 1, 1, 3), "the chosen champion counts");
        assert_eq!(row("Cleave"), (0, 2, 0, 2), "so does the sideboard");
        assert_eq!(row("U"), (1, 0, 0, 1), "an unknown code stands for itself");
        assert!(delta.get("Other").is_none());
        let order: Vec<&str> = delta.needs.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(order, ["Jinx", "Fury Rune", "U", "Cleave"]);
        assert_eq!(delta.needed(), 10);
        assert_eq!(delta.sideboard(), 3);
        assert_eq!(delta.short(), 6);
        assert_eq!(delta.short_names(), 3);

        let mut deck = deck;
        deck.remove_from(Board::Sideboard, "S");
        deck.remove_from(Board::Sideboard, "S");
        let delta = Delta::new(&deck, &owned, |code| names.get(code).copied());
        assert!(delta.get("Cleave").is_none());
    }
}
