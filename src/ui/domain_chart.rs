//! Charts by domain for the analysis view: energy curves whose bars stack
//! each domain's cards, and power symbols against runes as one proportional
//! bar.
//!
//! A domain's part of a bar is drawn with its symbol (■■ Calm, ★★ Chaos),
//! in its colour: the shapes tell the domains apart without the colours,
//! for colourblind readers, and match the legend's.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::text::{fit, pad_left};
use super::theme;
use crate::stats::{CURVE_MAX, DomainCurve, DomainRow, Segment};

/// Each column: a two-cell bar and a gap.
const COL_W: usize = 3;
const INDENT: usize = 1;

/// The rendered width of [`bars`].
pub const WIDTH: usize = INDENT + (CURVE_MAX as usize + 1) * COL_W;

pub fn symbol(s: &Segment) -> &'static str {
    match s {
        Segment::Domain(d) => theme::domain_symbol(d),
        Segment::Multi => "◈",
        Segment::Colorless => "○",
    }
}

pub fn color(s: &Segment) -> Color {
    match s {
        Segment::Domain(d) => theme::domain_color(d),
        Segment::Multi => theme::CYAN,
        Segment::Colorless => theme::DARK5,
    }
}

/// "■ Calm 15  ★ Chaos 25": the curve's cards by segment.
pub fn legend(curve: &DomainCurve) -> Line<'static> {
    let mut spans = Vec::new();
    for (s, n) in curve.by_segment() {
        let style = Style::new().fg(color(&s));
        spans.push(Span::styled(format!(" {} ", symbol(&s)), style));
        spans.push(Span::styled(s.label().to_string(), style));
        spans.push(Span::styled(
            format!(" {n} "),
            theme::NUMBER.add_modifier(Modifier::BOLD),
        ));
    }
    Line::from(spans)
}

/// "avg 3.0", or nothing without cards.
pub fn average(curve: &DomainCurve) -> String {
    curve
        .average()
        .map_or_else(String::new, |a| format!("avg {a:.1}"))
}

/// The curve as stacked bars at most `height` rows tall, each column's
/// count above its bar, and the cost axis: `height + 2` lines.
pub fn bars(curve: &DomainCurve, height: usize) -> Vec<Line<'static>> {
    let peak = curve.peak();
    let cols = curve.columns.len();
    // Each column's bar height; any card shows at least one row.
    let tall: Vec<usize> = (0..cols)
        .map(|c| {
            let n = curve.total(c);
            if n == 0 || peak == 0 {
                0
            } else {
                ((n as usize * height).div_ceil(peak as usize)).max(1)
            }
        })
        .collect();
    let mut lines = Vec::with_capacity(height + 2);
    // Rows from the top: row `r` is `height - r` cells above the axis.
    for r in 0..=height {
        let level = height - r; // 0-based cell index from the bottom
        let mut spans = vec![Span::raw(" ".repeat(INDENT))];
        for (c, &h) in tall.iter().enumerate() {
            let n = curve.total(c);
            if level < h {
                let seg = segment_at(&curve.columns[c], n, level, h);
                let seg = &curve.segments[seg];
                spans.push(Span::styled(
                    symbol(seg).repeat(2),
                    Style::new().fg(color(seg)),
                ));
                spans.push(Span::raw(" "));
            } else if level == h && n > 0 {
                spans.push(Span::styled(fit(&n.to_string(), COL_W), theme::FG_BOLD));
            } else {
                spans.push(Span::raw(" ".repeat(COL_W)));
            }
        }
        lines.push(Line::from(spans));
    }
    let mut axis = vec![Span::raw(" ".repeat(INDENT))];
    for c in 0..cols {
        let label = if c as i32 == CURVE_MAX {
            format!("{c}+")
        } else {
            c.to_string()
        };
        axis.push(Span::styled(fit(&label, COL_W), theme::LABEL));
    }
    lines.push(Line::from(axis));
    lines
}

/// Which segment fills cell `level` (from the bottom) of a bar `h` cells
/// tall for `counts`, totalling `n`.
fn segment_at(counts: &[i32], n: i32, level: usize, h: usize) -> usize {
    let cells = allocate(counts, n, h);
    let mut below = 0;
    for (i, c) in cells.iter().enumerate() {
        below += c;
        if level < below {
            return i;
        }
    }
    counts.iter().rposition(|&k| k > 0).unwrap_or(0)
}

/// Shares a bar's `h` cells among `counts` (totalling `n`) in proportion,
/// largest remainders first. Every segment with cards gets a cell when
/// there are enough, taken from the largest: a symbol that vanished would
/// say the domain has none there.
fn allocate(counts: &[i32], n: i32, h: usize) -> Vec<usize> {
    if n <= 0 {
        return vec![0; counts.len()];
    }
    let share = |k: i32| k as usize * h;
    let mut cells: Vec<usize> = counts.iter().map(|&k| share(k) / n as usize).collect();
    let mut order: Vec<usize> = (0..counts.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(share(counts[i]) % n as usize));
    // Fewer cells are left than segments with cards: one each, in order.
    let left = h - cells.iter().sum::<usize>();
    for &i in order.iter().filter(|&&i| counts[i] > 0).take(left) {
        cells[i] += 1;
    }
    let present = counts.iter().filter(|&&k| k > 0).count();
    if present <= h {
        for i in 0..counts.len() {
            if counts[i] > 0 && cells[i] == 0 {
                let big = (0..cells.len())
                    .max_by_key(|&j| cells[j])
                    .expect("some segment has cells");
                cells[big] -= 1;
                cells[i] = 1;
            }
        }
    }
    cells
}

/// Power symbols by domain as one bar `w` cells wide, then a line per
/// domain with its symbols and runes.
pub fn power(rows: &[DomainRow], w: usize) -> Vec<Line<'static>> {
    let total: i32 = rows.iter().map(|r| r.power_total).sum();
    let mut lines = Vec::new();
    let bar_w = w.saturating_sub(2);
    if total > 0 && bar_w > 0 {
        let mut spans = vec![Span::raw(" ")];
        let mut used = 0;
        let mut acc = 0;
        for r in rows {
            acc += r.power_total;
            // Cumulative rounding, so the parts fill the bar exactly.
            let end = (acc as usize * bar_w + total as usize / 2) / total as usize;
            if end > used {
                spans.push(Span::styled(
                    theme::domain_symbol(&r.domain).repeat(end - used),
                    Style::new().fg(theme::domain_color(&r.domain)),
                ));
                used = end;
            }
        }
        lines.push(Line::from(spans));
    } else {
        lines.push(Line::styled(" No cards cost power", theme::COMMENT_STYLE));
    }
    const NAME_W: usize = 10;
    for r in rows {
        let style = Style::new().fg(theme::domain_color(&r.domain));
        lines.push(Line::from(vec![
            Span::styled(format!(" {} ", theme::domain_symbol(&r.domain)), style),
            Span::styled(fit(r.domain.as_str(), NAME_W), style),
            Span::styled(pad_left(&r.power_total.to_string(), 4), theme::FG_BOLD),
            Span::styled(" symbols", theme::LABEL),
            Span::styled(pad_left(&r.runes.to_string(), 5), theme::FG_BOLD),
            Span::styled(" runes", theme::LABEL),
            Span::styled(format!("   {} cards", r.power_cards), theme::COMMENT_STYLE),
        ]));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Domain;

    fn text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn bars_stack_segments_under_their_counts() {
        let mut columns = vec![vec![0, 0]; CURVE_MAX as usize + 1];
        columns[1] = vec![6, 1];
        columns[3] = vec![0, 2];
        let curve = DomainCurve {
            segments: vec![
                Segment::Domain(Domain::Calm),
                Segment::Domain(Domain::Chaos),
            ],
            columns,
            cards: 9,
            energy: 12,
        };
        let lines = bars(&curve, 4);
        assert_eq!(lines.len(), 6);
        let rows: Vec<String> = lines.iter().map(text).collect();
        assert_eq!(rows[0].trim_end(), "    7");
        // Calm under Chaos in the 1 column; Chaos alone in the 3.
        assert_eq!(rows[4].trim_end(), "    ■■    ★★");
        assert_eq!(rows[1].trim_end(), "    ★★");
        assert!(rows[5].starts_with(" 0  1  2  3"), "{}", rows[5]);
        assert!(rows[5].trim_end().ends_with("10+"), "{}", rows[5]);
        assert!(rows.iter().all(|r| r.chars().count() == WIDTH));
        // Calm fills the bottom of the 1 column, Chaos its top.
        let colour = |row: usize| lines[row].spans[2].style.fg;
        assert_eq!(colour(4), Some(theme::domain_color(&Domain::Calm)));
        assert_eq!(colour(1), Some(theme::domain_color(&Domain::Chaos)));
        assert_eq!(average(&curve), "avg 1.3");
    }

    #[test]
    fn every_domain_in_a_bar_keeps_a_cell() {
        // In proportion, largest remainders first.
        assert_eq!(allocate(&[6, 1], 7, 4), [3, 1]);
        assert_eq!(allocate(&[1, 1, 1], 3, 3), [1, 1, 1]);
        // 1 of 9 would round to nothing; it takes a cell from the 8.
        assert_eq!(allocate(&[1, 8], 9, 3), [1, 2]);
        assert_eq!(allocate(&[0, 2], 2, 2), [0, 2]);
        // Too short for all three: the smallest goes.
        assert_eq!(allocate(&[1, 1, 7], 9, 1), [0, 0, 1]);
        assert_eq!(allocate(&[], 0, 3), Vec::<usize>::new());
    }

    #[test]
    fn power_bar_splits_by_symbols() {
        let row = |domain, power_total, runes| DomainRow {
            domain,
            cards: 0,
            power_cards: 1,
            power_total,
            runes,
        };
        let lines = power(&[row(Domain::Calm, 5, 6), row(Domain::Chaos, 15, 6)], 22);
        let bar = &lines[0];
        assert_eq!(text(bar).chars().count(), 21);
        assert_eq!(bar.spans[1].content, "■".repeat(5), "a quarter of 20");
        assert_eq!(bar.spans[2].content, "★".repeat(15));
        assert!(
            text(&lines[2]).contains("15 symbols    6 runes"),
            "{}",
            text(&lines[2])
        );
    }
}
