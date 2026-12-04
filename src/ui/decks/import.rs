//! Importing decks from decklist files and the clipboard.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};

use crate::models::{Deck, DeckEntry, RUNE_DECK_SIZE};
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

/// A parsed decklist.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parsed {
    pub lines: Vec<(i32, CardRef)>,
    /// Cards listed under a sideboard header, which aren't imported.
    pub sideboard: i32,
}

/// Parses a decklist: `<qty> <code> [name]` or `<qty> <name>` lines, as
/// rift-shell exports them or as other deck builders write them.
///
/// ```text
/// # Legend
/// 1 OGN-247/298 Daughter of the Void
/// Main Deck:
/// 3x Kai'Sa, Survivor
/// ```
///
/// Blank lines, `//` comments, and section headers (`# Legend`, or a line
/// ending in `:`) are skipped. A quantity may be written `3` or `3x`. Cards
/// under a sideboard header are counted but not listed: rift-shell decks
/// have no sideboard.
pub fn parse_deck_text(text: &str) -> Result<Parsed> {
    let mut out = Parsed::default();
    let mut in_sideboard = false;
    for (n, line) in text.lines().enumerate() {
        let line_num = n + 1;
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let header = line.strip_prefix('#').or_else(|| line.strip_suffix(':'));
        if let Some(header) = header {
            in_sideboard = header.trim().eq_ignore_ascii_case("sideboard");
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
        if in_sideboard {
            out.sideboard += qty;
            continue;
        }
        let rest = rest.trim();
        let first = rest.split_whitespace().next().unwrap_or_default();
        let card = if looks_like_code(first) {
            CardRef::Code(first.to_string())
        } else {
            CardRef::Name(rest.to_string())
        };
        out.lines.push((qty, card));
    }
    if out.lines.is_empty() {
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

/// Turns parsed lines into deck entries, looking codes and names up in the
/// card data. Unknown codes are kept as written (the card data may not be
/// imported yet); unknown names are an error. Repeated cards are merged.
pub fn resolve(store: &Store, lines: Vec<(i32, CardRef)>) -> Result<Vec<DeckEntry>> {
    let mut entries: Vec<DeckEntry> = Vec::new();
    let mut unknown = Vec::new();
    for (qty, card) in lines {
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
        match entries.iter_mut().find(|e| e.card_code == code) {
            Some(e) => e.quantity += qty,
            None => entries.push(DeckEntry::new(code, qty)),
        }
    }
    if !unknown.is_empty() {
        bail!("unknown cards: {}", unknown.join(", "));
    }
    Ok(entries)
}

/// A deck imported: its name, and the sideboard cards left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub name: String,
    pub sideboard: i32,
}

/// Parses, resolves and saves a decklist. Without a `name`, the deck is
/// named after its legend.
fn import_text(store: SharedStore, name: Option<String>, text: Result<String>) -> Msg {
    let result = (|| -> Result<Imported> {
        let parsed = parse_deck_text(&text?)?;
        let mut store = store.lock();
        let entries = resolve(&store, parsed.lines)?;
        let name = match name {
            Some(name) => name,
            None => {
                let codes: Vec<String> = entries.iter().map(|e| e.card_code.clone()).collect();
                let cards = store.get_cards_by_code_map(&codes)?;
                entries
                    .iter()
                    .filter_map(|e| cards.get(&e.card_code))
                    .find(|c| c.is_legend())
                    .map_or_else(
                        || format!("Deck {:04}", rand::random_range(0..10000)),
                        |c| c.display_name.clone(),
                    )
            }
        };
        let mut deck = Deck {
            name,
            entries,
            ..Default::default()
        };
        store.save_deck(&mut deck).context("save")?;
        Ok(Imported {
            name: deck.name,
            sideboard: parsed.sideboard,
        })
    })();
    Msg::DeckImported(result.map_err(err_string))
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

pub fn import_clipboard_cmd(store: SharedStore) -> Cmd {
    Cmd::task(move || import_text(store, None, read_clipboard().context("clipboard")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Catalog;

    #[test]
    fn parses_decklists() {
        let parsed = parse_deck_text(
            "# Legend\r\n1 OGN-247/298 Daughter of the Void\r\n\r\nMain Deck:\n\
             3x Kai'Sa - Survivor\n// note\n2 ogn-007a/298\n1 UNL-T04 Buff\n\
             6 RAD-R01 Fury Rune\n2 One-Two Punch\n",
        )
        .unwrap();
        assert_eq!(parsed.sideboard, 0);
        assert_eq!(
            parsed.lines,
            vec![
                (1, CardRef::Code("OGN-247/298".into())),
                (3, CardRef::Name("Kai'Sa - Survivor".into())),
                (2, CardRef::Code("ogn-007a/298".into())),
                (1, CardRef::Code("UNL-T04".into())),
                (6, CardRef::Code("RAD-R01".into())),
                (2, CardRef::Name("One-Two Punch".into())),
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
        assert!(err("Sideboard:\n2 Gust\n").contains("no cards"));
    }

    #[test]
    fn skips_the_sideboard() {
        let parsed = parse_deck_text(
            "Legend:\n1 Vex, Gloomist\n\nSideboard:\n2 Decree of Focus\n1 Gust\n\
             \nRunes:\n6 Calm Rune\n# Sideboard\n1 Hush\n",
        )
        .unwrap();
        assert_eq!(
            parsed.lines,
            vec![
                (1, CardRef::Name("Vex, Gloomist".into())),
                (6, CardRef::Name("Calm Rune".into())),
            ]
        );
        assert_eq!(parsed.sideboard, 4);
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
        let entries = resolve(
            &store,
            vec![
                (6, CardRef::Name("fury rune".into())),
                (2, CardRef::Code("ogn-007A/298".into())),
                (3, CardRef::Code("OGN-007/298".into())),
                (1, CardRef::Code("NEW-001/100".into())),
            ],
        )
        .unwrap();
        assert_eq!(
            entries,
            vec![
                DeckEntry::new("OGN-007/298", 9),
                DeckEntry::new("OGN-007a/298", 2),
                DeckEntry::new("NEW-001/100", 1),
            ]
        );
        let err = resolve(&store, vec![(1, CardRef::Name("Nope".into()))]).unwrap_err();
        assert_eq!(err.to_string(), "unknown cards: Nope");
    }
}
