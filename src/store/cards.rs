use std::collections::HashMap;

use anyhow::{Context, Result};
use rusqlite::types::Value;
use rusqlite::{OptionalExtension, Row, params_from_iter};

use super::{Store, placeholders};
use crate::models::{
    Card, CardFilter, CardQuery, CardSet, CardType, Domain, Image, Printing, SetRef, SortField,
    SortOrder,
};

const CARD_COLUMNS: &str = "c.card_code, c.id, c.gallery_id, c.collector_number, \
     c.set_code, s.name, c.name, c.subtitle, c.display_name, \
     c.supertype, c.rarity, c.champion, c.energy, c.power, c.might, \
     c.text, c.rich_text, c.alternate_art, c.signature_print, c.overnumbered, \
     c.orientation, c.image_url, c.image_width, c.image_height, c.image_alt, \
     c.might_bonus, c.effect, c.rich_effect";

const CARD_FROM: &str = "FROM cards c LEFT JOIN card_sets s ON s.code = c.set_code";

/// A card's latest price, and the one before it, in cents (NULL if none).
const LATEST_PRICE: &str = "(SELECT p.cents FROM card_prices p WHERE p.card_code = c.card_code \
     ORDER BY p.date DESC LIMIT 1)";
const PREVIOUS_PRICE: &str = "(SELECT p.cents FROM card_prices p WHERE p.card_code = c.card_code \
     ORDER BY p.date DESC LIMIT 1 OFFSET 1)";

impl Store {
    /// Retrieves a single card by its printed code (e.g. "OGN-001/298").
    pub fn get_card(&self, card_code: &str) -> Result<Option<Card>> {
        let card = self
            .conn
            .query_row(
                &format!("SELECT {CARD_COLUMNS} {CARD_FROM} WHERE c.card_code = ?"),
                [card_code],
                scan_card,
            )
            .optional()
            .context("get card")?;
        let Some(card) = card else {
            return Ok(None);
        };
        let mut cards = vec![card];
        self.hydrate_cards(&mut cards)?;
        Ok(cards.pop())
    }

    /// Returns cards matching the given query, with sort and pagination.
    pub fn query_cards(&self, q: &CardQuery) -> Result<Vec<Card>> {
        let f = &q.filter;
        let mut sql = format!("SELECT {CARD_COLUMNS} {CARD_FROM}");
        let mut args: Vec<Value> = Vec::new();
        let mut conditions: Vec<String> = Vec::new();

        if !f.name.is_empty() {
            conditions.push("c.display_name LIKE ?".into());
            args.push(Value::Text(format!("%{}%", f.name)));
        }
        if !f.types.is_empty() {
            conditions.push(format!(
                "EXISTS (SELECT 1 FROM card_types t WHERE t.card_code = c.card_code \
                 AND t.type IN ({}))",
                placeholders(f.types.len())
            ));
            args.extend(f.types.iter().map(|t| Value::Text(t.to_string())));
        }
        if !f.domains.is_empty() {
            conditions.push(format!(
                "EXISTS (SELECT 1 FROM card_domains d WHERE d.card_code = c.card_code \
                 AND d.domain IN ({}))",
                placeholders(f.domains.len())
            ));
            args.extend(f.domains.iter().map(|d| Value::Text(d.to_string())));
        }
        if !f.identity.is_empty() {
            // No domain outside the identity (Colorless always fits).
            conditions.push(format!(
                "NOT EXISTS (SELECT 1 FROM card_domains d WHERE d.card_code = c.card_code \
                 AND d.domain NOT IN ({}))",
                placeholders(f.identity.len() + 1)
            ));
            args.extend(f.identity.iter().map(|d| Value::Text(d.to_string())));
            args.push(Value::Text(Domain::Colorless.to_string()));
        }
        if !f.tag.is_empty() {
            conditions.push(
                "EXISTS (SELECT 1 FROM card_tags g WHERE g.card_code = c.card_code \
                 AND g.tag = ?)"
                    .into(),
            );
            args.push(Value::Text(f.tag.clone()));
        }
        if !f.champion.is_empty() {
            conditions.push("c.champion = ?".into());
            args.push(Value::Text(f.champion.clone()));
        }
        if f.exclude_tokens {
            conditions.push("COALESCE(c.supertype, '') != 'Token'".into());
        }
        if f.owned {
            // Owning any printing of a card counts, as in the collection's
            // deck comparison; with every printing listed, each stands alone.
            conditions.push(if f.all_printings {
                "EXISTS (SELECT 1 FROM collection o WHERE o.card_code = c.card_code)".into()
            } else {
                "EXISTS (SELECT 1 FROM collection o JOIN cards p ON p.card_code = o.card_code \
                 WHERE p.display_name = c.display_name)"
                    .into()
            });
        }
        if !f.all_printings {
            conditions.push(
                "c.alternate_art = 0 AND c.signature_print = 0 AND c.overnumbered = 0".into(),
            );
        }
        if !f.rarities.is_empty() {
            push_in(&mut conditions, &mut args, "c.rarity", &f.rarities);
        }
        if !f.set_codes.is_empty() {
            push_in(&mut conditions, &mut args, "c.set_code", &f.set_codes);
        }

        let ranges = [
            ("c.energy >= ?", f.min_energy),
            ("c.energy <= ?", f.max_energy),
            ("c.power >= ?", f.min_power),
            ("c.power <= ?", f.max_power),
            ("c.might >= ?", f.min_might),
            ("c.might <= ?", f.max_might),
        ];
        for (cond, bound) in ranges {
            if let Some(v) = bound {
                conditions.push(cond.into());
                args.push(Value::Integer(v.into()));
            }
        }
        for (op, bound) in [(">=", f.min_price), ("<=", f.max_price)] {
            if let Some(v) = bound {
                conditions.push(format!("{LATEST_PRICE} {op} ?"));
                args.push(Value::Integer(v));
            }
        }

        if !conditions.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&conditions.join(" AND "));
        }

        let order = match q.order {
            SortOrder::Asc => "ASC",
            SortOrder::Desc => "DESC",
        };
        // Cards without the stat sort after those with it, either way.
        let by_code = "s.sort_order, c.collector_number, c.card_code";
        let sort = match q.sort_by {
            SortField::Name => format!("c.display_name COLLATE NOCASE {order}, {by_code}"),
            SortField::Energy => format!("c.energy IS NULL, c.energy {order}, {by_code}"),
            SortField::Power => format!("c.power IS NULL, c.power {order}, {by_code}"),
            SortField::Might => format!("c.might IS NULL, c.might {order}, {by_code}"),
            SortField::Code => {
                format!("s.sort_order {order}, c.collector_number {order}, c.card_code {order}")
            }
            SortField::Rarity => format!(
                "CASE c.rarity WHEN 'Common' THEN 0 WHEN 'Uncommon' THEN 1 WHEN 'Rare' THEN 2 \
                 WHEN 'Epic' THEN 3 WHEN 'Showcase' THEN 4 ELSE 5 END {order}, {by_code}"
            ),
            SortField::Price => {
                format!("{LATEST_PRICE} IS NULL, {LATEST_PRICE} {order}, {by_code}")
            }
            SortField::Change => {
                let change = format!(
                    "({LATEST_PRICE} - {PREVIOUS_PRICE}) * 1.0 / NULLIF({PREVIOUS_PRICE}, 0)"
                );
                format!("{change} IS NULL, {change} {order}, {by_code}")
            }
            SortField::Owned => format!(
                "COALESCE((SELECT o.quantity FROM collection o WHERE o.card_code = c.card_code), 0) \
                 {order}, {by_code}"
            ),
        };
        sql.push_str(&format!(" ORDER BY {sort}"));

        if q.limit > 0 {
            sql.push_str(" LIMIT ?");
            args.push(Value::Integer(q.limit));
            if q.offset > 0 {
                sql.push_str(" OFFSET ?");
                args.push(Value::Integer(q.offset));
            }
        }

        let mut stmt = self.conn.prepare(&sql).context("query cards")?;
        let mut cards = stmt
            .query_map(params_from_iter(args), scan_card)
            .context("query cards")?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        // Hydrate child fields for all cards in a single pass per table.
        self.hydrate_cards(&mut cards)?;
        Ok(cards)
    }

    /// Returns the full, hydrated [`Card`] for each known code provided.
    pub fn get_cards_by_code_map(&self, codes: &[String]) -> Result<HashMap<String, Card>> {
        if codes.is_empty() {
            return Ok(HashMap::new());
        }
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {CARD_COLUMNS} {CARD_FROM} WHERE c.card_code IN ({})",
            placeholders(codes.len())
        ))?;
        let mut cards = stmt
            .query_map(params_from_iter(codes), scan_card)
            .context("get cards by code")?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        self.hydrate_cards(&mut cards)?;
        Ok(cards
            .into_iter()
            .map(|c| (c.public_code.clone(), c))
            .collect())
    }

    /// The stored code matching `code` ignoring case, e.g. "ogn-007A/298"
    /// finds "OGN-007a/298". A code without the set size, as deck codes
    /// write them, matches too: "OGN-007a" finds "OGN-007a/298".
    pub fn find_card_code(&self, code: &str) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT card_code FROM cards WHERE card_code = ?1 COLLATE NOCASE \
                 OR (instr(?1, '/') = 0 \
                     AND substr(card_code, 1, instr(card_code || '/', '/') - 1) = ?1 \
                         COLLATE NOCASE) \
                 ORDER BY card_code = ?1 DESC, card_code = ?1 COLLATE NOCASE DESC LIMIT 1",
                [code],
                |r| r.get(0),
            )
            .optional()
            .context("find card code")
    }

    /// The code of the card named `name` (ignoring case): its standard
    /// printing in the earliest set, else any printing. A name and subtitle
    /// may be joined by " - " or ", " ("Vex - Apathetic", "Vex, Apathetic"),
    /// and a legend matches by its full name ("Vex, Gloomist") or just its
    /// title ("Gloomist").
    pub fn find_card_by_name(&self, name: &str) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT c.card_code FROM cards c LEFT JOIN card_sets s ON s.code = c.set_code \
                 WHERE REPLACE(c.display_name, ' - ', ', ') = REPLACE(?1, ' - ', ', ') \
                     COLLATE NOCASE \
                 OR (c.champion IS NOT NULL AND c.name = ?1 COLLATE NOCASE \
                     AND EXISTS (SELECT 1 FROM card_types t \
                                 WHERE t.card_code = c.card_code AND t.type = 'Legend')) \
                 ORDER BY c.display_name = ?1 COLLATE NOCASE DESC, \
                 (c.alternate_art OR c.signature_print OR c.overnumbered), \
                 s.sort_order, c.collector_number LIMIT 1",
                [name],
                |r| r.get(0),
            )
            .optional()
            .context("find card by name")
    }

    /// Returns the card sets that have printings, in the card data's
    /// order. Riot lists sets before their cards are out (Legacy, for
    /// one); those are left out, as there's nothing in them to pick.
    pub fn get_all_sets(&self) -> Result<Vec<CardSet>> {
        let mut stmt = self.conn.prepare(
            "SELECT code, name, collector_number_max FROM card_sets s \
             WHERE EXISTS (SELECT 1 FROM cards c WHERE c.set_code = s.code) \
             ORDER BY sort_order, code",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(CardSet {
                code: r.get(0)?,
                name: r.get(1)?,
                collector_number_max: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every distinct card tag, alphabetically.
    pub fn get_all_tags(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT tag FROM card_tags ORDER BY tag COLLATE NOCASE")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>().context("get tags")
    }

    /// Every champion with a legend, champion unit or signature card,
    /// alphabetically.
    pub fn get_all_champions(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT champion FROM cards WHERE champion IS NOT NULL \
             ORDER BY champion COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()
            .context("get champions")
    }

    /// The number of cards matching the filter (ignores pagination).
    pub fn count_cards(&self, filter: &CardFilter) -> Result<usize> {
        let q = CardQuery {
            filter: filter.clone(),
            ..Default::default()
        };
        Ok(self.query_cards(&q)?.len())
    }

    /// Bulk-loads types, domains, tags and artists for `cards` using one
    /// query per child table, avoiding N+1 queries.
    fn hydrate_cards(&self, cards: &mut [Card]) -> Result<()> {
        if cards.is_empty() {
            return Ok(());
        }
        let codes: Vec<String> = cards.iter().map(|c| c.public_code.clone()).collect();
        let index: HashMap<String, usize> = codes
            .iter()
            .enumerate()
            .map(|(i, c)| (c.clone(), i))
            .collect();
        let ph = placeholders(codes.len());

        let mut for_each_pair =
            |sql: String, what: &str, apply: &mut dyn FnMut(&mut Card, String)| -> Result<()> {
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(&codes), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (code, value) = row.with_context(|| format!("hydrate {what}"))?;
                    if let Some(&i) = index.get(&code) {
                        apply(&mut cards[i], value);
                    }
                }
                Ok(())
            };

        for (table, column, what) in [
            ("card_types", "type", "types"),
            ("card_domains", "domain", "domains"),
            ("card_tags", "tag", "tags"),
            ("card_artists", "artist", "artists"),
        ] {
            for_each_pair(
                format!(
                    "SELECT card_code, {column} FROM {table} WHERE card_code IN ({ph}) \
                     ORDER BY card_code, sort_order"
                ),
                what,
                &mut |c, v| match what {
                    "types" => c.types.push(CardType::from(v)),
                    "domains" => c.domains.push(Domain::from(v)),
                    "tags" => c.tags.push(v),
                    _ => c.image.artists.push(v),
                },
            )?;
        }
        drop(for_each_pair);
        self.hydrate_prices(cards, &index)
    }
}

/// Appends `column IN (?,…)` with one argument per value.
fn push_in<T: ToString>(
    conditions: &mut Vec<String>,
    args: &mut Vec<Value>,
    column: &str,
    values: &[T],
) {
    conditions.push(format!("{column} IN ({})", placeholders(values.len())));
    args.extend(values.iter().map(|v| Value::Text(v.to_string())));
}

fn scan_card(r: &Row) -> rusqlite::Result<Card> {
    let stat = |i: usize| -> rusqlite::Result<Option<u8>> {
        Ok(r.get::<_, Option<i64>>(i)?
            .and_then(|v| u8::try_from(v).ok()))
    };
    let code: String = r.get(0)?;
    let set_code: String = r.get(4)?;
    Ok(Card {
        id: r.get(1)?,
        gallery_id: r.get(2)?,
        collector_number: r.get(3)?,
        set: SetRef {
            name: r
                .get::<_, Option<String>>(5)?
                .unwrap_or_else(|| set_code.clone()),
            id: set_code,
        },
        name: r.get(6)?,
        subtitle: r.get(7)?,
        display_name: r.get(8)?,
        supertype: r.get::<_, Option<String>>(9)?.map(Into::into),
        rarity: r.get::<_, String>(10)?.into(),
        champion: r.get(11)?,
        energy: stat(12)?,
        power: stat(13)?,
        might: stat(14)?,
        text: r.get(15)?,
        rich_text: r.get(16)?,
        printing: Printing {
            alternate_art: r.get(17)?,
            signature: r.get(18)?,
            overnumbered: r.get(19)?,
        },
        orientation: r.get::<_, Option<String>>(20)?.map(Into::into),
        image: Image {
            url: r.get(21)?,
            width: r.get(22)?,
            height: r.get(23)?,
            alt: r.get(24)?,
            artists: Vec::new(),
        },
        might_bonus: stat(25)?,
        effect: r.get(26)?,
        rich_effect: r.get(27)?,
        public_code: code,
        ..Default::default()
    })
}
