//! Riftbound constructed deck rules.
//!
//! A deck is a champion legend, a main deck of at least 40 cards that
//! includes a chosen champion (a champion unit of the legend's champion), a
//! 12-card rune deck and 3 battlefields. Every card must fall within the
//! legend's domains, no more than 3 copies of a card name are allowed (runes
//! aside), and up to 3 signature cards of the legend's champion may be
//! included.

use std::collections::HashMap;

use super::{
    Card, Deck, Domain, LEGEND_COUNT, MAIN_DECK_MIN, MAX_COPIES_PER_CARD, MAX_SIGNATURE_CARDS,
    ValidationError, ValidationResult, Zone,
};

impl Deck {
    pub fn validate(&self, cards: &HashMap<String, Card>) -> ValidationResult {
        validate_deck(Some(self), cards)
    }
}

/// The deck's legend: the first legend entry.
pub fn legend<'a>(deck: &Deck, cards: &'a HashMap<String, Card>) -> Option<&'a Card> {
    deck.entries
        .iter()
        .filter(|e| e.quantity > 0)
        .filter_map(|e| cards.get(&e.card_code))
        .find(|c| c.is_legend())
}

/// The deck's chosen champion: the first champion unit of the legend's
/// champion. Without a legend, the first champion unit.
pub fn chosen_champion<'a>(deck: &Deck, cards: &'a HashMap<String, Card>) -> Option<&'a Card> {
    let champion = legend(deck, cards).and_then(|l| l.champion.as_deref());
    deck.entries
        .iter()
        .filter(|e| e.quantity > 0)
        .filter_map(|e| cards.get(&e.card_code))
        .find(|c| c.is_champion_unit() && (champion.is_none() || c.champion.as_deref() == champion))
}

/// The domains a deck may use: its legend's.
pub fn domain_identity(deck: &Deck, cards: &HashMap<String, Card>) -> Vec<Domain> {
    legend(deck, cards).map_or_else(Vec::new, |l| l.domains.clone())
}

pub fn validate_deck(deck: Option<&Deck>, cards: &HashMap<String, Card>) -> ValidationResult {
    let mut result = ValidationResult::default();
    let Some(deck) = deck else {
        return result;
    };
    let mut push = |code: &str, message: String, cards: Vec<String>| {
        result.errors.push(ValidationError {
            code: code.into(),
            message,
            cards,
        });
    };

    // The deck's cards in order, merged by code.
    let mut entries: Vec<(&Card, i32)> = Vec::new();
    for e in deck.entries.iter().filter(|e| e.quantity > 0) {
        let Some(card) = cards.get(&e.card_code) else {
            push(
                "unknown_card",
                format!("{} isn't in the card data", e.card_code),
                vec![e.card_code.clone()],
            );
            continue;
        };
        match entries
            .iter_mut()
            .find(|(c, _)| c.public_code == card.public_code)
        {
            Some((_, q)) => *q += e.quantity,
            None => entries.push((card, e.quantity)),
        }
    }
    let codes = |pred: &dyn Fn(&Card) -> bool| -> Vec<String> {
        entries
            .iter()
            .filter(|(c, _)| pred(c))
            .map(|(c, _)| c.public_code.clone())
            .collect()
    };
    let zone_total = |zone: Zone| -> i32 {
        entries
            .iter()
            .filter(|(c, _)| Zone::of(c) == zone)
            .map(|(_, q)| q)
            .sum()
    };

    // Legend.
    let legends = zone_total(Zone::Legend);
    let legend = entries.iter().map(|(c, _)| *c).find(|c| c.is_legend());
    if legends == 0 {
        push("no_legend", "No legend".into(), Vec::new());
    } else if legends > LEGEND_COUNT {
        push(
            "too_many_legends",
            format!("{legends} legends; a deck has {LEGEND_COUNT}"),
            codes(&|c| c.is_legend()),
        );
    }
    let champion = legend.and_then(|l| l.champion.as_deref());
    let identity = legend.map(|l| l.domains.as_slice());

    // Main deck.
    let main = zone_total(Zone::Main);
    if main < MAIN_DECK_MIN {
        push(
            "main_deck_size",
            format!("Main deck has {main} cards; needs at least {MAIN_DECK_MIN}"),
            Vec::new(),
        );
    }
    let has_champion = entries.iter().any(|(c, _)| {
        c.is_champion_unit() && (champion.is_none() || c.champion.as_deref() == champion)
    });
    if !has_champion {
        let message = match champion {
            Some(name) => format!("No chosen champion: add a {name} champion unit"),
            None => "No chosen champion: add a champion unit".into(),
        };
        push("no_champion", message, Vec::new());
    }

    // Copies, counted by name across printings.
    let mut by_name: Vec<(&str, i32, Vec<String>)> = Vec::new();
    for (card, qty) in entries.iter().filter(|(c, _)| !c.is_rune()) {
        let name = card.display_name.as_str();
        match by_name.iter_mut().find(|(n, _, _)| *n == name) {
            Some((_, q, codes)) => {
                *q += qty;
                codes.push(card.public_code.clone());
            }
            None => by_name.push((name, *qty, vec![card.public_code.clone()])),
        }
    }
    for (name, qty, codes) in &by_name {
        let battlefield = entries
            .iter()
            .any(|(c, _)| c.display_name == *name && c.is_battlefield());
        let max = if battlefield { 1 } else { MAX_COPIES_PER_CARD };
        if *qty > max {
            let message = if battlefield {
                format!("{name}: battlefields must all be different")
            } else {
                format!("{name}: {qty} copies; the max is {max}")
            };
            push("too_many_copies", message, codes.clone());
        }
    }

    // Signature cards.
    let signatures: i32 = entries
        .iter()
        .filter(|(c, _)| c.is_signature())
        .map(|(_, q)| q)
        .sum();
    if signatures > MAX_SIGNATURE_CARDS {
        push(
            "too_many_signatures",
            format!("{signatures} signature cards; the max is {MAX_SIGNATURE_CARDS}"),
            codes(&|c| c.is_signature()),
        );
    }
    if let Some(champion) = champion {
        for (card, _) in entries.iter().filter(|(c, _)| c.is_signature()) {
            if let Some(other) = card.champion.as_deref().filter(|o| *o != champion) {
                push(
                    "wrong_champion",
                    format!(
                        "{} is {other}'s signature card; this deck's champion is {champion}",
                        card.display_name
                    ),
                    vec![card.public_code.clone()],
                );
            }
        }
    }

    // Domain identity.
    if let Some(identity) = identity {
        let allowed = |d: &Domain| *d == Domain::Colorless || identity.contains(d);
        for (card, _) in entries.iter().filter(|(c, _)| !c.is_legend()) {
            if !card.domains.iter().all(allowed) {
                let names: Vec<&str> = identity.iter().map(Domain::as_str).collect();
                push(
                    "off_domain",
                    format!("{} is outside {}", card.display_name, names.join("/")),
                    vec![card.public_code.clone()],
                );
            }
        }
    }

    // Tokens.
    for (card, _) in entries.iter().filter(|(c, _)| c.is_token()) {
        push(
            "token",
            format!("{} is a token", card.display_name),
            vec![card.public_code.clone()],
        );
    }

    // Rune deck and battlefields: exact sizes.
    for (zone, code, what) in [
        (Zone::Rune, "rune_deck_size", "runes"),
        (Zone::Battlefield, "battlefield_count", "battlefields"),
    ] {
        let have = zone_total(zone);
        let need = zone.required().expect("fixed-size zone");
        if have != need {
            // Only too many is about the cards themselves.
            let involved = if have > need {
                codes(&|c| Zone::of(c) == zone)
            } else {
                Vec::new()
            };
            push(code, format!("{have} {what}; a deck has {need}"), involved);
        }
    }

    result.valid = result.errors.is_empty();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CardType, DeckEntry, Supertype};

    fn card(code: &str, name: &str, types: &[CardType], domains: &[Domain]) -> Card {
        Card {
            public_code: code.into(),
            name: name.into(),
            display_name: name.into(),
            types: types.to_vec(),
            domains: domains.to_vec(),
            ..Default::default()
        }
    }

    /// A legal Kai'Sa (Fury/Mind) deck, plus a few spare cards.
    fn fixture() -> (Deck, HashMap<String, Card>) {
        use CardType::*;
        use Domain::*;
        let mut legend = card("L", "Daughter of the Void", &[Legend], &[Fury, Mind]);
        legend.champion = Some("Kai'Sa".into());
        let mut champ = card("C", "Kai'Sa - Survivor", &[Unit], &[Fury]);
        champ.supertype = Some(Supertype::Champion);
        champ.champion = Some("Kai'Sa".into());
        let mut sig = card("S", "Icathian Rain", &[Spell], &[Fury, Mind]);
        sig.supertype = Some(Supertype::Signature);
        sig.champion = Some("Kai'Sa".into());
        let mut other_sig = card("S2", "Fox-Fire", &[Spell], &[Calm, Mind]);
        other_sig.supertype = Some(Supertype::Signature);
        other_sig.champion = Some("Ahri".into());
        let mut cards = vec![
            legend,
            champ,
            sig,
            other_sig,
            card("R1", "Fury Rune", &[Rune], &[Fury]),
            card("R2", "Mind Rune", &[Rune], &[Mind]),
            card("B1", "Altar to Unity", &[Battlefield], &[Colorless]),
            card("B2", "Back-Alley Bar", &[Battlefield], &[Colorless]),
            card("B3", "Aspirant's Climb", &[Battlefield], &[Colorless]),
            card("CALM", "Calm Card", &[Unit], &[Calm]),
        ];
        for i in 0..13 {
            cards.push(card(
                &format!("M{i}"),
                &format!("Main {i}"),
                &[Unit],
                &[Mind],
            ));
        }
        let mut entries = vec![
            DeckEntry::new("L", 1),
            DeckEntry::new("C", 1),
            DeckEntry::new("S", 3),
            DeckEntry::new("R1", 6),
            DeckEntry::new("R2", 6),
            DeckEntry::new("B1", 1),
            DeckEntry::new("B2", 1),
            DeckEntry::new("B3", 1),
        ];
        // 1 champion + 3 signatures + 12×3 = 40.
        entries.extend((0..12).map(|i| DeckEntry::new(format!("M{i}"), 3)));
        let deck = Deck {
            entries,
            ..Default::default()
        };
        let cards = cards
            .into_iter()
            .map(|c| (c.public_code.clone(), c))
            .collect();
        (deck, cards)
    }

    fn codes(result: &ValidationResult) -> Vec<&str> {
        result.errors.iter().map(|e| e.code.as_str()).collect()
    }

    #[test]
    fn legal_deck_passes() {
        let (deck, cards) = fixture();
        let result = deck.validate(&cards);
        assert!(result.valid, "{:?}", result.errors);
        assert_eq!(chosen_champion(&deck, &cards).unwrap().public_code, "C");
        assert_eq!(
            domain_identity(&deck, &cards),
            vec![Domain::Fury, Domain::Mind]
        );
    }

    #[test]
    fn empty_deck_lists_what_is_missing() {
        let result = Deck::default().validate(&HashMap::new());
        assert_eq!(
            codes(&result),
            vec![
                "no_legend",
                "main_deck_size",
                "no_champion",
                "rune_deck_size",
                "battlefield_count"
            ]
        );
        assert!(result.errors.iter().all(|e| e.cards.is_empty()));
    }

    #[test]
    fn flags_rule_breaks_on_the_cards_involved() {
        let (mut deck, cards) = fixture();
        deck.add_card("M0"); // 4 copies
        deck.add_card("CALM"); // off domain
        deck.add_card("S2"); // another champion's signature, and a 4th signature
        deck.add_card("R1"); // 13 runes
        deck.add_card("B1"); // duplicate battlefield, and 4 battlefields
        let result = deck.validate(&cards);
        let by_code = |code: &str| {
            result
                .errors
                .iter()
                .filter(|e| e.code == code)
                .flat_map(|e| e.cards.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(by_code("too_many_copies"), vec!["B1", "M0"]);
        assert_eq!(by_code("off_domain"), vec!["CALM", "S2"]);
        assert_eq!(by_code("wrong_champion"), vec!["S2"]);
        assert_eq!(by_code("too_many_signatures"), vec!["S", "S2"]);
        assert_eq!(by_code("rune_deck_size"), vec!["R1", "R2"]);
        assert_eq!(by_code("battlefield_count"), vec!["B1", "B2", "B3"]);
    }

    #[test]
    fn copies_count_across_printings() {
        let (mut deck, mut cards) = fixture();
        let mut alt = cards["M0"].clone();
        alt.public_code = "M0a".into();
        cards.insert("M0a".into(), alt);
        deck.add_card("M0a");
        let result = deck.validate(&cards);
        let err = result
            .errors
            .iter()
            .find(|e| e.code == "too_many_copies")
            .unwrap();
        assert_eq!(err.cards, vec!["M0", "M0a"]);
    }

    #[test]
    fn champion_must_match_legend() {
        let (mut deck, mut cards) = fixture();
        cards.get_mut("C").unwrap().champion = Some("Ahri".into());
        deck.add_card("M12");
        let result = deck.validate(&cards);
        assert_eq!(codes(&result), vec!["no_champion"]);
        assert!(result.errors[0].message.contains("Kai'Sa"));
    }

    #[test]
    fn new_errors_ignores_existing_ones() {
        let (mut deck, cards) = fixture();
        deck.remove_card("M0");
        let before = deck.validate(&cards);
        deck.add_card("CALM");
        let after = deck.validate(&cards);
        let new: Vec<_> = after.new_errors(&before).iter().map(|e| &e.code).collect();
        assert_eq!(new, vec!["off_domain"]);
    }
}
