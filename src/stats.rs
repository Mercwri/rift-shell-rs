//! Deck statistics shared by the analysis screen and the PNG share image:
//! power needs against rune supply by domain, and sample opening hands.

use std::collections::HashMap;

use rand::seq::SliceRandom;

use crate::models::{Card, Deck, Domain, Zone, chosen_champion, domain_identity};

/// One domain's share of a deck: the main-deck cards in it, how many of
/// those cost power and how much in total, and the runes that pay for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainRow {
    pub domain: Domain,
    pub cards: i32,
    pub power_cards: i32,
    pub power_total: i32,
    pub runes: i32,
}

/// A row per domain the deck uses: its legend's domains first, then any
/// other domain its cards or runes bring in. Colorless is left out.
pub fn domain_rows(deck: &Deck, cards: &HashMap<String, Card>) -> Vec<DomainRow> {
    let mut rows: Vec<DomainRow> = domain_identity(deck, cards)
        .into_iter()
        .map(|domain| DomainRow {
            domain,
            cards: 0,
            power_cards: 0,
            power_total: 0,
            runes: 0,
        })
        .collect();
    for e in deck.entries.iter().filter(|e| e.quantity > 0) {
        let Some(card) = cards.get(&e.card_code) else {
            continue;
        };
        let zone = Zone::of(card);
        if !matches!(zone, Zone::Main | Zone::Rune) {
            continue;
        }
        for d in card.domains.iter().filter(|d| **d != Domain::Colorless) {
            let row = match rows.iter().position(|r| r.domain == *d) {
                Some(i) => &mut rows[i],
                None => {
                    rows.push(DomainRow {
                        domain: d.clone(),
                        cards: 0,
                        power_cards: 0,
                        power_total: 0,
                        runes: 0,
                    });
                    rows.last_mut().expect("just pushed")
                }
            };
            if zone == Zone::Rune {
                row.runes += e.quantity;
                continue;
            }
            row.cards += e.quantity;
            if let Some(p) = card.power.filter(|p| *p > 0) {
                row.power_cards += e.quantity;
                row.power_total += i32::from(p) * e.quantity;
            }
        }
    }
    rows
}

/// The cards an opening hand is drawn from: the main deck, less one copy of
/// the chosen champion, which starts the game set aside.
pub fn draw_pool<'a>(deck: &Deck, cards: &'a HashMap<String, Card>) -> Vec<&'a Card> {
    let champion = chosen_champion(deck, cards).map(|c| c.public_code.clone());
    let mut set_aside = false;
    let mut pool = Vec::new();
    for e in &deck.entries {
        let Some(card) = cards.get(&e.card_code) else {
            continue;
        };
        if Zone::of(card) != Zone::Main {
            continue;
        }
        let mut n = e.quantity.max(0) as usize;
        if !set_aside && champion.as_deref() == Some(card.public_code.as_str()) && n > 0 {
            set_aside = true;
            n -= 1;
        }
        pool.extend(std::iter::repeat_n(card, n));
    }
    pool
}

/// Shuffles the draw pool (see [`draw_pool`]) and returns the first `n`
/// cards.
pub fn draw_hand(deck: &Deck, cards: &HashMap<String, Card>, n: usize) -> Vec<Card> {
    let mut pool = draw_pool(deck, cards);
    pool.shuffle(&mut rand::rng());
    pool.into_iter().take(n).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CardType, DeckEntry, Supertype};

    fn card(code: &str, t: CardType, domains: &[Domain], power: Option<u8>) -> Card {
        Card {
            public_code: code.into(),
            display_name: code.into(),
            types: vec![t],
            domains: domains.to_vec(),
            power,
            ..Default::default()
        }
    }

    fn fixture() -> (Deck, HashMap<String, Card>) {
        use Domain::*;
        let mut legend = card("L", CardType::Legend, &[Fury, Mind], None);
        legend.champion = Some("Kai'Sa".into());
        let mut champ = card("C", CardType::Unit, &[Fury], Some(1));
        champ.supertype = Some(Supertype::Champion);
        champ.champion = Some("Kai'Sa".into());
        let cards: HashMap<_, _> = [
            legend,
            champ,
            card("F", CardType::Spell, &[Fury], Some(2)),
            card("M", CardType::Unit, &[Mind], None),
            card("X", CardType::Gear, &[Colorless], None),
            card("RF", CardType::Rune, &[Fury], None),
            card("RM", CardType::Rune, &[Mind], None),
            card("B", CardType::Battlefield, &[Colorless], None),
        ]
        .into_iter()
        .map(|c| (c.public_code.clone(), c))
        .collect();
        let deck = Deck {
            entries: vec![
                DeckEntry::new("L", 1),
                DeckEntry::new("C", 2),
                DeckEntry::new("F", 3),
                DeckEntry::new("M", 2),
                DeckEntry::new("X", 1),
                DeckEntry::new("RF", 7),
                DeckEntry::new("RM", 5),
                DeckEntry::new("B", 1),
            ],
            ..Default::default()
        };
        (deck, cards)
    }

    #[test]
    fn domains_compare_power_and_runes() {
        let (deck, cards) = fixture();
        let rows = domain_rows(&deck, &cards);
        assert_eq!(
            rows,
            vec![
                DomainRow {
                    domain: Domain::Fury,
                    cards: 5,
                    power_cards: 5,
                    power_total: 2 + 6,
                    runes: 7,
                },
                DomainRow {
                    domain: Domain::Mind,
                    cards: 2,
                    power_cards: 0,
                    power_total: 0,
                    runes: 5,
                },
            ]
        );
    }

    #[test]
    fn hands_come_from_the_main_deck_without_the_champion() {
        let (deck, cards) = fixture();
        let pool: Vec<&str> = draw_pool(&deck, &cards)
            .iter()
            .map(|c| c.public_code.as_str())
            .collect();
        assert_eq!(pool, ["C", "F", "F", "F", "M", "M", "X"]);
        assert_eq!(draw_hand(&deck, &cards, 4).len(), 4);
        assert_eq!(draw_hand(&deck, &cards, 50).len(), 7);
    }
}
