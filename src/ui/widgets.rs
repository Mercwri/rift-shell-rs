//! Window primitives: winbars, separators, the line-number gutter, scrolling
//! with `scrolloff`, floating windows and a `vim.ui.select`-style picker.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};

use super::keys::{Key, menu};
use super::text::{fit, fit_line, line_width, pad_left, split_line};
use super::theme;

/// Lines kept visible above and below the cursor.
pub const SCROLLOFF: usize = 3;

/// The change from `previous` to `now` cents, e.g. "▲$0.20 +19%", in
/// green up or red down; "unchanged" when they're equal.
pub fn price_change(now: i64, previous: i64) -> Span<'static> {
    use crate::prices::dollars;
    let diff = now - previous;
    if diff == 0 {
        return Span::styled("unchanged", theme::LABEL);
    }
    let pct = if previous > 0 {
        format!(" {:+.0}%", diff as f64 * 100.0 / previous as f64)
    } else {
        String::new()
    };
    let (arrow, style) = if diff > 0 {
        ("▲", theme::PRICE_UP)
    } else {
        ("▼", theme::PRICE_DOWN)
    };
    Span::styled(format!("{arrow}{}{pct}", dollars(diff.abs())), style)
}

pub fn fill(frame: &mut Frame, area: Rect, style: Style) {
    frame.render_widget(Block::new().style(style), area);
}

/// Renders lines into `area`, clipped, over `style`.
pub fn render_lines(frame: &mut Frame, area: Rect, lines: Vec<Line<'static>>, style: Style) {
    frame.render_widget(Paragraph::new(lines).style(style), area);
}

/// A window's title row: `left` then `right`, right-aligned.
pub fn winbar(
    frame: &mut Frame,
    area: Rect,
    left: Vec<Span<'static>>,
    right: Vec<Span<'static>>,
    focused: bool,
) {
    let style = if focused {
        theme::WINBAR
    } else {
        theme::WINBAR_NC
    };
    let left = left
        .into_iter()
        .map(|s| restyle(s, style, focused))
        .collect();
    let right = right
        .into_iter()
        .map(|s| restyle(s, style, focused))
        .collect();
    let row = Rect { height: 1, ..area };
    let line = split_line(left, right, row.width.into(), style);
    frame.render_widget(Paragraph::new(line).style(style), row);
}

/// Unstyled winbar text takes the winbar style; an unfocused winbar mutes
/// colours so the focused window stands out.
fn restyle(span: Span<'static>, base: Style, focused: bool) -> Span<'static> {
    let style = if focused {
        base.patch(span.style)
    } else {
        base.patch(span.style).fg(theme::DARK5)
    };
    Span::styled(span.content, style)
}

/// Pads `lines` to `h` rows with Neovim's `~` past-the-end markers.
pub fn end_of_buffer(lines: &mut Vec<Line<'static>>, h: usize) {
    while lines.len() < h {
        lines.push(Line::styled("~", theme::NON_TEXT));
    }
}

/// A vertical window separator.
pub fn vsep(frame: &mut Frame, x: u16, y: u16, h: u16) {
    let buf = frame.buffer_mut();
    for row in y..y + h {
        if buf.area.contains((x, row).into()) {
            buf[(x, row)]
                .set_symbol("│")
                .set_style(theme::WIN_SEPARATOR);
        }
    }
}

/// The scroll offset that keeps `cursor` on screen with `SCROLLOFF` lines
/// of context, moving as little as possible from `offset`.
pub fn scroll(offset: usize, cursor: usize, height: usize, len: usize) -> usize {
    if height == 0 || len == 0 {
        return 0;
    }
    let so = SCROLLOFF.min((height - 1) / 2);
    let mut off = offset;
    if cursor < off + so {
        off = cursor.saturating_sub(so);
    }
    if cursor + so >= off + height {
        off = cursor + so + 1 - height;
    }
    off.min(len.saturating_sub(height))
}

/// A `number relativenumber` gutter cell: the absolute number on the cursor
/// line, distances elsewhere.
pub fn line_number(row: usize, cursor: usize, w: usize, focused: bool) -> Span<'static> {
    if row == cursor {
        let style = if focused {
            theme::CURSOR_LINE_NR
        } else {
            theme::LINE_NR
        };
        // Vim left-aligns the current number.
        Span::styled(fit(&(row + 1).to_string(), w), style)
    } else {
        Span::styled(
            pad_left(&row.abs_diff(cursor).to_string(), w),
            theme::LINE_NR,
        )
    }
}

/// Puts the cursor-line background under a row, keeping each span's colour.
pub fn cursor_line(line: Line<'static>, w: usize) -> Line<'static> {
    let line = fit_line(line, w, theme::CURSOR_LINE);
    Line::from(
        line.spans
            .into_iter()
            .map(|s| {
                let style = s.style.bg(theme::BG_HIGHLIGHT);
                Span::styled(s.content, style)
            })
            .collect::<Vec<_>>(),
    )
}

/// Clears a centred floating window `w`×`h` (border included) within
/// `area`, draws its rounded border and title, and returns its inner area.
pub fn float(frame: &mut Frame, area: Rect, title: &str, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    let rect = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 3,
        w,
        h,
    );
    float_at(frame, rect, title)
}

/// A floating window at an exact position.
pub fn float_at(frame: &mut Frame, rect: Rect, title: &str) -> Rect {
    frame.render_widget(Clear, rect);
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::FLOAT_BORDER)
        .style(theme::FLOAT);
    if !title.is_empty() {
        block = block.title(Span::styled(format!(" {title} "), theme::FLOAT_TITLE));
    }
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    inner
}

/// One picker row: `label` with dim `detail` after it, highlighted when
/// selected.
pub fn menu_line(
    label: Vec<Span<'static>>,
    detail: &str,
    w: usize,
    selected: bool,
) -> Line<'static> {
    let base = if selected {
        theme::PMENU_SEL
    } else {
        theme::PMENU
    };
    let mut spans = vec![Span::styled(" ", base)];
    spans.extend(
        label
            .into_iter()
            .map(|s| Span::styled(s.content, base.patch(s.style))),
    );
    let mut line = Line::from(spans);
    if !detail.is_empty() {
        let lw = line_width(&line);
        let gap = 2;
        line.spans.push(Span::styled(" ".repeat(gap), base));
        line.spans.push(Span::styled(
            fit(detail, w.saturating_sub(lw + gap + 1)),
            base.patch(theme::PMENU_EXTRA),
        ));
    }
    let line = fit_line(line, w, base);
    Line::from(
        line.spans
            .into_iter()
            .map(|s| Span::styled(s.content, base.patch(s.style)))
            .collect::<Vec<_>>(),
    )
}

/// What a [`Select`] key press did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picked {
    None,
    Close,
    Item(usize),
}

/// A `vim.ui.select` float: a titled list to pick one item from.
pub struct Select {
    pub title: String,
    pub items: Vec<(String, String)>,
    pub cursor: usize,
}

impl Select {
    pub fn new(title: impl Into<String>, items: Vec<(String, String)>) -> Self {
        Self {
            title: title.into(),
            items,
            cursor: 0,
        }
    }

    pub fn handle_key(&mut self, key: &Key) -> Picked {
        if key.is(&menu::CLOSE) {
            return Picked::Close;
        }
        if key.is(&menu::SELECT) {
            return if self.items.is_empty() {
                Picked::Close
            } else {
                Picked::Item(self.cursor)
            };
        }
        if key.is(&menu::UP) {
            self.cursor = self.cursor.saturating_sub(1);
        } else if key.is(&menu::DOWN) {
            self.cursor = (self.cursor + 1).min(self.items.len().saturating_sub(1));
        } else if let Some(n) = key.name.parse::<usize>().ok().filter(|n| *n >= 1) {
            // Like `inputlist()`: a number picks that item.
            if n <= self.items.len() {
                return Picked::Item(n - 1);
            }
        }
        Picked::None
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let content_w = self
            .items
            .iter()
            .map(|(l, d)| super::text::width(l) + super::text::width(d) + 8)
            .max()
            .unwrap_or(20)
            .max(super::text::width(&self.title) + 4)
            .clamp(24, 72);
        let h = self.items.len().max(1) as u16 + 2;
        let inner = float(frame, area, &self.title, content_w as u16 + 2, h);
        let w = inner.width as usize;
        let mut lines: Vec<Line<'static>> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, (label, detail))| {
                let label = vec![
                    Span::styled(format!("{}. ", i + 1), theme::PMENU_EXTRA),
                    Span::raw(label.clone()),
                ];
                menu_line(label, detail, w, i == self.cursor)
            })
            .collect();
        if lines.is_empty() {
            lines.push(Line::styled(" (nothing to choose)", theme::PMENU_EXTRA));
        }
        let offset = scroll(0, self.cursor, inner.height as usize, lines.len());
        let lines = lines.into_iter().skip(offset).collect();
        render_lines(frame, inner, lines, theme::PMENU);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolloff_keeps_context() {
        // Moving down near the bottom edge scrolls early.
        assert_eq!(scroll(0, 6, 10, 100), 0);
        assert_eq!(scroll(0, 7, 10, 100), 1);
        // Moving up near the top edge scrolls early.
        assert_eq!(scroll(10, 12, 10, 100), 9);
        // Never past the end.
        assert_eq!(scroll(0, 99, 10, 100), 90);
        assert_eq!(scroll(5, 0, 10, 3), 0);
    }

    #[test]
    fn select_picks_by_number() {
        let mut s = Select::new(
            "t",
            vec![("a".into(), String::new()), ("b".into(), String::new())],
        );
        assert_eq!(s.handle_key(&Key::named("2")), Picked::Item(1));
        assert_eq!(s.handle_key(&Key::named("j")), Picked::None);
        assert_eq!(s.handle_key(&Key::named("j")), Picked::None);
        assert_eq!(s.handle_key(&Key::named("enter")), Picked::Item(1));
        assert_eq!(s.handle_key(&Key::named("esc")), Picked::Close);
    }
}
