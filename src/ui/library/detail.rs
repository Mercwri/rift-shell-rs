//! The card detail window — art beside the card's stats, with highlighted
//! card text below — and the `K` hover float with the art at full size.

use std::cell::Cell;
use std::path::Path;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use super::art::{art_dims, overlay_line, render_art_cells, render_art_frame, scrim};
use crate::models::{Card, MAX_COPIES_PER_CARD, Orientation, RUNE_DECK_SIZE, Zone};
use crate::ui::deckview::domain_dots;
use crate::ui::syntax::{highlight, wrap};
use crate::ui::theme;
use crate::ui::widgets::{float, price_change, render_lines, winbar};

/// The open deck's copies of a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InDeck {
    /// In the deck, the chosen champion included.
    pub copies: i32,
    pub sideboard: i32,
    /// Kept with the deck's tokens.
    pub tokens: i32,
    /// One of the copies is the chosen champion.
    pub chosen: bool,
}

pub struct View<'a> {
    pub card: Option<&'a Card>,
    pub image: Option<&'a Path>,
    /// Copies in the open deck, if one is open.
    pub in_deck: Option<InDeck>,
    /// The deck's validation error naming this card, if any.
    pub diagnostic: Option<&'a str>,
    /// The window has the right side to itself (no deck open): show the
    /// card large, with roomier text.
    pub large: bool,
    /// Rows the card text is scrolled down; clamped as it renders.
    pub scroll: &'a Cell<usize>,
}

/// Rows of card text the docked window always has room for.
const DOCKED_TEXT_ROWS: u16 = 6;
/// Rows the stats get when the window is too narrow for art beside them.
const DOCKED_INFO_ROWS: u16 = 8;

/// Narrowest the large layout's text column gets beside the art before the
/// art moves above the text.
const LARGE_COL_MIN: usize = 32;

/// The detail laid out for a width.
struct Laid {
    art: Option<(u16, u16)>,
    info: Vec<Line<'static>>,
    text: Vec<Line<'static>>,
}

/// The art's size beside the stats at window width `w`, if there's room.
fn docked_art(w: u16) -> Option<(u16, u16)> {
    let inner = w.saturating_sub(2) as usize;
    (inner >= 44).then(|| {
        let aw = (inner * 40 / 100).clamp(14, 26) as i32;
        let (aw, ah) = art_dims(aw, 0, false);
        (aw as u16, ah as u16)
    })
}

/// The docked window's height at width `w`. It depends only on the width,
/// never on the card, so the deck window below doesn't move as the
/// selection changes; text that doesn't fit scrolls.
pub fn docked_height(w: u16) -> u16 {
    let top = docked_art(w).map_or(DOCKED_INFO_ROWS, |(_, h)| h);
    1 + top + 1 + DOCKED_TEXT_ROWS
}

/// Renders `lines` in `area` scrolled down by `scroll`, clamped so the last
/// line can't scroll above the bottom. Returns whether lines are hidden
/// (above, below).
fn render_scrolled(
    frame: &mut Frame,
    area: Rect,
    lines: Vec<Line<'static>>,
    scroll: &Cell<usize>,
) -> (bool, bool) {
    let max = lines.len().saturating_sub(area.height.into());
    let off = scroll.get().min(max);
    scroll.set(off);
    render_lines(
        frame,
        area,
        lines.into_iter().skip(off).collect(),
        theme::NORMAL,
    );
    (off > 0, off < max)
}

/// The winbar's hint that the text scrolls.
fn scroll_hint((up, down): (bool, bool)) -> Vec<Span<'static>> {
    let arrows = match (up, down) {
        (false, false) => return Vec::new(),
        (true, true) => "▲▼",
        (true, false) => "▲",
        (false, true) => "▼",
    };
    vec![Span::styled(format!("{arrows} C-e C-y "), theme::LABEL)]
}

impl View<'_> {
    fn lay_out(&self, w: u16) -> Laid {
        let Some(card) = self.card else {
            return Laid {
                art: None,
                info: Vec::new(),
                text: Vec::new(),
            };
        };
        let inner = w.saturating_sub(2) as usize;
        let art = docked_art(w);
        let info_w = inner - art.map_or(0, |(aw, _)| aw as usize + 2);
        Laid {
            art,
            info: self.info_lines(card, info_w),
            text: text_lines(card, inner),
        }
    }

    fn info_lines(&self, card: &Card, w: usize) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        lines.push(Line::from(vec![
            Span::styled(card.public_code.clone(), theme::CONSTANT),
            Span::styled("  ", theme::LABEL),
            Span::styled(card.rarity.to_string(), theme::rarity(&card.rarity)),
        ]));
        if !card.set.name.is_empty() {
            lines.extend(wrap(
                &[Span::styled(card.set.name.clone(), theme::COMMENT_STYLE)],
                w,
            ));
        }

        let mut kind = vec![Span::styled(
            card.type_line(),
            theme::card(card).add_modifier(Modifier::BOLD),
        )];
        if !card.domains.is_empty() {
            kind.push(Span::raw("  "));
            kind.extend(domain_dots(&card.domains));
            let names: Vec<_> = card.domains.iter().map(|d| d.to_string()).collect();
            kind.push(Span::styled(format!(" {}", names.join("/")), theme::LABEL));
        }
        lines.extend(wrap(&kind, w));

        let stats = stat_spans(card);
        if !stats.is_empty() {
            lines.push(Line::from(stats));
        }
        if !card.tags.is_empty() {
            lines.extend(wrap(&[Span::styled(card.tags.join(" · "), theme::TYPE)], w));
        }
        if let Some(p) = &card.price {
            let mut spans = vec![
                Span::styled("Price ", theme::LABEL),
                Span::styled(
                    crate::prices::dollars(p.cents),
                    theme::NUMBER.add_modifier(Modifier::BOLD),
                ),
            ];
            if p.foil {
                spans.push(Span::styled(" foil", theme::LABEL));
            }
            if let Some(prev) = p.previous {
                spans.push(Span::raw(" "));
                spans.push(price_change(p.cents, prev));
            }
            spans.push(Span::styled(format!(" {}", p.date), theme::COMMENT_STYLE));
            lines.extend(wrap(&spans, w));
        }
        if card.is_banned() {
            lines.push(Line::styled(
                "⊘ Banned in Constructed",
                theme::DIAG_ERROR.add_modifier(Modifier::BOLD),
            ));
        }
        if let Some(champion) = &card.champion {
            lines.push(Line::from(vec![
                Span::styled("Champion ", theme::LABEL),
                Span::styled(champion.clone(), theme::STRING),
            ]));
        }
        let printing: Vec<&str> = [
            (card.printing.alternate_art, "alternate art"),
            (card.printing.signature, "signature"),
            (card.printing.overnumbered, "overnumbered"),
        ]
        .into_iter()
        .filter_map(|(on, label)| on.then_some(label))
        .collect();
        if !printing.is_empty() {
            lines.push(Line::styled(
                format!("Printing: {}", printing.join(", ")),
                theme::COMMENT_STYLE,
            ));
        }
        if !card.image.artists.is_empty() {
            lines.extend(wrap(
                &[Span::styled(
                    format!("Art: {}", card.image.artists.join(", ")),
                    theme::COMMENT_STYLE,
                )],
                w,
            ));
        }
        if let Some(d) = self.diagnostic {
            lines.extend(wrap(
                &[Span::styled(format!("✗ {d}"), theme::DIAG_ERROR)],
                w,
            ));
        }
        if let Some(d) = self.in_deck.filter(|d| d.tokens > 0) {
            lines.push(Line::from(vec![
                Span::styled("Kept with the deck ", theme::LABEL),
                Span::styled(
                    d.tokens.to_string(),
                    theme::DIAG_OK.add_modifier(Modifier::BOLD),
                ),
                Span::styled(" (tokens)", theme::LABEL),
            ]));
        }
        if let Some(d) = self.in_deck.filter(|d| d.copies > 0 || d.sideboard > 0) {
            let max = match Zone::of(card) {
                Zone::Rune => RUNE_DECK_SIZE,
                Zone::Main => MAX_COPIES_PER_CARD,
                Zone::Legend | Zone::Battlefield => 1,
            };
            let mut spans = vec![
                Span::styled("In deck ", theme::LABEL),
                Span::styled(
                    d.copies.to_string(),
                    theme::DIAG_OK.add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("/{max}"), theme::LABEL),
            ];
            if d.sideboard > 0 {
                spans.push(Span::styled("  Sideboard ", theme::LABEL));
                spans.push(Span::styled(d.sideboard.to_string(), theme::NUMBER));
            }
            lines.push(Line::from(spans));
            if d.chosen {
                lines.push(Line::styled(
                    "★ Chosen champion",
                    theme::CHOSEN_CHAMPION.add_modifier(Modifier::BOLD),
                ));
            }
        }
        lines
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        if area.height == 0 {
            return;
        }
        let Some(card) = self.card else {
            winbar(frame, area, Vec::new(), Vec::new(), false);
            let body = Rect {
                y: area.y + 1,
                height: area.height - 1,
                ..area
            };
            render_lines(
                frame,
                body,
                vec![Line::styled(" No card selected", theme::COMMENT_STYLE)],
                theme::NORMAL,
            );
            return;
        };
        let hidden = if self.large {
            self.render_large(frame, area, card)
        } else {
            self.render_docked(frame, area, card)
        };
        winbar(
            frame,
            area,
            vec![Span::raw(format!(" {}", card.display_name))],
            scroll_hint(hidden),
            true,
        );
    }

    /// Art beside the stats, card text below. Returns which text is hidden.
    fn render_docked(&self, frame: &mut Frame, area: Rect, card: &Card) -> (bool, bool) {
        let l = self.lay_out(area.width);
        let body = Rect {
            x: area.x + 1,
            y: area.y + 1,
            width: area.width.saturating_sub(2),
            height: area.height - 1,
        };
        frame.render_widget(
            ratatui::widgets::Block::new().style(theme::NORMAL),
            Rect {
                y: area.y + 1,
                height: area.height - 1,
                ..area
            },
        );

        let mut top = l.info.len() as u16;
        if let Some((aw, ah)) = l.art {
            render_art_frame(
                frame,
                body,
                self.image,
                aw.into(),
                ah.into(),
                landscape(card),
            );
            top = top.max(ah);
            let info_area = Rect {
                x: body.x + aw + 2,
                width: body.width.saturating_sub(aw + 2),
                ..body
            };
            render_lines(frame, info_area, l.info, theme::NORMAL);
        } else {
            render_lines(frame, body, l.info, theme::NORMAL);
        }

        render_below(frame, body, top + 1, l.text, self.scroll)
    }
}

impl View<'_> {
    /// The large layout: the art as big as the window allows beside the
    /// card's name, stats and text, with a margin and blank lines between
    /// sections. Text that won't fit beside the art moves below it at full
    /// width, and a narrow window stacks the art above everything.
    fn render_large(&self, frame: &mut Frame, area: Rect, card: &Card) -> (bool, bool) {
        let full = Rect {
            y: area.y + 1,
            height: area.height - 1,
            ..area
        };
        frame.render_widget(ratatui::widgets::Block::new().style(theme::NORMAL), full);
        // A margin of two columns and one row all round.
        let body = Rect {
            x: full.x + 2,
            y: full.y + 1,
            width: full.width.saturating_sub(4),
            height: full.height.saturating_sub(2),
        };
        if body.width < 8 || body.height < 4 {
            return (false, false);
        }
        let inner = body.width as usize;
        let max_h = i32::from(body.height);
        let title = Line::styled(
            card.display_name.clone(),
            theme::VARIABLE.add_modifier(Modifier::BOLD),
        );

        // Beside: art on the left, everything else in a column on the right.
        let aw = (inner * 45 / 100) as i32;
        let col_w = inner.saturating_sub(aw as usize + 3);
        if col_w >= LARGE_COL_MIN {
            let mut info = vec![title.clone(), Line::default()];
            info.extend(self.info_lines(card, col_w));
            let col_text = text_lines(card, col_w);
            let beside = |info: &[Line], text: &[Line]| {
                info.len() + usize::from(!text.is_empty()) + text.len()
            };
            if beside(&info, &col_text) <= body.height as usize {
                let (aw, ah) = art_dims(aw, max_h, false);
                render_art_frame(frame, body, self.image, aw, ah, landscape(card));
                let mut lines = info;
                if !col_text.is_empty() {
                    lines.push(Line::default());
                    lines.extend(col_text);
                }
                let col = Rect {
                    x: body.x + aw as u16 + 3,
                    width: col_w as u16,
                    ..body
                };
                render_lines(frame, col, lines, theme::NORMAL);
                return (false, false);
            }
            // Too much text for the column: put it below at full width,
            // shrinking the art (to half the height at most) to make room.
            let text = text_lines(card, inner);
            let room = max_h - text.len() as i32 - 1;
            let cap = room.max(max_h / 2).max(info.len() as i32);
            let (aw, ah) = art_dims(aw, cap, false);
            render_art_frame(frame, body, self.image, aw, ah, landscape(card));
            let col = Rect {
                x: body.x + aw as u16 + 3,
                width: inner.saturating_sub(aw as usize + 3) as u16,
                ..body
            };
            let top = (ah as u16).max(info.len() as u16);
            render_lines(frame, col, info, theme::NORMAL);
            return render_below(frame, body, top + 1, text, self.scroll);
        }

        // Stacked: art centred on top, then the rest at full width.
        let (aw, ah) = art_dims(inner as i32, max_h * 55 / 100, landscape(card));
        let art_area = Rect {
            x: body.x + (body.width.saturating_sub(aw as u16)) / 2,
            ..body
        };
        render_art_frame(frame, art_area, self.image, aw, ah, landscape(card));
        let mut lines = vec![title, Line::default()];
        lines.extend(self.info_lines(card, inner));
        let text = text_lines(card, inner);
        if !text.is_empty() {
            lines.push(Line::default());
            lines.extend(text);
        }
        render_below(frame, body, ah as u16 + 1, lines, self.scroll)
    }
}

/// Renders `lines` in `body` starting `gap` rows down, scrolled, if any
/// rows remain. Returns which lines are hidden (above, below).
fn render_below(
    frame: &mut Frame,
    body: Rect,
    gap: u16,
    lines: Vec<Line<'static>>,
    scroll: &Cell<usize>,
) -> (bool, bool) {
    if lines.is_empty() {
        return (false, false);
    }
    if gap >= body.height {
        return (false, true);
    }
    let area = Rect {
        y: body.y + gap,
        height: body.height - gap,
        ..body
    };
    render_scrolled(frame, area, lines, scroll)
}

/// Rules text, highlighted and wrapped, then what an equipment gives the
/// unit it's attached to.
fn text_lines(card: &Card, w: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if !card.text.is_empty() {
        lines.extend(wrap(&highlight(&card.text, theme::VARIABLE), w));
    }
    if !card.effect.is_empty() {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        let mut spans = vec![Span::styled("Equipped unit: ", theme::LABEL)];
        spans.extend(highlight(&card.effect, theme::VARIABLE));
        lines.extend(wrap(&spans, w));
    }
    lines
}

/// Battlefields are printed sideways.
fn landscape(card: &Card) -> bool {
    card.orientation == Some(Orientation::Landscape)
}

fn stat_spans(card: &Card) -> Vec<Span<'static>> {
    let pairs = [
        ("Energy", card.energy.map(|n| n.to_string())),
        ("Power", card.power.map(|n| n.to_string())),
        ("Might", card.might.map(|n| n.to_string())),
        ("Might bonus", card.might_bonus.map(|n| format!("+{n}"))),
    ];
    let mut spans = Vec::new();
    for (label, val) in pairs {
        let Some(val) = val else { continue };
        if !spans.is_empty() {
            spans.push(Span::raw("  "));
        }
        spans.push(Span::styled(format!("{label} "), theme::LABEL));
        spans.push(Span::styled(val, theme::NUMBER));
    }
    spans
}

/// Where the printed card puts its text, as fractions of the card's height:
/// the bottom of the rules box, how tall it is unless the text needs more
/// (up to `box_max`), and the footer row below it. The name and type line
/// sit just above the box.
struct Print {
    box_bottom: f32,
    box_h: f32,
    box_max: f32,
    footer: f32,
}

const PORTRAIT: Print = Print {
    box_bottom: 0.91,
    box_h: 0.26,
    box_max: 0.48,
    footer: 0.95,
};
const LANDSCAPE: Print = Print {
    box_bottom: 0.90,
    box_h: 0.16,
    box_max: 0.55,
    footer: 0.95,
};

/// Lays the card's text over its art in `rect`, roughly where the printed
/// card has it: costs top left, might top right, name and type line above
/// the rules box, set code and artist along the bottom.
fn overlay_text(frame: &mut Frame, rect: Rect, card: &Card, landscape: bool) {
    let (w, h) = (rect.width, rect.height);
    if w < 16 || h < 10 {
        return;
    }
    let p = if landscape { LANDSCAPE } else { PORTRAIT };
    let at = |f: f32| rect.y + (f32::from(h) * f) as u16;
    let margin = (w * 7 / 100).max(1);
    let (left, right) = (rect.x + margin, rect.right() - margin);
    let inner_w = right - left;
    let buf = frame.buffer_mut();

    // Rules box: padded a cell each side, grown upward if the text needs it.
    let text_w = inner_w.saturating_sub(2);
    let mut text = text_lines(card, text_w.into());
    let bottom = at(p.box_bottom);
    let want = text.len() as u16 + 2;
    let min_h = (f32::from(h) * p.box_h) as u16;
    let max_h = (f32::from(h) * p.box_max) as u16;
    let box_h = want.clamp(min_h, max_h.max(min_h));
    let top = bottom.saturating_sub(box_h).max(rect.y + 3);
    let panel = Rect::new(left, top, inner_w, bottom - top);
    if !text.is_empty() {
        scrim(buf, panel);
        let rows = panel.height.saturating_sub(2) as usize;
        if text.len() > rows && rows > 0 {
            text.truncate(rows);
            text[rows - 1].spans.push(Span::styled("…", theme::LABEL));
        }
        for (i, line) in text.iter().enumerate() {
            overlay_line(buf, left + 1, top + 1 + i as u16, text_w, line, true);
        }
    }

    // Name and type line, centred above the box.
    let centred = |buf: &mut ratatui::buffer::Buffer, y: u16, line: Line<'static>| {
        let pad = Line::from([vec![Span::raw(" ")], line.spans, vec![Span::raw(" ")]].concat());
        let lw = (pad.width() as u16).min(inner_w);
        overlay_line(buf, left + (inner_w - lw) / 2, y, lw, &pad, false);
    };
    let mut kind = vec![Span::styled(card.type_line(), theme::card(card))];
    if !card.tags.is_empty() {
        kind.push(Span::styled(
            format!(" · {}", card.tags.join(" · ")),
            theme::TYPE,
        ));
    }
    if top >= rect.y + 2 {
        centred(buf, top - 1, Line::from(kind));
        centred(
            buf,
            top - 2,
            Line::styled(card.display_name.clone(), theme::FG_BOLD),
        );
    }

    // Costs down the top left, might top right.
    let y0 = rect.y + (h * 6 / 100).max(1);
    let badge = |buf: &mut ratatui::buffer::Buffer, x: u16, y: u16, spans: Vec<Span<'static>>| {
        let line = Line::from([vec![Span::raw(" ")], spans, vec![Span::raw(" ")]].concat());
        overlay_line(buf, x, y, inner_w, &line, false);
    };
    let bold = |s: String, style: ratatui::style::Style| {
        Span::styled(s, style.add_modifier(Modifier::BOLD))
    };
    let mut y = y0;
    if let Some(e) = card.energy {
        badge(buf, left, y, vec![bold(e.to_string(), theme::NUMBER)]);
        y += 1;
    }
    if let Some(pw) = card.power.filter(|&n| n > 0) {
        let mut spans = vec![bold(pw.to_string(), theme::NUMBER), Span::raw(" ")];
        spans.extend(domain_dots(&card.domains));
        badge(buf, left, y, spans);
    }
    let might = match (card.might, card.might_bonus) {
        (Some(m), _) => Some(format!("⚔ {m}")),
        (None, Some(b)) => Some(format!("⚔ +{b}")),
        _ => None,
    };
    if let Some(m) = might {
        let wm = m.chars().count() as u16 + 2;
        badge(
            buf,
            right.saturating_sub(wm),
            y0,
            vec![bold(m, theme::FG_BOLD)],
        );
    }

    // Footer: code and rarity left, artist right.
    let fy = at(p.footer);
    if fy < rect.bottom() && fy > bottom {
        let code = vec![
            Span::styled(
                card.public_code.clone(),
                ratatui::style::Style::new().fg(theme::FG_DARK),
            ),
            Span::raw(" "),
            Span::styled(card.rarity.to_string(), theme::rarity(&card.rarity)),
        ];
        let code_w = Line::from(code.clone()).width() as u16 + 2;
        badge(buf, left, fy, code);
        if let Some(artist) = card.image.artists.first() {
            let room = inner_w.saturating_sub(code_w + 1);
            let a: String = artist.chars().take(room.saturating_sub(2).into()).collect();
            let aw = a.chars().count() as u16 + 2;
            if aw > 2 {
                badge(buf, right - aw, fy, vec![Span::styled(a, theme::LABEL)]);
            }
        }
    }
}

/// The `K` float: the card's art as large as the screen allows, with its
/// text laid over it when `with_text`.
pub fn render_hover(
    frame: &mut Frame,
    area: Rect,
    card: &Card,
    image: Option<&Path>,
    with_text: bool,
) {
    let landscape = landscape(card);
    let (aw, ah) = art_dims(
        area.width.saturating_sub(4).into(),
        area.height.saturating_sub(4).into(),
        landscape,
    );
    let inner = float(
        frame,
        area,
        &card.display_name,
        aw as u16 + 2,
        ah as u16 + 2,
    );
    if with_text {
        render_art_cells(frame, inner, image, aw, ah, landscape);
    } else {
        render_art_frame(frame, inner, image, aw, ah, landscape);
    }
    if with_text {
        let rect = Rect::new(inner.x, inner.y, aw as u16, ah as u16).intersection(inner);
        overlay_text(frame, rect, card, landscape);
    }
}
