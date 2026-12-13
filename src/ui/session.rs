//! What this run of the app has added to the collection: copies gained
//! or lost per printing since launch (or since `:session!`), kept in
//! memory only. Just the changes made here count, not a `:pull`'s.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::models::Card;

/// Shared by the views that change the collection.
#[derive(Debug, Clone, Default)]
pub struct Added(Arc<Mutex<HashMap<String, i32>>>);

impl Added {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, i32>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records `change` copies of `code` gained (negative: lost).
    pub fn record(&self, code: &str, change: i32) {
        if change == 0 {
            return;
        }
        let mut changes = self.lock();
        let n = changes.entry(code.to_string()).or_insert(0);
        *n += change;
        if *n == 0 {
            changes.remove(code);
        }
    }

    /// Copies of `code` gained this session (negative: lost).
    pub fn get(&self, code: &str) -> i32 {
        self.lock().get(code).copied().unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    pub fn clear(&self) {
        self.lock().clear();
    }

    /// The net copies and their worth at the latest prices in `cards`, and
    /// how many copies have no price.
    pub fn total<'a>(&self, cards: impl IntoIterator<Item = &'a Card>) -> Total {
        let changes = self.lock();
        let mut total = Total {
            copies: changes.values().sum(),
            ..Default::default()
        };
        let mut priced = 0;
        for card in cards {
            let Some(&n) = changes.get(&card.public_code) else {
                continue;
            };
            if let Some(p) = &card.price {
                total.cents += p.cents * i64::from(n);
                priced += n.abs();
            }
        }
        let all: i32 = changes.values().map(|n| n.abs()).sum();
        total.unpriced = all - priced;
        total.priced = priced;
        total
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Total {
    /// Net copies gained.
    pub copies: i32,
    /// What they're worth, in cents.
    pub cents: i64,
    /// Copies changed that have a price, and that have none.
    pub priced: i32,
    pub unpriced: i32,
}

impl Total {
    /// "+9 copies, +$37.20" (with how many have no price, if any).
    pub fn describe(&self) -> String {
        let sign = if self.cents > 0 { "+" } else { "" };
        let copies = if self.copies.abs() == 1 {
            "copy"
        } else {
            "copies"
        };
        let mut s = format!("{:+} {copies}", self.copies);
        if self.priced == 0 {
            // Nothing to put a worth on (e.g. before :updateprices).
            return s;
        }
        s.push_str(&format!(", {sign}{}", crate::prices::dollars(self.cents)));
        if self.unpriced > 0 {
            s.push_str(&format!(" ({} without a price)", self.unpriced));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Price;

    fn card(code: &str, cents: Option<i64>) -> Card {
        Card {
            public_code: code.into(),
            price: cents.map(|cents| Price {
                cents,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn totals_what_was_added_at_the_latest_prices() {
        let added = Added::default();
        assert!(added.is_empty());
        added.record("A", 3);
        added.record("B", 1);
        added.record("C", 2);
        // A typo put right: one of A's three taken off again.
        added.record("A", -1);
        let cards = [card("A", Some(250)), card("B", Some(1000)), card("C", None)];
        let total = added.total(&cards);
        assert_eq!(
            total,
            Total {
                copies: 5,
                cents: 1500,
                priced: 3,
                unpriced: 2
            }
        );
        assert_eq!(total.describe(), "+5 copies, +$15.00 (2 without a price)");
        assert_eq!(added.get("A"), 2);
    }

    #[test]
    fn changes_that_cancel_out_leave_nothing() {
        let added = Added::default();
        added.record("A", 2);
        added.record("A", -2);
        assert!(added.is_empty());
        added.record("B", -1);
        let total = added.total(&[card("B", Some(400))]);
        assert_eq!(total.describe(), "-1 copy, -$4.00");
        // With no prices recorded, just the copies.
        assert_eq!(added.total(&[card("B", None)]).describe(), "-1 copy");
        added.clear();
        assert!(added.is_empty());
    }
}
