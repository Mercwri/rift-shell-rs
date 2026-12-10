use std::collections::HashMap;

use anyhow::{Context, Result};
use rusqlite::{OptionalExtension, params, params_from_iter};

use super::{Store, placeholders};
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
        let codes: Vec<&str> = cards.iter().map(|c| c.public_code.as_str()).collect();
        let sql = format!(
            "SELECT card_code, date, cents, foil, n FROM (
                 SELECT card_code, date, cents, foil,
                        ROW_NUMBER() OVER (PARTITION BY card_code ORDER BY date DESC) AS n
                 FROM card_prices WHERE card_code IN ({})
             ) WHERE n <= 2",
            placeholders(codes.len())
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(&codes), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;
        for row in rows {
            let (code, date, cents, foil, n) = row.context("hydrate prices")?;
            let Some(&i) = index.get(&code) else { continue };
            let price = cards[i].price.get_or_insert_with(Price::default);
            if n == 1 {
                price.cents = cents;
                price.foil = foil;
                price.date = date;
            } else {
                price.previous = Some(cents);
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
}
