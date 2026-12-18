//! Drives the whole TUI headlessly: real key presses in, rendered screens
//! out. Background tasks run inline so every step settles deterministically.
//!
//! Run with `--nocapture` to see the rendered screens.

use std::collections::VecDeque;
use std::path::PathBuf;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use rift_shell::models::{CARDS_PATH, Catalog};
use rift_shell::store::{SharedStore, Store};
use rift_shell::ui::{App, Cmd, Key, Msg, View};

const W: u16 = 150;
const H: u16 = 48;

struct Driver {
    app: App,
    queue: VecDeque<Msg>,
    quit: bool,
    w: u16,
    h: u16,
}

impl Driver {
    fn new(db: &PathBuf) -> Self {
        Self::with_images(db, None)
    }

    fn with_images(db: &PathBuf, image_dir: Option<PathBuf>) -> Self {
        let store = SharedStore::new(Store::open(db).unwrap());
        let mut app = App::new(store, image_dir);
        app.resize(W, H);
        let mut d = Driver {
            app,
            queue: VecDeque::new(),
            quit: false,
            w: W,
            h: H,
        };
        let init = d.app.init();
        d.run(init);
        d.settle();
        d
    }

    fn run(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::None => {}
            Cmd::Msg(m) => self.queue.push_back(m),
            Cmd::Task(task) => {
                if let Some(m) = task() {
                    self.queue.push_back(m);
                }
            }
            Cmd::Batch(cmds) => cmds.into_iter().for_each(|c| self.run(c)),
            Cmd::Quit => self.quit = true,
        }
    }

    fn settle(&mut self) {
        while let Some(m) = self.queue.pop_front() {
            let cmd = self.app.update(m);
            self.run(cmd);
        }
    }

    fn key(&mut self, name: &str) -> &mut Self {
        let cmd = self.app.handle_key(&Key::named(name));
        self.run(cmd);
        self.settle();
        self
    }

    /// Types text one key at a time (spaces included).
    fn typed(&mut self, text: &str) -> &mut Self {
        for c in text.chars() {
            self.key(&c.to_string());
        }
        self
    }

    /// Runs an ex command.
    fn ex(&mut self, cmd: &str) -> &mut Self {
        self.key(":").typed(cmd).key("enter")
    }

    /// Resizes the app and the screen it's drawn on.
    fn resize(&mut self, w: u16, h: u16) {
        self.app.resize(w, h);
        (self.w, self.h) = (w, h);
    }

    fn buffer(&mut self) -> ratatui::buffer::Buffer {
        let mut terminal = Terminal::new(TestBackend::new(self.w, self.h)).unwrap();
        terminal.draw(|f| self.app.render(f)).unwrap();
        terminal.backend().buffer().clone()
    }

    fn screen(&mut self) -> String {
        let buf = self.buffer();
        (0..self.h)
            .map(|y| {
                let mut line = String::new();
                let mut x = 0;
                while x < self.w {
                    let s = buf[(x, y)].symbol();
                    line.push_str(s);
                    // Skip the cell a wide glyph covers.
                    x += unicode_width::UnicodeWidthStr::width(s).max(1) as u16;
                }
                line.trim_end().to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The statusline row.
    fn status(&mut self) -> String {
        self.screen()
            .lines()
            .nth(self.h as usize - 2)
            .unwrap_or_default()
            .to_string()
    }

    /// The command line row.
    fn cmdline(&mut self) -> String {
        self.screen()
            .lines()
            .nth(self.h as usize - 1)
            .unwrap_or_default()
            .to_string()
    }

    fn show(&mut self, title: &str) -> String {
        let s = self.screen();
        println!("──── {title} ────\n{s}\n");
        s
    }

    fn total(&self) -> i32 {
        self.app.active_deck().map_or(0, |d| d.total_cards())
    }
}

fn temp_db() -> PathBuf {
    std::env::temp_dir().join(format!("rift-shell-test-{}.db", uuid::Uuid::new_v4()))
}

/// A database with every card imported.
fn imported_db() -> PathBuf {
    let db = temp_db();
    Store::open(&db)
        .unwrap()
        .import_cards_from_json(CARDS_PATH)
        .unwrap();
    db
}

/// The file name `code`'s art is cached under: the last segment of its
/// image URL.
fn art_file(code: &str) -> String {
    let catalog = Catalog::load(CARDS_PATH).unwrap();
    let card = catalog.by_code(code).unwrap();
    let path = card.image.url.split('?').next().unwrap();
    path.rsplit('/').next().unwrap().to_string()
}

/// An image directory holding a solid red card image for `code`.
fn red_art_dir(code: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rift-shell-img-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    image::RgbaImage::from_pixel(63, 88, image::Rgba([200, 30, 40, 255]))
        .save_with_format(dir.join(art_file(code)), image::ImageFormat::Png)
        .unwrap();
    dir
}

#[test]
fn full_workflow() {
    let db = temp_db();
    let mut d = Driver::new(&db);

    let s = d.show("fresh start");
    assert!(s.contains("RIFT SHELL") && s.contains("NORMAL"));
    assert!(s.contains("No cards yet. Load them with :importcards"));

    d.ex("importcards");
    let s = d.show("library after import");
    assert!(
        d.cmdline().contains("1408 cards imported"),
        "{}",
        d.cmdline()
    );
    // Standard printings only, until asked.
    assert!(
        d.status().contains("1:1128"),
        "statusline shows the position: {}",
        d.status()
    );
    assert!(s.contains("OGN-001/298") && s.contains("Blazing Scorcher"));
    d.key("P");
    assert!(d.status().contains("1:1408"), "{}", d.status());
    d.key("P");

    // Decks view → new deck via the prompt → back in the library.
    d.key("@");
    assert_eq!(d.app.active_view(), View::Decks);
    assert!(d.screen().contains("No decks yet"));
    d.key("n");
    assert!(d.cmdline().starts_with("New deck:"));
    assert!(d.status().contains("INSERT"));
    d.typed("Fury Aggro").key("enter");
    assert_eq!(d.app.active_view(), View::Library);
    let s = d.show("library with an empty deck");
    assert!(s.contains("Fury Aggro") && s.contains("Empty deck"));

    // Add: enter twice, then a count on the next card.
    d.key("enter").key("enter").key("j").key("3").key("a");
    assert_eq!(d.total(), 5);
    let s = d.show("library with deck window");
    assert!(s.contains("5/40") && s.contains("Units"));
    assert!(s.contains("2× Blazing Scorcher"));
    assert!(s.contains("Legend 0/1") && s.contains("Runes 0/12"));

    // The 3-copy cap shows as an error in the command line.
    d.key("a");
    assert_eq!(d.total(), 5);
    assert!(
        d.cmdline()
            .contains("Brazen Buccaneer: 4 copies; the max is 3"),
        "{}",
        d.cmdline()
    );

    // Undo and redo step through deck states.
    d.key("u");
    assert_eq!(d.total(), 4);
    d.key("ctrl+r");
    assert_eq!(d.total(), 5);

    // Live search narrows as it's typed; Esc in normal mode clears it.
    d.key("/").typed("Kai'Sa");
    assert!(d.status().contains("COMMAND"));
    assert!(d.cmdline().starts_with("/Kai'Sa"));
    d.key("enter");
    assert!(d.status().contains("/Kai'Sa"));
    d.show("search 'Kai'Sa'");
    // Five Kai'Sa units, a signature spell, and the legend named for her.
    assert!(d.status().contains("1:7"), "{}", d.status());
    d.key("esc");
    assert!(!d.status().contains("/Kai"));

    // gd lists a card's champion cards; Ctrl-O comes back.
    d.ex("search Loose Cannon").key("gd");
    let s = d.show("Jinx cards");
    assert!(d.status().contains("Jinx cards"), "{}", d.status());
    assert!(d.status().contains("1:4"), "{}", d.status());
    assert!(s.contains("Jinx - Demolitionist") && s.contains("Super Mega Death Rocket!"));
    d.key("ctrl+o");
    assert!(d.status().contains("/Loose Cannon"));

    // The deck window takes focus; x removes the entry under its cursor.
    d.ex("noh").key("l");
    assert!(d.status().contains("deck"));
    let before = d.total();
    d.key("x");
    assert_eq!(d.total(), before - 1);
    d.key("h");

    // Filter picker: type column → Spell.
    d.key("f");
    assert!(d.status().contains("PICKER"));
    let s = d.show("filter picker");
    assert!(s.contains("Filters") && s.contains("Domain") && s.contains("Battlefield"));
    d.key("l").key("j").key("j").key("j").key(" ").key("enter");
    assert!(d.status().contains("Spell"), "{}", d.status());
    d.ex("type unit").ex("domain calm").ex("energy 2-3");
    let s = d.status();
    assert!(s.contains("Calm") && s.contains("Unit"), "{s}");
    d.key("C");

    // Analysis.
    d.key("#");
    assert_eq!(d.app.active_view(), View::Analysis);
    d.key("d");
    let s = d.show("analysis with a hand");
    assert!(s.contains("Energy curve") && s.contains("Energy curve by type"));
    assert!(s.contains("Champion") && s.contains("Opening hand"));
    assert!(s.contains("Power curve") && s.contains("Legality"));
    assert!(
        s.contains("No legend"),
        "the legality list names what's missing"
    );
    assert!(!s.contains("Draw 4 cards with d"), "the hand was drawn");

    // Rename from the deck list; the open deck follows.
    d.key("@").key("r");
    assert!(d.cmdline().starts_with("Rename: Fury Aggro"));
    d.key("ctrl+u").typed("Fury Rush").key("enter");
    assert!(d.cmdline().contains("Renamed to \"Fury Rush\""));
    assert_eq!(d.app.active_deck().unwrap().name, "Fury Rush");

    // Clone with the suggested name.
    d.key("c").key("enter");
    let s = d.show("deck list after clone");
    assert!(s.contains("Fury Rush (copy)"));

    // :q saves the session; a new app reopens the deck.
    d.ex("q");
    assert!(d.quit);
    let mut d2 = Driver::new(&db);
    assert_eq!(
        d2.app
            .active_deck()
            .expect("session restores the deck")
            .name,
        "Fury Rush"
    );
    let s = d2.show("restored session");
    assert!(s.contains("Fury Rush"));

    // Delete the clone, confirming with y.
    d2.key("@");
    let s = d2.screen();
    let first_is_clone = s
        .lines()
        .find(|l| l.contains("Fury Rush"))
        .unwrap()
        .contains("(copy)");
    if !first_is_clone {
        d2.key("j");
    }
    d2.key("x");
    assert!(d2.cmdline().contains("Delete \"Fury Rush (copy)\"? [y/N]"));
    d2.key("y");
    let s = d2.show("after delete");
    assert!(!s.contains("(copy)"));
    assert!(d2.app.active_deck().is_some(), "the open deck survives");

    let _ = std::fs::remove_file(db);
}

#[test]
fn deck_rules_guide_building() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.ex("new Jinx");

    // A legend sets the deck's domains; :playable filters to them.
    d.ex("champion jinx").ex("type legend");
    assert!(d.status().contains("1:1"), "{}", d.status());
    d.key("a");
    let s = d.show("deck with a legend");
    assert!(s.contains("Legend 1/1") && s.contains("Loose Cannon"));
    d.ex("nofilter").ex("playable");
    assert!(d.status().contains("in Fury/Chaos"), "{}", d.status());

    // A second legend and an off-domain card are refused.
    d.ex("nofilter")
        .ex("type legend")
        .key("gg")
        .key("j")
        .key("a");
    assert!(
        d.cmdline().contains("Not added: 2 legends"),
        "{}",
        d.cmdline()
    );
    d.ex("nofilter").ex("domain calm").key("gg").key("a");
    assert!(
        d.cmdline().contains("is outside Fury/Chaos"),
        "{}",
        d.cmdline()
    );
    assert_eq!(d.total(), 1);

    // Another champion's signature card is refused too.
    d.ex("nofilter")
        .ex("champion kai'sa")
        .ex("search Icathian")
        .key("a");
    assert!(
        d.cmdline().contains("Kai'Sa's signature card"),
        "{}",
        d.cmdline()
    );

    // The chosen champion and a signature card show in the analysis.
    d.ex("nofilter")
        .ex("search Jinx - Demolitionist")
        .key("a")
        .ex("search Super Mega")
        .key("a");
    d.key("#");
    let s = d.show("analysis of a Jinx deck");
    assert!(s.contains("Jinx - Demolitionist") && s.contains("Signatures 1/3"));
    assert!(s.contains("Fury") && s.contains("Chaos"));
    assert!(!s.contains("No chosen champion"));
    let _ = std::fs::remove_file(db);
}

#[test]
fn command_line_completes_and_reports_errors() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.ex("new Calm Control").ex("new Fury Aggro");
    assert_eq!(d.app.active_deck().unwrap().name, "Fury Aggro");

    // Tab completes a deck name; :e opens it.
    d.key(":").typed("e Ca").key("tab");
    assert!(d.cmdline().starts_with(":e Calm Control"));
    d.key("enter");
    assert_eq!(d.app.active_deck().unwrap().name, "Calm Control");

    // Several candidates open the menu and cycle.
    d.key(":").typed("e").key("tab");
    let s = d.show("completion menu");
    assert!(s.contains("edit") && s.contains("Export the open deck"));
    assert!(d.cmdline().starts_with(":edit"));
    d.key("tab");
    assert!(d.cmdline().starts_with(":export"), "{}", d.cmdline());
    d.key("esc");

    // Champion names complete, spaces and all.
    d.key(":").typed("champion Miss").key("tab");
    assert!(
        d.cmdline().starts_with(":champion Miss Fortune"),
        "{}",
        d.cmdline()
    );
    d.key("esc");

    // Unknown commands and bad arguments are errors.
    d.ex("frobnicate");
    assert!(d.cmdline().contains("Not a command: frobnicate"));
    d.ex("e Nope");
    assert!(d.cmdline().contains("No deck named \"Nope\""));
    d.ex("sets ZZ99");
    assert!(d.cmdline().contains("Unknown set: ZZ99"));
    d.ex("tag Nowhere");
    assert!(d.cmdline().contains("Unknown tag: Nowhere"));
    d.ex("playable");
    assert!(d.cmdline().contains("no legend yet"), "{}", d.cmdline());

    // History recalls by prefix.
    d.key(":").typed("e").key("up");
    assert!(d.cmdline().starts_with(":e Nope"));
    d.key("esc");

    // :tag filters by a known tag, case-insensitively.
    d.ex("tag ionia");
    assert!(d.status().contains("#Ionia"), "{}", d.status());

    // :draw from another view switches and draws once the cards load.
    d.key("gg").key("a").ex("draw");
    assert_eq!(d.app.active_view(), View::Analysis);
    assert!(!d.screen().contains("Draw 4 cards with d"));

    // :w reports the write.
    d.ex("w");
    assert!(d.cmdline().contains("\"Calm Control\" 1 cards written"));
    let _ = std::fs::remove_file(db);
}

#[test]
fn text_inputs_capture_hotkeys() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    // 'Z', 'Z' and '?' are typed into the search instead of acting.
    d.key("/").typed("ZZ?").key("esc");
    assert!(!d.quit);
    d.key("/").typed("zzzz no such card").key("enter");
    let s = d.show("no matches");
    assert!(s.contains("No cards match"));
    // Esc on the search restores what was there.
    d.key("/").typed("x").key("esc");
    assert!(d.status().contains("/zzzz no such card"));
    d.key("Z").key("Z");
    assert!(d.quit);
    let _ = std::fs::remove_file(db);
}

#[test]
fn adding_without_a_deck_explains_how() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.key("a");
    assert!(d.cmdline().contains("No deck open"));
    // Any key clears the message, like Vim.
    d.key("j");
    assert!(d.cmdline().is_empty());
    // Help lists the bindings and closes on any key.
    d.key("?");
    let s = d.show("help");
    assert!(s.contains("Keys") && s.contains("gd") && s.contains("Everywhere"));
    d.key("x");
    assert!(!d.screen().contains("any key closes"));
    let _ = std::fs::remove_file(db);
}

#[test]
fn renders_card_art_as_half_blocks() {
    let db = imported_db();
    let dir = red_art_dir("OGN-001/298");

    let mut d = Driver::with_images(&db, Some(dir.clone()));
    let count = |d: &mut Driver| {
        d.buffer()
            .content()
            .iter()
            .filter(|c| {
                c.symbol() == "▀"
                    && c.fg == Color::Rgb(200, 30, 40)
                    && c.bg == Color::Rgb(200, 30, 40)
            })
            .count()
    };
    let small = count(&mut d);
    assert!(small > 100, "expected half-block art, found {small} cells");
    // K shows it larger.
    d.key("K");
    let large = count(&mut d);
    assert!(large > small * 2, "hover art {large} vs {small}");
    // t takes the card text off the art, uncovering more of it, and leaves
    // the float open; t again puts it back.
    d.key("t");
    let bare = count(&mut d);
    assert!(bare > large, "bare art {bare} vs with text {large}");
    d.key("t");
    assert_eq!(count(&mut d), large);

    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_file(db);
}

#[test]
fn renders_at_any_size() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.ex("new Sized")
        .key("enter")
        .key("j")
        .key("enter")
        .key("l");
    let mut setups: Vec<(&str, Vec<&str>)> = vec![
        ("library", vec![]),
        ("picker", vec!["h", "f"]),
        ("hover", vec!["esc", "K"]),
        ("help", vec!["x", "?"]),
        ("cmdline", vec!["x", ":", "e", "tab"]),
        ("decks", vec!["esc", "@"]),
        ("export menu", vec!["e"]),
        ("analysis", vec!["esc", "#", "d"]),
    ];
    for (name, keys) in setups.drain(..) {
        for k in keys {
            d.key(k);
        }
        for (w, h) in [
            (1, 1),
            (10, 3),
            (20, 5),
            (40, 12),
            (60, 20),
            (80, 24),
            (220, 60),
        ] {
            d.app.resize(w, h);
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal
                .draw(|f| d.app.render(f))
                .unwrap_or_else(|e| panic!("{name} at {w}x{h}: {e}"));
        }
    }
    let _ = std::fs::remove_file(db);
}

#[test]
fn closing_a_deck_shows_the_large_card_view() {
    let db = imported_db();
    let dir = red_art_dir("OGN-001/298");
    let mut d = Driver::with_images(&db, Some(dir.clone()));
    let art = |d: &mut Driver| {
        d.buffer()
            .content()
            .iter()
            .filter(|c| c.symbol() == "▀" && c.fg == Color::Rgb(200, 30, 40))
            .count()
    };
    let large = art(&mut d);

    d.ex("new Closing");
    assert!(d.app.active_deck().is_some());
    d.key("gg");
    let small = art(&mut d);
    assert!(large > small, "no-deck art {large} vs deck art {small}");

    // :close unselects the deck and the card grows again.
    d.ex("close");
    assert!(d.app.active_deck().is_none());
    assert!(d.cmdline().contains("Closed \"Closing\""));
    assert_eq!(art(&mut d), large);

    // ⏎ in the deck list opens a deck; ⏎ on the open deck closes it.
    d.key("@").key("enter");
    assert!(d.app.active_deck().is_some());
    d.key("@").key("enter");
    assert!(d.app.active_deck().is_none());
    d.show("after closing");

    // The large view renders at any size.
    d.key("!");
    d.show("large card view");
    for (w, h) in [(1, 1), (20, 5), (40, 12), (60, 20), (89, 30), (220, 60)] {
        d.app.resize(w, h);
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal
            .draw(|f| d.app.render(f))
            .unwrap_or_else(|e| panic!("large view at {w}x{h}: {e}"));
    }

    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_file(db);
}

#[test]
fn deck_window_stays_put_and_card_text_scrolls() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.resize(120, 40);
    d.ex("new Steady");
    d.key("!");
    let deck_row = |d: &mut Driver| {
        d.screen()
            .lines()
            .position(|l| l.contains("│ Steady"))
            .expect("deck window title")
    };
    let row = deck_row(&mut d);
    // Cards with short and long text alike leave the deck window where it is.
    for _ in 0..40 {
        d.key("j");
        assert_eq!(deck_row(&mut d), row, "{}", d.screen());
    }

    // A card whose text overflows scrolls.
    d.ex("search Kharox");
    assert!(d.screen().contains("▼ C-e C-y"), "{}", d.screen());
    d.key("ctrl+e");
    assert!(d.screen().contains("▲"), "{}", d.screen());
    d.key("ctrl+y");
    assert!(d.screen().contains("▼ C-e C-y"));
    // Moving on resets the scroll (the app draws after every key).
    d.ex("search Death Mark");
    d.screen();
    d.key("ctrl+e");
    d.screen();
    d.ex("search Kharox");
    assert!(!d.screen().contains("▲▼ C-e") && !d.screen().contains("▲ C-e"));
    let _ = std::fs::remove_file(db);
}

#[test]
fn imports_a_decklist_from_another_builder() {
    // Name-only lines, ", " between name and subtitle, a champion section
    // and a sideboard.
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.ex("import tests/fixtures/vex.txt");
    assert!(d.cmdline().contains("Imported \"vex\""), "{}", d.cmdline());
    d.ex("e vex");
    let deck = d.app.active_deck().unwrap().clone();
    assert!(
        deck.champion.is_some(),
        "the Champion: section is the chosen one"
    );
    assert_eq!(deck.sideboard_total(), 10);
    let s = d.show("imported Vex deck");
    assert!(
        s.contains("Chosen Champion 1") && s.contains("Sideboard 10/10"),
        "{s}"
    );
    d.key("#");
    let s = d.show("imported Vex deck analysis");
    assert!(s.contains("Vex, Gloomist") && s.contains("Vex - Apathetic"));
    // Every part of the deck arrived, and with The Good Stuff corrected to
    // Chaos, the deck is legal.
    assert!(s.contains("40/40") && s.contains("✓ Legal deck"), "{s}");
    let _ = std::fs::remove_file(db);
}

#[test]
fn chosen_champion_and_sideboard() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.ex("new Jinx");

    // A champion unit added before the legend is just a unit...
    d.ex("search Jinx - Demolitionist").key("2").key("a");
    let deck = d.app.active_deck().unwrap().clone();
    assert_eq!(deck.champion, None);
    assert!(d.screen().contains("▾ Units 2"), "{}", d.screen());

    // ...until the legend arrives: then one copy is the chosen champion,
    // and the other stays a unit.
    d.ex("search Loose Cannon").key("a");
    let deck = d.app.active_deck().unwrap().clone();
    assert_eq!(deck.champion.as_deref(), Some("OGN-030/298"));
    assert_eq!(deck.card_count("OGN-030/298"), 2);
    let s = d.show("chosen champion");
    assert!(
        s.contains("▾ Chosen Champion 1") && s.contains("▾ Units 1"),
        "{s}"
    );
    d.ex("search Jinx - Demolitionist");
    assert!(
        d.screen().contains("★ Chosen champion"),
        "the detail marks it"
    );

    // With one chosen, another Jinx champion unit is just a unit.
    d.ex("search Jinx - Rebel").key("a");
    assert_eq!(
        d.app.active_deck().unwrap().champion.as_deref(),
        Some("OGN-030/298")
    );

    // s adds to the sideboard; the copy limit counts it.
    d.ex("search Jinx - Demolitionist").key("s");
    let deck = d.app.active_deck().unwrap().clone();
    assert_eq!(deck.sideboard_count("OGN-030/298"), 1);
    assert_eq!(deck.total_cards(), 4, "the sideboard isn't in the deck");
    let s = d.show("with a sideboard card");
    assert!(
        s.contains("▾ Sideboard 1") && s.contains("Sideboard 1/10"),
        "{s}"
    );
    d.key("s");
    assert!(
        d.cmdline().contains("4 copies; the max is 3"),
        "{}",
        d.cmdline()
    );

    // Only main deck cards go in the sideboard.
    d.ex("search Fury Rune").key("s");
    assert!(
        d.cmdline()
            .contains("Not added: Fury Rune can't be in the sideboard: it's a rune"),
        "{}",
        d.cmdline()
    );
    assert_eq!(d.app.active_deck().unwrap().sideboard_total(), 1);
    d.ex("search Jinx - Demolitionist");

    // In the deck window, x acts on the slot under the cursor: removing the
    // chosen champion hands the role to the remaining copy.
    d.key("l").key("gg");
    let s = d.screen();
    let rows: Vec<&str> = s.lines().filter(|l| l.contains("× ")).collect();
    let champion_row = rows
        .iter()
        .position(|l| l.contains("Jinx - Demolitionist"))
        .unwrap();
    for _ in 0..champion_row {
        d.key("j");
    }
    d.key("x");
    let deck = d.app.active_deck().unwrap().clone();
    assert_eq!(deck.champion.as_deref(), Some("OGN-030/298"));
    assert_eq!(deck.card_count("OGN-030/298"), 1);
    assert_eq!(deck.sideboard_count("OGN-030/298"), 1);

    // The deck list's preview names the chosen champion too.
    d.key("@");
    let s = d.show("deck list preview");
    let lines: Vec<&str> = s.lines().collect();
    let header = lines
        .iter()
        .position(|l| l.contains("▾ Chosen Champion"))
        .expect("chosen champion group");
    assert!(lines[header + 1].contains("Jinx - Demolitionist"), "{s}");
    assert!(!s.contains("isn't in the card data"), "{s}");
    let _ = std::fs::remove_file(db);
}

#[test]
fn deck_preview_scrolls_to_the_sideboard() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.resize(150, 40);
    d.ex("import tests/fixtures/vex.txt").key("@");
    let s = d.show("preview top");
    // The sideboard runs off the bottom; the title says so.
    assert!(!s.contains("Vilemaw"), "{s}");
    assert!(s.contains("▼ l"), "{s}");

    // l focuses the preview; G scrolls to its end.
    d.key("l");
    assert!(d.status().contains("preview"), "{}", d.status());
    d.key("G");
    let s = d.show("preview bottom");
    assert!(
        s.contains("Vilemaw") && s.contains("Tomb-Raider Barbara"),
        "{s}"
    );
    assert!(s.contains("▲ j k"), "{s}");
    // gg back to the top, k stops there.
    d.key("gg").key("k");
    assert!(d.screen().contains("▼ j k"));

    // h returns to the list, where j moves between decks again.
    d.key("h");
    assert!(!d.status().contains("preview"));
    let _ = std::fs::remove_file(db);
}

#[test]
fn collection_tallies_what_this_session_added() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.key("$");
    let s = d.show("nothing added yet");
    assert!(!s.contains("this session"), "{s}");
    d.ex("session");
    assert!(d.cmdline().contains("Nothing added"), "{}", d.cmdline());

    // 4 + 2 Calm Runes, then one taken off again: a net 5, no prices yet.
    d.key("/").typed("Calm Rune").key("enter");
    d.key("4").key("a").key("j").key("2").key("a").key("x");
    let s = d.show("session tally");
    assert!(s.contains("+5 copies this session"), "{s}");

    // :session lists just those two printings.
    d.ex("session");
    assert!(
        d.cmdline().contains("Added this session: +5 copies"),
        "{}",
        d.cmdline()
    );
    assert!(d.status().contains("added this session"), "{}", d.status());
    let s = d.show("session list");
    assert!(
        s.contains("OGN-042/298") && s.contains("OGN-042a/298"),
        "{s}"
    );
    assert!(!s.contains("RAD-R02"), "{s}");

    // :session! starts over; the copies stay owned.
    d.ex("session!");
    assert!(d.cmdline().contains("new session tally"), "{}", d.cmdline());
    let s = d.show("tally reset");
    assert!(!s.contains("this session"), "{s}");
    assert!(s.contains("5 copies · 1 cards"), "{s}");
}

#[test]
fn collection_tracks_cards_and_what_a_deck_needs() {
    let db = imported_db();
    let mut d = Driver::new(&db);

    // Without a deck: every printing, nothing owned.
    d.key("$");
    assert_eq!(d.app.active_view(), View::Collection);
    let s = d.show("empty collection");
    assert!(s.contains("Own") && s.contains("0 copies · 0 cards"), "{s}");
    assert!(d.status().contains("1:1408"), "{}", d.status());
    d.key("m");
    assert!(
        d.cmdline().contains("No deck to compare with"),
        "{}",
        d.cmdline()
    );

    // Own 6 Calm Runes, in two printings.
    d.key("/").typed("Calm Rune").key("enter");
    d.key("4").key("a").key("j").key("2").key("a");
    let s = d.show("calm runes owned");
    assert!(s.contains("6 copies · 1 cards"), "{s}");

    // With the Vex deck open, the deck's columns and a summary appear. It
    // uses 66 cards (legend, champion, 38 more main deck, 3 battlefields,
    // 12 runes and 10 sideboard) and the 6 runes, any printing, count.
    d.ex("import tests/fixtures/vex.txt").ex("e vex").key("$");
    let s = d.show("collection against the Vex deck");
    assert!(s.contains("Deck") && s.contains("Side") && s.contains("Short"), "{s}");
    assert!(
        s.contains("vex needs 66 cards (56 + 10 sideboard): own 6, 60 to get"),
        "{s}"
    );
    let calm = s.lines().find(|l| l.contains("OGN-042/298")).unwrap();
    assert!(calm.contains('✓'), "{calm}");

    // m lists only the deck's cards still to get.
    d.key("esc").key("m");
    assert!(d.status().contains("short for deck"), "{}", d.status());
    let s = d.show("short for deck");
    assert!(!s.contains("Calm Rune") && s.contains("Chaos Rune"), "{s}");
    assert!(s.contains("-6"), "6 Chaos Runes to get");

    // x takes copies off; the collection is saved as it changes.
    d.key("m").key("/").typed("Calm Rune").key("enter").key("x");
    assert!(d.cmdline().contains("Own 3× Calm Rune"), "{}", d.cmdline());
    let mut d2 = Driver::new(&db);
    d2.key("$").key("o");
    let s = d2.show("owned after restart");
    assert!(s.contains("5 copies · 1 cards"), "{s}");
    let _ = std::fs::remove_file(db);
}

#[test]
fn collection_filters_and_quick_entry() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.key("$");

    // f picks Origins (the first set); only its printings list.
    d.key("f").key("l").key("l").key("l").key(" ").key("enter");
    assert!(d.status().contains("OGN"), "{}", d.status());
    let s = d.show("collection filtered to OGN");
    assert!(s.contains("OGN-001/298") && !s.contains("SFD-001"), "{s}");

    // Quick entry: collector numbers within the set, as printed.
    d.key("i").typed("1 42x4 42a").key("enter");
    let line = d.cmdline();
    assert!(
        line.contains("Own Blazing Scorcher (1), Calm Rune (4), Calm Rune (1)"),
        "{line}"
    );
    assert!(line.contains("Add (OGN)"), "the prompt stays open: {line}");
    // A mistake changes nothing and comes back to fix.
    d.typed("7 nope").key("enter");
    assert!(
        d.cmdline().contains("Not a card number: nope"),
        "{}",
        d.cmdline()
    );
    d.key("ctrl+u").typed("-1 sfd-42").key("enter");
    assert!(
        d.cmdline().contains("Blazing Scorcher (0), Brutalizer (1)"),
        "{}",
        d.cmdline()
    );
    d.key("enter");
    assert!(d.cmdline().contains("Quick entry done"), "{}", d.cmdline());
    let s = d.show("after quick entry");
    assert!(s.contains("6 copies · 2 cards"), "{s}");

    // C clears the filter; every set lists again.
    d.key("C");
    assert!(!d.status().contains("OGN"), "{}", d.status());
    let _ = std::fs::remove_file(db);
}

#[test]
fn storage_boxes_hold_owned_cards() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    // Own 8 Calm Runes and 3 Defy (OGN-045); import the Vex deck, which
    // uses 6 Calm Runes and 3 Defy.
    d.key("$")
        .key("i")
        .typed("ogn-42x8 ogn-45x3")
        .key("enter")
        .key("enter");
    d.ex("import tests/fixtures/vex.txt");

    // A new box, linked to the deck.
    d.key("%");
    assert_eq!(d.app.active_view(), View::Assignments);
    let s = d.show("no boxes yet");
    assert!(s.contains("Unassigned") && s.contains("n: new box"), "{s}");
    d.key("n").typed("Vex box").key("enter");
    assert!(
        d.cmdline().contains("Created box \"Vex box\""),
        "{}",
        d.cmdline()
    );
    d.key("L").typed("vex").key("enter");
    assert!(
        d.cmdline().contains("\"Vex box\" holds \"vex\""),
        "{}",
        d.cmdline()
    );
    let s = d.show("an empty box for the Vex deck");
    assert!(s.contains("Vex box → vex"), "{s}");
    assert!(s.contains("holds vex: 0 of 66 cards, 66 missing"), "{s}");

    // F fills it from the free copies: 6 runes and 3 Defy.
    d.key("F");
    assert!(
        d.cmdline().contains("Moved 9 cards into \"Vex box\""),
        "{}",
        d.cmdline()
    );
    let s = d.show("filled");
    assert!(s.contains("holds vex: 9 of 66 cards, 57 missing"), "{s}");

    // A second box takes what's left, and no more.
    d.key("h").key("n").typed("Binder").key("enter");
    d.key("o").key("l");
    let s = d.show("binder, every owned card listed");
    assert!(s.contains("Calm Rune"), "{s}");
    d.key("/").typed("Calm Rune").key("enter");
    d.key("3").key("a");
    assert!(
        d.cmdline().contains("2× Calm Rune in \"Binder\""),
        "{}",
        d.cmdline()
    );
    d.key("a");
    assert!(
        d.cmdline().contains("No free copies of Calm Rune"),
        "{}",
        d.cmdline()
    );

    // The collection shows them boxed, and won't drop below that.
    d.key("$").key("/").typed("Calm Rune").key("enter");
    let s = d.show("collection with boxed copies");
    let calm = s.lines().find(|l| l.contains("OGN-042/298")).unwrap();
    assert!(calm.contains("8   8"), "own 8, 8 boxed: {calm}");
    d.key("x");
    assert!(d.cmdline().contains("are in boxes"), "{}", d.cmdline());

    // Deleting the binder frees its copies; restarting keeps the rest.
    d.key("%").key("h").key("D").key("y");
    assert!(
        d.cmdline().contains("its cards are unassigned"),
        "{}",
        d.cmdline()
    );
    let mut d2 = Driver::new(&db);
    d2.key("%").key("j");
    let s = d2.show("after restart");
    assert!(s.contains("Vex box") && !s.contains("Binder"), "{s}");
    assert!(s.contains("9 in box"), "{s}");
    let _ = std::fs::remove_file(db);
}

#[test]
fn analysis_stacks_curves_by_domain() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.ex("import tests/fixtures/vex.txt").ex("e vex").key("#");
    let s = d.show("Vex analysis");

    // Cards by domain, an average, and the stacked energy curve.
    assert!(s.contains("Energy curve · vex"), "{s}");
    assert!(s.contains("■ Calm") && s.contains("★ Chaos"), "{s}");
    assert!(s.contains("avg "), "{s}");
    assert!(!s.contains("no legend, battlefields or runes"), "{s}");
    assert!(s.contains(" 0  1  2  3  4  5  6  7  8  9  10 11 12"), "{s}");
    // By type, each with its own curve.
    for t in ["Units", "Spells", "Gear"] {
        assert!(s.lines().any(|l| l.contains(&format!(" {t} "))), "{t}: {s}");
    }
    // Power symbols against the 6 + 6 runes.
    assert!(
        s.contains("Power curve") && s.contains("2 domains · 12 runes"),
        "{s}"
    );
    let calm = s
        .lines()
        .find(|l| l.contains("■ Calm") && l.contains("symbols"))
        .unwrap();
    assert!(calm.contains("6 runes"), "{calm}");

    // Bars stack each domain's symbol, so they read without colour, and
    // each symbol keeps its domain's colour.
    assert!(s.contains("■■") && s.contains("★★"), "{s}");
    let buf = d.buffer();
    let colour = |glyph: &str| -> std::collections::HashSet<Color> {
        (0..d.h)
            .flat_map(|y| (0..d.w).map(move |x| (x, y)))
            .filter(|&(x, y)| buf[(x, y)].symbol() == glyph)
            .map(|(x, y)| buf[(x, y)].fg)
            .collect()
    };
    let (calm, chaos) = (colour("■"), colour("★"));
    assert_eq!((calm.len(), chaos.len()), (1, 1), "{calm:?} {chaos:?}");
    assert_ne!(calm, chaos);

    // The odds of opening with a unit of 2 energy or less, and a drawn
    // hand with energy, power and might in columns.
    assert!(s.contains("Opening hand odds · units ≤2 energy"), "{s}");
    assert!(s.contains("At least 1") && s.contains("4 units"), "{s}");
    let mulligan = s
        .lines()
        .find(|l| l.contains("Mulligan 2"))
        .expect("mulligan odds");
    assert!(
        mulligan.contains("77.4%"),
        "8 of 39: 61.7% + 38.3% × 41.0%: {mulligan}"
    );
    d.key("d");
    let s = d.show("Vex analysis with a hand");
    let header = s
        .lines()
        .find(|l| l.contains("Type") && l.contains("En  Pw  Mt"))
        .expect("hand columns");
    assert!(header.contains("Name"), "{header}");
    assert!(
        s.contains("energy") && (s.contains("▶ ") || s.contains("✗ No unit at ≤2 energy")),
        "the hand says whether it has an early unit: {s}"
    );
    let _ = std::fs::remove_file(db);
}

#[test]
fn imports_and_encodes_deck_codes() {
    use rift_shell::models::deckcode::{self, CodeDeck};
    // The Vex deck's code, from another deck builder.
    const VEX: &str = "CMAAAAAAAAAACAQAAAVKMAIAAACAEAAAFWYACAIDACIQCAYFAAVSYYYBAYAGWAYBAMAIKAICAQADLEIBAEDAA2QFAUAAAOSDVEA2YANAAIAQGABVAYCAAKUAAGBQDEYBSYA4CAIBAUAHEAQGACOQDIYBAAAQEBIAEUUAIAIAACUQCAIDAAWQEBAAHSAACAQGAAUWKAIEACLAC";
    let db = imported_db();
    let mut d = Driver::new(&db);

    // Named after its legend; the same deck as the decklist.
    d.ex(&format!("import {VEX}"));
    assert!(
        d.cmdline().contains("Imported \"Vex, Gloomist\""),
        "{}",
        d.cmdline()
    );
    d.ex("import tests/fixtures/vex.txt");
    let store = Store::open(&db).unwrap();
    let decks = store.list_decks().unwrap();
    let by_name = |n: &str| decks.iter().find(|x| x.name == n).unwrap().clone();
    let (from_code, from_list) = (by_name("Vex, Gloomist"), by_name("vex"));
    assert_eq!(from_code.champion, from_list.champion);
    let sorted = |mut v: Vec<rift_shell::models::DeckEntry>| {
        v.sort_by(|a, b| a.card_code.cmp(&b.card_code));
        v
    };
    assert_eq!(
        sorted(from_code.entries.clone()),
        sorted(from_list.entries.clone())
    );
    assert_eq!(
        sorted(from_code.sideboard.clone()),
        sorted(from_list.sideboard.clone())
    );

    // Legal, and it encodes back to the same code.
    d.ex("e Vex, Gloomist").key("#");
    let s = d.show("deck from a code");
    assert!(s.contains("40/40") && s.contains("✓ Legal deck"), "{s}");
    let code = deckcode::encode(&CodeDeck::of(&from_code).unwrap()).unwrap();
    assert_eq!(code, VEX);

    // A broken code says so.
    d.ex("import CMAAAAAAAAAACAQAAAVKMAIAAACAEAAAFWYA");
    assert!(d.cmdline().contains("deck code"), "{}", d.cmdline());
    let _ = std::fs::remove_file(db);
}

#[test]
fn boxes_are_picked_from_either_window() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.key("$")
        .key("i")
        .typed("ogn-42x8 ogn-45x3")
        .key("enter")
        .key("enter");
    d.ex("import tests/fixtures/vex.txt");
    d.key("%");
    d.key("F");
    assert!(
        d.cmdline().contains("No boxes yet: n makes one"),
        "{}",
        d.cmdline()
    );
    d.key("n").typed("Vex box").key("enter");
    d.key("L").typed("vex").key("enter");

    // Back on Unassigned with the cards focused, F says how to pick a box.
    d.key("k").key("l");
    d.key("F");
    assert!(
        d.cmdline().contains("] (or h, then j/k)"),
        "{}",
        d.cmdline()
    );

    // ] picks the next box without leaving the cards.
    d.key("]");
    let s = d.show("box picked from the cards");
    assert!(d.status().contains("Vex box"), "{}", d.status());
    assert!(s.contains("▶Vex box"), "{s}");
    d.key("F");
    assert!(
        d.cmdline().contains("Moved 9 cards into \"Vex box\""),
        "{}",
        d.cmdline()
    );
    d.key("[");
    assert!(d.show("back to unassigned").contains("▶Unassigned"));
    let _ = std::fs::remove_file(db);
}

#[test]
fn collection_lists_a_decks_cards() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.ex("import tests/fixtures/vex.txt");
    d.ex("close");
    d.key("$");

    // No deck open: d asks for one.
    d.key("d");
    assert_eq!(d.cmdline(), ":compare");
    d.typed("vex").key("enter");
    let s = d.show("the vex deck's cards");
    assert!(s.contains("Calm Rune") && s.contains("Defy"), "{s}");
    assert!(
        d.status().contains("vs vex") && d.status().contains("deck cards"),
        "{}",
        d.status()
    );
    // Every row is a card the deck uses.
    assert!(s.contains("needs"), "{s}");

    // d again lists every card, still compared with vex.
    d.key("d");
    assert!(!d.status().contains("deck cards"), "{}", d.status());
    d.key("d");
    assert!(d.status().contains("deck cards"), "{}", d.status());

    // :compare alone goes back to the open deck (none).
    d.ex("compare");
    assert!(
        d.cmdline().contains("Comparing with no deck"),
        "{}",
        d.cmdline()
    );
    assert!(!d.status().contains("vs vex"), "{}", d.status());

    // :compare from another view comes to the collection.
    d.key("!");
    d.ex("compare vex");
    assert_eq!(d.app.active_view(), View::Collection);
    assert!(d.status().contains("vs vex"), "{}", d.status());
    let _ = std::fs::remove_file(db);
}

#[test]
fn a_search_in_a_box_finds_any_card_to_put_in() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.key("%");
    d.key("n").typed("Box").key("enter");

    // Janna isn't owned yet: the search still finds her, and a counts the
    // copy owned as it goes in.
    d.key("/").typed("Janna").key("enter");
    let s = d.show("search in an empty box");
    assert!(s.contains("Janna - Savior"), "{s}");
    d.key("a");
    assert!(
        d.cmdline()
            .contains("1× Janna - Savior in \"Box\" (now own 1"),
        "{}",
        d.cmdline()
    );

    // Owned and boxed, she can't go in twice.
    d.key("a");
    assert!(
        d.cmdline().contains("own 1, all in \"Box\""),
        "{}",
        d.cmdline()
    );

    // The collection counts her.
    d.key("$").key("/").typed("Janna").key("enter");
    let s = d.show("collection");
    let janna = s.lines().find(|l| l.contains("Janna - Savior")).unwrap();
    assert!(janna.contains("1   1"), "own 1, 1 boxed: {janna}");

    // Without a search, the box lists only what it holds.
    d.key("%").key("esc");
    let s = d.show("box without search");
    assert!(
        s.contains("Janna - Savior") && s.contains("1 in box"),
        "{s}"
    );
    d.key("/").typed("zzzz").key("enter");
    assert!(d.show("no match").contains("No card matches \"zzzz\""));
    let _ = std::fs::remove_file(db);
}

#[test]
fn putting_cards_in_works_from_the_box_list() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.key("$")
        .key("i")
        .typed("ogn-42x8")
        .key("enter")
        .key("enter");
    d.key("%");
    d.key("n").typed("Box").key("enter");
    // o lists the owned cards and moves to them; a puts one in.
    d.key("o");
    d.key("a");
    assert!(
        d.cmdline().contains("1× Calm Rune in \"Box\""),
        "{}",
        d.cmdline()
    );
    // a with the box list focused acts on the card cursor too.
    d.key("h").key("2").key("a");
    assert!(
        d.cmdline().contains("3× Calm Rune in \"Box\""),
        "{}",
        d.cmdline()
    );
    assert!(d.show("three in").contains("3 in box"));
    let _ = std::fs::remove_file(db);
}

#[test]
fn decks_keep_the_tokens_their_cards_make() {
    let db = imported_db();
    let mut d = Driver::new(&db);
    d.ex("import tests/fixtures/vex.txt").ex("e vex");
    assert!(d.total() > 0);
    let before = d.total();

    // Baron Nashor goes in the deck; :tokens finds the Baron Pit he makes.
    d.key("/").typed("Baron Nashor").key("enter").key("a");
    assert_eq!(d.total(), before + 1);
    d.ex("tokens");
    assert!(
        // Bandle Scouts' Academy makes Gold, too.
        d.cmdline()
            .contains("Tokens added: Gold (SFD-T03), Baron Pit (UNL-T01)"),
        "{}",
        d.cmdline()
    );
    let deck = d.app.active_deck().unwrap().clone();
    assert_eq!(deck.token_count("UNL-T01"), 1);
    assert_eq!(d.total(), before + 1, "tokens aren't in the deck");
    assert_eq!(deck.tokens_total(), 2);
    d.key("l").key("G");
    let s = d.show("deck with its token");
    assert!(s.contains("Tokens 2") && s.contains("Baron Pit"), "{s}");
    d.ex("tokens");
    assert!(
        d.cmdline().contains("already keeps every token"),
        "{}",
        d.cmdline()
    );
    d.key("h");

    // a on a token keeps another copy with the tokens; x takes it back.
    d.key("/").typed("Baron Pit").key("enter").key("a");
    assert!(
        d.cmdline()
            .contains("2× Baron Pit kept with the deck's tokens"),
        "{}",
        d.cmdline()
    );
    assert_eq!(d.total(), before + 1);
    d.key("x");
    assert_eq!(d.app.active_deck().unwrap().token_count("UNL-T01"), 1);
    // u undoes :tokens like any deck change.
    d.key("u").key("u");
    assert_eq!(d.app.active_deck().unwrap().token_count("UNL-T01"), 1);
    d.key("u");
    assert_eq!(d.app.active_deck().unwrap().token_count("UNL-T01"), 0);
    d.key("ctrl+r");
    assert_eq!(d.app.active_deck().unwrap().token_count("UNL-T01"), 1);

    // The collection counts it as a card the deck needs, and a box fills it.
    d.key("$").key("/").typed("Baron Pit").key("enter");
    let s = d.show("collection with the deck's token");
    let pit = s.lines().find(|l| l.contains("UNL-T01")).unwrap();
    assert!(pit.contains("-1"), "one to get: {pit}");
    d.key("a");
    d.key("%").key("n").typed("Vex box").key("enter");
    d.key("L").typed("vex").key("enter");
    d.key("F");
    let s = d.show("box filled with the token");
    assert!(d.cmdline().contains("Moved 1 cards"), "{}", d.cmdline());
    assert!(s.contains("Baron Pit"), "{s}");

    // Tokens survive a restart.
    let d2 = Driver::new(&db);
    let deck = d2.app.active_deck().unwrap().clone();
    assert_eq!(deck.token_count("UNL-T01"), 1);
    let _ = std::fs::remove_file(db);
}

#[test]
fn library_lists_only_cards_owned() {
    let db = imported_db();
    let mut d = Driver::new(&db);

    // Own some Calm Runes, then show only what's owned in the library.
    d.key("$")
        .key("/")
        .typed("Calm Rune")
        .key("enter")
        .key("2")
        .key("a");
    d.key("!").key("o");
    assert!(
        d.cmdline().contains("Showing cards owned"),
        "{}",
        d.cmdline()
    );
    assert!(d.status().contains("owned"), "{}", d.status());
    let s = d.show("library, owned only");
    assert!(s.contains("Calm Rune") && !s.contains("Chaos Rune"), "{s}");

    // o again lists every card.
    d.key("o");
    assert!(
        d.cmdline().contains("Showing every card"),
        "{}",
        d.cmdline()
    );
    assert!(!d.status().contains("owned"), "{}", d.status());
    assert!(d.show("library, every card").contains("Brazen Buccaneer"));

    // With nothing matching, the message says how to get back.
    d.key("o").key("/").typed("Jinx").key("enter");
    assert!(d.show("no owned Jinx").contains("No cards owned match"));
    let _ = std::fs::remove_file(db);
}
