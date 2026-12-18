//! Importing decks from decklist files, deck codes and the clipboard.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};

use crate::models::deckcode::{self, CodeDeck};
use crate::models::{Board, Deck, RUNE_DECK_SIZE, legend, settle_champion, settle_tokens};
use crate::store::{SharedStore, Store};
use crate::ui::decks::export::read_clipboard;
use crate::ui::msg::{Cmd, Msg, err_string};

/// The `.json` files in the current directory and its `data/`, sorted.
pub fn json_files() -> Vec<String> {
    let mut files: Vec<String> = [".", "data"]
        .iter()
        .flat_map(|dir| {
            std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|name| name.to_lowercase().ends_with(".json"))
                .map(move |name| {
                    if *dir == "." {
                        name
                    } else {
                        format!("{dir}/{name}")
                    }
                })
        })
        .collect();
    files.sort();
    files
}

/// The `.txt` files in the current directory, sorted.
pub fn txt_files() -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(".")
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|name| name.to_lowercase().ends_with(".txt"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// How a decklist line names its card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardRef {
    /// A printed code, e.g. "OGN-001/298".
    Code(String),
    /// A card name, e.g. "Kai'Sa - Survivor".
    Name(String),
}

/// One parsed decklist line: how many, which card, and where it goes.
pub type Line = (i32, CardRef, Board);

/// Parses a decklist: `<qty> <code> [name]` or `<qty> <name>` lines, as
/// rift-shell exports them or as other deck builders write them.
///
/// ```text
/// # Legend
/// 1 OGN-247/298 Daughter of the Void
/// Champion:
/// 1 Kai'Sa, Survivor
/// Main Deck:
/// 3x Fury Rune
/// Sideboard:
/// 2 Cleave
/// Tokens:
/// 1 Baron Pit
/// ```
///
/// Blank lines, `//` comments, and section headers (`# Legend`, or a line
/// ending in `:`) are skipped. A quantity may be written `3` or `3x`. Cards
/// under a "Champion" header are for the chosen champion, under a
/// "Sideboard" header, the sideboard, and under "Tokens", the tokens kept
/// with the deck; any other header is the deck. (Tokens listed anywhere
/// are kept with the deck once their cards are known.)
pub fn parse_deck_text(text: &str) -> Result<Vec<Line>> {
    let mut out = Vec::new();
    let mut board = Board::Main;
    for (n, line) in text.lines().enumerate() {
        let line_num = n + 1;
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let header = line.strip_prefix('#').or_else(|| line.strip_suffix(':'));
        if let Some(header) = header {
            board = match header.trim().to_lowercase().as_str() {
                "sideboard" => Board::Sideboard,
                "tokens" | "token" => Board::Tokens,
                "champion" | "chosen champion" => Board::Champion,
                _ => Board::Main,
            };
            continue;
        }
        let (qty, rest) = line
            .split_once(char::is_whitespace)
            .ok_or_else(|| anyhow!("line {line_num}: expected '<qty> <card>', got {line:?}"))?;
        let qty: i32 = qty
            .trim_end_matches(['x', 'X'])
            .parse()
            .ok()
            .filter(|q| *q > 0)
            .ok_or_else(|| anyhow!("line {line_num}: invalid quantity {qty:?}"))?;
        if qty > RUNE_DECK_SIZE {
            bail!("line {line_num}: quantity {qty} is more than a deck can hold");
        }
        let rest = rest.trim();
        let first = rest.split_whitespace().next().unwrap_or_default();
        let card = if looks_like_code(first) {
            CardRef::Code(first.to_string())
        } else {
            CardRef::Name(rest.to_string())
        };
        out.push((qty, card, board));
    }
    if out.is_empty() {
        bail!("no cards found");
    }
    Ok(out)
}

/// A printed code: a set ID, a dash, then a collector, token or rune
/// number, e.g. "OGN-001/298", "OGN-299*/298", "UNL-T04", "RAD-R01". A name
/// like "One-Two Punch" has no digit after the dash.
fn looks_like_code(s: &str) -> bool {
    let Some((set, rest)) = s.split_once('-') else {
        return false;
    };
    (2..=4).contains(&set.len())
        && set.chars().all(|c| c.is_ascii_alphabetic())
        && rest
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && rest.chars().any(|c| c.is_ascii_digit())
}

/// A deck code's cards as decklist lines. The champion's copy, which the
/// code counts in the main deck, becomes its champion line.
pub fn code_lines(code: &CodeDeck) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let champion = code.champion.as_ref().map(|c| c.code());
    if let Some(c) = &champion {
        out.push((1, CardRef::Code(c.clone()), Board::Champion));
    }
    for (card, n) in &code.main {
        let code = card.code();
        let n = *n as i32 - i32::from(champion.as_ref() == Some(&code));
        if n > 0 {
            out.push((n, CardRef::Code(code), Board::Main));
        }
    }
    for (card, n) in &code.sideboard {
        out.push((*n as i32, CardRef::Code(card.code()), Board::Sideboard));
    }
    out
}

/// Parses a decklist, or decodes a deck code.
fn deck_lines(text: &str) -> Result<Vec<Line>> {
    if deckcode::looks_like_code(text) {
        let code = deckcode::decode(text).context("deck code")?;
        if code.main.is_empty() {
            bail!("the deck code holds no cards");
        }
        return Ok(code_lines(&code));
    }
    parse_deck_text(text)
}

/// Turns parsed lines into a deck's cards, looking codes and names up in
/// the card data. Unknown codes are kept as written (the card data may not
/// be imported yet); unknown names are an error. Repeated cards are merged.
/// The first champion line's first copy becomes the chosen champion; any
/// more go to the deck.
pub fn resolve(store: &Store, lines: Vec<Line>) -> Result<Deck> {
    let mut deck = Deck::default();
    let mut unknown = Vec::new();
    for (qty, card, board) in lines {
        let code = match card {
            CardRef::Code(code) => store.find_card_code(&code)?.unwrap_or(code),
            CardRef::Name(name) => match store.find_card_by_name(&name)? {
                Some(code) => code,
                None => {
                    unknown.push(name);
                    continue;
                }
            },
        };
        let mut rest = qty;
        if board == Board::Champion && deck.champion.is_none() {
            deck.champion = Some(code.clone());
            rest -= 1;
        }
        let board = match board {
            Board::Sideboard | Board::Tokens => board,
            Board::Main | Board::Champion => Board::Main,
        };
        for _ in 0..rest {
            deck.add_to(board, &code);
        }
    }
    if !unknown.is_empty() {
        bail!("unknown cards: {}", unknown.join(", "));
    }
    Ok(deck)
}

/// Parses (or decodes), resolves and saves a decklist or deck code,
/// returning the deck's name.
/// Without a `name`, the deck is named after its legend. A deck without a
/// chosen champion gets one from its champion units.
fn import_text(store: SharedStore, name: Option<String>, text: Result<String>) -> Msg {
    let result = text.and_then(|text| import_deck(&mut store.lock(), name, &text));
    Msg::DeckImported(result.map(|d| d.name).map_err(err_string))
}

/// Parses (or decodes), resolves and saves a decklist or deck code,
/// returning the saved deck. See [`import_text`] for naming.
pub fn import_deck(store: &mut Store, name: Option<String>, text: &str) -> Result<Deck> {
    let lines = deck_lines(text)?;
    let mut deck = resolve(store, lines)?;
    let cards = store.get_cards_by_code_map(&deck.unique_codes())?;
    settle_champion(&mut deck, &cards);
    settle_tokens(&mut deck, &cards);
    deck.name = name.unwrap_or_else(|| {
        legend(&deck, &cards).map_or_else(
            || format!("Deck {:04}", rand::random_range(0..10000)),
            |c| c.display_name.clone(),
        )
    });
    store.save_deck(&mut deck).context("save")?;
    Ok(deck)
}

pub fn import_deck_cmd(store: SharedStore, path: String) -> Cmd {
    Cmd::task(move || {
        let path = Path::new(&path);
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Imported".into());
        let text =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()));
        import_text(store, Some(name), text)
    })
}

/// `:import {code}`: a deck code, named after its legend.
pub fn import_code_cmd(store: SharedStore, code: String) -> Cmd {
    Cmd::task(move || import_text(store, None, Ok(code)))
}

pub fn import_clipboard_cmd(store: SharedStore) -> Cmd {
    Cmd::task(move || import_text(store, None, read_clipboard().context("clipboard")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Catalog, DeckEntry};

    #[test]
    fn parses_decklists() {
        let parsed = parse_deck_text(
            "# Legend\r\n1 OGN-247/298 Daughter of the Void\r\n\r\nMain Deck:\n\
             3x Kai'Sa - Survivor\n// note\n2 ogn-007a/298\n1 UNL-T04 Buff\n\
             6 RAD-R01 Fury Rune\n2 One-Two Punch\n",
        )
        .unwrap();
        use Board::Main;
        assert_eq!(
            parsed,
            vec![
                (1, CardRef::Code("OGN-247/298".into()), Main),
                (3, CardRef::Name("Kai'Sa - Survivor".into()), Main),
                (2, CardRef::Code("ogn-007a/298".into()), Main),
                (1, CardRef::Code("UNL-T04".into()), Main),
                (6, CardRef::Code("RAD-R01".into()), Main),
                (2, CardRef::Name("One-Two Punch".into()), Main),
            ]
        );
        let err = |text: &str| format!("{:#}", parse_deck_text(text).unwrap_err());
        assert_eq!(
            err("13 OGN-007/298\n"),
            "line 1: quantity 13 is more than a deck can hold"
        );
        assert!(err("x OGN-001/298\n").contains("invalid quantity"));
        assert!(err("3\n").contains("expected"));
        assert!(err("\n# nothing\n").contains("no cards"));
    }

    #[test]
    fn sections_pick_the_board() {
        let parsed = parse_deck_text(
            "Legend:\n1 Vex, Gloomist\nChampion:\n1 Vex, Apathetic\n\
             Sideboard:\n2 Decree of Focus\n\nRunes:\n6 Calm Rune\n# Sideboard\n1 Hush\n\
             Tokens:\n1 Baron Pit\n",
        )
        .unwrap();
        let name = |n: &str| CardRef::Name(n.into());
        assert_eq!(
            parsed,
            vec![
                (1, name("Vex, Gloomist"), Board::Main),
                (1, name("Vex, Apathetic"), Board::Champion),
                (2, name("Decree of Focus"), Board::Sideboard),
                (6, name("Calm Rune"), Board::Main),
                (1, name("Hush"), Board::Sideboard),
                (1, name("Baron Pit"), Board::Tokens),
            ]
        );
    }

    #[test]
    fn resolves_codes_and_names() {
        let json = r#"{"schema_version": 1, "locale": "en_US", "fetched_at": "", "total": 2,
          "sets": [{"id": "OGN", "name": "Origins", "collector_number_max": 298, "known_printings": 2}],
          "cards": [
            {"id": "ogn-007-298", "gallery_id": "ogn-007-298", "public_code": "OGN-007/298",
             "collector_number": 7, "name": "Fury Rune", "subtitle": null, "display_name": "Fury Rune",
             "set": {"id": "OGN", "name": "Origins"}, "type": "Rune", "supertype": "Basic",
             "rarity": "Common", "domains": ["Fury"], "attributes": {}, "text": {}, "tags": [],
             "printing": {"alternate_art": false, "signature": false, "overnumbered": false},
             "image": {"url": "", "width": 0, "height": 0, "alt": "Riftbound Rune: Fury Rune."},
             "orientation": "portrait"},
            {"id": "ogn-007a-298", "gallery_id": "ogn-007a-298", "public_code": "OGN-007a/298",
             "collector_number": 7, "name": "Fury Rune", "subtitle": null, "display_name": "Fury Rune",
             "set": {"id": "OGN", "name": "Origins"}, "type": "Rune", "supertype": "Basic",
             "rarity": "Showcase", "domains": ["Fury"], "attributes": {}, "text": {}, "tags": [],
             "printing": {"alternate_art": true, "signature": false, "overnumbered": false},
             "image": {"url": "", "width": 0, "height": 0, "alt": "Riftbound Rune: Fury Rune."},
             "orientation": "portrait"}
          ]}"#;
        let mut store = Store::open_in_memory().unwrap();
        store
            .import_catalog(&Catalog::from_slice(json.as_bytes()).unwrap())
            .unwrap();
        use Board::*;
        let deck = resolve(
            &store,
            vec![
                (6, CardRef::Name("fury rune".into()), Main),
                (2, CardRef::Code("ogn-007A/298".into()), Main),
                (3, CardRef::Code("OGN-007/298".into()), Main),
                (1, CardRef::Code("NEW-001/100".into()), Main),
                (2, CardRef::Code("NEW-002/100".into()), Champion),
                (1, CardRef::Code("NEW-003/100".into()), Champion),
                (2, CardRef::Code("OGN-007/298".into()), Sideboard),
            ],
        )
        .unwrap();
        assert_eq!(
            deck.entries,
            vec![
                DeckEntry::new("OGN-007/298", 9),
                DeckEntry::new("OGN-007a/298", 2),
                DeckEntry::new("NEW-001/100", 1),
                DeckEntry::new("NEW-002/100", 1),
                DeckEntry::new("NEW-003/100", 1),
            ]
        );
        assert_eq!(deck.champion.as_deref(), Some("NEW-002/100"));
        assert_eq!(deck.sideboard, vec![DeckEntry::new("OGN-007/298", 2)]);
        let err = resolve(&store, vec![(1, CardRef::Name("Nope".into()), Main)]).unwrap_err();
        assert_eq!(err.to_string(), "unknown cards: Nope");
    }
}
