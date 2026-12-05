//! The data that remote sync carries: the decks, deck_entries, collection,
//! boxes and box_cards tables, row for row. Cards (re-importable) and the session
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxRow {
    pub id: String,
    pub name: String,
    pub deck_id: String,
    pub created_at: String,
}

/// Copies of one printing in one box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxCardRow {
    pub box_id: String,
    pub card_code: String,
    pub quantity: i64,
}

/// Every deck, entry, owned printing and box, in a stable order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncData {
    pub decks: Vec<DeckRow>,
    pub entries: Vec<EntryRow>,
    pub collection: Vec<OwnedRow>,
    pub boxes: Vec<BoxRow>,
    pub box_cards: Vec<BoxCardRow>,
}

impl SyncData {
    /// Whether there's nothing to sync.
    pub fn is_empty(&self) -> bool {
        self.decks.is_empty() && self.collection.is_empty() && self.boxes.is_empty()
    }

    /// A hash of the content (not the decks' timestamps, which saving bumps
    /// even when nothing changed). Stable across builds: FNV-1a. An empty
    /// collection or set of boxes adds nothing, so data from before they
    /// were synced hashes as it did then.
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
        for b in &self.boxes {
            for s in [&b.id, &b.name, &b.deck_id] {
                feed(s);
            }
        }
        for c in &self.box_cards {
            feed(&c.box_id);
            feed(&c.card_code);
            feed(&c.quantity.to_string());
        }
        format!("{h:016x}")
    }
}

impl Store {
    /// Reads every deck, entry, owned printing and box.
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
        let boxes = self
            .conn
            .prepare("SELECT id, name, deck_id, created_at FROM boxes ORDER BY id")?
            .query_map([], |r| {
                Ok(BoxRow {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    deck_id: r.get(2)?,
                    created_at: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
            .context("read boxes")?;
        let box_cards = self
            .conn
            .prepare(
                "SELECT box_id, card_code, quantity FROM box_cards ORDER BY box_id, card_code",
            )?
            .query_map([], |r| {
                Ok(BoxCardRow {
                    box_id: r.get(0)?,
                    card_code: r.get(1)?,
                    quantity: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
            .context("read box contents")?;
        Ok(SyncData {
            decks,
            entries,
            collection,
            boxes,
            box_cards,
        })
    }

    /// Replaces every deck, entry, owned printing and box with `data`, in
    /// one transaction.
    pub fn replace_sync_data(&mut self, data: &SyncData) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM box_cards", [])?;
        tx.execute("DELETE FROM boxes", [])?;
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
            let mut insert = tx
                .prepare("INSERT INTO boxes (id, name, deck_id, created_at) VALUES (?, ?, ?, ?)")?;
            for b in &data.boxes {
                insert
                    .execute(params![b.id, b.name, b.deck_id, b.created_at])
                    .with_context(|| format!("insert box {}", b.name))?;
            }
            let mut insert =
                tx.prepare("INSERT INTO box_cards (box_id, card_code, quantity) VALUES (?, ?, ?)")?;
            for c in &data.box_cards {
                insert
                    .execute(params![c.box_id, c.card_code, c.quantity])
                    .with_context(|| format!("insert boxed {}", c.card_code))?;
            }
        }
        tx.commit().context("commit pulled data")?;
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
