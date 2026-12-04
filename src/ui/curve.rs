//! The energy × type "curve" of a main deck: a full grid for the analysis
//! view and the PNG share image, and a compact energy sparkline for deck
//! windows.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::theme;
use crate::models::{CardType, DeckEntry};

/// Columns of the grid; energy above `MAX_ENERGY` clamps into the last
/// column.
pub const MIN_ENERGY: i32 = 0;
pub const MAX_ENERGY: i32 = 9;

const CAT_W: usize = 4; // label column width
const COL_W: usize = 3; // per-energy and Σ column width
const ENERGIES: usize = (MAX_ENERGY + 1) as usize;

/// The rendered width of a grid/bar line, in cells.
pub const GRID_WIDTH: usize = CAT_W + (MAX_ENERGY - MIN_ENERGY + 1) as usize * COL_W + COL_W;

/// Lines [`Data::grid`] produces.
pub const GRID_LINES: usize = 6;

/// Lines [`Data::spark`] produces.
pub const SPARK_LINES: usize = 4;

const CAT_KINDS: [CardType; 3] = [CardType::Unit, CardType::Spell, CardType::Gear];
const CAT_LABELS: [&str; 3] = ["Unt", "Spl", "Gea"];

/// Tallied counts for a deck.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Data {
    counts: [[i32; ENERGIES]; 3],
    totals: [i32; ENERGIES],
    grand: i32,
}

/// Text style for the plain-text renderings: the TUI uses box-drawing
/// characters, the PNG export sticks to ASCII.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyphs {
    Unicode,
    Ascii,
}

impl Glyphs {
    fn divider(self) -> &'static str {
        match self {
            Glyphs::Unicode => "─",
            Glyphs::Ascii => "-",
        }
    }

    fn bar(self) -> &'static str {
        match self {
            Glyphs::Unicode => "█",
            Glyphs::Ascii => "#",
        }
    }
}

impl Data {
    /// Tallies deck entries by type and energy. `stat` resolves a card code
    /// to its type and energy cost; codes it returns `None` for (unknown
    /// cards, and those outside the main deck) are skipped.
    pub fn compute(entries: &[DeckEntry], stat: impl Fn(&str) -> Option<(CardType, i32)>) -> Data {
        let mut d = Data::default();
        for e in entries {
            let Some((cat, lv)) = stat(&e.card_code) else {
                continue;
            };
            let lv = lv.clamp(0, MAX_ENERGY) as usize;
            d.totals[lv] += e.quantity;
            d.grand += e.quantity;
            if let Some(ci) = CAT_KINDS.iter().position(|k| *k == cat) {
                d.counts[ci][lv] += e.quantity;
            }
        }
        d
    }

    /// Header, one row per category, a divider and a totals row, as plain
    /// text.
    pub fn grid_text(&self, glyphs: Glyphs) -> Vec<String> {
        let mut lines = Vec::with_capacity(GRID_LINES);
        let mut hdr = " ".repeat(CAT_W);
        for lv in MIN_ENERGY..=MAX_ENERGY {
            hdr += &format!("{:>COL_W$}", axis_label(lv));
        }
        hdr += &format!("{:>COL_W$}", "Σ");
        lines.push(hdr);

        for (ci, label) in CAT_LABELS.iter().enumerate() {
            let mut row = format!("{label:<CAT_W$}");
            let mut total = 0;
            for lv in MIN_ENERGY..=MAX_ENERGY {
                let n = self.counts[ci][lv as usize];
                total += n;
                row += &cell(n);
            }
            row += &cell(total);
            lines.push(row);
        }

        lines.push(glyphs.divider().repeat(GRID_WIDTH));

        let mut tot = format!("{:<CAT_W$}", "Tot");
        for lv in MIN_ENERGY..=MAX_ENERGY {
            tot += &cell(self.totals[lv as usize]);
        }
        tot += &cell(self.grand);
        lines.push(tot);
        lines
    }

    /// An energy-distribution bar chart `height` rows tall plus an axis row,
    /// as plain text.
    pub fn bars_text(&self, height: i32, glyphs: Glyphs) -> Vec<String> {
        let max_v = (MIN_ENERGY..=MAX_ENERGY)
            .map(|lv| self.totals[lv as usize])
            .max()
            .unwrap_or(0);
        let mut lines = Vec::new();
        for row in (1..=height).rev() {
            let mut line = " ".repeat(CAT_W);
            for lv in MIN_ENERGY..=MAX_ENERGY {
                let filled = max_v > 0 && self.totals[lv as usize] * height / max_v >= row;
                let c = if filled { glyphs.bar() } else { " " };
                line += &format!("{c:>COL_W$}");
            }
            lines.push(line);
        }
        let mut axis = " ".repeat(CAT_W);
        for lv in MIN_ENERGY..=MAX_ENERGY {
            axis += &format!("{:>COL_W$}", axis_label(lv));
        }
        lines.push(axis);
        lines
    }

    /// Per-energy totals for the energy costs the grid shows.
    pub fn energy_totals(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        (MIN_ENERGY..=MAX_ENERGY).map(|lv| (lv, self.totals[lv as usize]))
    }

    /// The grid with each cell highlighted: types in their colour,
    /// counts as numbers, empty cells dimmed ([`GRID_LINES`] lines).
    pub fn grid(&self) -> Vec<Line<'static>> {
        let mut lines = Vec::with_capacity(GRID_LINES);
        let mut hdr = vec![Span::styled(" ".repeat(CAT_W), theme::LABEL)];
        for lv in MIN_ENERGY..=MAX_ENERGY {
            hdr.push(Span::styled(
                format!("{:>COL_W$}", axis_label(lv)),
                theme::LABEL,
            ));
        }
        hdr.push(Span::styled(format!("{:>COL_W$}", "Σ"), theme::LABEL));
        lines.push(Line::from(hdr));

        for (ci, label) in CAT_LABELS.iter().enumerate() {
            let mut row = vec![Span::styled(
                format!("{label:<CAT_W$}"),
                theme::card_type(Some(&CAT_KINDS[ci])),
            )];
            for lv in MIN_ENERGY..=MAX_ENERGY {
                row.push(styled_cell(self.counts[ci][lv as usize], theme::NUMBER));
            }
            row.push(styled_cell(self.counts[ci].iter().sum(), theme::NUMBER));
            lines.push(Line::from(row));
        }
        lines.push(Line::styled(
            Glyphs::Unicode.divider().repeat(GRID_WIDTH),
            theme::NON_TEXT,
        ));
        let bold = theme::NUMBER.add_modifier(Modifier::BOLD);
        let mut tot = vec![Span::styled(format!("{:<CAT_W$}", "Tot"), theme::LABEL)];
        for lv in MIN_ENERGY..=MAX_ENERGY {
            tot.push(styled_cell(self.totals[lv as usize], bold));
        }
        tot.push(styled_cell(self.grand, bold));
        lines.push(Line::from(tot));
        lines
    }

    /// The bar chart as styled lines (`height` + 1 of them).
    pub fn bars(&self, height: i32) -> Vec<Line<'static>> {
        let text = self.bars_text(height, Glyphs::Unicode);
        let last = text.len() - 1;
        text.into_iter()
            .enumerate()
            .map(|(i, t)| {
                let style = if i == last {
                    theme::LABEL
                } else {
                    theme::FUNCTION
                };
                Line::styled(t, style)
            })
            .collect()
    }

    /// A compact energy chart: two rows of eighth-block bars, the count
    /// under each bar, and the energy axis ([`SPARK_LINES`] lines).
    pub fn spark(&self) -> Vec<Line<'static>> {
        const EIGHTHS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
        let max = self.energy_totals().map(|(_, n)| n).max().unwrap_or(0);
        let mut top = vec![Span::raw(" ".repeat(CAT_W))];
        let mut bottom = vec![Span::styled(format!("{:<CAT_W$}", ""), theme::LABEL)];
        let mut counts = vec![Span::styled(format!("{:<CAT_W$}", "#"), theme::LABEL)];
        let mut axis = vec![Span::styled(format!("{:<CAT_W$}", "En"), theme::LABEL)];
        for (lv, n) in self.energy_totals() {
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
                format!("{:>COL_W$}", axis_label(lv)),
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

/// An energy column's label: the last one holds everything above it.
fn axis_label(energy: i32) -> String {
    if energy == MAX_ENERGY {
        format!("{energy}+")
    } else {
        energy.to_string()
    }
}

fn styled_cell(n: i32, style: Style) -> Span<'static> {
    if n == 0 {
        Span::styled(format!("{:>COL_W$}", "·"), theme::NON_TEXT)
    } else {
        Span::styled(format!("{n:>COL_W$}"), style)
    }
}

fn cell(n: i32) -> String {
    if n == 0 {
        format!("{:>COL_W$}", "·")
    } else {
        format!("{n:>COL_W$}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_and_grid() {
        let entries = vec![
            DeckEntry::new("u1", 3), // Unit 2
            DeckEntry::new("u2", 2), // Unit 4
            DeckEntry::new("s1", 3), // Spell 1
            DeckEntry::new("g0", 1), // Gear 0
            DeckEntry::new("x1", 2), // unknown -> skipped
            DeckEntry::new("u9", 1), // Unit 12 -> clamped to 9+
        ];
        let d = Data::compute(&entries, |code| match code {
            "u1" => Some((CardType::Unit, 2)),
            "u2" => Some((CardType::Unit, 4)),
            "s1" => Some((CardType::Spell, 1)),
            "g0" => Some((CardType::Gear, 0)),
            "u9" => Some((CardType::Unit, 12)),
            _ => None,
        });

        assert_eq!(d.grand, 3 + 2 + 3 + 1 + 1);
        assert_eq!(d.counts[0][2], 3);
        assert_eq!(d.counts[0][4], 2);
        assert_eq!(d.counts[0][MAX_ENERGY as usize], 1, "energy 12 not clamped");
        assert_eq!(d.totals[0], 1);

        let grid = d.grid_text(Glyphs::Unicode);
        assert_eq!(grid.len(), GRID_LINES);
        assert_eq!(grid[0], "      0  1  2  3  4  5  6  7  8 9+  Σ");
        assert!(grid[1].starts_with("Unt"));
        assert!(grid[5].starts_with("Tot"));
        assert!(grid.iter().all(|l| l.chars().count() == GRID_WIDTH));
        assert_eq!(grid[1], "Unt   ·  ·  3  ·  2  ·  ·  ·  ·  1  6");
    }

    #[test]
    fn bars_line_count() {
        let d = Data::compute(&[], |_| None);
        assert_eq!(d.bars_text(4, Glyphs::Ascii).len(), 5);
        assert_eq!(d.bars(4).len(), 5);
        assert_eq!(d.spark().len(), SPARK_LINES);
    }
}
