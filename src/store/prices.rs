use std::collections::HashMap;

use anyhow::{Context, Result};
use rusqlite::{OptionalExtension, params};

use super::Store;
use crate::models::{Card, Price};
use crate::prices::Quote;

impl Store {
    /// Records `quotes` as the prices on `date` (YYYY-MM-DD), replacing any
    /// already fetched that day. Returns how many were saved.
    pub fn save_prices(&mut self, date: &str, quotes: &[Quote]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO card_prices (card_code, date, cents, foil, product_id)
                 VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(card_code, date) DO UPDATE SET
                    cents = excluded.cents, foil = excluded.foil,
                    product_id = excluded.product_id",
            )?;
            for q in quotes {
                stmt.execute(params![q.card_code, date, q.cents, q.foil, q.product_id])
                    .with_context(|| format!("save price of {}", q.card_code))?;
            }
        }
        tx.commit().context("save prices")?;
        Ok(quotes.len())
    }

    /// The day prices were last fetched, if ever.
    pub fn latest_price_date(&self) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT MAX(date) FROM card_prices", [], |r| r.get(0))
            .optional()
            .map(Option::flatten)
            .context("latest price date")
    }

    /// Every day with prices, YYYY-MM-DD.
    pub fn price_dates(&self) -> Result<std::collections::HashSet<String>> {
        let mut stmt = self.conn.prepare("SELECT DISTINCT date FROM card_prices")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>().context("price dates")
    }

    /// A printing's prices, oldest first: (date, cents).
    pub fn price_history(&self, card_code: &str) -> Result<Vec<(String, i64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT date, cents FROM card_prices WHERE card_code = ? ORDER BY date")?;
        let rows = stmt.query_map([card_code], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()
            .context("price history")
    }

    /// Fills in each card's latest price and the one before it.
    pub(super) fn hydrate_prices(
        &self,
        cards: &mut [Card],
        index: &HashMap<String, usize>,
    ) -> Result<()> {
        // Each code's two newest rows, read straight off the
        // (card_code, date) primary key: a window over the whole history
        // would read every price ever saved.
        let codes: Vec<&str> = cards.iter().map(|c| c.public_code.as_str()).collect();
        let codes = serde_json::to_string(&codes)?;
        let mut stmt = self.conn.prepare(
            "SELECT p.card_code, p.date, p.cents, p.foil
             FROM (SELECT DISTINCT value AS code FROM json_each(?)) c
             JOIN card_prices p ON p.rowid IN (
                 SELECT rowid FROM card_prices WHERE card_code = c.code
                 ORDER BY date DESC LIMIT 2)
             ORDER BY p.card_code, p.date DESC",
        )?;
        let rows = stmt.query_map([codes], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })?;
        let mut latest_of: Option<String> = None;
        for row in rows {
            let (code, date, cents, foil) = row.context("hydrate prices")?;
            let Some(&i) = index.get(&code) else { continue };
            // Rows come newest first, so a code's first row is its latest.
            if latest_of.as_deref() == Some(code.as_str()) {
                cards[i].price.get_or_insert_with(Price::default).previous = Some(cents);
            } else {
                cards[i].price = Some(Price {
                    cents,
                    foil,
                    date,
                    ..Default::default()
                });
                latest_of = Some(code);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(code: &str, cents: i64) -> Quote {
        Quote {
            card_code: code.into(),
            cents,
            foil: false,
            product_id: 1,
        }
    }

    #[test]
    fn prices_keep_a_history_one_per_day() {
        let mut store = Store::open_in_memory().unwrap();
        assert_eq!(store.latest_price_date().unwrap(), None);
        store
            .save_prices("2026-12-01", &[quote("OGN-001/298", 100)])
            .unwrap();
        store
            .save_prices("2026-12-02", &[quote("OGN-001/298", 120)])
            .unwrap();
        // A second fetch the same day replaces that day's price.
        store
            .save_prices("2026-12-02", &[quote("OGN-001/298", 150)])
            .unwrap();
        assert_eq!(
            store.latest_price_date().unwrap().as_deref(),
            Some("2026-12-02")
        );
        assert_eq!(
            store.price_history("OGN-001/298").unwrap(),
            vec![("2026-12-01".into(), 100), ("2026-12-02".into(), 150)]
        );

        let mut cards = vec![
            Card {
                public_code: "OGN-001/298".into(),
                ..Default::default()
            },
            Card {
                public_code: "OGN-002/298".into(),
                ..Default::default()
            },
        ];
        let index = HashMap::from([("OGN-001/298".into(), 0), ("OGN-002/298".into(), 1)]);
        store.hydrate_prices(&mut cards, &index).unwrap();
        let p = cards[0].price.as_ref().unwrap();
        assert_eq!(
            (p.cents, p.previous, p.date.as_str()),
            (150, Some(100), "2026-12-02")
        );
        assert_eq!(p.change(), Some(50));
        assert_eq!(cards[1].price, None);
    }

    #[test]
    fn hydrating_takes_the_two_newest_prices_of_each_card() {
        let mut store = Store::open_in_memory().unwrap();
        // Saved out of order, so only the dates decide which is newest.
        for (date, a, b) in [
            ("2026-12-03", 300, None),
            ("2026-12-01", 100, Some(7)),
            ("2026-12-04", 400, None),
            ("2026-12-02", 200, None),
        ] {
            let mut quotes = vec![quote("A", a)];
            quotes.extend(b.map(|b| quote("B", b)));
            store.save_prices(date, &quotes).unwrap();
        }
        let card = |code: &str| Card {
            public_code: code.into(),
            ..Default::default()
        };
        // "A" twice, as a deck's list might hold it; "C" has no prices.
        let mut cards = vec![card("A"), card("B"), card("C"), card("A")];
        let index = HashMap::from([("A".into(), 0), ("B".into(), 1), ("C".into(), 2)]);
        store.hydrate_prices(&mut cards, &index).unwrap();

        let a = cards[0].price.as_ref().unwrap();
        assert_eq!(
            (a.cents, a.previous, a.date.as_str()),
            (400, Some(300), "2026-12-04")
        );
        let b = cards[1].price.as_ref().unwrap();
        assert_eq!(
            (b.cents, b.previous, b.date.as_str()),
            (7, None, "2026-12-01")
        );
        assert_eq!(cards[2].price, None);
    }
}
