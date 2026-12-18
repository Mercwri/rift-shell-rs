use anyhow::{Context, Result, bail};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{OptionalExtension, Row, params};

use super::Store;
use crate::models::{Deck, DeckEntry};

const DECK_COLUMNS: &str = "id, name, description, created_at, updated_at, champion";

fn format_time(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

impl Store {
    /// Returns all saved decks ordered by most recently updated. Times are
    /// kept to the second, so decks saved in the same second fall back to
    /// the newest-inserted first, keeping the order stable.
    pub fn list_decks(&self) -> Result<Vec<Deck>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {DECK_COLUMNS} FROM decks ORDER BY updated_at DESC, rowid DESC"
        ))?;
        let mut decks = stmt
            .query_map([], scan_deck)
            .context("list decks")?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for deck in &mut decks {
            self.hydrate_deck(deck)?;
        }
        Ok(decks)
    }

    /// Returns a single deck by ID with all its entries.
    pub fn load_deck(&self, id: &str) -> Result<Option<Deck>> {
        let deck = self
            .conn
            .query_row(
                &format!("SELECT {DECK_COLUMNS} FROM decks WHERE id = ?"),
                [id],
                scan_deck,
            )
            .optional()
            .context("load deck")?;
        let Some(mut deck) = deck else {
            return Ok(None);
        };
        self.hydrate_deck(&mut deck)?;
        Ok(Some(deck))
    }

    /// Creates a new deck or updates an existing one (matched by ID). If the
    /// deck has no ID yet, a new UUID is assigned and the deck is inserted.
    pub fn save_deck(&mut self, d: &mut Deck) -> Result<()> {
        let now = Utc::now();
        if d.id.is_empty() {
            d.id = uuid::Uuid::new_v4().to_string();
            d.created_at = Some(now);
        }
        d.updated_at = Some(now);
        let created_at = d.created_at.unwrap_or(now);

        let tx = self.conn.transaction().context("begin tx")?;
        tx.execute(
            "INSERT INTO decks (id, name, description, created_at, updated_at, champion)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
                 name        = excluded.name,
                 description = excluded.description,
                 updated_at  = excluded.updated_at,
                 champion    = excluded.champion",
            params![
                d.id,
                d.name,
                d.description,
                format_time(created_at),
                format_time(now),
                d.champion.as_deref().unwrap_or("")
            ],
        )
        .context("upsert deck")?;

        // Replace all entries — simplest correct approach for a small deck.
        tx.execute("DELETE FROM deck_entries WHERE deck_id = ?", [&d.id])
            .context("clear entries")?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO deck_entries (deck_id, card_code, board, quantity, sort_order)
                 VALUES (?, ?, ?, ?, ?)",
            )?;
            for (board, entries) in [
                ("main", &d.entries),
                ("side", &d.sideboard),
                ("token", &d.tokens),
            ] {
                for (i, entry) in entries.iter().enumerate() {
                    insert
                        .execute(params![
                            d.id,
                            entry.card_code,
                            board,
                            entry.quantity,
                            i as i64
                        ])
                        .with_context(|| format!("insert entry {}", entry.card_code))?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Removes a deck and all its entries by ID. Errors if it doesn't exist.
    pub fn delete_deck(&mut self, id: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        // Foreign keys are off (see `Store::open`), so ON DELETE CASCADE
        // doesn't fire; remove the entries explicitly.
        tx.execute("DELETE FROM deck_entries WHERE deck_id = ?", [id])
            .context("delete deck entries")?;
        // Its box stays, holding the same cards, for no deck.
        tx.execute("UPDATE boxes SET deck_id = '' WHERE deck_id = ?", [id])
            .context("unlink the deck's boxes")?;
        let n = tx
            .execute("DELETE FROM decks WHERE id = ?", [id])
            .context("delete deck")?;
        if n == 0 {
            bail!("deck {id} not found");
        }
        tx.commit()?;
        Ok(())
    }

    /// Updates the name of a deck by ID.
    pub fn rename_deck(&self, id: &str, name: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE decks SET name = ?, updated_at = ? WHERE id = ?",
            params![name, format_time(Utc::now()), id],
        )?;
        Ok(())
    }

    fn hydrate_deck(&self, d: &mut Deck) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT card_code, quantity, board FROM deck_entries WHERE deck_id = ? \
             ORDER BY sort_order",
        )?;
        let rows = stmt
            .query_map([&d.id], |r| {
                Ok((
                    DeckEntry::new(r.get::<_, String>(0)?, r.get(1)?),
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
            .with_context(|| format!("load entries for deck {}", d.id))?;
        for (entry, board) in rows {
            match board.as_str() {
                "side" => d.sideboard.push(entry),
                "token" => d.tokens.push(entry),
                _ => d.entries.push(entry),
            }
        }
        Ok(())
    }
}

fn scan_deck(r: &Row) -> rusqlite::Result<Deck> {
    Ok(Deck {
        id: r.get(0)?,
        name: r.get(1)?,
        description: r.get(2)?,
        created_at: parse_time(&r.get::<_, String>(3)?),
        updated_at: parse_time(&r.get::<_, String>(4)?),
        champion: Some(r.get::<_, String>(5)?).filter(|c| !c.is_empty()),
        entries: Vec::new(),
        sideboard: Vec::new(),
        tokens: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_load_rename_delete_roundtrip() {
        let mut store = Store::open_in_memory().unwrap();
        let mut deck = Deck {
            name: "test".into(),
            champion: Some("OGN-039/298".into()),
            sideboard: vec![DeckEntry::new("OGN-001/298", 2)],
            tokens: vec![DeckEntry::new("UNL-T01", 1)],
            entries: vec![
                DeckEntry::new("OGN-001/298", 3),
                DeckEntry::new("OGN-007/298", 12),
            ],
            ..Default::default()
        };
        store.save_deck(&mut deck).unwrap();
        assert!(!deck.id.is_empty());

        let loaded = store.load_deck(&deck.id).unwrap().unwrap();
        assert_eq!(loaded.entries, deck.entries);
        assert_eq!(loaded.sideboard, deck.sideboard);
        assert_eq!(loaded.tokens, deck.tokens);
        assert_eq!(loaded.champion, deck.champion);
        assert_eq!(loaded.name, "test");

        store.rename_deck(&deck.id, "renamed").unwrap();
        assert_eq!(store.list_decks().unwrap()[0].name, "renamed");

        store.delete_deck(&deck.id).unwrap();
        assert!(store.load_deck(&deck.id).unwrap().is_none());
        assert!(store.delete_deck(&deck.id).is_err());
        let orphans: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM deck_entries", [], |r| r.get(0))
            .unwrap();
        assert_eq!(orphans, 0);
    }

    #[test]
    fn session_values() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.get_session_value("k").unwrap(), "");
        store.set_session_value("k", "v").unwrap();
        store.set_session_value("k", "w").unwrap();
        assert_eq!(store.get_session_value("k").unwrap(), "w");
    }
}
