//! The compact energy sparkline deck windows show under their cards. (The
//! analysis view and the share image chart curves by domain: see
//! `domain_chart` and `stats::energy_curve`.)

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::theme;
use crate::models::DeckEntry;

/// Energy columns run 0 to the most a card costs.
const MAX: i32 = crate::stats::CURVE_MAX;

const CAT_W: usize = 4; // label column width
const COL_W: usize = 3; // per-cost column width

/// The sparkline runs at least to this cost, so a cheap deck's chart
/// still shows the curve's shape.
const MIN_TOP: usize = 7;

/// Lines [`Data::spark`] produces.
pub const SPARK_LINES: usize = 4;

/// A main deck's copies at each energy cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Data {
    totals: Vec<i32>,
}

impl Data {
    /// Tallies deck entries by energy. `energy` gives a card code's cost,
    /// or `None` to skip it (unknown cards, and those outside the main
    /// deck).
    pub fn compute(entries: &[DeckEntry], energy: impl Fn(&str) -> Option<i32>) -> Data {
        let mut totals = vec![0; MAX as usize + 1];
        for e in entries {
            if let Some(cost) = energy(&e.card_code) {
                totals[cost.clamp(0, MAX) as usize] += e.quantity;
            }
        }
        Data { totals }
    }

    /// The columns a sparkline `width` cells wide shows: costs 0 up to the
    /// deck's highest (at least [`MIN_TOP`]), the last holding every cost
    /// above it ("N+") when they don't all fit. (copies, label) each.
    fn columns(&self, width: usize) -> Vec<(i32, String)> {
        let top = self
            .totals
            .iter()
            .rposition(|&n| n > 0)
            .unwrap_or(0)
            .max(MIN_TOP);
        let fit = (width.saturating_sub(CAT_W) / COL_W).max(2);
        let last = top.min(fit - 1);
        let mut cols: Vec<(i32, String)> = (0..=last)
            .map(|c| (self.totals[c], c.to_string()))
            .collect();
        if last < top {
            let rest: i32 = self.totals[last..].iter().sum();
            cols[last] = (rest, format!("{last}+"));
        }
        cols
    }

    /// A compact chart at most `width` cells wide: two rows of eighth-block
    /// bars, the count under each bar, and the axis ([`SPARK_LINES`]
    /// lines).
    pub fn spark(&self, width: usize) -> Vec<Line<'static>> {
        const EIGHTHS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
        let cols = self.columns(width);
        let max = cols.iter().map(|(n, _)| *n).max().unwrap_or(0);
        let mut top = vec![Span::raw(" ".repeat(CAT_W))];
        let mut bottom = vec![Span::styled(format!("{:<CAT_W$}", ""), theme::LABEL)];
        let mut counts = vec![Span::styled(format!("{:<CAT_W$}", "#"), theme::LABEL)];
        let mut axis = vec![Span::styled(format!("{:<CAT_W$}", "En"), theme::LABEL)];
        for (n, label) in cols {
            // 16 steps over two rows; any card shows at least a sliver.
            let h = if max == 0 || n == 0 {
                0
            } else {
                ((n * 16 + max - 1) / max).max(1)
            } as usize;
            let (t, b) = (h.saturating_sub(8), h.min(8));
            let bar = |e: usize| {
                Span::styled(
                    format!(" {}", EIGHTHS[e].repeat(COL_W - 1)),
                    theme::FUNCTION,
                )
            };
            top.push(bar(t));
            bottom.push(bar(b));
            counts.push(styled_cell(n, theme::NUMBER));
            axis.push(Span::styled(format!("{label:>COL_W$}"), theme::LABEL));
        }
        vec![
            Line::from(top),
            Line::from(bottom),
            Line::from(counts),
            Line::from(axis),
        ]
    }
}

fn styled_cell(n: i32, style: Style) -> Span<'static> {
    if n == 0 {
        Span::styled(format!("{:>COL_W$}", "·"), theme::NON_TEXT)
    } else {
        Span::styled(format!("{n:>COL_W$}"), style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn sparkline_counts_by_energy() {
        let entries = vec![
            DeckEntry::new("a", 3), // 2
            DeckEntry::new("b", 2), // 4
            DeckEntry::new("x", 2), // unknown: skipped
            DeckEntry::new("c", 1), // 12, the most
        ];
        let d = Data::compute(&entries, |code| match code {
            "a" => Some(2),
            "b" => Some(4),
            "c" => Some(12),
            _ => None,
        });
        // Wide enough: every cost up to the deck's highest, 12.
        let lines = d.spark(60);
        assert_eq!(lines.len(), SPARK_LINES);
        assert_eq!(
            text(&lines[2]),
            "#     ·  ·  3  ·  2  ·  ·  ·  ·  ·  ·  ·  1"
        );
        assert_eq!(
            text(&lines[3]),
            "En    0  1  2  3  4  5  6  7  8  9 10 11 12"
        );
        // Narrow: the costs that don't fit share the last column.
        let lines = d.spark(34);
        assert_eq!(text(&lines[2]), "#     ·  ·  3  ·  2  ·  ·  ·  ·  1");
        assert_eq!(text(&lines[3]), "En    0  1  2  3  4  5  6  7  8 9+");
        assert!(lines.iter().all(|l| text(l).chars().count() <= 34));
        // A cheap deck still shows costs up to 7.
        let cheap = Data::compute(&[DeckEntry::new("a", 3)], |_| Some(2));
        assert_eq!(text(&cheap.spark(60)[3]), "En    0  1  2  3  4  5  6  7");
    }
}
