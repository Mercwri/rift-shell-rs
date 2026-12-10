use anyhow::{Context, Result};
use rusqlite::params;

use super::Store;

/// Migrations embedded at compile time, applied in filename order. The
/// filenames double as their identity in `schema_migrations`.
const MIGRATIONS: &[(&str, &str)] = &[
    (
        "001_initial.sql",
        include_str!("migrations/001_initial.sql"),
    ),
    (
        "002_champion_and_sideboard.sql",
        include_str!("migrations/002_champion_and_sideboard.sql"),
    ),
    (
        "003_effect_and_might_bonus.sql",
        include_str!("migrations/003_effect_and_might_bonus.sql"),
    ),
    (
        "004_collection.sql",
        include_str!("migrations/004_collection.sql"),
    ),
    ("005_boxes.sql", include_str!("migrations/005_boxes.sql")),
    (
        "006_deck_tokens.sql",
        include_str!("migrations/006_deck_tokens.sql"),
    ),
    (
        "007_card_prices.sql",
        include_str!("migrations/007_card_prices.sql"),
    ),
];

const CREATE_MIGRATION_TABLE: &str = "
CREATE TABLE IF NOT EXISTS schema_migrations (
    filename   TEXT PRIMARY KEY,
    applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now'))
);";

impl Store {
    pub(super) fn migrate(&mut self) -> Result<()> {
        self.conn
            .execute_batch(CREATE_MIGRATION_TABLE)
            .context("create migration table")?;

        for (name, sql) in MIGRATIONS {
            let applied: i64 = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM schema_migrations WHERE filename = ?",
                    [name],
                    |r| r.get(0),
                )
                .with_context(|| format!("check migration {name}"))?;
            if applied > 0 {
                continue;
            }

            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)
                .with_context(|| format!("apply migration {name}"))?;
            tx.execute(
                "INSERT INTO schema_migrations (filename) VALUES (?)",
                params![name],
            )
            .with_context(|| format!("record migration {name}"))?;
            tx.commit()
                .with_context(|| format!("commit migration {name}"))?;
        }
        Ok(())
    }
}
