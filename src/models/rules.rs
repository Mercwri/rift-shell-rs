//! Riftbound constructed deck rules.
//!
//! A deck is a champion legend, a main deck of at least 40 cards that
//! includes a chosen champion (a champion unit of the legend's champion), a
//! 12-card rune deck and 3 battlefields. Every card must fall within the
//! legend's domains, no more than 3 copies of a card name are allowed (runes
//! aside, and the sideboard included), and up to 3 signature cards of the
//! legend's champion may be included. A sideboard holds up to 10 main deck
//! cards.

use std::collections::HashMap;

use super::{
    Card, Deck, DeckEntry, Domain, LEGEND_COUNT, MAIN_DECK_MIN, MAX_COPIES_PER_CARD,
    MAX_SIGNATURE_CARDS, SIDEBOARD_MAX, ValidationError, ValidationResult, Zone,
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

/// The deck's chosen champion.
pub fn chosen_champion<'a>(deck: &Deck, cards: &'a HashMap<String, Card>) -> Option<&'a Card> {
    cards.get(deck.champion.as_deref()?)
}

/// The domains a deck may use: its legend's.
pub fn domain_identity(deck: &Deck, cards: &HashMap<String, Card>) -> Vec<Domain> {
    legend(deck, cards).map_or_else(Vec::new, |l| l.domains.clone())
}

/// Whether `card` can be the chosen champion of a deck whose legend belongs
/// to `champion`.
fn can_be_chosen(card: &Card, champion: &str) -> bool {
    card.is_champion_unit() && card.champion.as_deref() == Some(champion)
}

/// Keeps the chosen champion in step with the legend: a chosen champion of
/// another champion goes back to the entries, and with none, a copy of the
/// first matching champion unit in the entries is chosen. Without a legend
/// nothing changes. Returns whether the deck changed.
pub fn settle_champion(deck: &mut Deck, cards: &HashMap<String, Card>) -> bool {
    let Some(champion) = legend(deck, cards).and_then(|l| l.champion.clone()) else {
        return false;
    };
    let mut changed = false;
    if let Some(code) = deck.champion.clone()
        && cards
            .get(&code)
            .is_some_and(|c| !can_be_chosen(c, &champion))
    {
        deck.champion = None;
        deck.add_card(&code);
        changed = true;
    }
    if deck.champion.is_none()
        && let Some(code) = deck
            .entries
            .iter()
            .filter(|e| e.quantity > 0)
            .find(|e| {
                cards
                    .get(&e.card_code)
                    .is_some_and(|c| can_be_chosen(c, &champion))
            })
            .map(|e| e.card_code.clone())
    {
        deck.entries
            .iter_mut()
            .find(|e| e.card_code == code)
            .expect("just found")
            .quantity -= 1;
        deck.entries.retain(|e| e.quantity > 0);
        deck.champion = Some(code);
        changed = true;
    }
    changed
}

/// Moves tokens out of the main deck and sideboard into the tokens kept
/// with the deck: a token is never part of the deck itself. Returns whether
/// the deck changed.
pub fn settle_tokens(deck: &mut Deck, cards: &HashMap<String, Card>) -> bool {
    let is_token = |e: &DeckEntry| cards.get(&e.card_code).is_some_and(Card::is_token);
    let moved: Vec<DeckEntry> = deck
        .entries
        .iter()
        .chain(&deck.sideboard)
        .filter(|e| e.quantity > 0 && is_token(e))
        .cloned()
        .collect();
    if moved.is_empty() {
        return false;
    }
    deck.entries.retain(|e| !is_token(e));
    deck.sideboard.retain(|e| !is_token(e));
    for e in moved {
        for _ in 0..e.quantity {
            deck.add_to(super::Board::Tokens, &e.card_code);
        }
    }
    true
}

/// A token's name as card text names it: "Recruit (DE)" is a Recruit.
fn token_name(token: &Card) -> &str {
    token.name.split(" (").next().unwrap_or(&token.name).trim()
}

/// Whether `text` makes a token called `name`: the name, then "token"
/// later in the same sentence, as in "play a 1 :rb_might: Recruit unit
/// token" or "add the Baron Pit battlefield token".
fn names_token(text: &str, name: &str) -> bool {
    let text = text.to_lowercase();
    let name = name.to_lowercase();
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    text.match_indices(&name).any(|(i, _)| {
        let rest = &text[i + name.len()..];
        if word(text[..i].chars().next_back()) || word(rest.chars().next()) {
            return false;
        }
        let sentence = rest.split(['.', '\n']).next().unwrap_or_default();
        // The token's kind ("unit", "gear", "battlefield") sits between.
        sentence
            .find("token")
            .is_some_and(|t| sentence[..t].split_whitespace().count() <= 2)
    })
}

/// The tokens the deck's cards make that it doesn't keep yet, one printing
/// of each, from `tokens` (every token card). A token printed more than once
/// is the one named plainly ("Recruit" before "Recruit (DE)"), else the
/// first.
pub fn tokens_made<'a>(
    deck: &Deck,
    cards: &HashMap<String, Card>,
    tokens: &'a [Card],
) -> Vec<&'a Card> {
    let texts: Vec<&str> = deck
        .slots()
        .iter()
        .filter(|s| s.board != super::Board::Tokens)
        .filter_map(|s| cards.get(&s.card_code))
        .filter(|c| !c.is_token())
        .flat_map(|c| [c.text.as_str(), c.effect.as_str()])
        .collect();
    let kept: Vec<&str> = deck
        .tokens
        .iter()
        .filter_map(|e| cards.get(&e.card_code))
        .map(token_name)
        .collect();
    let mut out: Vec<&Card> = Vec::new();
    for token in tokens.iter().filter(|t| t.is_token()) {
        let name = token_name(token);
        if kept.contains(&name) || !texts.iter().any(|t| names_token(t, name)) {
            continue;
        }
        match out.iter().position(|t| token_name(t) == name) {
            // A plainly named printing wins over a marked one.
            Some(i) if out[i].name != name && token.name == name => out[i] = token,
            Some(_) => {}
            None => out.push(token),
        }
    }
    out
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

    // The deck's cards in order, merged by code: the main deck (chosen
    // champion first) and the sideboard.
    let merge = |list: &[DeckEntry], push: &mut dyn FnMut(&str, String, Vec<String>)| {
        let mut out: Vec<(&Card, i32)> = Vec::new();
        for e in list.iter().filter(|e| e.quantity > 0) {
            let Some(card) = cards.get(&e.card_code) else {
                push(
                    "unknown_card",
                    format!("{} isn't in the card data", e.card_code),
                    vec![e.card_code.clone()],
                );
                continue;
            };
            match out
                .iter_mut()
                .find(|(c, _)| c.public_code == card.public_code)
            {
                Some((_, q)) => *q += e.quantity,
                None => out.push((card, e.quantity)),
            }
        }
        out
    };
    let entries = merge(&deck.main_entries(), &mut push);
    let sideboard = merge(&deck.sideboard, &mut push);
    let both = || entries.iter().chain(sideboard.iter());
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

    // The chosen champion.
    match deck.champion.as_deref().map(|code| (code, cards.get(code))) {
        None => {
            let message = match champion {
                Some(name) => format!("No chosen champion: add a {name} champion unit"),
                None => "No chosen champion: add a champion unit".into(),
            };
            push("no_champion", message, Vec::new());
        }
        // Reported as an unknown card above.
        Some((_, None)) => {}
        Some((code, Some(card))) => {
            if !card.is_champion_unit() {
                push(
                    "not_a_champion",
                    format!("{} isn't a champion unit", card.display_name),
                    vec![code.to_string()],
                );
            } else if let Some(champion) = champion.filter(|ch| !can_be_chosen(card, ch)) {
                push(
                    "wrong_chosen_champion",
                    format!(
                        "{} can't be the chosen champion of a {champion} deck",
                        card.display_name
                    ),
                    vec![code.to_string()],
                );
            }
        }
    }

    // Copies, counted by name across printings and the sideboard.
    let mut by_name: Vec<(&str, i32, Vec<String>)> = Vec::new();
    for (card, qty) in both().filter(|(c, _)| !c.is_rune()) {
        let name = card.display_name.as_str();
        match by_name.iter_mut().find(|(n, _, _)| *n == name) {
            Some((_, q, codes)) => {
                *q += qty;
                if !codes.contains(&card.public_code) {
                    codes.push(card.public_code.clone());
                }
            }
            None => by_name.push((name, *qty, vec![card.public_code.clone()])),
        }
    }
    for (name, qty, codes) in &by_name {
        let battlefield = both().any(|(c, _)| c.display_name == *name && c.is_battlefield());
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

    // The ban list, in the sideboard too.
    for (name, _, codes) in &by_name {
        if both().any(|(c, _)| c.display_name == *name && c.is_banned()) {
            push(
                "banned",
                format!("{name} is banned in Constructed"),
                codes.clone(),
            );
        }
    }

    // Signature cards: up to 3 in the deck, and only the legend's.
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
        let mut seen = Vec::new();
        for (card, _) in both().filter(|(c, _)| c.is_signature()) {
            if seen.contains(&&card.public_code) {
                continue;
            }
            seen.push(&card.public_code);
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

    // Domain identity, and no tokens, in the sideboard too.
    let mut seen = Vec::new();
    for (card, _) in both().filter(|(c, _)| !c.is_legend()) {
        if seen.contains(&&card.public_code) {
            continue;
        }
        seen.push(&card.public_code);
        if let Some(identity) = identity {
            let allowed = |d: &Domain| *d == Domain::Colorless || identity.contains(d);
            if !card.domains.iter().all(allowed) {
                let names: Vec<&str> = identity.iter().map(Domain::as_str).collect();
                push(
                    "off_domain",
                    format!("{} is outside {}", card.display_name, names.join("/")),
                    vec![card.public_code.clone()],
                );
            }
        }
        if card.is_token() {
            push(
                "token",
                format!("{} is a token", card.display_name),
                vec![card.public_code.clone()],
            );
        }
    }

    // The sideboard: main deck cards only, and up to 10 of them.
    for (card, _) in &sideboard {
        let zone = Zone::of(card);
        if zone != Zone::Main {
            push(
                "not_sideboardable",
                format!(
                    "{} can't be in the sideboard: it's a {}",
                    card.display_name,
                    match zone {
                        Zone::Legend => "legend",
                        Zone::Battlefield => "battlefield",
                        _ => "rune",
                    }
                ),
                vec![card.public_code.clone()],
            );
        }
    }
    // The tokens kept with the deck: tokens only.
    for e in deck.tokens.iter().filter(|e| e.quantity > 0) {
        if let Some(card) = cards.get(&e.card_code).filter(|c| !c.is_token()) {
            push(
                "not_a_token",
                format!("{} isn't a token", card.display_name),
                vec![card.public_code.clone()],
            );
        }
    }

    let side_total: i32 = sideboard.iter().map(|(_, q)| q).sum();
    if side_total > SIDEBOARD_MAX {
        push(
            "sideboard_size",
            format!("{side_total} sideboard cards; the max is {SIDEBOARD_MAX}"),
            sideboard
                .iter()
                .map(|(c, _)| c.public_code.clone())
                .collect(),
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
    use crate::models::{Board, CardType, Supertype};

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
            card(
                "B3",
                "Grove of the God-Willow",
                &[Battlefield],
                &[Colorless],
            ),
            card("BAN", "Called Shot", &[Spell], &[Mind]),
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
            champion: Some("C".into()),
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
        deck.add_to(Board::Sideboard, "CALM"); // a 2nd off-domain copy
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
    fn chosen_champion_must_match_legend() {
        let (deck, mut cards) = fixture();
        cards.get_mut("C").unwrap().champion = Some("Ahri".into());
        let result = deck.validate(&cards);
        assert_eq!(codes(&result), vec!["wrong_chosen_champion"]);
        assert_eq!(result.errors[0].cards, vec!["C"]);

        let (mut deck, cards) = fixture();
        deck.champion = None;
        deck.add_card("M12");
        let result = deck.validate(&cards);
        assert_eq!(codes(&result), vec!["no_champion"]);
        assert!(result.errors[0].message.contains("Kai'Sa"));
    }

    #[test]
    fn sideboard_copies_count_toward_the_limit() {
        let (mut deck, cards) = fixture();
        deck.add_to(Board::Sideboard, "M1");
        let result = deck.validate(&cards);
        assert_eq!(codes(&result), vec!["too_many_copies"]);
        // The chosen champion counts too.
        let (mut deck, cards) = fixture();
        for _ in 0..3 {
            deck.add_card("C");
        }
        assert_eq!(codes(&deck.validate(&cards)), vec!["too_many_copies"]);
    }

    #[test]
    fn sideboard_holds_up_to_ten_main_deck_cards() {
        let (mut deck, mut cards) = fixture();
        for i in 0..4 {
            let code = format!("X{i}");
            cards.insert(
                code.clone(),
                card(&code, &code, &[CardType::Spell], &[Domain::Mind]),
            );
        }
        // 3 + 3 + 3 + 1 = 10.
        for (code, n) in [("X0", 3), ("X1", 3), ("X2", 3), ("X3", 1)] {
            for _ in 0..n {
                deck.add_to(Board::Sideboard, code);
            }
        }
        assert!(deck.validate(&cards).valid);

        deck.add_to(Board::Sideboard, "X3");
        let result = deck.validate(&cards);
        assert_eq!(codes(&result), vec!["sideboard_size"]);
        assert_eq!(
            result.errors[0].message,
            "11 sideboard cards; the max is 10"
        );
        assert_eq!(result.errors[0].cards, ["X0", "X1", "X2", "X3"]);

        // Legends, runes and battlefields stay out of it.
        let (mut deck, cards) = fixture();
        for code in ["L", "R1", "B1"] {
            deck.add_to(Board::Sideboard, code);
        }
        let result = deck.validate(&cards);
        let flagged: Vec<&ValidationError> = result
            .errors
            .iter()
            .filter(|e| e.code == "not_sideboardable")
            .collect();
        let flagged_cards: Vec<&str> = flagged.iter().map(|e| e.cards[0].as_str()).collect();
        assert_eq!(flagged_cards, ["L", "R1", "B1"]);
        assert_eq!(
            flagged[0].message,
            "Daughter of the Void can't be in the sideboard: it's a legend"
        );
    }

    #[test]
    fn flags_banned_cards_in_the_deck_and_sideboard() {
        let (mut deck, cards) = fixture();
        deck.add_to(Board::Sideboard, "BAN");
        let result = deck.validate(&cards);
        assert_eq!(codes(&result), vec!["banned"]);
        assert_eq!(result.errors[0].cards, vec!["BAN"]);
        assert_eq!(
            result.errors[0].message,
            "Called Shot is banned in Constructed"
        );
    }

    #[test]
    fn settles_the_chosen_champion() {
        let (mut deck, mut cards) = fixture();
        // Champion units added before choosing: one copy is promoted.
        deck.champion = None;
        deck.add_card("C");
        deck.add_card("C");
        assert!(settle_champion(&mut deck, &cards));
        assert_eq!(deck.champion.as_deref(), Some("C"));
        assert_eq!(deck.card_count("C"), 2);
        assert!(!settle_champion(&mut deck, &cards));

        // One of another champion goes back to the entries; with no
        // matching unit left there, none is chosen.
        cards.get_mut("C").unwrap().champion = Some("Ahri".into());
        assert!(settle_champion(&mut deck, &cards));
        assert_eq!(deck.champion, None);
        assert_eq!(deck.card_count("C"), 2);

        // Without a legend nothing changes.
        let mut deck = Deck::default();
        deck.add_card("C");
        assert!(!settle_champion(&mut deck, &cards));
    }

    fn token(code: &str, name: &str, types: &[CardType]) -> Card {
        let mut t = card(code, name, types, &[]);
        t.supertype = Some(Supertype::Token);
        t
    }

    #[test]
    fn tokens_are_kept_apart_from_the_deck() {
        let (mut deck, mut cards) = fixture();
        let pit = token("PIT", "Baron Pit", &[CardType::Battlefield]);
        cards.insert("PIT".into(), pit);
        assert!(validate_deck(Some(&deck), &cards).valid);
        deck.add_card("PIT");
        deck.add_to(Board::Sideboard, "PIT");
        assert!(codes(&validate_deck(Some(&deck), &cards)).contains(&"token"));

        // Settling moves both copies to the tokens, where no rule counts them.
        assert!(settle_tokens(&mut deck, &cards));
        assert_eq!(deck.tokens, vec![DeckEntry::new("PIT", 2)]);
        assert_eq!(deck.token_count("PIT"), 2);
        assert!(validate_deck(Some(&deck), &cards).valid);
        assert!(!settle_tokens(&mut deck, &cards));

        // Only tokens belong there.
        deck.add_to(Board::Tokens, "M0");
        assert_eq!(
            codes(&validate_deck(Some(&deck), &cards)),
            vec!["not_a_token"]
        );
    }

    #[test]
    fn finds_the_tokens_a_decks_cards_make() {
        let (mut deck, mut cards) = fixture();
        let mut baron = card("BN", "Baron Nashor", &[CardType::Unit], &[]);
        baron.text = "As you play me, add the Baron Pit battlefield token to the board if it's \
                      not there already. If you do, I enter there."
            .into();
        let mut recruiter = card("RC", "Recruiter", &[CardType::Unit], &[]);
        recruiter.text =
            ":rb_energy_1:, :rb_exhaust:: Play a 1 :rb_might: Recruit unit token.".into();
        let mut gold = card("GL", "Goldsmith", &[CardType::Unit], &[]);
        // Named without "token" after it: not made.
        gold.text = "Your Gold is worth more. Spend Gold freely.".into();
        for c in [baron, recruiter, gold] {
            cards.insert(c.public_code.clone(), c);
        }
        for code in ["BN", "RC", "GL"] {
            deck.add_card(code);
        }
        let tokens = vec![
            token("T1", "Recruit (DE)", &[CardType::Unit]),
            token("T2", "Baron Pit", &[CardType::Battlefield]),
            token("T3", "Recruit", &[CardType::Unit]),
            token("T4", "Gold", &[CardType::Gear]),
            token("T5", "Bird", &[CardType::Unit]),
        ];
        let made: Vec<&str> = tokens_made(&deck, &cards, &tokens)
            .iter()
            .map(|t| t.public_code.as_str())
            .collect();
        assert_eq!(made, ["T3", "T2"], "the plain Recruit, and the Baron Pit");

        // Tokens already kept, under any printing, aren't suggested again.
        cards.insert("T1".into(), tokens[0].clone());
        deck.add_to(Board::Tokens, "T1");
        let made: Vec<&str> = tokens_made(&deck, &cards, &tokens)
            .iter()
            .map(|t| t.public_code.as_str())
            .collect();
        assert_eq!(made, ["T2"]);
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
