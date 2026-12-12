//! Renders a deck as a phone-sized PNG note: the decklist by section, then
//! the cards (other than runes) still missing from the collection, to send to yourself and
//! read while trading or shopping.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};
use image::{Rgba, RgbaImage};

use super::export::{card_name, deck_sections, sanitize_filename};
use super::shareimage::{BOLD, BORDER, Canvas, Face, HEADER, MUTED, REGULAR, TITLE, VALUE};
use crate::models::{Card, Deck, Delta, Need};
use crate::store::SharedStore;
use crate::ui::msg::{Cmd, ExportOutcome, Msg, err_string};

/// A phone screen's width in pixels at 3× (1080 / 3 = 360 points).
const WIDTH: i32 = 1080;
const MARGIN: i32 = 60;
/// The quantity column, right-aligned within it.
const QTY_W: i32 = 70;
const QTY_GAP: i32 = 24;
const SECTION_GAP: i32 = 40;

const MISSING: Rgba<u8> = Rgba([0xF5, 0x9E, 0x0B, 0xff]);
const COMPLETE: Rgba<u8> = Rgba([0x34, 0xD3, 0x99, 0xff]);

fn title_face() -> Face {
    Face::new(&BOLD, 60.0)
}
fn sub_face() -> Face {
    Face::new(&REGULAR, 32.0)
}
fn header_face() -> Face {
    Face::new(&BOLD, 38.0)
}
fn line_face() -> Face {
    Face::new(&REGULAR, 36.0)
}
fn note_face() -> Face {
    Face::new(&REGULAR, 28.0)
}

/// One line of the note, top to bottom.
#[derive(Debug, Clone, PartialEq)]
enum Row {
    Title(String),
    Subtitle(String),
    /// A section's name, a count on the right, and whether it's the
    /// missing cards.
    Header {
        title: String,
        count: String,
        missing: bool,
    },
    /// Copies, card name, and a muted note on the right.
    Card {
        qty: i32,
        name: String,
        note: String,
    },
    /// A full line of text in a colour.
    Text(String, Rgba<u8>),
    Gap,
}

impl Row {
    fn height(&self) -> i32 {
        match self {
            Row::Title(_) => title_face().line_height() + 4,
            Row::Subtitle(_) => sub_face().line_height(),
            Row::Header { .. } => header_face().line_height() + 22,
            Row::Card { .. } | Row::Text(..) => line_face().line_height() + 6,
            Row::Gap => SECTION_GAP,
        }
    }
}

pub fn export_note_cmd(deck: Deck, store: SharedStore) -> Cmd {
    Cmd::task(move || {
        let result = (|| -> Result<ExportOutcome> {
            let (cards, owned) = {
                let store = store.lock();
                let owned = store.get_collection().context("load the collection")?;
                // Owned printings' names too: any printing of a card counts.
                let mut codes = deck.unique_codes();
                codes.extend(owned.keys().cloned());
                codes.sort();
                codes.dedup();
                let cards = store.get_cards_by_code_map(&codes).context("load cards")?;
                (cards, owned)
            };
            let img = render_note(&deck, &cards, &owned);
            let path = format!("{}-note.png", sanitize_filename(&deck.name));
            img.save_with_format(&path, image::ImageFormat::Png)
                .with_context(|| format!("write {path}"))?;
            Ok(ExportOutcome::File(path))
        })();
        Msg::Exported(result.map_err(err_string))
    })
}

/// Draws the note: the deck's name, its sections, then what's missing
/// against `owned` (copies by printing code).
pub fn render_note(
    deck: &Deck,
    cards: &HashMap<String, Card>,
    owned: &HashMap<String, i32>,
) -> RgbaImage {
    let rows = note_rows(deck, cards, owned);
    let height = MARGIN * 2 + rows.iter().map(Row::height).sum::<i32>();
    let mut c = Canvas::new(WIDTH, height);
    let right = WIDTH - MARGIN;
    let mut y = MARGIN;
    for row in &rows {
        let h = row.height();
        match row {
            Row::Title(s) => {
                let f = title_face();
                c.text(MARGIN, y + f.ascent(), &fit(f, s, right - MARGIN), f, TITLE);
            }
            Row::Subtitle(s) => {
                let f = sub_face();
                c.text(MARGIN, y + f.ascent(), &fit(f, s, right - MARGIN), f, MUTED);
            }
            Row::Header {
                title,
                count,
                missing,
            } => {
                let f = header_face();
                let base = y + f.ascent();
                let colour = if *missing { MISSING } else { HEADER };
                c.text(MARGIN, base, title, f, colour);
                let cf = sub_face();
                c.text(right - cf.measure(count), base, count, cf, MUTED);
                let rule = base + f.descent() + 10;
                let rule_colour = if *missing { MISSING } else { BORDER };
                c.fill(MARGIN, rule, right, rule + 2, rule_colour);
            }
            Row::Card { qty, name, note } => {
                let f = line_face();
                let base = y + f.ascent();
                let q = qty.to_string();
                c.text(MARGIN + QTY_W - f.measure(&q), base, &q, f, MUTED);
                let nf = note_face();
                let note_w = if note.is_empty() {
                    0
                } else {
                    nf.measure(note) + QTY_GAP
                };
                if !note.is_empty() {
                    c.text(right - nf.measure(note), base, note, nf, MUTED);
                }
                let x = MARGIN + QTY_W + QTY_GAP;
                c.text(x, base, &fit(f, name, right - x - note_w), f, VALUE);
            }
            Row::Text(s, colour) => {
                let f = line_face();
                c.text(
                    MARGIN,
                    y + f.ascent(),
                    &fit(f, s, right - MARGIN),
                    f,
                    *colour,
                );
            }
            Row::Gap => {}
        }
        y += h;
    }
    c.img
}

fn note_rows(deck: &Deck, cards: &HashMap<String, Card>, owned: &HashMap<String, i32>) -> Vec<Row> {
    let mut rows = vec![Row::Title(deck.name.clone())];
    let total: i32 = deck.slots().iter().map(|s| s.quantity).sum();
    rows.push(Row::Subtitle(format!(
        "{total} cards · {}",
        chrono::Local::now().format("%-d %b %Y")
    )));

    for (title, entries) in deck_sections(deck, cards) {
        let count: i32 = entries.iter().map(|e| e.quantity).sum();
        rows.push(Row::Gap);
        rows.push(Row::Header {
            title: title.to_string(),
            count: count.to_string(),
            missing: false,
        });
        rows.extend(entries.iter().map(|e| Row::Card {
            qty: e.quantity,
            name: card_name(e, cards).to_string(),
            note: String::new(),
        }));
    }

    // Runes are left out: they're easy to come by.
    let runes: HashSet<&str> = cards
        .values()
        .filter(|c| c.is_rune())
        .map(|c| c.display_name.as_str())
        .collect();
    let delta = Delta::new(deck, owned, |code| {
        cards.get(code).map(|c| c.display_name.as_str())
    });
    let missing: Vec<&Need> = delta
        .needs
        .iter()
        .filter(|n| n.short() > 0 && !runes.contains(n.name.as_str()))
        .collect();
    let short: i32 = missing.iter().map(|n| n.short()).sum();
    rows.push(Row::Gap);
    rows.push(Row::Header {
        title: "Missing".into(),
        count: match short {
            0 => String::new(),
            n => format!("{n} to get"),
        },
        missing: true,
    });
    if missing.is_empty() {
        rows.push(Row::Text("Nothing: you own every card.".into(), COMPLETE));
    } else {
        rows.extend(missing.into_iter().map(|n| Row::Card {
            qty: n.short(),
            name: n.name.clone(),
            note: format!("have {}/{}", n.owned, n.needed),
        }));
    }
    rows
}

/// `s`, cut short with "…" if it's wider than `max` pixels.
fn fit(face: Face, s: &str, max: i32) -> String {
    if face.measure(s) <= max {
        return s.to_string();
    }
    let mut out: String = s.to_string();
    while !out.is_empty() && face.measure(&format!("{out}…")) > max {
        out.pop();
    }
    format!("{}…", out.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CardType, DeckEntry};

    fn card(code: &str, name: &str, t: CardType) -> Card {
        Card {
            public_code: code.into(),
            display_name: name.into(),
            types: vec![t],
            ..Default::default()
        }
    }

    fn fixture() -> (Deck, HashMap<String, Card>) {
        let cards: HashMap<String, Card> = [
            card(
                "OGN-247/298",
                "Kai'Sa, Daughter of the Void",
                CardType::Legend,
            ),
            card("OGN-001/298", "Cleave", CardType::Spell),
            card("OGN-001a/298", "Cleave", CardType::Spell),
            card("OGN-010/298", "Blazing Scorcher", CardType::Unit),
            card("OGN-007/298", "Fury Rune", CardType::Rune),
        ]
        .into_iter()
        .map(|c| (c.public_code.clone(), c))
        .collect();
        let deck = Deck {
            name: "Kai'Sa Tempo".into(),
            entries: vec![
                DeckEntry::new("OGN-247/298", 1),
                DeckEntry::new("OGN-001/298", 3),
                DeckEntry::new("OGN-010/298", 2),
                // Never owned, but runes aren't listed as missing.
                DeckEntry::new("OGN-007/298", 6),
            ],
            sideboard: vec![DeckEntry::new("OGN-001/298", 1)],
            ..Default::default()
        };
        (deck, cards)
    }

    #[test]
    fn lists_the_deck_then_what_is_missing() {
        let (deck, cards) = fixture();
        // Two Cleaves, one of them the alternate art: any printing counts.
        let owned = HashMap::from([
            ("OGN-001/298".into(), 1),
            ("OGN-001a/298".into(), 1),
            ("OGN-247/298".into(), 1),
        ]);
        let rows = note_rows(&deck, &cards, &owned);
        let headers: Vec<&str> = rows
            .iter()
            .filter_map(|r| match r {
                Row::Header { title, .. } => Some(title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            headers,
            ["Legend", "Main Deck", "Runes", "Sideboard", "Missing"]
        );

        let missing_at = rows
            .iter()
            .position(|r| matches!(r, Row::Header { missing: true, .. }))
            .unwrap();
        assert_eq!(
            rows[missing_at],
            Row::Header {
                title: "Missing".into(),
                count: "4 to get".into(),
                missing: true
            }
        );
        // Deck order; the main deck and sideboard Cleaves count together.
        assert_eq!(
            rows[missing_at + 1..],
            [
                Row::Card {
                    qty: 2,
                    name: "Cleave".into(),
                    note: "have 2/4".into()
                },
                Row::Card {
                    qty: 2,
                    name: "Blazing Scorcher".into(),
                    note: "have 0/2".into()
                },
            ]
        );
    }

    #[test]
    fn says_so_when_nothing_is_missing() {
        let (deck, cards) = fixture();
        let owned = HashMap::from([
            ("OGN-247/298".into(), 1),
            ("OGN-001/298".into(), 4),
            ("OGN-010/298".into(), 3),
        ]);
        let rows = note_rows(&deck, &cards, &owned);
        assert!(matches!(rows.last(), Some(Row::Text(s, _)) if s.starts_with("Nothing")));

        // Phone width, and tall enough for every row.
        let img = render_note(&deck, &cards, &owned);
        assert_eq!(img.width() as i32, WIDTH);
        assert_eq!(
            img.height() as i32,
            MARGIN * 2 + rows.iter().map(Row::height).sum::<i32>()
        );
    }

    #[test]
    fn long_names_are_cut_to_fit() {
        let f = line_face();
        let long = "A very long card name that cannot possibly fit on one line of a phone";
        let cut = fit(f, long, 400);
        assert!(cut.ends_with('…'));
        assert!(f.measure(&cut) <= 400);
        assert_eq!(fit(f, "Cleave", 400), "Cleave");
    }
}
