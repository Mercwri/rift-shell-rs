//! Deck statistics shared by the analysis screen and the PNG share image:
//! energy curves stacked by domain, power needs against rune supply by
//! domain, sample opening hands, and the odds of opening with a cheap unit.

use std::collections::HashMap;

use rand::seq::SliceRandom;

use crate::models::{Card, CardType, Deck, Domain, MULLIGAN, Zone, domain_identity};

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
/// other domain its cards or runes bring in. Colorless is left out, and so
/// is the sideboard; the chosen champion counts.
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
    for e in deck.main_entries().iter().filter(|e| e.quantity > 0) {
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

/// Where a main-deck card's share of a curve goes: its domain, or Multi
/// for a card of two domains (counted once, in neither), or Colorless.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    Domain(Domain),
    Multi,
    Colorless,
}

impl Segment {
    pub fn of(card: &Card) -> Segment {
        let mut domains = card.domains.iter().filter(|d| **d != Domain::Colorless);
        match (domains.next(), domains.next()) {
            (Some(d), None) => Segment::Domain(d.clone()),
            (Some(_), Some(_)) => Segment::Multi,
            (None, _) => Segment::Colorless,
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Segment::Domain(d) => d.as_str(),
            Segment::Multi => "Multi",
            Segment::Colorless => "Colorless",
        }
    }
}

/// Energy costs above this share its column ("10+").
pub const CURVE_MAX: i32 = 10;

/// A main deck's energy curve, each cost's cards split by [`Segment`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainCurve {
    /// The segments, in stacking order (bottom first).
    pub segments: Vec<Segment>,
    /// Per cost 0..=[`CURVE_MAX`], per segment: copies.
    pub columns: Vec<Vec<i32>>,
    /// Copies counted.
    pub cards: i32,
    /// Their energy, summed (uncapped).
    pub energy: i32,
}

impl DomainCurve {
    /// Copies at column `cost`.
    pub fn total(&self, cost: usize) -> i32 {
        self.columns[cost].iter().sum()
    }

    /// The tallest column.
    pub fn peak(&self) -> i32 {
        (0..self.columns.len())
            .map(|c| self.total(c))
            .max()
            .unwrap_or(0)
    }

    /// Mean energy, if there are any cards.
    pub fn average(&self) -> Option<f64> {
        (self.cards > 0).then(|| f64::from(self.energy) / f64::from(self.cards))
    }

    /// Copies in each segment.
    pub fn by_segment(&self) -> Vec<(Segment, i32)> {
        self.segments
            .iter()
            .enumerate()
            .map(|(i, s)| (s.clone(), self.columns.iter().map(|c| c[i]).sum()))
            .collect()
    }
}

/// The segments of `deck`'s main deck, in a fixed order every curve of it
/// shares: the legend's domains, then other domains as the cards bring
/// them in, then Multi and Colorless. Only segments with cards appear.
fn segments(deck: &Deck, cards: &HashMap<String, Card>) -> Vec<Segment> {
    let main = main_deck(deck, cards);
    let present: Vec<Segment> = main.iter().map(|(c, _)| Segment::of(c)).collect();
    let mut order: Vec<Segment> = domain_identity(deck, cards)
        .into_iter()
        .map(Segment::Domain)
        .collect();
    for s in &present {
        if matches!(s, Segment::Domain(_)) && !order.contains(s) {
            order.push(s.clone());
        }
    }
    order.push(Segment::Multi);
    order.push(Segment::Colorless);
    order.retain(|s| present.contains(s));
    order
}

/// The main deck's cards and copies: units, spells and gear, the chosen
/// champion included; no legend, battlefields, runes or sideboard.
fn main_deck<'a>(deck: &Deck, cards: &'a HashMap<String, Card>) -> Vec<(&'a Card, i32)> {
    deck.main_entries()
        .iter()
        .filter(|e| e.quantity > 0)
        .filter_map(|e| cards.get(&e.card_code).map(|c| (c, e.quantity)))
        .filter(|(c, _)| Zone::of(c) == Zone::Main)
        .collect()
}

/// The main deck's energy curve by domain; with `only`, just the cards of
/// that type.
pub fn energy_curve(
    deck: &Deck,
    cards: &HashMap<String, Card>,
    only: Option<&CardType>,
) -> DomainCurve {
    let segments = segments(deck, cards);
    let mut curve = DomainCurve {
        columns: vec![vec![0; segments.len()]; CURVE_MAX as usize + 1],
        segments,
        cards: 0,
        energy: 0,
    };
    for (card, n) in main_deck(deck, cards) {
        if only.is_some_and(|t| card.primary_type() != Some(t)) {
            continue;
        }
        let energy = card.energy.map_or(0, i32::from);
        let seg = Segment::of(card);
        let i = curve
            .segments
            .iter()
            .position(|s| *s == seg)
            .expect("every main-deck card's segment is listed");
        curve.columns[energy.min(CURVE_MAX) as usize][i] += n;
        curve.cards += n;
        curve.energy += energy * n;
    }
    curve
}

/// The cards an opening hand is drawn from: the main deck, less the chosen
/// champion, which starts the game set aside.
pub fn draw_pool<'a>(deck: &Deck, cards: &'a HashMap<String, Card>) -> Vec<&'a Card> {
    let mut pool = Vec::new();
    for e in &deck.entries {
        let Some(card) = cards.get(&e.card_code) else {
            continue;
        };
        if Zone::of(card) == Zone::Main {
            pool.extend(std::iter::repeat_n(card, e.quantity.max(0) as usize));
        }
    }
    pool
}

/// The most energy a unit can cost and still count as an early play:
/// games are short, so a unit for turn one or two matters most.
pub const CHEAP_UNIT_ENERGY: u8 = 2;

/// A unit costing [`CHEAP_UNIT_ENERGY`] or less.
pub fn is_cheap_unit(card: &Card) -> bool {
    card.has_type(&CardType::Unit) && card.energy.unwrap_or(0) <= CHEAP_UNIT_ENERGY
}

/// The chances of drawing cheap units (see [`is_cheap_unit`]) in a hand.
#[derive(Debug, Clone, PartialEq)]
pub struct HandOdds {
    /// Cards a hand is drawn from.
    pub pool: usize,
    /// Of those, cheap units.
    pub hits: usize,
    /// Cards in the hand.
    pub draws: usize,
    /// The chance of exactly `k` cheap units, for `k` in `0..=draws`.
    pub exactly: Vec<f64>,
    /// The chance of at least one after a mulligan: a hand without one
    /// sets aside [`MULLIGAN`] cards and draws as many from the rest (the
    /// set-aside cards go to the bottom, out of reach).
    pub with_mulligan: f64,
}

impl HandOdds {
    /// The chance of at least one cheap unit.
    pub fn at_least_one(&self) -> f64 {
        1.0 - self.exactly.first().copied().unwrap_or(1.0)
    }
}

/// The hypergeometric odds of cheap units in a `draws`-card hand from the
/// draw pool (see [`draw_pool`]).
pub fn cheap_unit_odds(deck: &Deck, cards: &HashMap<String, Card>, draws: usize) -> HandOdds {
    let pool = draw_pool(deck, cards);
    let hits = pool.iter().filter(|c| is_cheap_unit(c)).count();
    let draws = draws.min(pool.len());
    let exactly: Vec<f64> = (0..=draws)
        .map(|k| hypergeometric(pool.len(), hits, draws, k))
        .collect();
    // A hand with none drew only misses, so every hit is still in the
    // rest of the deck. (When there are more hits than that, a hand
    // without one can't happen and its chance is 0.)
    let rest = pool.len() - draws;
    let redraw = MULLIGAN.min(draws).min(rest);
    let redraw_hit = 1.0 - hypergeometric(rest, hits.min(rest), redraw, 0);
    let with_mulligan = 1.0 - exactly[0] + exactly[0] * redraw_hit;
    HandOdds {
        pool: pool.len(),
        hits,
        draws,
        exactly,
        with_mulligan,
    }
}

/// The chance of exactly `k` successes in `n` draws without replacement
/// from `total` items, `successes` of them successes.
pub fn hypergeometric(total: usize, successes: usize, n: usize, k: usize) -> f64 {
    if n > total || k > n {
        return 0.0;
    }
    choose(successes, k) * choose(total - successes, n - k) / choose(total, n)
}

/// n choose k, as a float (exact for the sizes a deck has).
fn choose(n: usize, k: usize) -> f64 {
    if k > n {
        return 0.0;
    }
    let k = k.min(n - k);
    (0..k).fold(1.0, |acc, i| acc * (n - i) as f64 / (i + 1) as f64)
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
            champion: Some("C".into()),
            sideboard: vec![DeckEntry::new("F", 2)],
            entries: vec![
                DeckEntry::new("L", 1),
                DeckEntry::new("C", 1),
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
    fn energy_curves_stack_by_domain() {
        use Domain::*;
        let (mut deck, mut cards) = fixture();
        let mut costed = |code: &str, t, domains: &[Domain], energy| {
            let mut c = card(code, t, domains, None);
            c.energy = Some(energy);
            cards.insert(code.into(), c);
        };
        costed("FM", CardType::Unit, &[Fury, Mind], 3);
        costed("BIG", CardType::Spell, &[Chaos], 12);
        deck.entries.push(DeckEntry::new("FM", 2));
        deck.entries.push(DeckEntry::new("BIG", 1));

        let all = energy_curve(&deck, &cards, None);
        // The legend's domains first, then others, Multi, Colorless.
        assert_eq!(
            all.segments,
            [
                Segment::Domain(Fury),
                Segment::Domain(Mind),
                Segment::Domain(Chaos),
                Segment::Multi,
                Segment::Colorless,
            ]
        );
        // 2 C (the chosen champion and another), 3 F, 2 M, 1 X, 2 FM,
        // 1 BIG: no legend, runes or battlefield, and no sideboard.
        assert_eq!(all.cards, 11);
        assert_eq!(all.total(0), 8, "cards without energy cost 0");
        assert_eq!(all.columns[3], [0, 0, 0, 2, 0]);
        assert_eq!(
            all.columns[CURVE_MAX as usize],
            [0, 0, 1, 0, 0],
            "12 is 10+"
        );
        assert_eq!(all.energy, 2 * 3 + 12);
        assert_eq!(all.peak(), 8);
        assert_eq!(
            all.by_segment(),
            [
                (Segment::Domain(Fury), 5),
                (Segment::Domain(Mind), 2),
                (Segment::Domain(Chaos), 1),
                (Segment::Multi, 2),
                (Segment::Colorless, 1),
            ]
        );

        let units = energy_curve(&deck, &cards, Some(&CardType::Unit));
        assert_eq!(units.segments, all.segments, "every curve shares colours");
        assert_eq!(units.cards, 2 + 2 + 2);
        assert_eq!(units.average(), Some(1.0));
        let gear = energy_curve(&deck, &cards, Some(&CardType::Legend));
        assert_eq!(gear.average(), None);
    }

    #[test]
    fn hypergeometric_odds() {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        // 4 cards from 40 with 8 hits: 1 - C(32,4)/C(40,4).
        let none = 35960.0 / 91390.0;
        assert!(close(hypergeometric(40, 8, 4, 0), none));
        assert!(close(hypergeometric(40, 8, 4, 4), 70.0 / 91390.0));
        let all: f64 = (0..=4).map(|k| hypergeometric(40, 8, 4, k)).sum();
        assert!(close(all, 1.0));
        // Impossible counts.
        assert_eq!(hypergeometric(40, 2, 4, 3), 0.0);
        assert_eq!(hypergeometric(5, 4, 4, 0), 0.0, "only 1 non-hit to draw");
        assert_eq!(hypergeometric(3, 1, 4, 1), 0.0);
        assert!(close(hypergeometric(10, 0, 4, 0), 1.0));
    }

    #[test]
    fn odds_of_a_cheap_unit() {
        let (mut deck, mut cards) = fixture();
        // C (energy 0 unit) is the chosen champion, so its copy in the
        // entries is the only one in the pool; M is a unit with no energy
        // (0). A 3-energy unit doesn't count; a 2-energy spell doesn't.
        let mut costed = |code: &str, t, energy| {
            let mut c = card(code, t, &[Domain::Fury], None);
            c.energy = Some(energy);
            cards.insert(code.into(), c);
        };
        costed("U2", CardType::Unit, 2);
        costed("U3", CardType::Unit, 3);
        costed("S2", CardType::Spell, 2);
        deck.entries.push(DeckEntry::new("U2", 3));
        deck.entries.push(DeckEntry::new("U3", 3));
        deck.entries.push(DeckEntry::new("S2", 3));
        assert!(is_cheap_unit(&cards["U2"]) && !is_cheap_unit(&cards["U3"]));
        assert!(!is_cheap_unit(&cards["S2"]));

        let odds = cheap_unit_odds(&deck, &cards, 4);
        // Pool: C, 3 F, 2 M, X, 3 U2, 3 U3, 3 S2 = 16; hits: C, 2 M, 3 U2.
        assert_eq!((odds.pool, odds.hits, odds.draws), (16, 6, 4));
        assert_eq!(odds.exactly.len(), 5);
        let none = choose(10, 4) / choose(16, 4);
        assert!((odds.at_least_one() - (1.0 - none)).abs() < 1e-9);
        // Without one, 2 more from the 12 left, all 6 hits among them.
        let still_none = choose(6, 2) / choose(12, 2);
        assert!((odds.with_mulligan - (1.0 - none * still_none)).abs() < 1e-9);
        assert!(odds.with_mulligan > odds.at_least_one());

        // A hand can't be bigger than the pool.
        let tiny = Deck {
            entries: vec![DeckEntry::new("U2", 2)],
            ..Default::default()
        };
        let odds = cheap_unit_odds(&tiny, &cards, 4);
        assert_eq!((odds.draws, odds.at_least_one()), (2, 1.0));
        assert_eq!(
            odds.with_mulligan, 1.0,
            "nothing left to redraw, nothing needed"
        );

        // No cheap units at all: no mulligan helps.
        let none = Deck {
            entries: vec![DeckEntry::new("U3", 3), DeckEntry::new("S2", 3)],
            ..Default::default()
        };
        let odds = cheap_unit_odds(&none, &cards, 4);
        assert_eq!((odds.at_least_one(), odds.with_mulligan), (0.0, 0.0));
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
