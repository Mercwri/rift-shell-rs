use std::collections::HashMap;

use anyhow::{Context, Result};
use rusqlite::params;

use super::Store;

impl Store {
    /// Copies owned of each printing, by card code. Printings not owned
    /// are absent.
    pub fn get_collection(&self) -> Result<HashMap<String, i32>> {
        let mut stmt = self
            .conn
            .prepare("SELECT card_code, quantity FROM collection")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()
            .context("load collection")
    }

    /// Records owning `quantity` copies of a printing; 0 removes it.
    pub fn set_owned(&self, card_code: &str, quantity: i32) -> Result<()> {
        if quantity <= 0 {
            self.conn
                .execute("DELETE FROM collection WHERE card_code = ?", [card_code])
        } else {
            self.conn.execute(
                "INSERT INTO collection (card_code, quantity) VALUES (?, ?)
                 ON CONFLICT(card_code) DO UPDATE SET quantity = excluded.quantity",
                params![card_code, quantity],
            )
        }
        .with_context(|| format!("set owned {card_code}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_counts_round_trip() {
        let store = Store::open_in_memory().unwrap();
        assert!(store.get_collection().unwrap().is_empty());
        store.set_owned("OGN-001/298", 3).unwrap();
        store.set_owned("OGN-007/298", 12).unwrap();
        store.set_owned("OGN-001/298", 2).unwrap();
        let owned = store.get_collection().unwrap();
        assert_eq!(owned["OGN-001/298"], 2);
        assert_eq!(owned["OGN-007/298"], 12);
        store.set_owned("OGN-007/298", 0).unwrap();
        assert!(!store.get_collection().unwrap().contains_key("OGN-007/298"));
    }
}
