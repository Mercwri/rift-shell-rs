//! The compact energy sparkline deck windows show under their cards. (The
//! analysis view and the share image chart curves by domain: see
//! `domain_chart` and `stats::energy_curve`.)

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::theme;
use crate::models::DeckEntry;

/// Energy columns run 0 to this; higher costs share the last ("9+").
const MAX: i32 = 9;

const CAT_W: usize = 4; // label column width
const COL_W: usize = 3; // per-cost column width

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

    fn label(cost: i32) -> String {
        if cost == MAX {
            format!("{cost}+")
        } else {
            cost.to_string()
        }
    }

    /// A compact chart: two rows of eighth-block bars, the count under each
    /// bar, and the axis ([`SPARK_LINES`] lines).
    pub fn spark(&self) -> Vec<Line<'static>> {
        const EIGHTHS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
        let max = self.totals.iter().copied().max().unwrap_or(0);
        let mut top = vec![Span::raw(" ".repeat(CAT_W))];
        let mut bottom = vec![Span::styled(format!("{:<CAT_W$}", ""), theme::LABEL)];
        let mut counts = vec![Span::styled(format!("{:<CAT_W$}", "#"), theme::LABEL)];
        let mut axis = vec![Span::styled(format!("{:<CAT_W$}", "En"), theme::LABEL)];
        for (c, &n) in self.totals.iter().enumerate() {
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
            axis.push(Span::styled(
                format!("{:>COL_W$}", Self::label(c as i32)),
                theme::LABEL,
            ));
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
            DeckEntry::new("c", 1), // 12: the 9+ column
        ];
        let d = Data::compute(&entries, |code| match code {
            "a" => Some(2),
            "b" => Some(4),
            "c" => Some(12),
            _ => None,
        });
        let lines = d.spark();
        assert_eq!(lines.len(), SPARK_LINES);
        assert_eq!(text(&lines[2]), "#     ·  ·  3  ·  2  ·  ·  ·  ·  1");
        assert_eq!(text(&lines[3]), "En    0  1  2  3  4  5  6  7  8 9+");
    }
}
