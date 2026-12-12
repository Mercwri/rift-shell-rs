//! Exporting decks: decklist files, clipboard copies, PNG images.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use anyhow::{Context, Result, anyhow};

use crate::models::{Card, Deck, DeckEntry, Zone};
use crate::ui::msg::{Cmd, ExportOutcome, Msg, err_string};

/// The decklist format: one `<qty> <code> <name>` line per card, under a
/// `#` comment header for each part of the deck:
///
/// ```text
/// # Legend
/// 1 OGN-251/298 Jinx, Loose Cannon
/// # Champion
/// 1 OGN-030/298 Jinx - Demolitionist
/// # Main Deck
/// 2 OGN-030/298 Jinx - Demolitionist
/// # Battlefields
/// 1 OGN-275/298 Altar to Unity
/// # Runes
/// 6 OGN-007/298 Fury Rune
/// # Sideboard
/// 2 OGN-004/298 Cleave
/// # Tokens
/// 1 UNL-T01 Baron Pit
/// ```
///
/// Cards missing from `cards` are listed under the main deck by code.
pub fn format_deck_list(deck: &Deck, cards: &HashMap<String, Card>) -> String {
    let mut out = String::new();
    for (title, entries) in deck_sections(deck, cards) {
        out.push_str(&format!("# {title}\n"));
        for e in &entries {
            out.push_str(&format!(
                "{} {} {}\n",
                e.quantity,
                e.card_code,
                card_name(e, cards)
            ));
        }
    }
    out
}

/// A deck entry's card name, or its code if the card isn't known.
pub fn card_name<'a>(e: &'a DeckEntry, cards: &'a HashMap<String, Card>) -> &'a str {
    cards
        .get(&e.card_code)
        .map_or(e.card_code.as_str(), |c| c.display_name.as_str())
}

/// The deck's parts in decklist order (legend, champion, main deck,
/// battlefields, runes, sideboard, tokens), leaving out empty ones.
pub fn deck_sections(
    deck: &Deck,
    cards: &HashMap<String, Card>,
) -> Vec<(&'static str, Vec<DeckEntry>)> {
    let zone_of = |e: &&DeckEntry| cards.get(&e.card_code).map_or(Zone::Main, Zone::of);
    let in_zone = |zone: Zone| -> Vec<DeckEntry> {
        deck.entries
            .iter()
            .filter(|e| e.quantity > 0 && zone_of(e) == zone)
            .cloned()
            .collect()
    };
    let counted = |entries: &[DeckEntry]| -> Vec<DeckEntry> {
        entries.iter().filter(|e| e.quantity > 0).cloned().collect()
    };
    let champion: Vec<DeckEntry> = deck
        .champion
        .iter()
        .map(|c| DeckEntry::new(c.clone(), 1))
        .collect();
    vec![
        (Zone::Legend.label(), in_zone(Zone::Legend)),
        ("Champion", champion),
        (Zone::Main.label(), in_zone(Zone::Main)),
        (Zone::Battlefield.label(), in_zone(Zone::Battlefield)),
        (Zone::Rune.label(), in_zone(Zone::Rune)),
        ("Sideboard", counted(&deck.sideboard)),
        ("Tokens", counted(&deck.tokens)),
    ]
    .into_iter()
    .filter(|(_, entries)| !entries.is_empty())
    .collect()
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

/// Copies `deck`'s deck code to the clipboard. If the clipboard can't be
/// reached, the message shows the code instead.
pub fn copy_deck_code_cmd(deck: &Deck) -> Cmd {
    let code = crate::models::deckcode::CodeDeck::of(deck)
        .and_then(|c| crate::models::deckcode::encode(&c));
    Cmd::task(move || {
        let result = code.and_then(|code| match write_clipboard(code.clone()) {
            Ok(()) => Ok(ExportOutcome::Copied(format!(
                "Deck code copied to the clipboard: {code}"
            ))),
            Err(e) => Err(anyhow!("clipboard: {e}; the deck code is {code}")),
        });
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
            card("OGN-039/298", "Kai'Sa - Survivor", CardType::Unit),
        ]
        .into_iter()
        .map(|c| (c.public_code.clone(), c))
        .collect();
        let deck = Deck {
            champion: Some("OGN-039/298".into()),
            entries: vec![
                DeckEntry::new("OGN-007/298", 12),
                DeckEntry::new("OGN-001/298", 3),
                DeckEntry::new("XXX-001/001", 1),
                DeckEntry::new("OGN-247/298", 1),
            ],
            sideboard: vec![DeckEntry::new("OGN-001/298", 1)],
            tokens: vec![DeckEntry::new("UNL-T01", 1)],
            ..Default::default()
        };
        assert_eq!(
            format_deck_list(&deck, &cards),
            "# Legend\n1 OGN-247/298 Daughter of the Void\n\
             # Champion\n1 OGN-039/298 Kai'Sa - Survivor\n\
             # Main Deck\n3 OGN-001/298 Blazing Scorcher\n1 XXX-001/001 XXX-001/001\n\
             # Runes\n12 OGN-007/298 Fury Rune\n\
             # Sideboard\n1 OGN-001/298 Blazing Scorcher\n\
             # Tokens\n1 UNL-T01 UNL-T01\n"
        );
    }

    #[test]
    fn sanitizes_filenames() {
        assert_eq!(sanitize_filename("  Kai'Sa Tempo v2! "), "kaisa-tempo-v2");
        assert_eq!(sanitize_filename("--__--"), "deck");
        assert_eq!(sanitize_filename("Ξ Deck"), "ξ-deck");
    }
}
