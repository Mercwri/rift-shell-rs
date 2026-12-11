//! The `gp` price graph: a card's price history in a float, after the
//! Bloomberg Terminal's GP screen: a line on black with amber axes, under a
//! row of the period's figures.
//!
//! The keyboard zooms the view in and out of the history and scrolls it
//! through time; the figures and the price axis follow what's in view.

use chrono::NaiveDate;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Axis, Chart, Dataset, GraphType};

use crate::models::Card;
use crate::prices::dollars;
use crate::ui::keys::{Key, graph as keys};
use crate::ui::text::split_line;
use crate::ui::theme;
use crate::ui::widgets::{float, price_change, render_lines};

/// Widest and tallest the float gets.
const MAX_W: u16 = 84;
const MAX_H: u16 = 22;

/// The fewest days the view narrows to.
const MIN_SPAN: i64 = 7;

/// What a key did to the graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphKey {
    /// Handled (or ignored); the graph stays open.
    Stay,
    Close,
}

/// A printing's prices, oldest first.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceGraph {
    pub code: String,
    pub name: String,
    pub foil: bool,
    pub points: Vec<(NaiveDate, i64)>,
    /// The view's first day, as days after the first price.
    from: i64,
    /// How many days the view covers.
    span: i64,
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
        let mut g = PriceGraph {
            code: card.public_code.clone(),
            name: card.display_name.clone(),
            foil: card.price.as_ref().is_some_and(|p| p.foil),
            points: history
                .into_iter()
                .filter_map(|(d, c)| Some((NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()?, c)))
                .collect(),
            from: 0,
            span: 0,
        };
        g.span = g.total_days();
        g
    }

    /// Days from the first price to the last.
    fn total_days(&self) -> i64 {
        match (self.points.first(), self.points.last()) {
            (Some(a), Some(b)) => (b.0 - a.0).num_days().max(0),
            _ => 0,
        }
    }

    /// The days in view, as days after the first price.
    pub fn view(&self) -> (i64, i64) {
        (self.from, self.from + self.span)
    }

    /// Whether the whole history is in view.
    pub fn showing_all(&self) -> bool {
        self.span >= self.total_days()
    }

    /// Moves the view to start at `from`, kept within the history.
    fn set_from(&mut self, from: i64) {
        self.from = from.clamp(0, (self.total_days() - self.span).max(0));
    }

    /// Narrows (`in`) or widens the view by half, about its middle, or about
    /// its right edge when that's the latest price.
    fn zoom(&mut self, zoom_in: bool) {
        let total = self.total_days();
        let at_end = self.from + self.span >= total;
        let span = if zoom_in {
            (self.span / 2).max(MIN_SPAN.min(total))
        } else {
            (self.span * 2).min(total)
        };
        let from = if at_end {
            total - span
        } else {
            self.from + (self.span - span) / 2
        };
        self.span = span;
        self.set_from(from);
    }

    /// Handles a key while the graph is open.
    pub fn handle_key(&mut self, key: &Key) -> GraphKey {
        let step = (self.span / 4).max(1);
        if key.is(&keys::CLOSE) {
            return GraphKey::Close;
        } else if key.is(&keys::ZOOM_IN) {
            self.zoom(true);
        } else if key.is(&keys::ZOOM_OUT) {
            self.zoom(false);
        } else if key.is(&keys::SCROLL_BACK) {
            self.set_from(self.from - step);
        } else if key.is(&keys::SCROLL_FORWARD) {
            self.set_from(self.from + step);
        } else if key.is(&keys::PAGE_BACK) {
            self.set_from(self.from - self.span);
        } else if key.is(&keys::PAGE_FORWARD) {
            self.set_from(self.from + self.span);
        } else if key.is(&keys::START) {
            self.set_from(0);
        } else if key.is(&keys::END) {
            self.set_from(i64::MAX / 2);
        } else if key.is(&keys::ALL) {
            self.span = self.total_days();
            self.from = 0;
        }
        GraphKey::Stay
    }

    /// The prices in view, as (days after the first price, cents).
    fn visible(&self) -> Vec<(i64, i64)> {
        let Some(&(start, _)) = self.points.first() else {
            return Vec::new();
        };
        let (a, b) = self.view();
        self.points
            .iter()
            .map(|&(d, c)| ((d - start).num_days(), c))
            .filter(|&(x, _)| (a..=b).contains(&x))
            .collect()
    }

    /// The figures for the prices in view.
    pub fn figures(&self) -> Option<Figures> {
        let points = self.visible();
        let cents = points.iter().map(|&(_, c)| c);
        Some(Figures {
            last: points.last()?.1,
            first: points.first()?.1,
            high: cents.clone().max()?,
            low: cents.clone().min()?,
            average: cents.sum::<i64>() / points.len() as i64,
        })
    }

    /// The line through the view: the prices in it, plus where the line
    /// crosses each edge from a price outside, so it runs edge to edge.
    fn line(&self) -> Vec<(f64, f64)> {
        let Some(&(start, _)) = self.points.first() else {
            return Vec::new();
        };
        let (a, b) = self.view();
        let (a, b) = (a as f64, b as f64);
        let all: Vec<(f64, f64)> = self
            .points
            .iter()
            .map(|&(d, c)| ((d - start).num_days() as f64, c as f64 / 100.0))
            .collect();
        let at = |x: f64| {
            all.windows(2).find_map(|w| {
                let ((x0, y0), (x1, y1)) = (w[0], w[1]);
                (x0 < x && x < x1).then(|| y0 + (y1 - y0) * (x - x0) / (x1 - x0))
            })
        };
        let mut line = Vec::new();
        line.extend(at(a).map(|y| (a, y)));
        line.extend(all.iter().copied().filter(|&(x, _)| a <= x && x <= b));
        line.extend(at(b).map(|y| (b, y)));
        line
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
            vec![self.hint_line(inner.width as usize)],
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
        let days = self.visible().len();
        spans.push(Span::styled(
            format!("  {days} day{}", if days == 1 { "" } else { "s" }),
            theme::LABEL,
        ));
        Line::from(spans)
    }

    /// The keys, and the dates in view when zoomed.
    fn hint_line(&self, width: usize) -> Line<'static> {
        let left = vec![Span::styled(
            " +/- zoom  h/l scroll  H/L page  0/$ ends  a all  q closes",
            theme::COMMENT_STYLE,
        )];
        let mut right = Vec::new();
        if let (Some(&(first, _)), false) = (self.points.first(), self.showing_all()) {
            let (a, b) = self.view();
            let day = |n: i64| (first + chrono::Duration::days(n)).format("%d %b %y");
            right.push(Span::styled(
                format!("{} – {} ", day(a), day(b)),
                theme::LABEL,
            ));
        }
        split_line(left, right, width, theme::FLOAT)
    }

    fn render_chart(&self, frame: &mut Frame, area: Rect) {
        let first = self.points[0].0;
        let (a, b) = self.view();
        let start = first + chrono::Duration::days(a);
        let end = first + chrono::Duration::days(b);
        let data = self.line();
        let (x0, x1) = (a as f64, (b as f64).max(a as f64 + 1.0));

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

        let up = data.last().map(|p| p.1) >= data.first().map(|p| p.1);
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
                    .bounds([x0, x1])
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

    fn press(g: &mut PriceGraph, name: &str) -> GraphKey {
        g.handle_key(&Key::named(name))
    }

    #[test]
    fn zooms_and_scrolls_through_time() {
        // 64 days, a price each day.
        let start = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
        let days: Vec<(String, i64)> = (0..=64)
            .map(|i| ((start + chrono::Duration::days(i)).to_string(), 100 + i))
            .collect();
        let card = Card::default();
        let mut g = PriceGraph::new(&card, days);
        assert_eq!(g.view(), (0, 64));
        assert!(g.showing_all());

        // Zooming in from the whole history keeps the latest prices in view.
        press(&mut g, "+");
        assert_eq!(g.view(), (32, 64));
        assert_eq!(g.figures().unwrap().first, 132);
        press(&mut g, "k");
        assert_eq!(g.view(), (48, 64));

        // Scrolling moves a quarter of the view, a page moves all of it,
        // and neither runs off either end.
        press(&mut g, "h");
        assert_eq!(g.view(), (44, 60));
        press(&mut g, "H");
        assert_eq!(g.view(), (28, 44));
        for _ in 0..10 {
            press(&mut g, "H");
        }
        assert_eq!(g.view(), (0, 16));
        press(&mut g, "$");
        assert_eq!(g.view(), (48, 64));
        press(&mut g, "0");
        assert_eq!(g.view(), (0, 16));

        // Zooming away from the end keeps the middle; never narrower than a
        // week, never wider than the history.
        press(&mut g, "l");
        assert_eq!(g.view(), (4, 20));
        press(&mut g, "+");
        assert_eq!(g.view(), (8, 16));
        press(&mut g, "+");
        press(&mut g, "+");
        assert_eq!(g.view().1 - g.view().0, MIN_SPAN);
        for _ in 0..10 {
            press(&mut g, "-");
        }
        assert!(g.showing_all());
        press(&mut g, "+");
        press(&mut g, "a");
        assert!(g.showing_all());

        assert_eq!(press(&mut g, "x"), GraphKey::Stay);
        assert_eq!(press(&mut g, "q"), GraphKey::Close);
        assert_eq!(press(&mut g, "esc"), GraphKey::Close);
    }

    #[test]
    fn the_line_runs_edge_to_edge() {
        // Weekly prices: a view between them still draws the line across.
        let mut g = graph(&[
            ("2026-10-01", 100),
            ("2026-10-15", 300),
            ("2026-10-29", 100),
        ]);
        g.span = 7;
        g.set_from(3);
        let line = g.line();
        assert_eq!(line.first(), Some(&(3.0, 1.0 + 2.0 * 3.0 / 14.0)));
        assert_eq!(line.last(), Some(&(10.0, 1.0 + 2.0 * 10.0 / 14.0)));
        // No prices in view: no figures, but still a line.
        assert_eq!(g.figures(), None);
        assert_eq!(line.len(), 2);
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
