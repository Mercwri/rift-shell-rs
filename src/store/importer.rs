use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::params;

use super::Store;
use crate::models::Catalog;

impl Store {
    /// Reads a card data snapshot (see [`crate::models::Snapshot`]) and upserts every card into the
    /// database. Existing cards with the same code are updated in place.
    pub fn import_cards_from_json(&mut self, path: impl AsRef<Path>) -> Result<usize> {
        let catalog = Catalog::load(path)?;
        self.import_catalog(&catalog)
    }

    pub fn import_catalog(&mut self, catalog: &Catalog) -> Result<usize> {
        let tx = self.conn.transaction().context("begin tx")?;

        for (i, set) in catalog.sets.iter().enumerate() {
            tx.execute(
                "INSERT INTO card_sets (code, name, collector_number_max, sort_order)
                 VALUES (?, ?, ?, ?)
                 ON CONFLICT(code) DO UPDATE SET
                    name=excluded.name,
                    collector_number_max=excluded.collector_number_max,
                    sort_order=excluded.sort_order",
                params![set.id, set.name, set.collector_number_max, i as i64],
            )
            .with_context(|| format!("upsert set {}", set.id))?;
        }

        let mut imported = 0;
        for card in &catalog.cards {
            let code = &card.public_code;
            tx.execute(
                "INSERT INTO cards
                    (card_code, id, gallery_id, collector_number, set_code, name, subtitle,
                     display_name, supertype, rarity, champion, energy, power, might, text,
                     rich_text, alternate_art, signature_print, overnumbered, orientation,
                     image_url, image_width, image_height, image_alt, might_bonus, effect,
                     rich_effect)
                 VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(card_code) DO UPDATE SET
                    id=excluded.id,
                    gallery_id=excluded.gallery_id,
                    collector_number=excluded.collector_number,
                    set_code=excluded.set_code,
                    name=excluded.name,
                    subtitle=excluded.subtitle,
                    display_name=excluded.display_name,
                    supertype=excluded.supertype,
                    rarity=excluded.rarity,
                    champion=excluded.champion,
                    energy=excluded.energy,
                    power=excluded.power,
                    might=excluded.might,
                    text=excluded.text,
                    rich_text=excluded.rich_text,
                    alternate_art=excluded.alternate_art,
                    signature_print=excluded.signature_print,
                    overnumbered=excluded.overnumbered,
                    orientation=excluded.orientation,
                    image_url=excluded.image_url,
                    image_width=excluded.image_width,
                    image_height=excluded.image_height,
                    image_alt=excluded.image_alt,
                    might_bonus=excluded.might_bonus,
                    effect=excluded.effect,
                    rich_effect=excluded.rich_effect",
                params![
                    code,
                    card.id,
                    card.gallery_id,
                    card.collector_number,
                    card.set.id,
                    card.name,
                    card.subtitle,
                    card.display_name,
                    card.supertype.as_ref().map(|s| s.as_str()),
                    card.rarity.as_str(),
                    card.champion,
                    card.energy,
                    card.power,
                    card.might,
                    card.text,
                    card.rich_text,
                    card.printing.alternate_art,
                    card.printing.signature,
                    card.printing.overnumbered,
                    card.orientation.as_ref().map(|o| o.as_str()),
                    card.image.url,
                    card.image.width,
                    card.image.height,
                    card.image.alt,
                    card.might_bonus,
                    card.effect,
                    card.rich_effect,
                ],
            )
            .with_context(|| format!("upsert card {code}"))?;

            // Replace child rows for this card.
            let children: [(&str, &str, Vec<&str>); 4] = [
                (
                    "card_types",
                    "type",
                    card.types.iter().map(|t| t.as_str()).collect(),
                ),
                (
                    "card_domains",
                    "domain",
                    card.domains.iter().map(|d| d.as_str()).collect(),
                ),
                (
                    "card_tags",
                    "tag",
                    card.tags.iter().map(String::as_str).collect(),
                ),
                (
                    "card_artists",
                    "artist",
                    card.image.artists.iter().map(String::as_str).collect(),
                ),
            ];
            for (table, column, values) in children {
                tx.execute(&format!("DELETE FROM {table} WHERE card_code=?"), [code])
                    .with_context(|| format!("clear {table} for {code}"))?;
                for (i, value) in values.iter().enumerate() {
                    // Upstream occasionally repeats a value; keep the first.
                    tx.execute(
                        &format!(
                            "INSERT OR IGNORE INTO {table} (card_code, {column}, sort_order) \
                             VALUES (?,?,?)"
                        ),
                        params![code, value, i as i64],
                    )
                    .with_context(|| format!("insert {column} for {code}"))?;
                }
            }
            imported += 1;
        }

        tx.commit()?;
        Ok(imported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CardFilter, CardQuery, CardType, Domain, SortField, SortOrder};

    const SNAPSHOT: &str = r#"{
      "schema_version": 1, "locale": "en_US", "fetched_at": "2026-10-26T20:27:52.627Z",
      "total": 4,
      "sets": [{"id": "LGC", "name": "Legacy", "collector_number_max": 239, "known_printings": 0}, {"id": "OGN", "name": "Origins", "collector_number_max": 298, "known_printings": 4}],
      "cards": [
        {"id": "ogn-247-298", "gallery_id": "ogn-247-298", "public_code": "OGN-247/298",
         "collector_number": 247, "name": "Daughter of the Void", "subtitle": null,
         "display_name": "Daughter of the Void", "set": {"id": "OGN", "name": "Origins"},
         "type": "Legend", "supertype": null, "rarity": "Rare", "domains": ["Fury", "Mind"],
         "attributes": {"energy": null, "power": null, "might": null},
         "text": {"plain": "legend text", "rich": "<p>legend text</p>"}, "tags": ["Kai'Sa"],
         "printing": {"alternate_art": false, "signature": false, "overnumbered": false},
         "image": {"url": "https://example.invalid/l.png", "width": 744, "height": 1039,
                   "alt": "Riftbound Legend: Daughter of the Void.", "artists": ["A"]},
         "orientation": "portrait"},
        {"id": "ogn-039-298", "gallery_id": "ogn-039-298", "public_code": "OGN-039/298",
         "collector_number": 39, "name": "Kai'Sa", "subtitle": "Survivor",
         "display_name": "Kai'Sa - Survivor", "set": {"id": "OGN", "name": "Origins"},
         "type": "Unit", "supertype": "Champion", "rarity": "Rare", "domains": ["Fury"],
         "attributes": {"energy": 4, "power": 1, "might": 4},
         "text": {"plain": "", "rich": ""}, "tags": ["Kai'Sa", "The Void"],
         "printing": {"alternate_art": false, "signature": false, "overnumbered": false},
         "image": {"url": "https://example.invalid/c.png", "width": 744, "height": 1039,
                   "alt": "Riftbound Unit: Kai'Sa.", "artists": []},
         "orientation": "portrait"},
        {"id": "ogn-039a-298", "gallery_id": "ogn-039a-298", "public_code": "OGN-039a/298",
         "collector_number": 39, "name": "Kai'Sa", "subtitle": "Survivor",
         "display_name": "Kai'Sa - Survivor", "set": {"id": "OGN", "name": "Origins"},
         "type": "Unit", "supertype": "Champion", "rarity": "Showcase", "domains": ["Fury"],
         "attributes": {"energy": 4, "power": 1, "might": 4},
         "text": {"plain": "", "rich": ""}, "tags": ["Kai'Sa", "The Void"],
         "printing": {"alternate_art": true, "signature": false, "overnumbered": false},
         "image": {"url": "https://example.invalid/ca.png", "width": 744, "height": 1039,
                   "alt": "Riftbound Unit: Kai'Sa.", "artists": []},
         "orientation": "portrait"},
        {"id": "ogn-001-298", "gallery_id": "ogn-001-298", "public_code": "OGN-001/298",
         "collector_number": 1, "name": "Blazing Scorcher", "subtitle": null,
         "display_name": "Blazing Scorcher", "set": {"id": "OGN", "name": "Origins"},
         "type": "Unit", "supertype": null, "rarity": "Common", "domains": ["Calm"],
         "attributes": {"energy": 5, "power": null, "might": 0},
         "text": {"plain": "[Accelerate]", "rich": "<p>[Accelerate]</p>"}, "tags": ["Dragon"],
         "printing": {"alternate_art": false, "signature": false, "overnumbered": false},
         "image": {"url": "https://example.invalid/b.png", "width": 744, "height": 1039,
                   "alt": "Riftbound Spell: Blazing Scorcher.", "artists": ["B", "C"]},
         "orientation": "portrait"}
      ]
    }"#;

    #[test]
    fn sorts_and_filters_by_price() {
        use crate::prices::Quote;
        let mut store = Store::open_in_memory().unwrap();
        store
            .import_catalog(&Catalog::from_slice(SNAPSHOT.as_bytes()).unwrap())
            .unwrap();
        let quote = |code: &str, cents| Quote {
            card_code: code.into(),
            cents,
            foil: false,
            product_id: 1,
        };
        // Day 1: legend $1, Kai'Sa $4. Day 2: legend $3 (+200%), Kai'Sa $5
        // (+25%), Scorcher $0.10 (no change yet).
        store
            .save_prices(
                "2026-12-01",
                &[quote("OGN-247/298", 100), quote("OGN-039/298", 400)],
            )
            .unwrap();
        store
            .save_prices(
                "2026-12-02",
                &[
                    quote("OGN-247/298", 300),
                    quote("OGN-039/298", 500),
                    quote("OGN-001/298", 10),
                ],
            )
            .unwrap();
        let codes = |sort_by, order, filter: CardFilter| -> Vec<String> {
            store
                .query_cards(&CardQuery {
                    filter,
                    sort_by,
                    order,
                    ..Default::default()
                })
                .unwrap()
                .into_iter()
                .map(|c| c.public_code)
                .collect()
        };
        let all = CardFilter {
            all_printings: true,
            ..Default::default()
        };
        // Unpriced cards come last either way.
        assert_eq!(
            codes(SortField::Price, SortOrder::Desc, all.clone()),
            ["OGN-039/298", "OGN-247/298", "OGN-001/298", "OGN-039a/298"]
        );
        assert_eq!(
            codes(SortField::Price, SortOrder::Asc, all.clone()),
            ["OGN-001/298", "OGN-247/298", "OGN-039/298", "OGN-039a/298"]
        );
        assert_eq!(
            codes(SortField::Change, SortOrder::Desc, all.clone()),
            ["OGN-247/298", "OGN-039/298", "OGN-001/298", "OGN-039a/298"]
        );
        let priced = |lo, hi| CardFilter {
            min_price: lo,
            max_price: hi,
            ..all.clone()
        };
        assert_eq!(
            codes(SortField::Code, SortOrder::Asc, priced(Some(100), None)),
            ["OGN-039/298", "OGN-247/298"]
        );
        assert_eq!(
            codes(SortField::Code, SortOrder::Asc, priced(None, Some(300))),
            ["OGN-001/298", "OGN-247/298"]
        );
    }

    #[test]
    fn sorts_by_copies_owned() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .import_catalog(&Catalog::from_slice(SNAPSHOT.as_bytes()).unwrap())
            .unwrap();
        store.set_owned("OGN-039/298", 1).unwrap();
        store.set_owned("OGN-001/298", 3).unwrap();
        let codes = |order| -> Vec<String> {
            store
                .query_cards(&CardQuery {
                    filter: CardFilter {
                        all_printings: true,
                        ..Default::default()
                    },
                    sort_by: SortField::Owned,
                    order,
                    ..Default::default()
                })
                .unwrap()
                .into_iter()
                .map(|c| c.public_code)
                .collect()
        };
        // Unowned printings count as 0, in code order among themselves.
        assert_eq!(
            codes(SortOrder::Desc),
            ["OGN-001/298", "OGN-039/298", "OGN-039a/298", "OGN-247/298"]
        );
        assert_eq!(
            codes(SortOrder::Asc),
            ["OGN-039a/298", "OGN-247/298", "OGN-039/298", "OGN-001/298"]
        );
    }

    #[test]
    fn imports_and_queries_cards() {
        let mut store = Store::open_in_memory().unwrap();
        let catalog = Catalog::from_slice(SNAPSHOT.as_bytes()).unwrap();
        assert_eq!(store.import_catalog(&catalog).unwrap(), 4);
        // Re-import is an idempotent upsert.
        assert_eq!(store.import_catalog(&catalog).unwrap(), 4);

        let legend = store.get_card("OGN-247/298").unwrap().unwrap();
        assert_eq!(legend, catalog.cards[0]);
        let scorcher = store.get_card("OGN-001/298").unwrap().unwrap();
        // The alt text's type wins over the listed one.
        assert_eq!(scorcher.types, vec![CardType::Spell]);
        assert_eq!(scorcher.might, Some(0));
        assert_eq!(scorcher.image.artists, vec!["B", "C"]);
        let sets = store.get_all_sets().unwrap();
        assert_eq!(sets.len(), 1, "a set with no printings isn't listed");
        assert_eq!(sets[0].name, "Origins");
        assert_eq!(store.get_all_champions().unwrap(), vec!["Kai'Sa"]);
        assert_eq!(legend.display_name, "Kai'Sa, Daughter of the Void");
        // Decklists may name a legend in full or by its title alone.
        for name in ["kai'sa, daughter of the void", "Daughter of the Void"] {
            assert_eq!(
                store.find_card_by_name(name).unwrap().as_deref(),
                Some("OGN-247/298"),
                "{name}"
            );
        }
        assert_eq!(store.find_card_by_name("Blazing").unwrap(), None);
        // Other deck builders join name and subtitle with a comma.
        for name in ["Kai'Sa - Survivor", "kai'sa, survivor"] {
            assert_eq!(
                store.find_card_by_name(name).unwrap().as_deref(),
                Some("OGN-039/298"),
                "{name}"
            );
        }

        let query = |filter: CardFilter| {
            store
                .query_cards(&CardQuery {
                    filter,
                    sort_by: SortField::Code,
                    ..Default::default()
                })
                .unwrap()
                .into_iter()
                .map(|c| c.public_code)
                .collect::<Vec<_>>()
        };
        // Standard printings only, unless asked.
        assert_eq!(
            query(CardFilter::default()),
            vec!["OGN-001/298", "OGN-039/298", "OGN-247/298"]
        );
        assert_eq!(
            query(CardFilter {
                champion: "Kai'Sa".into(),
                all_printings: true,
                ..Default::default()
            }),
            vec!["OGN-039/298", "OGN-039a/298", "OGN-247/298"]
        );
        // Within Fury/Mind: not the Calm card.
        assert_eq!(
            query(CardFilter {
                identity: vec![Domain::Fury, Domain::Mind],
                ..Default::default()
            }),
            vec!["OGN-039/298", "OGN-247/298"]
        );
        assert_eq!(
            query(CardFilter {
                domains: vec![Domain::Mind, Domain::Calm],
                ..Default::default()
            }),
            vec!["OGN-001/298", "OGN-247/298"]
        );
        assert_eq!(
            query(CardFilter {
                types: vec![CardType::Unit],
                min_power: Some(1),
                ..Default::default()
            }),
            vec!["OGN-039/298"]
        );
        assert_eq!(
            query(CardFilter {
                name: "scorch".into(),
                tag: "Dragon".into(),
                max_might: Some(0),
                ..Default::default()
            }),
            vec!["OGN-001/298"]
        );
    }
}
