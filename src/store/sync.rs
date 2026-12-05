//! The deck data that remote sync carries: the decks and deck_entries
//! tables, row for row. Cards (re-importable) and the session (this
//! machine's UI state) stay local.

use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::Store;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckRow {
    pub id: String,
    pub name: String,
    pub description: String,
    pub created_at: String,
    pub updated_at: String,
    pub champion: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryRow {
    pub deck_id: String,
    pub card_code: String,
    pub board: String,
    pub quantity: i64,
    pub sort_order: i64,
}

/// Every deck and entry, in a stable order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckData {
    pub decks: Vec<DeckRow>,
    pub entries: Vec<EntryRow>,
}

impl DeckData {
    /// A hash of the decks' content (not their timestamps, which saving
    /// bumps even when nothing changed). Stable across builds: FNV-1a.
    pub fn fingerprint(&self) -> String {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed = |s: &str| {
            for b in s.bytes().chain([0xff]) {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        };
        for d in &self.decks {
            for s in [&d.id, &d.name, &d.description, &d.champion] {
                feed(s);
            }
        }
        for e in &self.entries {
            for s in [&e.deck_id, &e.card_code, &e.board] {
                feed(s);
            }
            feed(&e.quantity.to_string());
            feed(&e.sort_order.to_string());
        }
        format!("{h:016x}")
    }
}

impl Store {
    /// Reads every deck and entry.
    pub fn deck_data(&self) -> Result<DeckData> {
        let decks = self
            .conn
            .prepare(
                "SELECT id, name, description, created_at, updated_at, champion
                 FROM decks ORDER BY id",
            )?
            .query_map([], |r| {
                Ok(DeckRow {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    description: r.get(2)?,
                    created_at: r.get(3)?,
                    updated_at: r.get(4)?,
                    champion: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
            .context("read decks")?;
        let entries = self
            .conn
            .prepare(
                "SELECT deck_id, card_code, board, quantity, sort_order FROM deck_entries
                 ORDER BY deck_id, board, sort_order, card_code",
            )?
            .query_map([], |r| {
                Ok(EntryRow {
                    deck_id: r.get(0)?,
                    card_code: r.get(1)?,
                    board: r.get(2)?,
                    quantity: r.get(3)?,
                    sort_order: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
            .context("read deck entries")?;
        Ok(DeckData { decks, entries })
    }

    /// Replaces every deck and entry with `data`, in one transaction.
    pub fn replace_deck_data(&mut self, data: &DeckData) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM deck_entries", [])?;
        tx.execute("DELETE FROM decks", [])?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO decks (id, name, description, created_at, updated_at, champion)
                 VALUES (?, ?, ?, ?, ?, ?)",
            )?;
            for d in &data.decks {
                insert
                    .execute(params![
                        d.id,
                        d.name,
                        d.description,
                        d.created_at,
                        d.updated_at,
                        d.champion
                    ])
                    .with_context(|| format!("insert deck {}", d.name))?;
            }
            let mut insert = tx.prepare(
                "INSERT INTO deck_entries (deck_id, card_code, board, quantity, sort_order)
                 VALUES (?, ?, ?, ?, ?)",
            )?;
            for e in &data.entries {
                insert
                    .execute(params![
                        e.deck_id,
                        e.card_code,
                        e.board,
                        e.quantity,
                        e.sort_order
                    ])
                    .with_context(|| format!("insert entry {} of {}", e.card_code, e.deck_id))?;
            }
        }
        tx.commit().context("commit pulled decks")?;
        Ok(())
    }

    /// Writes a copy of the whole database to `path`, replacing any file
    /// there.
    pub fn backup_to(&self, path: &Path) -> Result<()> {
        if path.exists() {
            std::fs::remove_file(path)
                .with_context(|| format!("remove old backup {}", path.display()))?;
        }
        self.conn
            .execute("VACUUM INTO ?", [path.to_string_lossy()])
            .with_context(|| format!("back up the database to {}", path.display()))?;
        Ok(())
    }
}
