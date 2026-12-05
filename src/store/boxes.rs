//! Storage boxes and the copies in them. Every box together holds no more
//! copies of a printing than the collection owns: each change is checked
//! against the copies still free, in the same transaction.

use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};

use super::Store;
use crate::models::StorageBox;

impl Store {
    /// Every box with its contents, oldest first.
    pub fn list_boxes(&self) -> Result<Vec<StorageBox>> {
        let mut boxes: Vec<StorageBox> = self
            .conn
            .prepare("SELECT id, name, deck_id, created_at FROM boxes ORDER BY created_at, name")?
            .query_map([], |r| {
                Ok(StorageBox {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    deck_id: r.get(2)?,
                    created_at: r.get(3)?,
                    cards: HashMap::new(),
                })
            })?
            .collect::<rusqlite::Result<_>>()
            .context("list boxes")?;
        let mut stmt = self
            .conn
            .prepare("SELECT box_id, card_code, quantity FROM box_cards")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get(2)?))
        })?;
        for row in rows {
            let (box_id, code, n) = row.context("list box contents")?;
            if let Some(b) = boxes.iter_mut().find(|b| b.id == box_id) {
                b.cards.insert(code, n);
            }
        }
        Ok(boxes)
    }

    /// Creates an empty box called `name`.
    pub fn create_box(&self, name: &str) -> Result<StorageBox> {
        let name = self.box_name(name, None)?;
        let b = StorageBox {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            created_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            ..Default::default()
        };
        self.conn
            .execute(
                "INSERT INTO boxes (id, name, deck_id, created_at) VALUES (?, ?, '', ?)",
                params![b.id, b.name, b.created_at],
            )
            .context("create box")?;
        Ok(b)
    }

    pub fn rename_box(&self, id: &str, name: &str) -> Result<()> {
        let name = self.box_name(name, Some(id))?;
        let n = self
            .conn
            .execute("UPDATE boxes SET name = ? WHERE id = ?", params![name, id])
            .context("rename box")?;
        if n == 0 {
            bail!("no such box");
        }
        Ok(())
    }

    /// Deletes a box; its copies become unassigned.
    pub fn delete_box(&mut self, id: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM box_cards WHERE box_id = ?", [id])?;
        tx.execute("DELETE FROM boxes WHERE id = ?", [id])?;
        tx.commit().context("delete box")
    }

    /// Links a box to the deck it holds; "" unlinks it.
    pub fn link_box(&self, id: &str, deck_id: &str) -> Result<()> {
        self.conn
            .execute(
                "UPDATE boxes SET deck_id = ? WHERE id = ?",
                params![deck_id, id],
            )
            .context("link box")?;
        Ok(())
    }

    /// Puts `quantity` copies of a printing in a box (0 takes them all
    /// out). Fails if the collection's free copies can't cover it.
    pub fn set_boxed(&mut self, box_id: &str, card_code: &str, quantity: i32) -> Result<()> {
        let tx = self.conn.transaction()?;
        set_boxed(&tx, box_id, card_code, quantity)?;
        tx.commit().context("save box")
    }

    /// Adds copies to a box, all or none: (printing code, copies to add).
    pub fn add_to_box(&mut self, box_id: &str, cards: &[(String, i32)]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for (code, add) in cards {
            let have: i32 = tx
                .query_row(
                    "SELECT quantity FROM box_cards WHERE box_id = ? AND card_code = ?",
                    params![box_id, code],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(0);
            set_boxed(&tx, box_id, code, have + add)?;
        }
        tx.commit().context("fill box")
    }

    /// Copies in any box, by printing code.
    pub fn boxed_totals(&self) -> Result<HashMap<String, i32>> {
        boxed_totals(&self.conn)
    }

    /// A trimmed, unused box name.
    fn box_name(&self, name: &str, except: Option<&str>) -> Result<String> {
        let name = name.trim();
        if name.is_empty() {
            bail!("a box needs a name");
        }
        let taken: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM boxes WHERE name = ? COLLATE NOCASE AND id != ?)",
            params![name, except.unwrap_or("")],
            |r| r.get(0),
        )?;
        if taken {
            bail!("there's already a box called \"{name}\"");
        }
        Ok(name.to_string())
    }
}

/// Copies in any box, by printing code.
pub(super) fn boxed_totals(conn: &Connection) -> Result<HashMap<String, i32>> {
    let mut stmt =
        conn.prepare("SELECT card_code, SUM(quantity) FROM box_cards GROUP BY card_code")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect::<rusqlite::Result<_>>()
        .context("count boxed copies")
}

fn set_boxed(conn: &Connection, box_id: &str, card_code: &str, quantity: i32) -> Result<()> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM boxes WHERE id = ?)",
        [box_id],
        |r| r.get(0),
    )?;
    if !exists {
        bail!("no such box");
    }
    if quantity <= 0 {
        conn.execute(
            "DELETE FROM box_cards WHERE box_id = ? AND card_code = ?",
            params![box_id, card_code],
        )?;
        return Ok(());
    }
    let owned: i32 = conn
        .query_row(
            "SELECT quantity FROM collection WHERE card_code = ?",
            [card_code],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    let elsewhere: i32 = conn.query_row(
        "SELECT COALESCE(SUM(quantity), 0) FROM box_cards WHERE card_code = ? AND box_id != ?",
        params![card_code, box_id],
        |r| r.get(0),
    )?;
    let free = owned - elsewhere;
    if quantity > free {
        bail!(
            "{card_code}: only {} free (own {owned}, {elsewhere} in other boxes)",
            free.max(0)
        );
    }
    conn.execute(
        "INSERT INTO box_cards (box_id, card_code, quantity) VALUES (?, ?, ?)
         ON CONFLICT(box_id, card_code) DO UPDATE SET quantity = excluded.quantity",
        params![box_id, card_code, quantity],
    )
    .with_context(|| format!("box {card_code}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_hold_only_free_copies() {
        let mut store = Store::open_in_memory().unwrap();
        store.set_owned("A", 3).unwrap();
        let deck_box = store.create_box("Jinx box").unwrap();
        let binder = store.create_box(" Binder ").unwrap();
        assert_eq!(binder.name, "Binder");
        assert!(store.create_box("jinx BOX").is_err(), "names are unique");
        assert!(store.create_box("  ").is_err());

        store.set_boxed(&deck_box.id, "A", 2).unwrap();
        let err = store.set_boxed(&binder.id, "A", 2).unwrap_err();
        assert!(err.to_string().contains("only 1 free"), "{err}");
        store.set_boxed(&binder.id, "A", 1).unwrap();
        assert!(store.set_boxed(&binder.id, "B", 1).is_err(), "not owned");
        assert_eq!(store.boxed_totals().unwrap()["A"], 3);

        // The collection can't drop below what's boxed.
        assert!(store.set_owned("A", 2).is_err());
        store.set_boxed(&binder.id, "A", 0).unwrap();
        store.set_owned("A", 2).unwrap();

        // Filling is all or none.
        store.set_owned("B", 1).unwrap();
        let fill = [("B".to_string(), 1), ("A".to_string(), 1)];
        assert!(store.add_to_box(&binder.id, &fill).is_err());
        assert_eq!(store.boxed_totals().unwrap().get("B"), None);
        store.add_to_box(&binder.id, &fill[..1]).unwrap();

        store.link_box(&deck_box.id, "deck-1").unwrap();
        store.rename_box(&deck_box.id, "Jinx").unwrap();
        assert!(store.rename_box(&deck_box.id, "binder").is_err());
        let boxes = store.list_boxes().unwrap();
        assert_eq!(boxes.len(), 2);
        let jinx = boxes.iter().find(|b| b.id == deck_box.id).unwrap();
        assert_eq!(
            (jinx.name.as_str(), jinx.deck_id.as_str(), jinx.total()),
            ("Jinx", "deck-1", 2)
        );
        let binder = boxes.iter().find(|b| b.id == binder.id).unwrap();
        assert_eq!(binder.count("B"), 1);

        // Deleting a box frees its copies.
        store.delete_box(&deck_box.id).unwrap();
        assert_eq!(store.boxed_totals().unwrap().get("A"), None);
        assert_eq!(store.list_boxes().unwrap().len(), 1);
    }
}
