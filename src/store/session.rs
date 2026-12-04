use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use super::Store;

impl Store {
    /// Returns the stored value for `key`, or "" if not set.
    pub fn get_session_value(&self, key: &str) -> Result<String> {
        Ok(self
            .conn
            .query_row("SELECT value FROM session WHERE key = ?", [key], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or_default())
    }

    /// Upserts `key` → `value`.
    pub fn set_session_value(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO session (key, value) VALUES (?, ?)",
            params![key, value],
        )?;
        Ok(())
    }
}
