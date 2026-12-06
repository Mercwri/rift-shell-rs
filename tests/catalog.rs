//! Loads the real card data snapshot, `data/cards.json`.

use std::collections::HashSet;
use std::path::Path;

use rift_shell::models::{CARDS_PATH, CardType, Catalog, Domain, Supertype};

fn catalog() -> Catalog {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(CARDS_PATH);
    Catalog::load(&path).expect("card data missing; run `rift-shell update-cards`")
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

#[test]
fn riots_errors_are_corrected() {
    let cat = catalog();
    // Riot's gallery says Body; the printed card is Chaos.
    let good_stuff = cat.by_code("RAD-106/167").unwrap();
    assert_eq!(good_stuff.display_name, "The Good Stuff");
    assert_eq!(good_stuff.domains, vec![Domain::Chaos]);
    // Every correction finds its card.
    for fix in rift_shell::models::corrections() {
        let card = cat.by_code(&fix.code).expect(&fix.code);
        assert_eq!(card.name, fix.name, "{}", fix.code);
    }
}

#[test]
fn equipment_keeps_its_effect_and_might_bonus() {
    let cat = catalog();
    let axe = cat.by_code("UNL-019/219").unwrap();
    assert_eq!(axe.display_name, "Blighted Battleaxe");
    assert_eq!(axe.might_bonus, Some(4));
    assert!(axe.text.starts_with("[Equip]"), "{}", axe.text);
    assert!(axe.effect.contains("deal 4 to me"), "{}", axe.effect);
    let with_effect = cat.cards.iter().filter(|c| !c.effect.is_empty()).count();
    let with_bonus = cat.cards.iter().filter(|c| c.might_bonus.is_some()).count();
    assert!(
        with_effect >= 35 && with_bonus >= 43,
        "{with_effect} {with_bonus}"
    );
}

#[test]
fn every_banned_card_is_in_the_data() {
    let cat = catalog();
    for name in &rift_shell::models::banlist().cards {
        assert!(
            cat.cards.iter().any(|c| c.display_name == *name),
            "banned card {name:?} matches no card's display name"
        );
    }
}
