use std::collections::VecDeque;
use std::io::stdout;
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind};
use crossterm::execute;
use ratatui::DefaultTerminal;

use rift_shell::models::{CARDS_PATH, Snapshot};
use rift_shell::store::{self, SharedStore, Store};
use rift_shell::sync::{self, Config};
use rift_shell::ui::{App, Cmd, Key, Msg};
use rift_shell::{gallery, prices};

/// `rift-shell update-cards`: fetches the card data and writes it to
/// `path`, unless it looks broken next to what's there already.
fn update_cards(path: &Path) -> ! {
    let result = (|| -> anyhow::Result<(Snapshot, Vec<String>)> {
        eprintln!("Fetching card data from Riot's card gallery…");
        let mut snapshot = gallery::fetch_snapshot(&mut gallery::Http::default())?;
        let mut kept = Vec::new();
        if path.exists() {
            let old = Snapshot::load(path)?;
            let sets: Vec<String> = old.sets.iter().map(|s| s.id.clone()).collect();
            gallery::check_refresh(&snapshot, old.cards.len(), &sets)?;
            kept = gallery::carry_forward(&mut snapshot, &old);
        }
        snapshot.save(path)?;
        Ok((snapshot, kept))
    })();
    match result {
        Ok((s, kept)) => {
            if !kept.is_empty() {
                eprintln!(
                    "Kept {} cards the gallery no longer lists: {}",
                    kept.len(),
                    kept.join(", ")
                );
            }
            eprintln!(
                "Saved {} printings across {} sets to {}",
                s.total,
                s.sets.len(),
                path.display()
            );
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("update-cards failed: {e:#}");
            std::process::exit(1);
        }
    }
}

/// `rift-shell update-prices`: records today's card prices in the
/// database. Run daily (e.g. from cron) to follow them over time.
fn update_prices() -> ! {
    let result = (|| {
        let store = SharedStore::new(Store::new()?);
        eprintln!("Fetching card prices from {}…", prices::SOURCE_PAGE);
        prices::update(&store, &mut gallery::Http::default())
    })();
    match result {
        Ok(u) => {
            eprintln!(
                "Saved prices of {} of {} printings for {}",
                u.priced, u.cards, u.date
            );
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("update-prices failed: {e:#}");
            std::process::exit(1);
        }
    }
}

/// `rift-shell backfill-prices`: fills in past prices from tcgcsv's daily
/// archives, weekly unless told otherwise.
fn backfill_prices(args: &[&str]) -> ! {
    use prices::backfill::{self, Day, Plan};
    let result = (|| -> anyhow::Result<backfill::Report> {
        let mut plan = Plan::weekly();
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            let mut value = |name: &str| {
                it.next()
                    .copied()
                    .ok_or_else(|| anyhow::anyhow!("{name} needs a value"))
            };
            match *arg {
                "--daily" => plan.every = 1,
                "--every" => {
                    plan.every = value("--every")?
                        .parse()
                        .ok()
                        .filter(|&n| n >= 1)
                        .ok_or_else(|| anyhow::anyhow!("--every needs a number of days"))?;
                }
                "--from" => {
                    let v = value("--from")?;
                    plan.from = chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d").map_err(|_| {
                        anyhow::anyhow!("--from needs a date like 2025-11-01, not {v}")
                    })?;
                }
                other => anyhow::bail!("unknown option {other}"),
            }
        }
        let days = plan.days();
        if days.is_empty() {
            anyhow::bail!("no days between {} and {}", plan.from, plan.to);
        }
        eprintln!(
            "Filling in prices for {} days from {} to {} (about {} MB to download, less for days already recorded)…",
            days.len(),
            days[0],
            days[days.len() - 1],
            days.len() * 4
        );
        let store = SharedStore::new(Store::new()?);
        let mut http = gallery::Http::with_timeout(Duration::from_secs(180));
        let total = days.len();
        backfill::backfill(
            &store,
            &mut gallery::Http::default(),
            &mut http,
            &plan,
            &mut |i, date, day| {
                let what = match day {
                    Day::Saved(n) => format!("{n} prices"),
                    Day::Had => "already recorded".into(),
                    Day::Missing => "no archive".into(),
                    Day::Empty => "no Riftbound prices yet".into(),
                };
                eprintln!("[{}/{total}] {date}: {what}", i + 1);
            },
        )
    })();
    match result {
        Ok(r) => {
            eprintln!(
                "Saved {} prices over {} days ({} already recorded, {} without prices)",
                r.prices,
                r.saved,
                r.had,
                r.missing + r.empty
            );
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("backfill-prices failed: {e:#}");
            eprintln!("Days saved so far are kept; run it again to carry on.");
            std::process::exit(1);
        }
    }
}

/// How long quitting waits for in-flight background work (e.g. a deck save).
const QUIT_GRACE: Duration = Duration::from_secs(2);

const USAGE: &str = "\
usage: rift-shell                     open the deck builder
       rift-shell update-cards [file] fetch the card data from Riot's card
                                      gallery into file (default data/cards.json)
       rift-shell update-prices       record today's card prices (TCGplayer
                                      market, via tcgcsv.com)
       rift-shell backfill-prices [--daily | --every N] [--from YYYY-MM-DD]
                                      fill in past prices from tcgcsv's daily
                                      archives (default: weekly, back to
                                      2025-10-01)
       rift-shell sync login [--account ID] [--database NAME]
                                      connect to a Cloudflare D1 database
                                      (default name: rift-shell)
       rift-shell sync push [--force] copy the local decks to the database
       rift-shell sync pull [--force] copy the database's decks here
       rift-shell sync status         show what's connected and in sync
       rift-shell sync logout         forget the database and the API token
       rift-shell mcp                 serve the cards, decks and collection to
                                      AI tools over MCP (stdio)";

/// `rift-shell sync …`.
fn sync_cli(args: &[&str]) -> ! {
    let result = match args {
        ["login", rest @ ..] => sync_login(rest),
        ["logout"] => Config::remove().map(|had| {
            eprintln!(
                "{}",
                if had {
                    "Logged out; the API token is forgotten"
                } else {
                    "Not logged in"
                }
            );
        }),
        ["push"] => sync_transfer(true, false),
        ["push", "--force" | "-f"] => sync_transfer(true, true),
        ["pull"] => sync_transfer(false, false),
        ["pull", "--force" | "-f"] => sync_transfer(false, true),
        ["status"] => sync_status(),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    match result {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            let hint = if e.downcast_ref::<sync::Conflict>().is_some() {
                " (or --force to overwrite)"
            } else {
                ""
            };
            eprintln!("sync failed: {e:#}{hint}");
            std::process::exit(1);
        }
    }
}

fn sync_login(args: &[&str]) -> anyhow::Result<()> {
    let mut account = std::env::var(sync::ACCOUNT_ENV)
        .ok()
        .filter(|a| !a.is_empty());
    let mut database = sync::DEFAULT_DATABASE.to_string();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .map(|v| v.to_string())
                .ok_or_else(|| anyhow::anyhow!("{name} needs a value"))
        };
        match *arg {
            "--account" => account = Some(value("--account")?),
            "--database" => database = value("--database")?,
            other => anyhow::bail!("unknown option {other}"),
        }
    }
    let (token, from_env) = match std::env::var(sync::TOKEN_ENV) {
        Ok(t) if !t.trim().is_empty() => (t.trim().to_string(), true),
        _ => {
            eprintln!(
                "Create an API token at https://dash.cloudflare.com/profile/api-tokens\n\
                 with the Account › D1 › Edit permission."
            );
            (sync::read_secret("API token: ")?, false)
        }
    };
    if token.is_empty() {
        anyhow::bail!("no API token given");
    }
    eprintln!("Looking for the D1 database \"{database}\"…");
    let mut config = sync::login(&token, account.as_deref(), &database)?;
    if from_env {
        // Keep reading it from the environment rather than saving it.
        config.api_token.clear();
    }
    let path = config.save()?;
    eprintln!(
        "Connected to \"{}\" ({}) in account {}",
        config.database_name, config.database_id, config.account_id
    );
    if from_env {
        eprintln!(
            "Saved to {}; the token stays in {}",
            path.display(),
            sync::TOKEN_ENV
        );
    } else {
        eprintln!("Saved to {} (readable only by you)", path.display());
    }
    Ok(())
}

fn sync_transfer(push: bool, force: bool) -> anyhow::Result<()> {
    let config = Config::require()?;
    let store = SharedStore::new(Store::new()?);
    let mut remote = config.remote();
    if push {
        let r = sync::push(&store, &mut remote, force)?;
        eprintln!("Pushed {r} to \"{}\"", config.database_name);
    } else {
        let backup = sync::backup_path();
        let r = sync::pull(&store, &mut remote, force, backup.as_deref())?;
        eprintln!("Pulled {r} from \"{}\"", config.database_name);
        if let Some(b) = backup {
            eprintln!("The previous database is backed up at {}", b.display());
        }
    }
    Ok(())
}

fn sync_status() -> anyhow::Result<()> {
    let Some(config) = Config::load()? else {
        println!("Not logged in: run `rift-shell sync login`");
        return Ok(());
    };
    println!(
        "Database: \"{}\" ({}) in account {}",
        config.database_name, config.database_id, config.account_id
    );
    let store = SharedStore::new(Store::new()?);
    let local = store.lock().sync_data()?;
    let synced = sync::synced_version(&store)?;
    let changed = sync::local_changed(&store)?;
    match sync::remote_state(&mut config.remote())? {
        None => println!("Remote:   nothing pushed yet"),
        Some(r) => {
            let behind = if synced.is_empty() {
                "never synced here"
            } else if r.version == synced {
                "up to date"
            } else {
                "another machine pushed since; pull to catch up"
            };
            let owned = match r.owned {
                Some(n) => format!("{n} owned printings"),
                None => "no collection".to_string(),
            };
            let boxes = r
                .boxes
                .map_or("no boxes".to_string(), |n| format!("{n} boxes"));
            println!(
                "Remote:   {} decks, {owned}, {boxes}, pushed {} ({behind})",
                r.decks, r.pushed_at
            );
        }
    }
    let state = match changed {
        None => "never synced",
        Some(true) => "changed since the last sync",
        Some(false) => "unchanged since the last sync",
    };
    println!(
        "Local:    {} decks, {} owned printings, {} boxes, {state}",
        local.decks.len(),
        local.collection.len(),
        local.boxes.len()
    );
    Ok(())
}

/// `rift-shell mcp`: serves MCP on stdin and stdout until the client
/// closes it.
fn mcp() -> ! {
    let result = Store::new().and_then(rift_shell::mcp::serve);
    if let Err(e) = result {
        eprintln!("mcp: {e:#}");
        std::process::exit(1);
    }
    std::process::exit(0);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => {}
        ["update-cards"] => update_cards(Path::new(CARDS_PATH)),
        ["update-cards", file] => update_cards(Path::new(file)),
        ["update-prices"] => update_prices(),
        ["backfill-prices", rest @ ..] => backfill_prices(rest),
        ["sync", rest @ ..] => sync_cli(rest),
        ["mcp"] => mcp(),
        ["-h" | "--help" | "help"] => {
            println!("{USAGE}");
            return;
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
    let store = match Store::new() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("failed to initialize store: {e:#}");
            std::process::exit(1);
        }
    };
    let image_dir = store::data_dir().ok().map(|d| d.join("images"));
    let mut app = App::new(SharedStore::new(store), image_dir);

    let mut terminal = ratatui::init();
    // Before any events are read: the terminal answers on stdin.
    rift_shell::ui::init_graphics();
    let _ = execute!(stdout(), EnableBracketedPaste);
    let result = run(&mut terminal, &mut app);
    let _ = execute!(stdout(), DisableBracketedPaste);
    ratatui::restore();

    if let Err(e) = result {
        eprintln!("application error: {e:#}");
        std::process::exit(1);
    }
}

#[allow(clippy::large_enum_variant)] // short-lived; moved once per event
enum LoopEvent {
    Terminal(Event),
    Msg(Msg),
    InputError(std::io::Error),
}

/// Executes commands: immediate messages are queued for processing right
/// after the current update; tasks run on background threads.
struct Runtime {
    tx: Sender<LoopEvent>,
    queue: VecDeque<Msg>,
    tasks: Vec<JoinHandle<()>>,
    quit: bool,
}

impl Runtime {
    fn run(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::None => {}
            Cmd::Msg(msg) => self.queue.push_back(msg),
            Cmd::Task(task) => {
                let tx = self.tx.clone();
                self.tasks.retain(|t| !t.is_finished());
                self.tasks.push(thread::spawn(move || {
                    if let Some(msg) = task() {
                        let _ = tx.send(LoopEvent::Msg(msg));
                    }
                }));
            }
            Cmd::Batch(cmds) => cmds.into_iter().for_each(|c| self.run(c)),
            Cmd::Quit => self.quit = true,
        }
    }

    /// Processes queued messages (and any messages they produce).
    fn drain(&mut self, app: &mut App) {
        while let Some(msg) = self.queue.pop_front() {
            let cmd = app.update(msg);
            self.run(cmd);
        }
    }

    /// Gives in-flight tasks a moment to finish so a just-made change is
    /// saved before the process exits.
    fn wait_for_tasks(&mut self) {
        let deadline = Instant::now() + QUIT_GRACE;
        while self.tasks.iter().any(|t| !t.is_finished()) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn run(terminal: &mut DefaultTerminal, app: &mut App) -> Result<()> {
    let (tx, rx) = mpsc::channel();

    let input_tx = tx.clone();
    thread::spawn(move || {
        loop {
            match event::read() {
                Ok(ev) => {
                    if input_tx.send(LoopEvent::Terminal(ev)).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = input_tx.send(LoopEvent::InputError(e));
                    break;
                }
            }
        }
    });

    let mut rt = Runtime {
        tx,
        queue: VecDeque::new(),
        tasks: Vec::new(),
        quit: false,
    };

    let size = terminal.size()?;
    app.resize(size.width, size.height);
    let init = app.init();
    rt.run(init);
    rt.drain(app);

    while !rt.quit {
        terminal.draw(|frame| app.render(frame))?;

        let cmd = match rx.recv()? {
            LoopEvent::Terminal(Event::Key(k)) if k.kind != KeyEventKind::Release => {
                app.handle_key(&Key::from_event(&k))
            }
            LoopEvent::Terminal(Event::Paste(text)) => app.handle_key(&Key::paste(text)),
            LoopEvent::Terminal(Event::Resize(w, h)) => {
                app.resize(w, h);
                Cmd::None
            }
            LoopEvent::Terminal(_) => Cmd::None,
            LoopEvent::Msg(msg) => app.update(msg),
            LoopEvent::InputError(e) => return Err(e.into()),
        };
        rt.run(cmd);
        rt.drain(app);
    }

    rt.wait_for_tasks();
    Ok(())
}
