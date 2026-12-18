//! Syncing the decks, collection and storage boxes with a Cloudflare D1
//! database, over Cloudflare's REST API.
//!
//! Sync mirrors whole states: `push` makes the remote a copy of the local
//! data (decks, collection and boxes), `pull` makes the local data a copy
//! of the remote.
//! Each machine remembers (in its session table) the remote version it last
//! synced with and a fingerprint of its data at that moment, so neither
//! direction silently overwrites work: a push fails if another machine
//! pushed since, and a pull fails if the local data changed since. `force`
//! overrides both, and a pull always backs up the local database first.
//!
//! Only decks, the collection and boxes travel. Cards are re-imported from
//! the card data, and the session is this machine's UI state.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::store::{self, BoxCardRow, BoxRow, DeckRow, EntryRow, OwnedRow, SharedStore, SyncData};

/// The D1 database `login` looks for when none is named.
pub const DEFAULT_DATABASE: &str = "rift-shell";
/// Overrides the saved API token.
pub const TOKEN_ENV: &str = "CLOUDFLARE_API_TOKEN";
/// Picks the account at login when the token can see several.
pub const ACCOUNT_ENV: &str = "CLOUDFLARE_ACCOUNT_ID";

const API: &str = "https://api.cloudflare.com/client/v4";
const CONFIG_FILE: &str = "sync.json";
/// Written before a pull replaces the local decks.
pub const BACKUP_FILE: &str = "rift-shell.pre-pull.db";

/// Session keys: the remote version last synced with, and the local data's
/// fingerprint then.
const VERSION_KEY: &str = "sync_version";
const FINGERPRINT_KEY: &str = "sync_fingerprint";

/// D1 binds at most 100 parameters per statement.
const MAX_PARAMS: usize = 100;

// ── Configuration ───────────────────────────────────────────────────────────

/// Where the remote is and how to reach it: `sync.json` in the data
/// directory, readable only by its owner.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub account_id: String,
    pub database_id: String,
    pub database_name: String,
    /// Empty when the token comes from the environment.
    #[serde(default)]
    pub api_token: String,
}

impl Config {
    pub fn path() -> Result<PathBuf> {
        Ok(store::data_dir()?.join(CONFIG_FILE))
    }

    /// The saved configuration, if any, with `CLOUDFLARE_API_TOKEN` taking
    /// the token's place when it's set.
    pub fn load() -> Result<Option<Config>> {
        let path = Self::path()?;
        if !path.exists() {
            return Ok(None);
        }
        let text =
            std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        let mut config: Config =
            serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
        if let Some(token) = env_token() {
            config.api_token = token;
        }
        if config.api_token.is_empty() {
            bail!("no API token: set {TOKEN_ENV} or run `rift-shell sync login`");
        }
        Ok(Some(config))
    }

    /// [`Config::load`], failing when there's no configuration.
    pub fn require() -> Result<Config> {
        Self::load()?.ok_or_else(|| anyhow!("not logged in: run `rift-shell sync login`"))
    }

    pub fn save(&self) -> Result<PathBuf> {
        let path = Self::path()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(self)?;
        write_private(&path, text.as_bytes())
            .with_context(|| format!("write {}", path.display()))?;
        Ok(path)
    }

    /// Deletes the saved configuration. Returns whether there was one.
    pub fn remove() -> Result<bool> {
        let path = Self::path()?;
        if !path.exists() {
            return Ok(false);
        }
        std::fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
        Ok(true)
    }

    pub fn remote(&self) -> D1 {
        D1 {
            api: Cloudflare::new(&self.api_token),
            account_id: self.account_id.clone(),
            database_id: self.database_id.clone(),
        }
    }
}

fn env_token() -> Option<String> {
    std::env::var(TOKEN_ENV)
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// Writes a file only its owner can read: it holds an API token.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        opts.mode(0o600);
        // An existing file keeps its mode through open(); tighten it.
        if path.exists() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    opts.open(path)?.write_all(bytes)
}

// ── The Cloudflare API ──────────────────────────────────────────────────────

/// A Cloudflare API client authenticated with an API token.
pub struct Cloudflare {
    agent: ureq::Agent,
    token: String,
}

impl Cloudflare {
    pub fn new(token: &str) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(60)))
            // Error responses carry Cloudflare's explanation in the body.
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            agent,
            token: token.to_string(),
        }
    }

    /// Calls the API and returns the envelope's `result`.
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let url = format!("{API}{path}");
        let auth = format!("Bearer {}", self.token);
        let mut resp = match body {
            None => self
                .agent
                .get(&url)
                .header("Authorization", &auth)
                .header("User-Agent", "rift-shell")
                .call(),
            Some(b) => self
                .agent
                .post(&url)
                .header("Authorization", &auth)
                .header("User-Agent", "rift-shell")
                .header("Content-Type", "application/json")
                .send(serde_json::to_string(b)?),
        }
        .with_context(|| format!("{method} {path}"))?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_string()
            .with_context(|| format!("read the response to {method} {path}"))?;
        let envelope: Value = serde_json::from_str(&text)
            .map_err(|_| anyhow!("Cloudflare returned HTTP {status} for {method} {path}"))?;
        if envelope.get("success").and_then(Value::as_bool) != Some(true) {
            let errors: Vec<String> = envelope
                .get("errors")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|e| {
                    let msg = e.get("message").and_then(Value::as_str).unwrap_or("?");
                    match e.get("code").and_then(Value::as_i64) {
                        Some(code) => format!("{msg} ({code})"),
                        None => msg.to_string(),
                    }
                })
                .collect();
            let why = if errors.is_empty() {
                format!("HTTP {status}")
            } else {
                errors.join("; ")
            };
            bail!("Cloudflare refused {method} {path}: {why}");
        }
        Ok(envelope.get("result").cloned().unwrap_or(Value::Null))
    }

    /// The accounts the token can reach: (id, name).
    pub fn accounts(&self) -> Result<Vec<(String, String)>> {
        let result = self.call("GET", "/accounts?per_page=50", None)?;
        Ok(result
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| {
                Some((
                    a.get("id")?.as_str()?.to_string(),
                    a.get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                ))
            })
            .collect())
    }

    /// The id of the account's D1 database called `name`.
    pub fn find_database(&self, account_id: &str, name: &str) -> Result<Option<String>> {
        let path = format!(
            "/accounts/{account_id}/d1/database?name={}&per_page=100",
            url_encode(name)
        );
        let result = self.call("GET", &path, None)?;
        Ok(result
            .as_array()
            .into_iter()
            .flatten()
            .find(|d| d.get("name").and_then(Value::as_str) == Some(name))
            .and_then(|d| d.get("uuid").and_then(Value::as_str))
            .map(str::to_string))
    }
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// One SQL statement and its parameters.
#[derive(Debug, Clone, Serialize)]
pub struct Stmt {
    pub sql: String,
    pub params: Vec<String>,
}

impl Stmt {
    fn new(sql: impl Into<String>) -> Self {
        Self {
            sql: sql.into(),
            params: Vec::new(),
        }
    }
}

/// A row: column name → value.
pub type Row = Map<String, Value>;

/// Runs SQL against the remote database. The real one is [`D1`]; tests
/// stand in a local SQLite database.
pub trait Remote {
    /// Runs the statements as one batch (one transaction), returning each
    /// one's rows.
    fn batch(&mut self, stmts: &[Stmt]) -> Result<Vec<Vec<Row>>>;
}

/// A D1 database reached through Cloudflare's REST API.
pub struct D1 {
    api: Cloudflare,
    account_id: String,
    database_id: String,
}

impl Remote for D1 {
    fn batch(&mut self, stmts: &[Stmt]) -> Result<Vec<Vec<Row>>> {
        let path = format!(
            "/accounts/{}/d1/database/{}/query",
            self.account_id, self.database_id
        );
        let result = self
            .api
            .call("POST", &path, Some(&json!({ "batch": stmts })))?;
        let results = result
            .as_array()
            .ok_or_else(|| anyhow!("D1 returned no results"))?;
        if results.len() != stmts.len() {
            bail!(
                "D1 returned {} results for {} statements",
                results.len(),
                stmts.len()
            );
        }
        results
            .iter()
            .map(|r| {
                if r.get("success").and_then(Value::as_bool) == Some(false) {
                    bail!("a D1 statement failed");
                }
                Ok(r.get("results")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|row| row.as_object().cloned())
                    .collect())
            })
            .collect()
    }
}

// ── Login ───────────────────────────────────────────────────────────────────

/// Finds `database` with `token`, checks it answers, and returns the
/// configuration to save. `account` picks one when the token reaches
/// several.
pub fn login(token: &str, account: Option<&str>, database: &str) -> Result<Config> {
    let api = Cloudflare::new(token);
    let account_id = match account {
        Some(a) => a.to_string(),
        None => {
            let accounts = api.accounts().context("list the token's accounts")?;
            match accounts.as_slice() {
                [] => bail!(
                    "the token can't see any account; give one with --account (or {ACCOUNT_ENV})"
                ),
                [(id, _)] => id.clone(),
                many => {
                    let list: Vec<String> =
                        many.iter().map(|(id, n)| format!("  {id}  {n}")).collect();
                    bail!(
                        "the token reaches several accounts; pick one with --account:\n{}",
                        list.join("\n")
                    );
                }
            }
        }
    };
    let database_id = api
        .find_database(&account_id, database)
        .context("look up the D1 database")?
        .ok_or_else(|| anyhow!("no D1 database called \"{database}\" in account {account_id}"))?;
    let config = Config {
        account_id,
        database_id,
        database_name: database.to_string(),
        api_token: token.to_string(),
    };
    config
        .remote()
        .batch(&[Stmt::new("SELECT 1 AS ok")])
        .context("query the database (does the token have D1 Edit permission?)")?;
    Ok(config)
}

/// Reads a secret from the terminal without echoing it, or a line from
/// piped input.
pub fn read_secret(prompt: &str) -> Result<String> {
    use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
    use crossterm::terminal;

    if !std::io::stdin().is_terminal() {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        return Ok(line.trim().to_string());
    }
    eprint!("{prompt}");
    std::io::stderr().flush()?;
    terminal::enable_raw_mode()?;
    let read = (|| -> Result<Option<String>> {
        let mut secret = String::new();
        loop {
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => match k.code {
                    KeyCode::Enter => return Ok(Some(secret)),
                    KeyCode::Esc => return Ok(None),
                    KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                        return Ok(None);
                    }
                    KeyCode::Backspace => {
                        secret.pop();
                    }
                    KeyCode::Char(c) => secret.push(c),
                    _ => {}
                },
                Event::Paste(text) => secret.push_str(&text),
                _ => {}
            }
        }
    })();
    terminal::disable_raw_mode()?;
    eprintln!();
    read?
        .map(|s| s.trim().to_string())
        .ok_or_else(|| anyhow!("cancelled"))
}

// ── Push and pull ───────────────────────────────────────────────────────────

/// Why a sync was refused. Callers add how to force it.
#[derive(Debug)]
pub enum Conflict {
    /// Another machine pushed since this one last synced.
    RemoteChanged { pushed_at: String },
    /// The local decks, collection or boxes changed since the last sync.
    LocalChanged,
}

impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Conflict::RemoteChanged { pushed_at } => write!(
                f,
                "the remote changed since this machine last synced (pushed {pushed_at}); pull first"
            ),
            Conflict::LocalChanged => write!(
                f,
                "the local decks, collection or boxes changed since the last sync; push them first"
            ),
        }
    }
}

impl std::error::Error for Conflict {}

/// What a push or pull moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub decks: usize,
    pub entries: usize,
    /// Printings in the collection.
    pub owned: usize,
    pub boxes: usize,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} decks ({} entries), {} owned printings and {} boxes",
            self.decks, self.entries, self.owned, self.boxes
        )
    }
}

impl Report {
    fn of(data: &SyncData) -> Self {
        Self {
            decks: data.decks.len(),
            entries: data.entries.len(),
            owned: data.collection.len(),
            boxes: data.boxes.len(),
        }
    }
}

/// What the remote holds about its last push.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteState {
    pub version: String,
    pub pushed_at: String,
    pub decks: usize,
    /// Printings in the collection; `None` when the last push came from a
    /// version of rift-shell that didn't sync the collection.
    pub owned: Option<usize>,
    /// Storage boxes; `None` when the last push came from a version that
    /// didn't sync them.
    pub boxes: Option<usize>,
}

const SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS decks (
        id          TEXT PRIMARY KEY,
        name        TEXT NOT NULL,
        description TEXT NOT NULL DEFAULT '',
        created_at  TEXT NOT NULL,
        updated_at  TEXT NOT NULL,
        champion    TEXT NOT NULL DEFAULT ''
    )",
    "CREATE TABLE IF NOT EXISTS deck_entries (
        deck_id    TEXT NOT NULL,
        card_code  TEXT NOT NULL,
        board      TEXT NOT NULL DEFAULT 'main',
        quantity   INTEGER NOT NULL DEFAULT 1,
        sort_order INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (deck_id, board, card_code)
    )",
    "CREATE TABLE IF NOT EXISTS collection (
        card_code TEXT PRIMARY KEY,
        quantity  INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS boxes (
        id         TEXT PRIMARY KEY,
        name       TEXT NOT NULL,
        deck_id    TEXT NOT NULL DEFAULT '',
        created_at TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS box_cards (
        box_id    TEXT NOT NULL,
        card_code TEXT NOT NULL,
        quantity  INTEGER NOT NULL,
        PRIMARY KEY (box_id, card_code)
    )",
    "CREATE TABLE IF NOT EXISTS sync_meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    )",
];

/// The remote's last push, or `None` if nothing has been pushed.
pub fn remote_state(remote: &mut dyn Remote) -> Result<Option<RemoteState>> {
    let tables = remote.batch(&[Stmt::new(
        "SELECT name FROM sqlite_master
         WHERE type = 'table' AND name IN ('sync_meta', 'collection', 'boxes')",
    )])?;
    let has = |name: &str| {
        tables.first().is_some_and(|t| {
            t.iter()
                .any(|r| r.get("name").and_then(Value::as_str) == Some(name))
        })
    };
    if !has("sync_meta") {
        return Ok(None);
    }
    let mut stmts = vec![
        Stmt::new("SELECT key, value FROM sync_meta"),
        Stmt::new("SELECT COUNT(*) AS n FROM decks"),
    ];
    // Tables a remote pushed by an older version lacks.
    let mut optional = |table: &str| {
        has(table).then(|| {
            stmts.push(Stmt::new(format!("SELECT COUNT(*) AS n FROM {table}")));
            stmts.len() - 1
        })
    };
    let (collection_at, boxes_at) = (optional("collection"), optional("boxes"));
    let rows = remote.batch(&stmts)?;
    let count = |i: usize| -> Result<usize> {
        Ok(rows[i]
            .first()
            .map(|r| int(r, "n"))
            .transpose()?
            .unwrap_or(0) as usize)
    };
    let meta = |key: &str| -> Option<String> {
        rows[0]
            .iter()
            .find(|r| r.get("key").and_then(Value::as_str) == Some(key))
            .and_then(|r| r.get("value").and_then(Value::as_str))
            .map(str::to_string)
    };
    let Some(version) = meta("version") else {
        return Ok(None);
    };
    Ok(Some(RemoteState {
        version,
        pushed_at: meta("pushed_at").unwrap_or_default(),
        decks: count(1)?,
        owned: collection_at.map(count).transpose()?,
        boxes: boxes_at.map(count).transpose()?,
    }))
}

/// Makes the remote a copy of the local decks, collection and boxes.
pub fn push(store: &SharedStore, remote: &mut dyn Remote, force: bool) -> Result<Report> {
    let (data, synced) = {
        let store = store.lock();
        (store.sync_data()?, store.get_session_value(VERSION_KEY)?)
    };
    if !force
        && let Some(state) = remote_state(remote)?
        && state.version != synced
    {
        return Err(Conflict::RemoteChanged {
            pushed_at: state.pushed_at,
        }
        .into());
    }

    let version = uuid::Uuid::new_v4().to_string();
    let pushed_at = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
    let mut stmts: Vec<Stmt> = SCHEMA.iter().map(|s| Stmt::new(*s)).collect();
    stmts.push(Stmt::new("DELETE FROM box_cards"));
    stmts.push(Stmt::new("DELETE FROM boxes"));
    stmts.push(Stmt::new("DELETE FROM collection"));
    stmts.push(Stmt::new("DELETE FROM deck_entries"));
    stmts.push(Stmt::new("DELETE FROM decks"));
    stmts.extend(inserts(
        "decks (id, name, description, created_at, updated_at, champion)",
        data.decks.iter().map(|d| {
            vec![
                d.id.clone(),
                d.name.clone(),
                d.description.clone(),
                d.created_at.clone(),
                d.updated_at.clone(),
                d.champion.clone(),
            ]
        }),
    ));
    stmts.extend(inserts(
        "deck_entries (deck_id, card_code, board, quantity, sort_order)",
        data.entries.iter().map(|e| {
            vec![
                e.deck_id.clone(),
                e.card_code.clone(),
                e.board.clone(),
                e.quantity.to_string(),
                e.sort_order.to_string(),
            ]
        }),
    ));
    stmts.extend(inserts(
        "collection (card_code, quantity)",
        data.collection
            .iter()
            .map(|o| vec![o.card_code.clone(), o.quantity.to_string()]),
    ));
    stmts.extend(inserts(
        "boxes (id, name, deck_id, created_at)",
        data.boxes.iter().map(|b| {
            vec![
                b.id.clone(),
                b.name.clone(),
                b.deck_id.clone(),
                b.created_at.clone(),
            ]
        }),
    ));
    stmts.extend(inserts(
        "box_cards (box_id, card_code, quantity)",
        data.box_cards.iter().map(|c| {
            vec![
                c.box_id.clone(),
                c.card_code.clone(),
                c.quantity.to_string(),
            ]
        }),
    ));
    stmts.push(Stmt {
        sql:
            "INSERT OR REPLACE INTO sync_meta (key, value) VALUES ('version', ?), ('pushed_at', ?)"
                .into(),
        params: vec![version.clone(), pushed_at],
    });
    remote
        .batch(&stmts)
        .context("push the decks, collection and boxes")?;

    let store = store.lock();
    store.set_session_value(VERSION_KEY, &version)?;
    store.set_session_value(FINGERPRINT_KEY, &data.fingerprint())?;
    Ok(Report::of(&data))
}

/// Makes the local decks, collection and boxes a copy of the remote, after
/// backing up the local database to `backup` (if given). A remote pushed
/// before the collection or boxes were synced has none, so the local ones
/// are emptied.
pub fn pull(
    store: &SharedStore,
    remote: &mut dyn Remote,
    force: bool,
    backup: Option<&Path>,
) -> Result<Report> {
    let state = remote_state(remote)?.ok_or_else(|| anyhow!("nothing has been pushed yet"))?;
    if !force {
        let store = store.lock();
        let data = store.sync_data()?;
        let synced = store.get_session_value(FINGERPRINT_KEY)?;
        let unchanged = if synced.is_empty() {
            data.is_empty()
        } else {
            data.fingerprint() == synced
        };
        if !unchanged {
            return Err(Conflict::LocalChanged.into());
        }
    }

    let mut stmts = vec![
        Stmt::new(
            "SELECT id, name, description, created_at, updated_at, champion
             FROM decks ORDER BY id",
        ),
        Stmt::new(
            "SELECT deck_id, card_code, board, quantity, sort_order FROM deck_entries
             ORDER BY deck_id, board, sort_order, card_code",
        ),
    ];
    let collection_at = state.owned.is_some().then(|| {
        stmts.push(Stmt::new(
            "SELECT card_code, quantity FROM collection ORDER BY card_code",
        ));
        stmts.len() - 1
    });
    let boxes_at = state.boxes.is_some().then(|| {
        stmts.push(Stmt::new(
            "SELECT id, name, deck_id, created_at FROM boxes ORDER BY id",
        ));
        stmts.push(Stmt::new(
            "SELECT box_id, card_code, quantity FROM box_cards ORDER BY box_id, card_code",
        ));
        stmts.len() - 2
    });
    let rows = remote
        .batch(&stmts)
        .context("pull the decks, collection and boxes")?;
    let rows_at = |i: Option<usize>| i.map_or(&[][..], |i| rows[i].as_slice());
    let decks = rows[0]
        .iter()
        .map(|r| {
            Ok(DeckRow {
                id: text(r, "id")?,
                name: text(r, "name")?,
                description: text(r, "description")?,
                created_at: text(r, "created_at")?,
                updated_at: text(r, "updated_at")?,
                champion: text(r, "champion")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let entries = rows[1]
        .iter()
        .map(|r| {
            Ok(EntryRow {
                deck_id: text(r, "deck_id")?,
                card_code: text(r, "card_code")?,
                board: text(r, "board")?,
                quantity: int(r, "quantity")?,
                sort_order: int(r, "sort_order")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let collection = rows_at(collection_at)
        .iter()
        .map(|r| {
            Ok(OwnedRow {
                card_code: text(r, "card_code")?,
                quantity: int(r, "quantity")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let boxes = rows_at(boxes_at)
        .iter()
        .map(|r| {
            Ok(BoxRow {
                id: text(r, "id")?,
                name: text(r, "name")?,
                deck_id: text(r, "deck_id")?,
                created_at: text(r, "created_at")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let box_cards = rows_at(boxes_at.map(|i| i + 1))
        .iter()
        .map(|r| {
            Ok(BoxCardRow {
                box_id: text(r, "box_id")?,
                card_code: text(r, "card_code")?,
                quantity: int(r, "quantity")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let data = SyncData {
        decks,
        entries,
        collection,
        boxes,
        box_cards,
    };

    let mut store = store.lock();
    if let Some(path) = backup {
        store.backup_to(path)?;
    }
    store.replace_sync_data(&data)?;
    store.set_session_value(VERSION_KEY, &state.version)?;
    store.set_session_value(FINGERPRINT_KEY, &data.fingerprint())?;
    Ok(Report::of(&data))
}

/// Whether the local decks, collection or boxes changed since the last sync;
/// `None` if this machine never synced.
pub fn local_changed(store: &SharedStore) -> Result<Option<bool>> {
    let store = store.lock();
    let synced = store.get_session_value(FINGERPRINT_KEY)?;
    if synced.is_empty() {
        return Ok(None);
    }
    Ok(Some(store.sync_data()?.fingerprint() != synced))
}

/// The remote version this machine last synced with ("" if none).
pub fn synced_version(store: &SharedStore) -> Result<String> {
    store.lock().get_session_value(VERSION_KEY)
}

/// The default backup path, in the data directory.
pub fn backup_path() -> Option<PathBuf> {
    store::data_dir().ok().map(|d| d.join(BACKUP_FILE))
}

/// Multi-row INSERTs of `rows` into `table`, within D1's parameter limit.
fn inserts(table: &str, rows: impl Iterator<Item = Vec<String>>) -> Vec<Stmt> {
    let rows: Vec<Vec<String>> = rows.collect();
    let Some(width) = rows.first().map(Vec::len) else {
        return Vec::new();
    };
    let tuple = format!("({})", vec!["?"; width].join(", "));
    rows.chunks(MAX_PARAMS / width)
        .map(|chunk| Stmt {
            sql: format!(
                "INSERT INTO {table} VALUES {}",
                vec![tuple.as_str(); chunk.len()].join(", ")
            ),
            params: chunk.concat(),
        })
        .collect()
}

fn text(row: &Row, col: &str) -> Result<String> {
    match row.get(col) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Null) | None => Ok(String::new()),
        Some(v) => Ok(v.to_string()),
    }
}

fn int(row: &Row, col: &str) -> Result<i64> {
    match row.get(col) {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .ok_or_else(|| anyhow!("{col} is not a whole number: {n}")),
        Some(Value::String(s)) => s.parse().map_err(|_| anyhow!("{col} is not a number: {s}")),
        other => bail!("{col} is missing or not a number: {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Deck, DeckEntry};
    use crate::store::Store;
    use rusqlite::Connection;

    /// A remote that is a local SQLite database, binding every parameter
    /// as text the way D1's REST API does.
    struct Fake {
        conn: Connection,
        calls: usize,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                conn: Connection::open_in_memory().unwrap(),
                calls: 0,
            }
        }
    }

    impl Remote for Fake {
        fn batch(&mut self, stmts: &[Stmt]) -> Result<Vec<Vec<Row>>> {
            self.calls += 1;
            let tx = self.conn.transaction()?;
            let mut out = Vec::new();
            for s in stmts {
                let mut stmt = tx.prepare(&s.sql)?;
                let names: Vec<String> = stmt.column_names().map(str::to_string).collect();
                let mut rows = stmt.query(rusqlite::params_from_iter(s.params.iter()))?;
                let mut result = Vec::new();
                while let Some(r) = rows.next()? {
                    let mut row = Row::new();
                    for (i, n) in names.iter().enumerate() {
                        let v = match r.get_ref(i)? {
                            rusqlite::types::ValueRef::Null => Value::Null,
                            rusqlite::types::ValueRef::Integer(i) => json!(i),
                            rusqlite::types::ValueRef::Real(f) => json!(f),
                            rusqlite::types::ValueRef::Text(t) => {
                                json!(String::from_utf8_lossy(t))
                            }
                            rusqlite::types::ValueRef::Blob(_) => Value::Null,
                        };
                        row.insert(n.clone(), v);
                    }
                    result.push(row);
                }
                out.push(result);
            }
            tx.commit()?;
            Ok(out)
        }
    }

    fn store() -> SharedStore {
        SharedStore::new(Store::open_in_memory().unwrap())
    }

    fn deck(store: &SharedStore, name: &str, cards: &[(&str, i32)]) -> Deck {
        let mut d = Deck {
            name: name.into(),
            entries: cards
                .iter()
                .map(|(c, q)| DeckEntry {
                    card_code: c.to_string(),
                    quantity: *q,
                })
                .collect(),
            sideboard: vec![DeckEntry {
                card_code: "OGN-004/298".into(),
                quantity: 2,
            }],
            ..Default::default()
        };
        store.lock().save_deck(&mut d).unwrap();
        d
    }

    #[test]
    fn push_then_pull_copies_every_deck() {
        let a = store();
        let jinx = deck(&a, "Jinx", &[("OGN-030/298", 3), ("OGN-007/298", 6)]);
        let many: Vec<(String, i32)> = (0..45).map(|i| (format!("X-{i:03}"), 1)).collect();
        let many: Vec<(&str, i32)> = many.iter().map(|(c, q)| (c.as_str(), *q)).collect();
        deck(&a, "Big", &many);
        a.lock().set_owned("OGN-030/298", 2).unwrap();
        a.lock().set_owned("OGN-007/298", 12).unwrap();
        let jinx_box = {
            let mut store = a.lock();
            let b = store.create_box("Jinx box").unwrap();
            store.link_box(&b.id, &jinx.id).unwrap();
            store.set_boxed(&b.id, "OGN-007/298", 5).unwrap();
            store.create_box("Empty").unwrap();
            b
        };

        let mut remote = Fake::new();
        assert_eq!(remote_state(&mut remote).unwrap(), None);
        let pushed = push(&a, &mut remote, false).unwrap();
        assert_eq!(pushed.decks, 2);
        assert_eq!(pushed.entries, 2 + 1 + 45 + 1);
        assert_eq!((pushed.owned, pushed.boxes), (2, 2));

        let b = store();
        let pulled = pull(&b, &mut remote, false, None).unwrap();
        assert_eq!(pulled, pushed);
        assert_eq!(b.lock().sync_data().unwrap(), a.lock().sync_data().unwrap());
        let state = remote_state(&mut remote).unwrap().unwrap();
        assert_eq!(
            (state.decks, state.owned, state.boxes),
            (2, Some(2), Some(2))
        );
        assert_eq!(b.lock().get_collection().unwrap()["OGN-007/298"], 12);
        let boxes = b.lock().list_boxes().unwrap();
        let pulled_box = boxes.iter().find(|x| x.id == jinx_box.id).unwrap();
        assert_eq!(pulled_box.deck_id, jinx.id);
        assert_eq!(pulled_box.count("OGN-007/298"), 5);
    }

    #[test]
    fn collection_changes_are_local_changes() {
        let (a, b) = (store(), store());
        let mut remote = Fake::new();
        deck(&a, "A", &[("OGN-001/298", 1)]);
        push(&a, &mut remote, false).unwrap();
        pull(&b, &mut remote, false, None).unwrap();

        // Owning a card is a change a pull would lose.
        b.lock().set_owned("OGN-001/298", 3).unwrap();
        assert_eq!(local_changed(&b).unwrap(), Some(true));
        assert!(matches!(
            pull(&b, &mut remote, false, None)
                .unwrap_err()
                .downcast_ref::<Conflict>(),
            Some(Conflict::LocalChanged)
        ));
        push(&b, &mut remote, false).unwrap();
        pull(&a, &mut remote, false, None).unwrap();
        assert_eq!(a.lock().get_collection().unwrap()["OGN-001/298"], 3);

        // A machine with only a collection, never synced, can't pull over it.
        let c = store();
        c.lock().set_owned("OGN-002/298", 1).unwrap();
        assert!(pull(&c, &mut remote, false, None).is_err());

        // Nor over boxes, or what's in them.
        let b_box = b.lock().create_box("Binder").unwrap();
        assert_eq!(local_changed(&b).unwrap(), Some(true));
        push(&b, &mut remote, false).unwrap();
        b.lock().set_boxed(&b_box.id, "OGN-001/298", 1).unwrap();
        assert!(pull(&b, &mut remote, false, None).is_err());
    }

    #[test]
    fn decks_alone_fingerprint_as_before() {
        // Machines that synced before the collection did must not see
        // their decks as changed.
        let a = store();
        deck(&a, "A", &[("OGN-001/298", 1)]);
        let data = a.lock().sync_data().unwrap();
        assert!(data.collection.is_empty());
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed = |s: &str| {
            for b in s.bytes().chain([0xff]) {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        };
        for d in &data.decks {
            for s in [&d.id, &d.name, &d.description, &d.champion] {
                feed(s);
            }
        }
        for e in &data.entries {
            for s in [&e.deck_id, &e.card_code, &e.board] {
                feed(s);
            }
            feed(&e.quantity.to_string());
            feed(&e.sort_order.to_string());
        }
        assert_eq!(data.fingerprint(), format!("{h:016x}"));
    }

    #[test]
    fn pulls_a_remote_pushed_without_a_collection() {
        let a = store();
        let mut remote = Fake::new();
        deck(&a, "A", &[("OGN-001/298", 1)]);
        push(&a, &mut remote, false).unwrap();
        // As an older rift-shell left it: no collection or box tables.
        remote
            .conn
            .execute_batch("DROP TABLE collection; DROP TABLE boxes; DROP TABLE box_cards")
            .unwrap();
        let state = remote_state(&mut remote).unwrap().unwrap();
        assert_eq!((state.owned, state.boxes), (None, None));

        let b = store();
        let pulled = pull(&b, &mut remote, false, None).unwrap();
        assert_eq!((pulled.decks, pulled.owned, pulled.boxes), (1, 0, 0));
        // Pushing again brings the tables back.
        b.lock().set_owned("OGN-001/298", 1).unwrap();
        b.lock().create_box("Binder").unwrap();
        push(&b, &mut remote, false).unwrap();
        let state = remote_state(&mut remote).unwrap().unwrap();
        assert_eq!((state.owned, state.boxes), (Some(1), Some(1)));
    }

    #[test]
    fn pull_refuses_an_empty_remote() {
        let a = store();
        deck(&a, "Mine", &[("OGN-001/298", 1)]);
        let err = pull(&a, &mut Fake::new(), true, None).unwrap_err();
        assert!(err.to_string().contains("nothing has been pushed"));
        assert_eq!(a.lock().sync_data().unwrap().decks.len(), 1);
    }

    #[test]
    fn push_refuses_to_overwrite_another_machines_push() {
        let (a, b) = (store(), store());
        let mut remote = Fake::new();
        deck(&a, "A", &[("OGN-001/298", 1)]);
        push(&a, &mut remote, false).unwrap();
        pull(&b, &mut remote, false, None).unwrap();

        // B pushes a change; A, behind, can't push over it.
        deck(&b, "B", &[("OGN-002/298", 1)]);
        push(&b, &mut remote, false).unwrap();
        let err = push(&a, &mut remote, false).unwrap_err();
        assert!(matches!(
            err.downcast_ref::<Conflict>(),
            Some(Conflict::RemoteChanged { .. })
        ));
        // Once A pulls, it's current again.
        pull(&a, &mut remote, false, None).unwrap();
        assert_eq!(a.lock().sync_data().unwrap().decks.len(), 2);
        push(&a, &mut remote, false).unwrap();
        // Forcing overwrites regardless.
        push(&b, &mut remote, true).unwrap();
    }

    #[test]
    fn pull_refuses_to_overwrite_local_changes() {
        let (a, b) = (store(), store());
        let mut remote = Fake::new();
        deck(&a, "A", &[("OGN-001/298", 1)]);
        push(&a, &mut remote, false).unwrap();

        // B has decks it never synced.
        deck(&b, "Local", &[("OGN-003/298", 1)]);
        let err = pull(&b, &mut remote, false, None).unwrap_err();
        assert!(matches!(
            err.downcast_ref::<Conflict>(),
            Some(Conflict::LocalChanged)
        ));
        pull(&b, &mut remote, true, None).unwrap();
        assert_eq!(b.lock().sync_data().unwrap().decks[0].name, "A");

        // Saving without changing anything isn't a change.
        let mut d = b.lock().list_decks().unwrap().remove(0);
        b.lock().save_deck(&mut d).unwrap();
        assert_eq!(local_changed(&b).unwrap(), Some(false));
        pull(&b, &mut remote, false, None).unwrap();

        // Editing is.
        d.name = "Renamed".into();
        b.lock().save_deck(&mut d).unwrap();
        assert_eq!(local_changed(&b).unwrap(), Some(true));
        assert!(pull(&b, &mut remote, false, None).is_err());
    }

    #[test]
    fn pull_backs_up_first() {
        let dir = std::env::temp_dir().join(format!("rift-sync-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = SharedStore::new(Store::open(dir.join("a.db")).unwrap());
        let mut remote = Fake::new();
        deck(&a, "A", &[("OGN-001/298", 1)]);
        push(&a, &mut remote, false).unwrap();
        let backup = dir.join("backup.db");
        pull(&a, &mut remote, false, Some(&backup)).unwrap();
        pull(&a, &mut remote, false, Some(&backup)).unwrap();
        let restored = Store::open(&backup).unwrap();
        assert_eq!(restored.sync_data().unwrap().decks.len(), 1);
        // Close both databases first: Windows won't delete open files.
        drop((restored, a));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn inserts_stay_within_the_parameter_limit() {
        let rows = (0..45).map(|i| vec![i.to_string(); 6]);
        let stmts = inserts("t (a, b, c, d, e, f)", rows);
        assert_eq!(stmts.len(), 3);
        assert!(stmts.iter().all(|s| s.params.len() <= MAX_PARAMS));
        assert_eq!(stmts.iter().map(|s| s.params.len()).sum::<usize>(), 45 * 6);
    }
}
