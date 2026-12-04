//! Renders a deck as a shareable PNG: a grid of card thumbnails with counts,
//! then energy curve, power curve, power and champion panels mirroring the
//! analysis screen.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use anyhow::{Context, Result};
use image::{Rgba, RgbaImage, imageops::FilterType};

use super::export::sanitize_filename;
use crate::models::{
    Board, Card, Deck, MAIN_DECK_MIN, MAX_SIGNATURE_CARDS, Slot, Zone, chosen_champion, legend,
    validate_deck,
};
use crate::stats;
use crate::store::SharedStore;
use crate::ui::curve::{self, Axis, Glyphs};
use crate::ui::deckview;
use crate::ui::library::art::{decode_image, download_art, local_name};
use crate::ui::msg::{Cmd, ExportOutcome, Msg, err_string};
use crate::ui::text::truncate;

// Colors mirror the TUI palette so the image matches it.
const BG_BASE: Rgba<u8> = Rgba([0x11, 0x18, 0x27, 0xff]);
const BG_PANEL: Rgba<u8> = Rgba([0x1F, 0x29, 0x37, 0xff]);
const BORDER: Rgba<u8> = Rgba([0x4B, 0x55, 0x63, 0xff]);
const TITLE: Rgba<u8> = Rgba([0xFF, 0xFF, 0xFF, 0xff]);
const HEADER: Rgba<u8> = Rgba([0xF9, 0xFA, 0xFB, 0xff]);
const MUTED: Rgba<u8> = Rgba([0x9C, 0xA3, 0xAF, 0xff]);
const VALUE: Rgba<u8> = Rgba([0xD1, 0xD5, 0xDB, 0xff]);

// The Go fonts (BSD-licensed; see assets/fonts/LICENSE).
static REGULAR: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../../../assets/fonts/Go-Regular.ttf"))
        .expect("embedded Go-Regular.ttf is valid")
});
static BOLD: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../../../assets/fonts/Go-Bold.ttf"))
        .expect("embedded Go-Bold.ttf is valid")
});
static MONO: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../../../assets/fonts/Go-Mono.ttf"))
        .expect("embedded Go-Mono.ttf is valid")
});

const THUMB_W: i32 = 132;
const CELL_GAP: i32 = 16;
const QTY_LABEL_H: i32 = 30;
const MARGIN: i32 = 28;
const TITLE_H: i32 = 60;
const PANEL_GAP: i32 = 20;
const PANEL_H: i32 = 300;
const PANEL_MIN_W: i32 = 240;
const PANEL_PAD: i32 = 14;

/// Card aspect ratio: 63×88 mm.
fn thumb_h() -> i32 {
    (f64::from(THUMB_W) * 88.0 / 63.0).round() as i32
}

/// A font at a size in pixels per em (as with a 72 DPI point size).
#[derive(Clone, Copy)]
struct Face {
    font: &'static FontRef<'static>,
    scale: PxScale,
}

impl Face {
    fn new(font: &'static FontRef<'static>, size: f32) -> Self {
        // ab_glyph scales by ascent-descent; convert from an em size.
        let units_per_em = font.units_per_em().unwrap_or(1000.0);
        let scale = PxScale::from(size * font.height_unscaled() / units_per_em);
        Self { font, scale }
    }

    fn ascent(&self) -> i32 {
        self.font.as_scaled(self.scale).ascent().ceil() as i32
    }

    fn descent(&self) -> i32 {
        (-self.font.as_scaled(self.scale).descent()).ceil() as i32
    }

    fn line_height(&self) -> i32 {
        let f = self.font.as_scaled(self.scale);
        (f.ascent() - f.descent() + f.line_gap()).ceil() as i32
    }

    fn measure(&self, s: &str) -> i32 {
        let f = self.font.as_scaled(self.scale);
        let mut w = 0.0;
        let mut prev = None;
        for c in s.chars() {
            let id = f.glyph_id(c);
            if let Some(p) = prev {
                w += f.kern(p, id);
            }
            w += f.h_advance(id);
            prev = Some(id);
        }
        w.round() as i32
    }
}

/// An RGBA buffer with text/shape helpers.
struct Canvas {
    img: RgbaImage,
}

impl Canvas {
    fn new(w: i32, h: i32) -> Self {
        Self {
            img: RgbaImage::from_pixel(w.max(1) as u32, h.max(1) as u32, BG_BASE),
        }
    }

    fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, col: Rgba<u8>) {
        let (w, h) = (self.img.width() as i32, self.img.height() as i32);
        for y in y0.max(0)..y1.min(h) {
            for x in x0.max(0)..x1.min(w) {
                self.img.put_pixel(x as u32, y as u32, col);
            }
        }
    }

    fn stroke_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, col: Rgba<u8>, t: i32) {
        self.fill(x0, y0, x1, y0 + t, col);
        self.fill(x0, y1 - t, x1, y1, col);
        self.fill(x0, y0, x0 + t, y1, col);
        self.fill(x1 - t, y0, x1, y1, col);
    }

    /// Draws `s` with its baseline at (x, y).
    fn text(&mut self, x: i32, y: i32, s: &str, face: Face, col: Rgba<u8>) {
        let f = face.font.as_scaled(face.scale);
        let (w, h) = (self.img.width() as i32, self.img.height() as i32);
        let mut caret = x as f32;
        let mut prev = None;
        for c in s.chars() {
            let id = f.glyph_id(c);
            if let Some(p) = prev {
                caret += f.kern(p, id);
            }
            let glyph = id.with_scale_and_position(face.scale, point(caret, y as f32));
            caret += f.h_advance(id);
            prev = Some(id);
            let Some(outline) = f.outline_glyph(glyph) else {
                continue;
            };
            let bounds = outline.px_bounds();
            outline.draw(|gx, gy, coverage| {
                let px = bounds.min.x as i32 + gx as i32;
                let py = bounds.min.y as i32 + gy as i32;
                if px < 0 || py < 0 || px >= w || py >= h {
                    return;
                }
                let dst = self.img.get_pixel_mut(px as u32, py as u32);
                let a = coverage.clamp(0.0, 1.0);
                for i in 0..3 {
                    dst.0[i] =
                        (f32::from(col.0[i]) * a + f32::from(dst.0[i]) * (1.0 - a)).round() as u8;
                }
            });
        }
    }

    fn text_centered(&mut self, cx: i32, y: i32, s: &str, face: Face, col: Rgba<u8>) {
        let w = face.measure(s);
        self.text(cx - w / 2, y, s, face, col);
    }

    /// Scales `src` into the rectangle and composites it over the canvas.
    fn image(&mut self, src: &RgbaImage, x: i32, y: i32, w: i32, h: i32) {
        let scaled = image::imageops::resize(src, w as u32, h as u32, FilterType::CatmullRom);
        image::imageops::overlay(&mut self.img, &scaled, x.into(), y.into());
    }

    fn placeholder_thumb(&mut self, x: i32, y: i32, w: i32, h: i32, label: &str) {
        self.fill(x, y, x + w, y + h, BG_PANEL);
        let face = Face::new(&REGULAR, 13.0);
        self.text_centered(x + w / 2, y + h / 2, &truncate(label, 12), face, MUTED);
    }

    fn panel(&mut self, x: i32, y: i32, w: i32, h: i32, title: &str, lines: &[String]) {
        self.fill(x, y, x + w, y + h, BG_PANEL);
        self.stroke_rect(x, y, x + w, y + h, BORDER, 2);

        let title_face = Face::new(&BOLD, 18.0);
        let body = Face::new(&MONO, 13.0);
        let ty = y + PANEL_PAD + title_face.ascent();
        self.text(x + PANEL_PAD, ty, title, title_face, HEADER);

        let div_y = ty + title_face.descent() + 10;
        self.fill(x + PANEL_PAD, div_y, x + w - PANEL_PAD, div_y + 1, BORDER);

        let mut cy = div_y + 10 + body.ascent();
        for line in lines {
            if cy > y + h - PANEL_PAD {
                break;
            }
            self.text(x + PANEL_PAD, cy, line, body, VALUE);
            cy += body.line_height();
        }
    }
}

/// Loads full card data for the deck, renders the PNG, and writes it to the
/// working directory.
pub fn export_image_cmd(deck: Deck, store: SharedStore, image_dir: Option<PathBuf>) -> Cmd {
    Cmd::task(move || {
        let result = (|| -> Result<ExportOutcome> {
            let codes = deck.unique_codes();
            let cards = store
                .lock()
                .get_cards_by_code_map(&codes)
                .context("load cards")?;
            let img = render_deck_image(&deck, &cards, image_dir.as_deref());
            let path = format!("{}.png", sanitize_filename(&deck.name));
            img.save_with_format(&path, image::ImageFormat::Png)
                .with_context(|| format!("write {path}"))?;
            Ok(ExportOutcome::File(path))
        })();
        Msg::Exported(result.map_err(err_string))
    })
}

/// Lays out the deck as a title, a grid of card thumbnails with quantity
/// labels, and a row of four panels (energy and power curves, power and
/// runes by domain, champion and legality).
pub fn render_deck_image(
    deck: &Deck,
    cards: &HashMap<String, Card>,
    image_dir: Option<&Path>,
) -> RgbaImage {
    ensure_art_downloaded(deck, cards, image_dir);

    let n = deck.slots().len().max(1) as i32;
    let cols = (f64::from(n) * 1.4).sqrt().ceil().clamp(1.0, f64::from(n)) as i32;
    let rows = (n + cols - 1) / cols;

    let thumb_h = thumb_h();
    let cell_w = THUMB_W + CELL_GAP;
    let cell_h = thumb_h + QTY_LABEL_H + CELL_GAP;
    let grid_w = cols * cell_w + CELL_GAP;
    let grid_h = rows * cell_h + CELL_GAP;

    let energy_lines = curve_grid_lines(curve::ENERGY, deck, cards);
    let power_curve_lines = curve_grid_lines(curve::POWER, deck, cards);
    let power_lines = power_lines(deck, cards);
    let deck_lines = deck_lines(deck, cards);

    let body = Face::new(&MONO, 13.0);
    let widest = [&energy_lines, &power_curve_lines, &power_lines, &deck_lines]
        .iter()
        .flat_map(|ls| ls.iter())
        .map(|l| body.measure(l))
        .max()
        .unwrap_or(0);
    let min_panel_w = (widest + PANEL_PAD * 2).max(PANEL_MIN_W);

    let canvas_w = (grid_w + MARGIN * 2).max(min_panel_w * 4 + PANEL_GAP * 3 + MARGIN * 2);
    let canvas_h = MARGIN + TITLE_H + grid_h + PANEL_GAP + PANEL_H + MARGIN;
    let mut c = Canvas::new(canvas_w, canvas_h);

    // Title
    let title_face = Face::new(&BOLD, 32.0);
    let baseline = MARGIN + title_face.ascent();
    c.text(MARGIN, baseline, &deck.name, title_face, TITLE);
    let sub_face = Face::new(&REGULAR, 18.0);
    let sub = format!(
        "{} / {MAIN_DECK_MIN} main deck",
        deck.zone_count(Zone::Main, cards)
    );
    let sub_w = sub_face.measure(&sub);
    c.text(canvas_w - MARGIN - sub_w, baseline, &sub, sub_face, MUTED);

    // Card grid
    let grid_top = MARGIN + TITLE_H;
    let qty_face = Face::new(&MONO, 15.0);
    let empty = Card::default();
    for (i, e) in sorted_entries_for_export(deck, cards).iter().enumerate() {
        let (col, row) = (i as i32 % cols, i as i32 / cols);
        let x = MARGIN + CELL_GAP + col * cell_w;
        let y = grid_top + CELL_GAP + row * cell_h;

        let card = cards.get(&e.card_code).unwrap_or(&empty);
        match load_card_thumb(image_dir, card) {
            Some(thumb) => c.image(&thumb, x, y, THUMB_W, thumb_h),
            None => c.placeholder_thumb(x, y, THUMB_W, thumb_h, &e.card_code),
        }
        c.stroke_rect(x, y, x + THUMB_W, y + thumb_h, BORDER, 2);

        // The chosen champion and the sideboard are marked.
        let label = match e.board {
            Board::Champion => format!("{} chosen", e.card_code),
            Board::Main => format!("{} ×{}", e.card_code, e.quantity),
            Board::Sideboard => format!("SB {} ×{}", e.card_code, e.quantity),
        };
        c.text_centered(
            x + THUMB_W / 2,
            y + thumb_h + QTY_LABEL_H - 10,
            &label,
            qty_face,
            VALUE,
        );
    }

    // Bottom panels: energy curve · power curve · power and runes ·
    // champion and legality
    let panel_y = grid_top + grid_h + PANEL_GAP;
    let panel_w = (canvas_w - MARGIN * 2 - PANEL_GAP * 3) / 4;
    let panels = [
        ("Energy curve", &energy_lines),
        ("Power curve", &power_curve_lines),
        ("Power and runes", &power_lines),
        ("Deck", &deck_lines),
    ];
    for (i, (title, lines)) in panels.into_iter().enumerate() {
        let x = MARGIN + i as i32 * (panel_w + PANEL_GAP);
        c.panel(x, panel_y, panel_w, PANEL_H, title, lines);
    }

    c.img
}

/// Entries ordered for the image grid as the deck window shows them —
/// legend, champions, units, spells, gear, battlefields, runes — leaving the
/// player's own order untouched.
fn sorted_entries_for_export(deck: &Deck, cards: &HashMap<String, Card>) -> Vec<Slot> {
    deckview::ordered(deck, cards)
}

/// Best-effort fetch of missing card art so the grid doesn't show
/// placeholders for cards the library screen hasn't displayed yet.
fn ensure_art_downloaded(deck: &Deck, cards: &HashMap<String, Card>, image_dir: Option<&Path>) {
    let Some(dir) = image_dir else {
        return;
    };
    for code in deck.unique_codes() {
        let Some(card) = cards.get(&code) else {
            continue;
        };
        let Some(name) = local_name(&card.image.url) else {
            continue;
        };
        let local = dir.join(name);
        if !local.exists() {
            // Best-effort; a placeholder shows on failure.
            let _ = download_art(&local, &card.image.url);
        }
    }
}

/// A card's cached art, turned upright if it's printed sideways so it fills
/// a portrait cell.
fn load_card_thumb(image_dir: Option<&Path>, card: &Card) -> Option<RgbaImage> {
    let name = local_name(&card.image.url)?;
    let img = decode_image(&image_dir?.join(name))?.to_rgba8();
    Some(if img.width() > img.height() {
        image::imageops::rotate90(&img)
    } else {
        img
    })
}

/// The main deck's cost × type grid along `axis`, plus a bar chart, in
/// ASCII.
fn curve_grid_lines(axis: Axis, deck: &Deck, cards: &HashMap<String, Card>) -> Vec<String> {
    let d = deckview::curve(axis, deck, cards);
    let mut lines = d.grid_text(Glyphs::Ascii);
    lines.extend(d.bars_text(4, Glyphs::Ascii));
    lines
}

/// Per domain: main-deck cards, cards with a power cost, total power, and
/// runes.
fn power_lines(deck: &Deck, cards: &HashMap<String, Card>) -> Vec<String> {
    let rows = stats::domain_rows(deck, cards);
    if rows.is_empty() {
        return vec!["No legend yet.".into()];
    }
    let mut lines = vec![format!(
        "{:<9}{:>6}{:>6}{:>6}{:>6}",
        "", "Cards", "Power", "Sum", "Runes"
    )];
    for r in rows {
        lines.push(format!(
            "{:<9}{:>6}{:>6}{:>6}{:>6}",
            r.domain.as_str(),
            r.cards,
            r.power_cards,
            r.power_total,
            r.runes
        ));
    }
    lines
}

/// The legend, chosen champion, signature count and the rule check.
fn deck_lines(deck: &Deck, cards: &HashMap<String, Card>) -> Vec<String> {
    const NAME_W: usize = 26;
    let name =
        |c: Option<&Card>| c.map_or("none".to_string(), |c| truncate(&c.display_name, NAME_W));
    let signatures: i32 = deck
        .entries
        .iter()
        .filter(|e| cards.get(&e.card_code).is_some_and(Card::is_signature))
        .map(|e| e.quantity)
        .sum();
    let mut lines = vec![
        format!("Legend:     {}", name(legend(deck, cards))),
        format!("Champion:   {}", name(chosen_champion(deck, cards))),
        format!("Signatures: {signatures} / {MAX_SIGNATURE_CARDS}"),
        String::new(),
    ];
    let result = validate_deck(Some(deck), cards);
    if result.valid {
        lines.push("Legal deck".into());
    } else {
        lines.extend(
            result
                .errors
                .iter()
                .map(|e| format!("x {}", truncate(&e.message, NAME_W + 10))),
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CardType, DeckEntry, Domain, Supertype};

    #[test]
    fn renders_image_with_placeholders() {
        let card = |code: &str, t: CardType, power: Option<u8>| Card {
            public_code: code.into(),
            display_name: code.into(),
            types: vec![t],
            domains: vec![Domain::Fury],
            energy: Some(2),
            power,
            ..Default::default()
        };
        let mut legend = card("OGN-247/298", CardType::Legend, None);
        legend.energy = None;
        legend.champion = Some("Kai'Sa".into());
        let mut champ = card("OGN-039/298", CardType::Unit, Some(1));
        champ.supertype = Some(Supertype::Champion);
        champ.champion = Some("Kai'Sa".into());
        let cards: HashMap<String, Card> =
            [legend, champ, card("OGN-001/298", CardType::Spell, Some(1))]
                .into_iter()
                .map(|c| (c.public_code.clone(), c))
                .collect();
        let deck = Deck {
            name: "Test Deck".into(),
            champion: Some("OGN-039/298".into()),
            entries: vec![
                DeckEntry::new("OGN-001/298", 3),
                DeckEntry::new("OGN-247/298", 1),
            ],
            ..Default::default()
        };
        let sorted: Vec<_> = sorted_entries_for_export(&deck, &cards)
            .into_iter()
            .map(|e| e.card_code)
            .collect();
        assert_eq!(sorted, vec!["OGN-247/298", "OGN-039/298", "OGN-001/298"]);

        assert_eq!(
            power_lines(&deck, &cards)[1]
                .split_whitespace()
                .collect::<Vec<_>>(),
            ["Fury", "4", "4", "4", "0"]
        );
        let summary = deck_lines(&deck, &cards);
        assert_eq!(summary[1], "Champion:   OGN-039/298");
        assert_eq!(summary[2], "Signatures: 0 / 3");

        let img = render_deck_image(&deck, &cards, None);
        // 3 entries → 3 columns, 1 row; the panels set the minimum width.
        assert_eq!(
            img.height() as i32,
            MARGIN
                + TITLE_H
                + (thumb_h() + QTY_LABEL_H + CELL_GAP)
                + CELL_GAP
                + PANEL_GAP
                + PANEL_H
                + MARGIN
        );
        // The title text was drawn in white somewhere in the title band.
        let title_band = (MARGIN as u32..(MARGIN + TITLE_H) as u32)
            .flat_map(|y| (0..img.width()).map(move |x| (x, y)));
        assert!(
            title_band
                .into_iter()
                .any(|(x, y)| img.get_pixel(x, y).0[0] > 0xF0)
        );
    }
}
