//! Renders a deck as a shareable PNG: a grid of card thumbnails with counts,
//! then panels mirroring the analysis screen: the energy curve stacked by
//! domain, the same for units, spells and gear, the power curve, and the
//! deck's legend, champion and legality.
//!
//! Each domain's part of a chart is filled in its colour with its own
//! pattern (stripes, dots, hatching), shown in the legends too, so the
//! charts read without colour.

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
use crate::stats::{self, DomainCurve, DomainRow, Segment};
use crate::store::SharedStore;
use crate::ui::deckview;
use crate::ui::domain_chart;
use crate::ui::library::art::{decode_image, download_art, local_name};
use crate::ui::msg::{Cmd, ExportOutcome, Msg, err_string};
use crate::ui::text::truncate;

// Colors mirror the TUI palette so the image matches it.
pub(super) const BG_BASE: Rgba<u8> = Rgba([0x11, 0x18, 0x27, 0xff]);
pub(super) const BG_PANEL: Rgba<u8> = Rgba([0x1F, 0x29, 0x37, 0xff]);
pub(super) const BORDER: Rgba<u8> = Rgba([0x4B, 0x55, 0x63, 0xff]);
pub(super) const TITLE: Rgba<u8> = Rgba([0xFF, 0xFF, 0xFF, 0xff]);
pub(super) const HEADER: Rgba<u8> = Rgba([0xF9, 0xFA, 0xFB, 0xff]);
pub(super) const MUTED: Rgba<u8> = Rgba([0x9C, 0xA3, 0xAF, 0xff]);
pub(super) const VALUE: Rgba<u8> = Rgba([0xD1, 0xD5, 0xDB, 0xff]);

// The Go fonts (BSD-licensed; see assets/fonts/LICENSE).
pub(super) static REGULAR: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../../../assets/fonts/Go-Regular.ttf"))
        .expect("embedded Go-Regular.ttf is valid")
});
pub(super) static BOLD: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../../../assets/fonts/Go-Bold.ttf"))
        .expect("embedded Go-Bold.ttf is valid")
});
pub(super) static MONO: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../../../assets/fonts/Go-Mono.ttf"))
        .expect("embedded Go-Mono.ttf is valid")
});

const THUMB_W: i32 = 132;
const CELL_GAP: i32 = 16;
const QTY_LABEL_H: i32 = 30;
const MARGIN: i32 = 28;
const TITLE_H: i32 = 60;
const PANEL_GAP: i32 = 20;
const PANEL_H: i32 = 420;
const PANEL_MIN_W: i32 = 240;
/// Charts need room for thirteen columns of bars (energy 0 to 12).
const CHART_MIN_W: i32 = 390;
const PANEL_PAD: i32 = 14;

/// Card aspect ratio: 63×88 mm.
fn thumb_h() -> i32 {
    (f64::from(THUMB_W) * 88.0 / 63.0).round() as i32
}

/// A font at a size in pixels per em (as with a 72 DPI point size).
#[derive(Clone, Copy)]
pub(super) struct Face {
    font: &'static FontRef<'static>,
    scale: PxScale,
}

impl Face {
    pub(super) fn new(font: &'static FontRef<'static>, size: f32) -> Self {
        // ab_glyph scales by ascent-descent; convert from an em size.
        let units_per_em = font.units_per_em().unwrap_or(1000.0);
        let scale = PxScale::from(size * font.height_unscaled() / units_per_em);
        Self { font, scale }
    }

    pub(super) fn ascent(&self) -> i32 {
        self.font.as_scaled(self.scale).ascent().ceil() as i32
    }

    pub(super) fn descent(&self) -> i32 {
        (-self.font.as_scaled(self.scale).descent()).ceil() as i32
    }

    pub(super) fn line_height(&self) -> i32 {
        let f = self.font.as_scaled(self.scale);
        (f.ascent() - f.descent() + f.line_gap()).ceil() as i32
    }

    pub(super) fn measure(&self, s: &str) -> i32 {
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
pub(super) struct Canvas {
    pub(super) img: RgbaImage,
}

impl Canvas {
    pub(super) fn new(w: i32, h: i32) -> Self {
        Self {
            img: RgbaImage::from_pixel(w.max(1) as u32, h.max(1) as u32, BG_BASE),
        }
    }

    pub(super) fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, col: Rgba<u8>) {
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
    pub(super) fn text(&mut self, x: i32, y: i32, s: &str, face: Face, col: Rgba<u8>) {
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

    pub(super) fn text_centered(&mut self, cx: i32, y: i32, s: &str, face: Face, col: Rgba<u8>) {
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

    /// A panel's frame, title and (right-aligned) note; returns the
    /// content area as (x, y, w, h).
    fn panel_frame(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        title: &str,
        note: &str,
    ) -> (i32, i32, i32, i32) {
        self.fill(x, y, x + w, y + h, BG_PANEL);
        self.stroke_rect(x, y, x + w, y + h, BORDER, 2);

        let title_face = Face::new(&BOLD, 18.0);
        let ty = y + PANEL_PAD + title_face.ascent();
        self.text(x + PANEL_PAD, ty, title, title_face, HEADER);
        if !note.is_empty() {
            let note_face = Face::new(&BOLD, 13.0);
            let nw = note_face.measure(note);
            self.text(x + w - PANEL_PAD - nw, ty, note, note_face, MUTED);
        }

        let div_y = ty + title_face.descent() + 10;
        self.fill(x + PANEL_PAD, div_y, x + w - PANEL_PAD, div_y + 1, BORDER);
        let top = div_y + 10;
        (
            x + PANEL_PAD,
            top,
            w - PANEL_PAD * 2,
            y + h - PANEL_PAD - top,
        )
    }

    fn panel(&mut self, x: i32, y: i32, w: i32, h: i32, title: &str, lines: &[String]) {
        let (cx, cy, _, ch) = self.panel_frame(x, y, w, h, title, "");
        let body = Face::new(&MONO, 13.0);
        let mut ly = cy + body.ascent();
        for line in lines {
            if ly > cy + ch {
                break;
            }
            self.text(cx, ly, line, body, VALUE);
            ly += body.line_height();
        }
    }

    /// Fills a rectangle with `seg`'s colour and its pattern, drawn in a
    /// darker shade.
    fn segment_fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, seg: &Segment) {
        let base = segment_rgba(seg);
        let dark = shade(base, 0.55);
        let pattern = Pattern::of(seg);
        let (w, h) = (self.img.width() as i32, self.img.height() as i32);
        for y in y0.max(0)..y1.min(h) {
            for x in x0.max(0)..x1.min(w) {
                let col = if pattern.marks(x - x0, y - y0) {
                    dark
                } else {
                    base
                };
                self.img.put_pixel(x as u32, y as u32, col);
            }
        }
    }

    /// A legend swatch and its label; returns the x after it.
    fn swatch(&mut self, x: i32, baseline: i32, seg: &Segment, label: &str, face: Face) -> i32 {
        let size = face.ascent();
        self.segment_fill(x, baseline - size, x + size, baseline, seg);
        self.text(x + size + 6, baseline, label, face, VALUE);
        x + size + 6 + face.measure(label) + 16
    }

    /// `curve` as bars stacked by domain in the box (x, y, w, h): each
    /// column's count above its bar, the costs underneath.
    fn stacked_bars(&mut self, x: i32, y: i32, w: i32, h: i32, curve: &DomainCurve) {
        let count_face = Face::new(&BOLD, 12.0);
        let axis_face = Face::new(&REGULAR, 11.0);
        let cols = curve.columns.len() as i32;
        let col_w = w / cols.max(1);
        let bar_w = (col_w * 6 / 10).max(4);
        let axis_y = y + h - axis_face.descent();
        let floor = axis_y - axis_face.ascent() - 5;
        let top = y + count_face.ascent() + 4;
        let max_h = (floor - top).max(1);
        let peak = curve.peak().max(1);
        self.fill(x, floor, x + col_w * cols, floor + 1, BORDER);
        for c in 0..curve.columns.len() {
            let cx = x + c as i32 * col_w;
            self.text_centered(cx + col_w / 2, axis_y, &c.to_string(), axis_face, MUTED);
            let n = curve.total(c);
            if n == 0 {
                continue;
            }
            let bar_h = (n * max_h / peak).max(2);
            let (bx0, bx1) = (cx + (col_w - bar_w) / 2, cx + (col_w + bar_w) / 2);
            // Stack from the floor up, each segment its share.
            let mut below = 0;
            for (i, k) in curve.columns[c].iter().enumerate() {
                if *k == 0 {
                    continue;
                }
                let y1 = floor - below * bar_h / n;
                below += k;
                let y0 = floor - below * bar_h / n;
                self.segment_fill(bx0, y0, bx1, y1, &curve.segments[i]);
            }
            self.text_centered(
                cx + col_w / 2,
                floor - bar_h - 4,
                &n.to_string(),
                count_face,
                TITLE,
            );
        }
    }
}

/// A domain's fill pattern, so the charts read without colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pattern {
    Solid,
    Diagonal,
    BackDiagonal,
    Horizontal,
    Vertical,
    Dots,
    Crosshatch,
    Checker,
}

impl Pattern {
    fn of(seg: &Segment) -> Pattern {
        use crate::models::Domain;
        match seg {
            Segment::Domain(Domain::Calm) => Pattern::Solid,
            Segment::Domain(Domain::Fury) => Pattern::Diagonal,
            Segment::Domain(Domain::Chaos) => Pattern::BackDiagonal,
            Segment::Domain(Domain::Body) => Pattern::Horizontal,
            Segment::Domain(Domain::Mind) => Pattern::Dots,
            Segment::Domain(Domain::Order) => Pattern::Crosshatch,
            Segment::Multi => Pattern::Checker,
            Segment::Colorless | Segment::Domain(_) => Pattern::Vertical,
        }
    }

    /// Whether the pattern darkens the pixel at (x, y) within its fill.
    fn marks(self, x: i32, y: i32) -> bool {
        const STEP: i32 = 6;
        match self {
            Pattern::Solid => false,
            Pattern::Diagonal => (x + y).rem_euclid(STEP) < 2,
            Pattern::BackDiagonal => (x - y).rem_euclid(STEP) < 2,
            Pattern::Horizontal => y.rem_euclid(STEP) < 2,
            Pattern::Vertical => x.rem_euclid(STEP) < 2,
            Pattern::Dots => x.rem_euclid(STEP) < 2 && y.rem_euclid(STEP) < 2,
            Pattern::Crosshatch => (x + y).rem_euclid(STEP) < 1 || (x - y).rem_euclid(STEP) < 1,
            Pattern::Checker => (x / 4 + y / 4) % 2 == 0,
        }
    }
}

fn segment_rgba(seg: &Segment) -> Rgba<u8> {
    match domain_chart::color(seg) {
        ratatui::style::Color::Rgb(r, g, b) => Rgba([r, g, b, 0xff]),
        _ => VALUE,
    }
}

fn shade(c: Rgba<u8>, k: f32) -> Rgba<u8> {
    let f = |v: u8| (f32::from(v) * k).round() as u8;
    Rgba([f(c.0[0]), f(c.0[1]), f(c.0[2]), 0xff])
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

    let charts = Charts::of(deck, cards);
    let deck_lines = deck_lines(deck, cards);

    let body = Face::new(&MONO, 13.0);
    let widest = deck_lines
        .iter()
        .map(|l| body.measure(l))
        .max()
        .unwrap_or(0);
    let min_panel_w = (widest + PANEL_PAD * 2).max(PANEL_MIN_W).max(CHART_MIN_W);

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

        let label = thumb_label(e);
        c.text_centered(
            x + THUMB_W / 2,
            y + thumb_h + QTY_LABEL_H - 10,
            &label,
            label_face(&label),
            VALUE,
        );
    }

    // Bottom panels: energy curve · energy curve by type · power curve ·
    // the deck.
    let panel_y = grid_top + grid_h + PANEL_GAP;
    let panel_w = (canvas_w - MARGIN * 2 - PANEL_GAP * 3) / 4;
    let x = |i: i32| MARGIN + i * (panel_w + PANEL_GAP);
    charts.energy(&mut c, x(0), panel_y, panel_w);
    charts.by_type(&mut c, x(1), panel_y, panel_w);
    charts.power(&mut c, x(2), panel_y, panel_w);
    c.panel(x(3), panel_y, panel_w, PANEL_H, "Deck", &deck_lines);

    c.img
}

/// The analysis view's charts, for drawing.
struct Charts {
    energy: DomainCurve,
    by_type: Vec<(&'static str, DomainCurve)>,
    domains: Vec<DomainRow>,
}

impl Charts {
    fn of(deck: &Deck, cards: &HashMap<String, Card>) -> Charts {
        use crate::models::CardType;
        Charts {
            energy: stats::energy_curve(deck, cards, None),
            by_type: [
                ("Units", CardType::Unit),
                ("Spells", CardType::Spell),
                ("Gear", CardType::Gear),
            ]
            .into_iter()
            .map(|(name, t)| (name, stats::energy_curve(deck, cards, Some(&t))))
            .collect(),
            domains: stats::domain_rows(deck, cards),
        }
    }

    /// Cards by domain, then the stacked energy curve.
    fn energy(&self, c: &mut Canvas, x: i32, y: i32, w: i32) {
        let avg = domain_chart::average(&self.energy).to_uppercase();
        let (cx, cy, cw, ch) = c.panel_frame(x, y, w, PANEL_H, "Energy curve", &avg);
        let face = Face::new(&BOLD, 13.0);
        let baseline = cy + face.ascent();
        let mut sx = cx;
        for (seg, n) in self.energy.by_segment() {
            sx = c.swatch(sx, baseline, &seg, &format!("{} {n}", seg.label()), face);
        }
        let top = baseline + face.descent() + 10;
        c.stacked_bars(cx, top, cw, cy + ch - top, &self.energy);
    }

    /// A small stacked curve each for units, spells and gear.
    fn by_type(&self, c: &mut Canvas, x: i32, y: i32, w: i32) {
        let cards = format!("{} CARDS", self.energy.cards);
        let (cx, cy, cw, ch) = c.panel_frame(x, y, w, PANEL_H, "Energy curve by type", &cards);
        let label = Face::new(&BOLD, 13.0);
        let note = Face::new(&BOLD, 11.0);
        let row_h = ch / self.by_type.len().max(1) as i32;
        for (i, (name, curve)) in self.by_type.iter().enumerate() {
            let ry = cy + i as i32 * row_h;
            let baseline = ry + label.ascent();
            let head = format!("{name}  {}", curve.cards);
            c.text(cx, baseline, &head, label, HEADER);
            let avg = domain_chart::average(curve).to_uppercase();
            c.text(cx + cw - note.measure(&avg), baseline, &avg, note, MUTED);
            let top = baseline + label.descent() + 2;
            c.stacked_bars(cx, top, cw, ry + row_h - top - 4, curve);
        }
    }

    /// Power symbols by domain as one bar, then each domain's symbols,
    /// runes and cards that cost power.
    fn power(&self, c: &mut Canvas, x: i32, y: i32, w: i32) {
        let runes: i32 = self.domains.iter().map(|r| r.runes).sum();
        let n = self.domains.len();
        let note = format!(
            "{n} DOMAIN{} · {runes} RUNES",
            if n == 1 { "" } else { "S" }
        );
        let (cx, cy, cw, _) = c.panel_frame(x, y, w, PANEL_H, "Power curve", &note);
        let body = Face::new(&REGULAR, 13.0);
        let bold = Face::new(&BOLD, 13.0);
        if self.domains.is_empty() {
            c.text(cx, cy + body.ascent(), "No legend yet.", body, MUTED);
            return;
        }
        let total: i32 = self.domains.iter().map(|r| r.power_total).sum();
        let bar_h = 22;
        if total > 0 {
            let mut acc = 0;
            for r in &self.domains {
                let x0 = cx + acc * cw / total;
                acc += r.power_total;
                let x1 = cx + acc * cw / total;
                c.segment_fill(x0, cy, x1, cy + bar_h, &Segment::Domain(r.domain.clone()));
            }
        } else {
            c.fill(cx, cy, cx + cw, cy + bar_h, BORDER);
        }
        let mut ly = cy + bar_h + 16 + bold.ascent();
        for r in &self.domains {
            let seg = Segment::Domain(r.domain.clone());
            c.swatch(cx, ly, &seg, r.domain.as_str(), bold);
            let figures = format!(
                "{} symbols   {} runes   {} cards",
                r.power_total, r.runes, r.power_cards
            );
            c.text(cx + cw - body.measure(&figures), ly, &figures, body, VALUE);
            ly += bold.line_height() + 6;
        }
    }
}

/// A thumbnail's label: the code without the set size, and the copies.
/// The chosen champion, the sideboard and the tokens are marked.
fn thumb_label(e: &Slot) -> String {
    let code = e.card_code.split('/').next().unwrap_or(&e.card_code);
    match e.board {
        Board::Champion => format!("{code} chosen"),
        Board::Main => format!("{code} ×{}", e.quantity),
        Board::Sideboard => format!("SB {code} ×{}", e.quantity),
        Board::Tokens => format!("T {code} ×{}", e.quantity),
    }
}

/// The largest label font (15px down to 10px) that fits `label` within a
/// thumbnail's width, so neighbouring labels never run together.
fn label_face(label: &str) -> Face {
    let mut size = 15.0;
    while size > 10.0 && Face::new(&MONO, size).measure(label) > THUMB_W {
        size -= 0.5;
    }
    Face::new(&MONO, size)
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

    /// The Vex deck from the real card data, drawn without art. Set
    /// `RIFT_SHELL_PNG` to a path to save the image and look at it.
    #[test]
    fn draws_the_domain_charts() {
        use crate::models::CARDS_PATH;
        use crate::store::Store;
        use crate::ui::decks::import::{parse_deck_text, resolve};
        let mut store = Store::open_in_memory().unwrap();
        store.import_cards_from_json(CARDS_PATH).unwrap();
        let text = std::fs::read_to_string("tests/fixtures/vex.txt").unwrap();
        let mut deck = resolve(&store, parse_deck_text(&text).unwrap()).unwrap();
        deck.name = "Vex".into();
        let cards = store.get_cards_by_code_map(&deck.unique_codes()).unwrap();
        let img = render_deck_image(&deck, &cards, None);
        if let Ok(path) = std::env::var("RIFT_SHELL_PNG") {
            img.save(path).unwrap();
        }

        // The panel band holds Calm and Chaos fills, each with its pattern
        // in a darker shade.
        let band = img.height() - (PANEL_H + MARGIN) as u32..img.height() - MARGIN as u32;
        let pixels: std::collections::HashSet<[u8; 4]> = band
            .flat_map(|y| (0..img.width()).map(move |x| (x, y)))
            .map(|(x, y)| img.get_pixel(x, y).0)
            .collect();
        use crate::models::Domain;
        for d in [Domain::Calm, Domain::Chaos] {
            let base = segment_rgba(&Segment::Domain(d.clone()));
            assert!(pixels.contains(&base.0), "{d:?} fill");
            if d == Domain::Chaos {
                assert!(pixels.contains(&shade(base, 0.55).0), "Chaos stripes");
            }
        }
        assert_ne!(
            Pattern::of(&Segment::Domain(Domain::Calm)),
            Pattern::of(&Segment::Domain(Domain::Chaos))
        );
    }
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

        // Labels drop the set size and fit their cell.
        let slots = sorted_entries_for_export(&deck, &cards);
        let labels: Vec<String> = slots.iter().map(thumb_label).collect();
        assert_eq!(labels, ["OGN-247 ×1", "OGN-039 chosen", "OGN-001 ×3"]);
        let long = Slot {
            card_code: "OGN-169a/298".into(),
            quantity: 12,
            board: Board::Sideboard,
        };
        assert_eq!(thumb_label(&long), "SB OGN-169a ×12");
        assert!(label_face(&thumb_label(&long)).measure(&thumb_label(&long)) <= THUMB_W);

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
