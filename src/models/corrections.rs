//! Corrections to Riot's card data, shipped with the app in
//! `assets/corrections.json`.
//!
//! Riot's gallery has errors (a few cards with the wrong domain, for
//! example). The snapshot keeps the data as Riot has it; corrections are
//! applied when it's loaded, so they survive every refresh and are dropped
//! simply by deleting the entry once Riot fixes the card.
//!
//! Each entry names a card by printed code, gives the card's name as a
//! check, says why, and replaces any of `domains` and `types`.

use std::sync::LazyLock;

use serde::Deserialize;

use super::{Card, CardType, Domain};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Correction {
    /// The printing's code, e.g. "RAD-106/167".
    pub code: String,
    /// The card's name, which must match: a guard against a mistyped code.
    pub name: String,
    pub domains: Option<Vec<Domain>>,
    pub types: Option<Vec<CardType>>,
    /// Why the card data is wrong, and how that's known.
    pub reason: String,
}

static BUNDLED: LazyLock<Vec<Correction>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../assets/corrections.json"))
        .expect("assets/corrections.json is valid (checked by a test)")
});

/// The corrections that ship with the app.
pub fn corrections() -> &'static [Correction] {
    &BUNDLED
}

/// Applies the bundled corrections to `cards`.
pub fn apply_corrections(cards: &mut [Card]) {
    apply(corrections(), cards);
}

fn apply(corrections: &[Correction], cards: &mut [Card]) {
    for fix in corrections {
        let Some(card) = cards
            .iter_mut()
            .find(|c| c.public_code == fix.code && c.name == fix.name)
        else {
            continue;
        };
        if let Some(domains) = &fix.domains {
            card.domains = domains.clone();
        }
        if let Some(types) = &fix.types {
            card.types = types.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_corrections_parse_and_use_known_values() {
        assert!(!corrections().is_empty());
        for fix in corrections() {
            assert!(!fix.reason.is_empty(), "{} needs a reason", fix.code);
            for d in fix.domains.iter().flatten() {
                assert!(d.is_known(), "{}: unknown domain {d}", fix.code);
            }
            for t in fix.types.iter().flatten() {
                assert!(t.is_known(), "{}: unknown type {t}", fix.code);
            }
        }
    }

    #[test]
    fn corrects_only_the_named_card() {
        let card = |code: &str, name: &str| Card {
            public_code: code.into(),
            name: name.into(),
            domains: vec![Domain::Body],
            ..Default::default()
        };
        let mut cards = vec![card("A-1", "Right"), card("A-2", "Other")];
        let fixes = [
            Correction {
                code: "A-1".into(),
                name: "Right".into(),
                domains: Some(vec![Domain::Chaos]),
                types: Some(vec![CardType::Gear]),
                reason: "test".into(),
            },
            // The wrong name for its code: skipped.
            Correction {
                code: "A-2".into(),
                name: "Mistyped".into(),
                domains: Some(vec![Domain::Chaos]),
                types: None,
                reason: "test".into(),
            },
        ];
        apply(&fixes, &mut cards);
        assert_eq!(cards[0].domains, vec![Domain::Chaos]);
        assert_eq!(cards[0].types, vec![CardType::Gear]);
        assert_eq!(cards[1].domains, vec![Domain::Body]);
    }
}
