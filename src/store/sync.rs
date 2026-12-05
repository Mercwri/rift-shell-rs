//! The data that remote sync carries: the decks, deck_entries and
//! collection tables, row for row. Cards (re-importable) and the session
//! (this machine's UI state) stay local.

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

/// Copies owned of one printing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedRow {
    pub card_code: String,
    pub quantity: i64,
}

/// Every deck, entry and owned printing, in a stable order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncData {
    pub decks: Vec<DeckRow>,
    pub entries: Vec<EntryRow>,
    pub collection: Vec<OwnedRow>,
}

impl SyncData {
    /// Whether there's nothing to sync.
    pub fn is_empty(&self) -> bool {
        self.decks.is_empty() && self.collection.is_empty()
    }

    /// A hash of the decks' and collection's content (not the decks'
    /// timestamps, which saving bumps even when nothing changed). Stable
    /// across builds: FNV-1a. An empty collection adds nothing, so it hashes
    /// as the decks alone did before the collection was synced.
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
        for o in &self.collection {
            feed(&o.card_code);
            feed(&o.quantity.to_string());
        }
        format!("{h:016x}")
    }
}

impl Store {
    /// Reads every deck, entry and owned printing.
    pub fn sync_data(&self) -> Result<SyncData> {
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
        let collection = self
            .conn
            .prepare("SELECT card_code, quantity FROM collection ORDER BY card_code")?
            .query_map([], |r| {
                Ok(OwnedRow {
                    card_code: r.get(0)?,
                    quantity: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
            .context("read the collection")?;
        Ok(SyncData {
            decks,
            entries,
            collection,
        })
    }

    /// Replaces every deck, entry and owned printing with `data`, in one
    /// transaction.
    pub fn replace_sync_data(&mut self, data: &SyncData) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM collection", [])?;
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
            let mut insert =
                tx.prepare("INSERT INTO collection (card_code, quantity) VALUES (?, ?)")?;
            for o in &data.collection {
                insert
                    .execute(params![o.card_code, o.quantity])
                    .with_context(|| format!("insert owned {}", o.card_code))?;
            }
        }
        tx.commit().context("commit pulled decks and collection")?;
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
