//! The analysis view for the open deck. On the left, the main deck's energy
//! curve with each domain's cards stacked as its symbol, and the same curve
//! for units, spells and gear. On the right, the legend, champion and
//! signature cards, the power curve (power symbols against runes by
//! domain), legality, the odds of opening with a unit of 2 energy or less,
//! and sample opening hands, which mark such units.

use std::collections::HashMap;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::models::{
    Card, CardType, Deck, MAX_SIGNATURE_CARDS, MULLIGAN, OPENING_HAND, ValidationResult, Zone,
    chosen_champion, legend, validate_deck,
};
use crate::stats::{self, CHEAP_UNIT_ENERGY, DomainCurve, DomainRow, HandOdds, is_cheap_unit};
use crate::store::SharedStore;
use crate::ui::deckview::{Problems, summary};
use crate::ui::domain_chart;
use crate::ui::keys::{Key, analysis as keys};
use crate::ui::msg::{Cmd, Msg, err_string};
use crate::ui::text::{fit, pad_left, split_line, truncate};
use crate::ui::theme;
use crate::ui::widgets::{price_change, render_lines, vsep, winbar};

pub struct Model {
    store: SharedStore,
    deck: Option<Deck>,
    cards: HashMap<String, Card>,

    domains: Vec<DomainRow>,
    /// The main deck's energy curve, then units', spells' and gear's.
    curve: Option<DomainCurve>,
    by_type: Vec<(&'static str, DomainCurve)>,
    /// The odds of cheap units in an opening hand.
    odds: Option<HandOdds>,
    validation: ValidationResult,
    hand: Vec<Card>,
    /// A draw asked for while the deck's cards were loading.
    pending: bool,

    loaded: bool,
    err: Option<String>,
}

impl Model {
    pub fn new(store: SharedStore) -> Self {
        Self {
            store,
            deck: None,
            cards: HashMap::new(),
            domains: Vec::new(),
            curve: None,
            by_type: Vec::new(),
            odds: None,
            validation: ValidationResult::default(),
            hand: Vec::new(),
            pending: false,
            loaded: false,
            err: None,
        }
    }

    /// Switches to `deck` and loads its cards in the background. The hand
    /// is kept when it's the same deck.
    pub fn set_deck(&mut self, deck: Option<Deck>) -> Cmd {
        let same = self.deck.as_ref().map(|d| &d.id) == deck.as_ref().map(|d| &d.id);
        if !same {
            self.hand.clear();
            self.pending = false;
        }
        self.deck = deck;
        self.err = None;
        let Some(deck) = &self.deck else {
            self.cards.clear();
            self.loaded = true;
            return Cmd::None;
        };
        self.loaded = false;
        let codes = deck.unique_codes();
        let store = self.store.clone();
        Cmd::task(move || {
            Msg::AnalysisCardsLoaded(
                store
                    .lock()
                    .get_cards_by_code_map(&codes)
                    .map_err(err_string),
            )
        })
    }

    /// Reloads the deck's cards, e.g. for new prices.
    pub fn reload(&mut self) -> Cmd {
        self.set_deck(self.deck.clone())
    }

    pub fn update(&mut self, msg: Msg) -> Cmd {
        if let Msg::AnalysisCardsLoaded(result) = msg {
            self.loaded = true;
            match result {
                Err(e) => self.err = Some(e),
                Ok(cards) => {
                    self.cards = cards;
                    if let Some(deck) = &self.deck {
                        self.domains = stats::domain_rows(deck, &self.cards);
                        self.odds = Some(stats::cheap_unit_odds(deck, &self.cards, OPENING_HAND));
                        self.curve = Some(stats::energy_curve(deck, &self.cards, None));
                        self.by_type = [
                            ("Units", CardType::Unit),
                            ("Spells", CardType::Spell),
                            ("Gear", CardType::Gear),
                        ]
                        .into_iter()
                        .map(|(name, t)| (name, stats::energy_curve(deck, &self.cards, Some(&t))))
                        .collect();
                        self.validation = validate_deck(Some(deck), &self.cards);
                    }
                    if std::mem::take(&mut self.pending) {
                        self.draw();
                    }
                }
            }
        }
        Cmd::None
    }

    /// Draws a sample opening hand, as soon as the deck's cards are in.
    pub fn draw(&mut self) -> Cmd {
        let Some(deck) = &self.deck else {
            return Cmd::error("No deck open");
        };
        if !self.loaded {
            self.pending = true;
            return Cmd::None;
        }
        if self.err.is_some() {
            return Cmd::None;
        }
        self.hand = stats::draw_hand(deck, &self.cards, OPENING_HAND);
        Cmd::None
    }

    pub fn handle_key(&mut self, key: &Key) -> Cmd {
        if key.is(&keys::DRAW_HAND) {
            self.draw()
        } else {
            Cmd::None
        }
    }

    // ── View ────────────────────────────────────────────────────────────────

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let message = if self.deck.is_none() {
            Some(Line::styled(
                " No deck open. :e {deck} opens one",
                theme::COMMENT_STYLE,
            ))
        } else if !self.loaded {
            Some(Line::styled(" Loading…", theme::COMMENT_STYLE))
        } else {
            self.err
                .as_ref()
                .map(|e| Line::styled(format!(" Error: {e}"), theme::MSG_ERROR))
        };
        if let Some(msg) = message {
            winbar(frame, area, vec![Span::raw(" Analysis")], Vec::new(), true);
            let body = Rect {
                y: area.y + 1,
                height: area.height.saturating_sub(1),
                ..area
            };
            render_lines(frame, body, vec![msg], theme::NORMAL);
            return;
        }

        let left_w = (area.width / 2)
            .max(domain_chart::WIDTH as u16 + 2)
            .min(area.width);
        let left = Rect {
            width: left_w,
            ..area
        };
        let right = Rect {
            x: area.x + left_w + 1,
            width: area.width.saturating_sub(left_w + 1),
            ..area
        };
        vsep(frame, area.x + left_w, area.y, area.height);

        let deck = self.deck.as_ref().expect("checked above");
        let curve_title = vec![Span::raw(format!(" Energy curve · {}", deck.name))];
        let curve_right = {
            let mut s = Vec::new();
            if let Some(c) = &self.curve {
                s.push(Span::styled(domain_chart::average(c), theme::FG_BOLD));
                s.push(Span::raw("  "));
            }
            s.extend(summary(
                deck.zone_count(Zone::Main, &self.cards),
                Problems::of(&self.validation),
            ));
            s.push(Span::raw(" "));
            s
        };
        let cards = self.curve.as_ref().map_or(0, |c| c.cards);
        stack(
            frame,
            left,
            vec![
                (curve_title, curve_right, self.energy_lines()),
                (
                    vec![Span::raw(" Energy curve by type")],
                    vec![Span::styled(format!("{cards} cards "), theme::LABEL)],
                    self.type_lines(left_w as usize),
                ),
            ],
        );
        let w = right.width as usize;
        let hint = |k: &str, what: &str| {
            vec![
                Span::styled(k.to_string(), theme::FUNCTION),
                Span::styled(format!(" {what} "), theme::COMMENT_STYLE),
            ]
        };
        stack(
            frame,
            right,
            vec![
                (
                    vec![Span::raw(" Champion")],
                    Vec::new(),
                    self.champion_lines(w),
                ),
                (
                    vec![Span::raw(" Power curve")],
                    vec![Span::styled(
                        format!(
                            "{} domain{} · {} runes ",
                            self.domains.len(),
                            if self.domains.len() == 1 { "" } else { "s" },
                            self.domains.iter().map(|r| r.runes).sum::<i32>()
                        ),
                        theme::LABEL,
                    )],
                    self.domain_lines(w),
                ),
                (
                    vec![Span::raw(" Legality")],
                    self.value_spans(),
                    self.legality_lines(),
                ),
                (
                    vec![Span::raw(format!(
                        " Opening hand odds · units ≤{CHEAP_UNIT_ENERGY} energy"
                    ))],
                    self.odds
                        .as_ref()
                        .map(|o| {
                            vec![Span::styled(
                                format!("{} of {} cards ", o.hits, o.pool),
                                theme::LABEL,
                            )]
                        })
                        .unwrap_or_default(),
                    self.odds_lines(w),
                ),
                (
                    vec![Span::raw(" Opening hand")],
                    hint("d", "draw"),
                    self.hand_lines(w),
                ),
            ],
        );
    }

    /// The cards by domain, and the main deck's energy curve stacked by
    /// domain (units, spells and gear: no legend, battlefields or runes).
    fn energy_lines(&self) -> Vec<Line<'static>> {
        let Some(curve) = &self.curve else {
            return Vec::new();
        };
        if curve.cards == 0 {
            return vec![Line::styled(
                " No units, spells or gear yet",
                theme::COMMENT_STYLE,
            )];
        }
        let mut lines = vec![domain_chart::legend(curve), Line::default()];
        lines.extend(domain_chart::bars(curve, ENERGY_BARS));
        lines
    }

    /// The energy curve of each of units, spells and gear, under a line
    /// with its count and average.
    fn type_lines(&self, w: usize) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        for (name, curve) in &self.by_type {
            let left = vec![
                Span::styled(
                    format!(" {name} "),
                    theme::VARIABLE.add_modifier(Modifier::BOLD),
                ),
                Span::styled(curve.cards.to_string(), theme::LABEL),
            ];
            let right = vec![Span::styled(
                format!("{} ", domain_chart::average(curve)),
                theme::FG_BOLD,
            )];
            let width = w.min(domain_chart::WIDTH + 1);
            lines.push(split_line(left, right, width, Style::new()));
            if curve.cards > 0 {
                lines.extend(domain_chart::bars(curve, TYPE_BARS));
            }
        }
        lines
    }

    /// Power symbols by domain against the runes that pay for them.
    fn domain_lines(&self, w: usize) -> Vec<Line<'static>> {
        if self.domains.is_empty() {
            return vec![Line::styled(
                " Add a legend to set the deck's domains",
                theme::COMMENT_STYLE,
            )];
        }
        domain_chart::power(&self.domains, w.min(48))
    }

    /// The deck's price, its change since the previous prices, and copies
    /// without one, e.g. "$214.50 ▲$3.10 +1% · 2 unpriced". Empty when
    /// none of its cards has a price.
    fn value_spans(&self) -> Vec<Span<'static>> {
        let Some(deck) = &self.deck else {
            return Vec::new();
        };
        if !self.cards.values().any(|c| c.price.is_some()) {
            return Vec::new();
        }
        let v = deck.value(&self.cards);
        let mut spans = vec![Span::styled(
            crate::prices::dollars(v.cents),
            theme::FG_BOLD,
        )];
        if v.previous_cents != v.cents {
            spans.push(Span::raw(" "));
            spans.push(price_change(v.cents, v.previous_cents));
        }
        if v.unpriced > 0 {
            spans.push(Span::styled(
                format!(" · {} unpriced", v.unpriced),
                theme::LABEL,
            ));
        }
        spans.push(Span::raw(" "));
        spans
    }

    fn legality_lines(&self) -> Vec<Line<'static>> {
        if self.validation.errors.is_empty() {
            return vec![Line::styled(" ✓ Legal deck", theme::DIAG_OK)];
        }
        self.validation
            .errors
            .iter()
            .map(|e| {
                // Missing pieces are warnings; rule breaks are errors.
                let (sign, style) = if e.cards.is_empty() {
                    ("○", theme::DIAG_WARN)
                } else {
                    ("✗", theme::DIAG_ERROR)
                };
                Line::styled(format!(" {sign} {}", e.message), style)
            })
            .collect()
    }

    /// The legend, the chosen champion and the signature cards.
    fn champion_lines(&self, w: usize) -> Vec<Line<'static>> {
        let Some(deck) = &self.deck else {
            return Vec::new();
        };
        let label = |s: &str| Span::styled(format!(" {}", fit(s, 11)), theme::LABEL);
        let name_w = w.saturating_sub(12);
        let named = |c: Option<&Card>, missing: &str| match c {
            Some(c) => Span::styled(
                truncate(&c.display_name, name_w),
                theme::card(c).add_modifier(Modifier::BOLD),
            ),
            None => Span::styled(missing.to_string(), theme::COMMENT_STYLE),
        };
        let mut lines = vec![
            Line::from(vec![
                label("Legend"),
                named(legend(deck, &self.cards), "none"),
            ]),
            Line::from(vec![
                label("Champion"),
                named(chosen_champion(deck, &self.cards), "none"),
            ]),
        ];
        let signatures: Vec<(&Card, i32)> = deck
            .entries
            .iter()
            .filter_map(|e| self.cards.get(&e.card_code).map(|c| (c, e.quantity)))
            .filter(|(c, _)| c.is_signature())
            .collect();
        let total: i32 = signatures.iter().map(|(_, q)| q).sum();
        let total_style = if total > MAX_SIGNATURE_CARDS {
            theme::DIAG_ERROR
        } else {
            theme::NUMBER
        };
        lines.push(Line::from(vec![
            label("Signatures"),
            Span::styled(total.to_string(), total_style),
            Span::styled(format!("/{MAX_SIGNATURE_CARDS}"), theme::LABEL),
        ]));
        for (card, qty) in signatures {
            lines.push(Line::from(vec![
                Span::styled(pad_left(&format!("{qty}× "), 15), theme::NUMBER),
                Span::styled(
                    truncate(&card.display_name, w.saturating_sub(16)),
                    theme::card(card),
                ),
            ]));
        }
        lines
    }

    /// The chance of at least one cheap unit in the opening hand as a
    /// gauge, and after a mulligan, then of each number of them.
    fn odds_lines(&self, w: usize) -> Vec<Line<'static>> {
        let Some(odds) = &self.odds else {
            return Vec::new();
        };
        if odds.pool == 0 {
            return vec![Line::styled(" No cards to draw yet", theme::COMMENT_STYLE)];
        }
        const LABEL_W: usize = 15;
        const PCT_W: usize = 7;
        let bar_w = w.saturating_sub(1 + LABEL_W + PCT_W + 1).clamp(4, 40);
        let headline = |label: &str, p: f64| {
            let style = if p >= GOOD_ODDS {
                theme::DIAG_OK
            } else if p >= FAIR_ODDS {
                theme::DIAG_WARN
            } else {
                theme::DIAG_ERROR
            };
            let mut spans = vec![Span::styled(fit(label, LABEL_W + 1), theme::FG_BOLD)];
            spans.extend(gauge(p, bar_w, style));
            spans.push(Span::styled(percent(p), style.add_modifier(Modifier::BOLD)));
            Line::from(spans)
        };
        let mut lines = vec![
            headline(" At least 1", odds.at_least_one()),
            headline(&format!(" Mulligan {MULLIGAN}"), odds.with_mulligan),
            Line::default(),
        ];
        for (k, p) in odds.exactly.iter().enumerate() {
            let label = format!(" {k} unit{}", if k == 1 { "" } else { "s" });
            let mut row = vec![Span::styled(fit(&label, LABEL_W + 1), theme::LABEL)];
            row.extend(gauge(*p, bar_w, theme::FUNCTION));
            row.push(Span::styled(percent(*p), theme::NUMBER));
            lines.push(Line::from(row));
        }
        lines
    }

    /// The drawn cards under column headings, units of
    /// [`CHEAP_UNIT_ENERGY`] or less marked.
    fn hand_lines(&self, w: usize) -> Vec<Line<'static>> {
        if self.hand.is_empty() {
            return vec![Line::styled(
                format!(" Draw {OPENING_HAND} cards with d"),
                theme::COMMENT_STYLE,
            )];
        }
        let cols = HandCols::new(w);
        let mut lines = vec![cols.header()];
        lines.extend(self.hand.iter().map(|c| cols.row(c)));
        let cheap = self.hand.iter().filter(|c| is_cheap_unit(c)).count();
        lines.push(Line::styled(
            match cheap {
                0 => format!(" ✗ No unit at ≤{CHEAP_UNIT_ENERGY} energy"),
                n => format!(
                    " ▶ {n} unit{} at ≤{CHEAP_UNIT_ENERGY} energy",
                    if n == 1 { "" } else { "s" }
                ),
            },
            if cheap == 0 {
                theme::DIAG_WARN
            } else {
                theme::DIAG_OK
            },
        ));
        lines
    }
}

/// Rows the energy curve's tallest bar takes.
const ENERGY_BARS: usize = 6;
/// Rows each type's tallest bar takes.
const TYPE_BARS: usize = 3;

/// At least this chance of a cheap unit shows as good; at least
/// [`FAIR_ODDS`], fair; less, poor.
const GOOD_ODDS: f64 = 0.8;
const FAIR_ODDS: f64 = 0.6;

/// A bar `w` cells wide (and a space), filled to `p` (0 to 1) with solid
/// blocks in `style`, the rest shaded: it reads by shape as well as
/// colour.
fn gauge(p: f64, w: usize, style: Style) -> Vec<Span<'static>> {
    let filled = ((p * w as f64).round() as usize).min(w);
    vec![
        Span::styled("█".repeat(filled), style),
        Span::styled(format!("{} ", "░".repeat(w - filled)), theme::NON_TEXT),
    ]
}

fn percent(p: f64) -> String {
    pad_left(&format!("{:.1}%", p * 100.0), 6)
}

/// The opening hand's columns: a mark, type, name, and energy, power and
/// might each in its own column.
struct HandCols {
    name: usize,
}

const MARK_W: usize = 3;
const TYPE_W: usize = 7;
const STAT_W: usize = 4;

impl HandCols {
    fn new(w: usize) -> Self {
        Self {
            name: w.saturating_sub(MARK_W + TYPE_W + 3 * STAT_W + 1).min(36),
        }
    }

    fn header(&self) -> Line<'static> {
        Line::from(vec![
            Span::raw(" ".repeat(MARK_W)),
            Span::styled(fit("Type", TYPE_W), theme::LABEL),
            Span::styled(fit("Name", self.name), theme::LABEL),
            Span::styled(pad_left("En", STAT_W), theme::LABEL),
            Span::styled(pad_left("Pw", STAT_W), theme::LABEL),
            Span::styled(pad_left("Mt", STAT_W), theme::LABEL),
        ])
    }

    /// A card's row. A cheap unit is marked ▶ (so it reads without colour)
    /// and its name and energy are bold green.
    fn row(&self, c: &Card) -> Line<'static> {
        let cheap = is_cheap_unit(c);
        let stat = |v: Option<String>, style: Style| match v {
            Some(v) => Span::styled(pad_left(&v, STAT_W), style),
            None => Span::styled(pad_left("·", STAT_W), theme::NON_TEXT),
        };
        let might = c
            .might
            .map(|m| m.to_string())
            .or(c.might_bonus.map(|b| format!("+{b}")));
        let (mark, name_style, energy_style) = if cheap {
            let hi = theme::DIAG_OK.add_modifier(Modifier::BOLD);
            (Span::styled(" ▶ ", hi), hi, hi)
        } else {
            (
                Span::raw(" ".repeat(MARK_W)),
                theme::VARIABLE,
                theme::NUMBER,
            )
        };
        Line::from(vec![
            mark,
            Span::styled(fit(theme::card_short(c), TYPE_W), theme::card(c)),
            Span::styled(
                fit(
                    &truncate(&c.display_name, self.name.saturating_sub(1)),
                    self.name,
                ),
                name_style,
            ),
            stat(c.energy.map(|e| e.to_string()), energy_style),
            stat(c.power.map(|p| p.to_string()), theme::NUMBER),
            stat(might, theme::NUMBER),
        ])
    }
}

type Section = (Vec<Span<'static>>, Vec<Span<'static>>, Vec<Line<'static>>);

/// Stacks titled sections down `area`, each as tall as its content; the
/// last one takes what's left.
fn stack(frame: &mut Frame, area: Rect, sections: Vec<Section>) {
    let mut y = area.y;
    let bottom = area.y + area.height;
    let n = sections.len();
    for (i, (title, right, lines)) in sections.into_iter().enumerate() {
        if y >= bottom {
            break;
        }
        let want = lines.len() as u16 + 1 + u16::from(i + 1 < n);
        let h = if i + 1 == n {
            bottom - y
        } else {
            want.min(bottom - y)
        };
        let rect = Rect {
            y,
            height: h,
            ..area
        };
        winbar(frame, rect, title, right, true);
        if h > 1 {
            let body = Rect {
                y: y + 1,
                height: h - 1,
                ..rect
            };
            render_lines(frame, body, lines, theme::NORMAL);
        }
        y += h;
    }
}
