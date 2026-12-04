//! Loads the real snapshot from the `data/riftbound-card-data` submodule.

use std::collections::HashSet;
use std::path::Path;

use rift_shell::models::{CARDS_PATH, CardType, Catalog, Domain, Supertype};

fn catalog() -> Catalog {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(CARDS_PATH);
    Catalog::load(&path).expect("card data missing; run `git submodule update --init`")
}

#[test]
fn loads_every_card() {
    let cat = catalog();
    assert_eq!(cat.cards.len(), cat.total as usize);
    let known: u32 = cat.sets.iter().map(|s| s.known_printings).sum();
    assert_eq!(known, cat.total);
}

#[test]
fn ids_and_codes_are_unique() {
    let cat = catalog();
    let ids: HashSet<_> = cat.cards.iter().map(|c| &c.id).collect();
    let codes: HashSet<_> = cat.cards.iter().map(|c| &c.public_code).collect();
    assert_eq!(ids.len(), cat.cards.len());
    assert_eq!(codes.len(), cat.cards.len());
}

#[test]
fn known_values_cover_the_data() {
    let cat = catalog();
    for c in &cat.cards {
        assert!(c.rarity.is_known(), "{}: rarity {}", c.id, c.rarity);
        assert!(c.types.iter().all(CardType::is_known), "{}", c.id);
        assert!(c.domains.iter().all(Domain::is_known), "{}", c.id);
        if let Some(s) = &c.supertype {
            assert!(s.is_known(), "{}: supertype {s}", c.id);
        }
    }
}

#[test]
fn only_typeless_records_are_tokens() {
    let cat = catalog();
    for c in cat.cards.iter().filter(|c| c.types.is_empty()) {
        assert_eq!(c.supertype, Some(Supertype::Token), "{} has no type", c.id);
    }
}

#[test]
fn corrects_upstream_type_errors() {
    let cat = catalog();
    let supernova = cat.by_code("RAD-059/167").unwrap();
    assert_eq!(supernova.display_name, "Supernova");
    assert_eq!(supernova.types, vec![CardType::Spell]);

    let porobot = cat.by_code("VEN-058/166").unwrap();
    assert_eq!(porobot.types, vec![CardType::Unit, CardType::Gear]);

    // Upstream has no `type` for this one at all.
    let scorched = cat.by_code("RAD-006/167").unwrap();
    assert_eq!(scorched.types, vec![CardType::Spell]);
}

#[test]
fn printings_are_separate_records() {
    let cat = catalog();
    let alt = cat.by_code("OGN-007a/298").unwrap();
    assert!(alt.printing.alternate_art);
    let sig = cat.card("ogn-299*-298").unwrap();
    assert!(sig.printing.signature && sig.printing.overnumbered);
    assert!(sig.is_legend());
}

#[test]
fn legends_are_named_with_their_champion() {
    let cat = catalog();
    let vex = cat.by_code("UNL-193/219").unwrap();
    assert_eq!(vex.name, "Gloomist");
    assert_eq!(vex.display_name, "Vex, Gloomist");
    let starter = cat.by_code("OGS-017/024").unwrap();
    assert_eq!(starter.display_name, "Annie, Dark Child - Starter");
    // Every legend has a champion to be named after.
    for c in cat.cards.iter().filter(|c| c.is_legend()) {
        assert!(c.champion.is_some(), "{} has no champion", c.public_code);
    }
}
