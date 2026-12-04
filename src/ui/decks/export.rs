//! Exporting decks: decklist files, clipboard copies, PNG images.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use anyhow::{Context, Result, anyhow};

use crate::models::{Card, Deck, Zone};
use crate::ui::msg::{Cmd, ExportOutcome, Msg, err_string};

/// The decklist format: one `<qty> <code> <name>` line per card, under a
/// `#` comment header for each part of the deck:
///
/// ```text
/// # Legend
/// 1 OGN-247/298 Daughter of the Void
/// # Main Deck
/// 3 OGN-039/298 Kai'Sa - Survivor
/// # Battlefields
/// 1 OGN-289/298 Altar to Unity
/// # Runes
/// 6 OGN-007/298 Fury Rune
/// ```
///
/// Cards missing from `cards` are listed under the main deck by code.
pub fn format_deck_list(deck: &Deck, cards: &HashMap<String, Card>) -> String {
    let mut out = String::new();
    for zone in Zone::ALL {
        let lines: Vec<String> = deck
            .entries
            .iter()
            .filter(|e| e.quantity > 0)
            .filter(|e| cards.get(&e.card_code).map_or(Zone::Main, Zone::of) == zone)
            .map(|e| {
                let name = cards
                    .get(&e.card_code)
                    .map_or(e.card_code.as_str(), |c| c.display_name.as_str());
                format!("{} {} {}\n", e.quantity, e.card_code, name)
            })
            .collect();
        if lines.is_empty() {
            continue;
        }
        out.push_str(&format!("# {}\n", zone.label()));
        out.extend(lines);
    }
    out
}

pub fn export_deck_cmd(deck: Deck, list: String) -> Cmd {
    Cmd::task(move || {
        let path = format!("{}.txt", sanitize_filename(&deck.name));
        let result = std::fs::write(&path, list)
            .with_context(|| format!("write {path}"))
            .map(|()| ExportOutcome::File(path));
        Msg::Exported(result.map_err(err_string))
    })
}

/// One clipboard handle for the app's lifetime: on X11/Wayland the copied
/// text is served by its owner and vanishes if the handle is dropped.
static CLIPBOARD: LazyLock<Mutex<Option<arboard::Clipboard>>> = LazyLock::new(Default::default);

fn write_clipboard(text: String) -> Result<()> {
    let mut guard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(arboard::Clipboard::new().map_err(|e| anyhow!("{e}"))?);
    }
    let clipboard = guard.as_mut().expect("initialized above");
    clipboard.set_text(text).map_err(|e| anyhow!("{e}"))
}

/// The clipboard's text.
pub fn read_clipboard() -> Result<String> {
    let mut guard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(arboard::Clipboard::new().map_err(|e| anyhow!("{e}"))?);
    }
    let clipboard = guard.as_mut().expect("initialized above");
    clipboard.get_text().map_err(|e| anyhow!("{e}"))
}

pub fn copy_to_clipboard_cmd(text: String, note: &'static str) -> Cmd {
    Cmd::task(move || {
        let result = write_clipboard(text)
            .context("clipboard")
            .map(|()| ExportOutcome::Copied(note.into()));
        Msg::Exported(result.map_err(err_string))
    })
}

/// A filesystem-safe, lowercase, hyphenated version of a deck name.
pub fn sanitize_filename(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if matches!(c, ' ' | '-' | '_') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    if out.is_empty() {
        "deck".into()
    } else {
        out.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CardType, DeckEntry};

    #[test]
    fn decklist_groups_by_zone() {
        let card = |code: &str, name: &str, t: CardType| Card {
            public_code: code.into(),
            display_name: name.into(),
            types: vec![t],
            ..Default::default()
        };
        let cards: HashMap<String, Card> = [
            card("OGN-007/298", "Fury Rune", CardType::Rune),
            card("OGN-001/298", "Blazing Scorcher", CardType::Unit),
            card("OGN-247/298", "Daughter of the Void", CardType::Legend),
        ]
        .into_iter()
        .map(|c| (c.public_code.clone(), c))
        .collect();
        let deck = Deck {
            entries: vec![
                DeckEntry::new("OGN-007/298", 12),
                DeckEntry::new("OGN-001/298", 3),
                DeckEntry::new("XXX-001/001", 1),
                DeckEntry::new("OGN-247/298", 1),
            ],
            ..Default::default()
        };
        assert_eq!(
            format_deck_list(&deck, &cards),
            "# Legend\n1 OGN-247/298 Daughter of the Void\n\
             # Main Deck\n3 OGN-001/298 Blazing Scorcher\n1 XXX-001/001 XXX-001/001\n\
             # Runes\n12 OGN-007/298 Fury Rune\n"
        );
    }

    #[test]
    fn sanitizes_filenames() {
        assert_eq!(sanitize_filename("  Kai'Sa Tempo v2! "), "kaisa-tempo-v2");
        assert_eq!(sanitize_filename("--__--"), "deck");
        assert_eq!(sanitize_filename("Ξ Deck"), "ξ-deck");
    }
}
