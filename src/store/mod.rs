//! SQLite persistence for cards, decks, the collection, storage boxes and
//! session state.

mod boxes;
mod cards;
mod collection;
mod decks;
mod importer;
mod migrate;
mod prices;
mod session;
mod sync;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result, anyhow};
use rusqlite::Connection;

pub use sync::{BoxCardRow, BoxRow, DeckRow, EntryRow, OwnedRow, SyncData};

const APP_NAME: &str = "rift-shell";

pub struct Store {
    conn: Connection,
}

/// A store shared between the UI thread and background tasks. SQLite works
/// best with a single writer connection, so access is serialized.
#[derive(Clone)]
pub struct SharedStore(Arc<Mutex<Store>>);

impl SharedStore {
    pub fn new(store: Store) -> Self {
        Self(Arc::new(Mutex::new(store)))
    }

    pub fn lock(&self) -> MutexGuard<'_, Store> {
        // A panic while holding the lock leaves the connection itself intact.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Store {
    /// Opens (creating if needed) the database in the user data directory:
    ///
    /// - Linux:   `$XDG_DATA_HOME/rift-shell/` (falls back to `~/.local/share/rift-shell/`)
    /// - macOS:   `~/Library/Application Support/rift-shell/`
    /// - Windows: `%APPDATA%\rift-shell\`
    pub fn new() -> Result<Self> {
        let dir = data_dir().context("resolve data dir")?;
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("create data dir {}", dir.display()))?;
        Self::open(dir.join(format!("{APP_NAME}.db")))
    }

    /// Opens the database at `path` and applies pending migrations.
    ///
    /// Foreign keys are off: decks may reference cards that haven't been
    /// imported yet.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let conn =
            Connection::open(path).with_context(|| format!("open db at {}", path.display()))?;
        Self::from_connection(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(conn: Connection) -> Result<Self> {
        // The bundled SQLite enables foreign keys by default.
        conn.pragma_update(None, "foreign_keys", false)?;
        // The app and `rift-shell mcp` may have the database open at once:
        // wait for the other's write rather than failing.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let mut store = Self { conn };
        store.migrate().context("migrate")?;
        Ok(store)
    }
}

/// The resolved user data directory for the application.
pub fn data_dir() -> Result<PathBuf> {
    let home = || dirs::home_dir().ok_or_else(|| anyhow!("cannot determine home directory"));
    if cfg!(windows) {
        let base = std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| anyhow!("%APPDATA% is not set"))?;
        Ok(PathBuf::from(base).join(APP_NAME))
    } else if cfg!(target_os = "macos") {
        Ok(home()?
            .join("Library")
            .join("Application Support")
            .join(APP_NAME))
    } else if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Ok(PathBuf::from(xdg).join(APP_NAME))
    } else {
        Ok(home()?.join(".local").join("share").join(APP_NAME))
    }
}

/// `?,?,?` with `n` placeholders.
fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}
