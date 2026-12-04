//! Width-aware text helpers shared by the screens.

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Display width in terminal cells.
pub fn width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// The total display width of a line.
pub fn line_width(line: &Line) -> usize {
    line.spans.iter().map(|s| width(&s.content)).sum()
}

/// Pads `s` with trailing spaces to `w` cells.
pub fn pad_right(s: &str, w: usize) -> String {
    let n = w.saturating_sub(width(s));
    format!("{s}{}", " ".repeat(n))
}

/// Pads `s` with leading spaces to `w` cells.
pub fn pad_left(s: &str, w: usize) -> String {
    let n = w.saturating_sub(width(s));
    format!("{}{s}", " ".repeat(n))
}

/// Shortens `s` to at most `max` cells, ending in "…" when cut.
pub fn truncate(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if w + cw > max - 1 {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

/// `s` truncated then padded to exactly `w` cells.
pub fn fit(s: &str, w: usize) -> String {
    pad_right(&truncate(s, w), w)
}

/// Pads (or truncates) a line to exactly `w` cells, filling with `fill`.
pub fn fit_line(mut line: Line<'static>, w: usize, fill: Style) -> Line<'static> {
    let mut used = 0;
    let mut spans = Vec::new();
    for span in line.spans.drain(..) {
        let sw = width(&span.content);
        if used + sw <= w {
            used += sw;
            spans.push(span);
        } else {
            let cut = truncate(&span.content, w - used);
            used += width(&cut);
            spans.push(Span::styled(cut, span.style));
            break;
        }
    }
    if used < w {
        spans.push(Span::styled(" ".repeat(w - used), fill));
    }
    Line::from(spans)
}

/// Lines that end on `right`, right-aligned in `w` cells after `left`
/// (which is truncated if both don't fit).
pub fn split_line(
    left: Vec<Span<'static>>,
    right: Vec<Span<'static>>,
    w: usize,
    fill: Style,
) -> Line<'static> {
    let rw: usize = right.iter().map(|s| width(&s.content)).sum();
    let mut line = fit_line(Line::from(left), w.saturating_sub(rw), fill);
    line.spans.extend(right);
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_by_width() {
        assert_eq!(truncate("Gundam", 10), "Gundam");
        assert_eq!(truncate("Gundam Astray", 6), "Gunda…");
        assert_eq!(truncate("x", 0), "");
        assert_eq!(truncate("【Deploy】", 5), "【De…");
        assert_eq!(pad_left("×4", 4), "  ×4");
        assert_eq!(fit("abc", 5), "abc  ");
        let l = fit_line(Line::raw("abcdef"), 4, Style::new());
        assert_eq!(l.to_string(), "abc…");
        let l = split_line(
            vec![Span::raw("left")],
            vec![Span::raw("R")],
            8,
            Style::new(),
        );
        assert_eq!(l.to_string(), "left   R");
    }
}
