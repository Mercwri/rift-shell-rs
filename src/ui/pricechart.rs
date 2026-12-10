//! The `gp` price graph: a card's price history in a float, after the
//! Bloomberg Terminal's GP screen: a line on black with amber axes, under a
//! row of the period's figures.

use chrono::NaiveDate;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Axis, Chart, Dataset, GraphType};

use crate::models::Card;
use crate::prices::dollars;
use crate::ui::text::split_line;
use crate::ui::theme;
use crate::ui::widgets::{float, price_change, render_lines};

/// Widest and tallest the float gets.
const MAX_W: u16 = 84;
const MAX_H: u16 = 22;

/// A printing's prices, oldest first.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceGraph {
    pub code: String,
    pub name: String,
    pub foil: bool,
    pub points: Vec<(NaiveDate, i64)>,
}

/// The period's figures: last, first, high, low and average, in cents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Figures {
    pub last: i64,
    pub first: i64,
    pub high: i64,
    pub low: i64,
    pub average: i64,
}

impl PriceGraph {
    /// From the store's history (date strings that don't parse are left out).
    pub fn new(card: &Card, history: Vec<(String, i64)>) -> PriceGraph {
        PriceGraph {
            code: card.public_code.clone(),
            name: card.display_name.clone(),
            foil: card.price.as_ref().is_some_and(|p| p.foil),
            points: history
                .into_iter()
                .filter_map(|(d, c)| Some((NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()?, c)))
                .collect(),
        }
    }

    pub fn figures(&self) -> Option<Figures> {
        let cents = self.points.iter().map(|&(_, c)| c);
        Some(Figures {
            last: self.points.last()?.1,
            first: self.points.first()?.1,
            high: cents.clone().max()?,
            low: cents.clone().min()?,
            average: cents.sum::<i64>() / self.points.len() as i64,
        })
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let w = MAX_W.min(area.width.saturating_sub(2));
        let h = MAX_H.min(area.height.saturating_sub(1));
        let title = format!("{} GP", self.code);
        let inner = float(frame, area, &title, w, h);
        if inner.height < 3 {
            return;
        }

        let mut left = vec![Span::styled(
            format!(" {}", self.name),
            theme::TITLE.add_modifier(Modifier::BOLD),
        )];
        if self.foil {
            left.push(Span::styled(" foil", theme::LABEL));
        }
        let right = vec![Span::styled("TCGplayer market · USD ", theme::LABEL)];
        let mut head = vec![split_line(left, right, inner.width as usize, theme::FLOAT)];
        head.push(self.figures_line());
        render_lines(frame, Rect { height: 2, ..inner }, head, theme::FLOAT);
        let hint = Rect {
            y: inner.y + inner.height - 1,
            height: 1,
            ..inner
        };
        render_lines(
            frame,
            hint,
            vec![Line::styled(" any key closes", theme::COMMENT_STYLE)],
            theme::FLOAT,
        );
        let body = Rect {
            y: inner.y + 3,
            height: inner.height.saturating_sub(4),
            ..inner
        };
        if self.points.len() < 2 {
            let note = if self.points.is_empty() {
                " No prices yet: :updateprices records today's"
            } else {
                " One day of prices so far: run :updateprices (or rift-shell update-prices) daily to draw a graph"
            };
            render_lines(
                frame,
                body,
                vec![Line::styled(note, theme::COMMENT_STYLE)],
                theme::FLOAT,
            );
            return;
        }
        self.render_chart(frame, body);
    }

    /// "Last $2.10  Chg ▲$0.20 +11%  High $2.50  Low $1.80  Avg $2.05  14 days".
    fn figures_line(&self) -> Line<'static> {
        let Some(f) = self.figures() else {
            return Line::default();
        };
        let figure = |label: &str, cents: i64| {
            [
                Span::styled(format!("  {label} "), theme::LABEL),
                Span::styled(dollars(cents), theme::NUMBER.add_modifier(Modifier::BOLD)),
            ]
        };
        let mut spans: Vec<Span<'static>> = figure("Last", f.last).into();
        spans[0] = Span::styled(" Last ", theme::LABEL);
        spans.push(Span::styled("  Chg ", theme::LABEL));
        spans.push(price_change(f.last, f.first));
        spans.extend(figure("High", f.high));
        spans.extend(figure("Low", f.low));
        spans.extend(figure("Avg", f.average));
        let days = self.points.len();
        spans.push(Span::styled(
            format!("  {days} day{}", if days == 1 { "" } else { "s" }),
            theme::LABEL,
        ));
        Line::from(spans)
    }

    fn render_chart(&self, frame: &mut Frame, area: Rect) {
        let start = self.points[0].0;
        let end = self.points[self.points.len() - 1].0;
        let data: Vec<(f64, f64)> = self
            .points
            .iter()
            .map(|&(d, c)| ((d - start).num_days() as f64, c as f64 / 100.0))
            .collect();
        let span_days = ((end - start).num_days() as f64).max(1.0);

        let (lo, hi) = data.iter().fold((f64::MAX, f64::MIN), |(lo, hi), &(_, y)| {
            (lo.min(y), hi.max(y))
        });
        // Room above and below the line; a flat line gets a band around it.
        let pad = ((hi - lo) * 0.1).max(hi * 0.02).max(0.05);
        let (y0, y1) = ((lo - pad).max(0.0), hi + pad);
        let money =
            |v: f64| Span::styled(dollars((v * 100.0).round() as i64), theme::FG_DARK_STYLE);
        let day =
            |d: NaiveDate| Span::styled(d.format("%d %b %y").to_string(), theme::FG_DARK_STYLE);
        let mid = start + chrono::Duration::days((end - start).num_days() / 2);

        let up = self.points[self.points.len() - 1].1 >= self.points[0].1;
        let line_style = if up {
            theme::PRICE_LINE_UP
        } else {
            theme::PRICE_LINE_DOWN
        };
        let datasets = vec![
            Dataset::default()
                .marker(Marker::Braille)
                .graph_type(GraphType::Line)
                .style(line_style)
                .data(&data),
        ];
        let chart = Chart::new(datasets)
            .style(theme::FLOAT)
            .x_axis(
                Axis::default()
                    .style(theme::CHART_AXIS)
                    .bounds([0.0, span_days])
                    .labels(vec![day(start), day(mid), day(end)]),
            )
            .y_axis(
                Axis::default()
                    .style(theme::CHART_AXIS)
                    .bounds([y0, y1])
                    .labels(vec![money(y0), money((y0 + y1) / 2.0), money(y1)]),
            );
        frame.render_widget(chart, area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn graph(points: &[(&str, i64)]) -> PriceGraph {
        let card = Card {
            public_code: "OGN-001/298".into(),
            display_name: "Blazing Scorcher".into(),
            ..Default::default()
        };
        PriceGraph::new(
            &card,
            points.iter().map(|&(d, c)| (d.to_string(), c)).collect(),
        )
    }

    #[test]
    fn figures_cover_the_period() {
        let g = graph(&[
            ("2026-12-01", 100),
            ("2026-12-02", 180),
            ("2026-12-05", 120),
        ]);
        assert_eq!(
            g.figures(),
            Some(Figures {
                last: 120,
                first: 100,
                high: 180,
                low: 100,
                average: 133,
            })
        );
        assert_eq!(graph(&[]).figures(), None);
    }

    #[test]
    fn renders_at_any_size() {
        for points in [
            vec![],
            vec![("2026-12-01", 100)],
            vec![("2026-12-01", 100), ("2026-12-01", 100)],
            vec![("2026-12-01", 0), ("2026-12-09", 0)],
            vec![
                ("2026-11-01", 4200),
                ("2026-12-01", 3900),
                ("2026-12-09", 4500),
            ],
        ] {
            let g = graph(&points);
            for (w, h) in [(100, 30), (20, 6), (3, 2)] {
                let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
                t.draw(|f| g.render(f, f.area())).unwrap();
            }
        }
    }
}
