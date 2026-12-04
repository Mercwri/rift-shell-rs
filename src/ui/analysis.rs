//! The analysis view for the open deck: the energy and power curves and
//! deck legality on the left; the legend, champion and signature cards,
//! power against runes by domain, and sample opening hands on the right.

use std::collections::HashMap;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::models::{
    Card, Deck, MAX_SIGNATURE_CARDS, OPENING_HAND, ValidationResult, Zone, chosen_champion, legend,
    validate_deck,
};
use crate::stats::{self, DomainRow};
use crate::store::SharedStore;
use crate::ui::curve;
use crate::ui::deckview::{self, Problems, summary};
use crate::ui::keys::{Key, analysis as keys};
use crate::ui::msg::{Cmd, Msg, err_string};
use crate::ui::text::{fit, pad_left, truncate};
use crate::ui::theme;
use crate::ui::widgets::{render_lines, vsep, winbar};

pub struct Model {
    store: SharedStore,
    deck: Option<Deck>,
    cards: HashMap<String, Card>,

    domains: Vec<DomainRow>,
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

    pub fn update(&mut self, msg: Msg) -> Cmd {
        if let Msg::AnalysisCardsLoaded(result) = msg {
            self.loaded = true;
            match result {
                Err(e) => self.err = Some(e),
                Ok(cards) => {
                    self.cards = cards;
                    if let Some(deck) = &self.deck {
                        self.domains = stats::domain_rows(deck, &self.cards);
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
            .max(curve::ENERGY.width() as u16 + 2)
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
            let mut s = summary(
                deck.zone_count(Zone::Main, &self.cards),
                Problems::of(&self.validation),
            );
            s.push(Span::raw(" "));
            s
        };
        stack(
            frame,
            left,
            vec![
                (curve_title, curve_right, self.curve_lines(curve::ENERGY, 4)),
                (
                    vec![Span::raw(" Power curve")],
                    Vec::new(),
                    self.curve_lines(curve::POWER, 3),
                ),
                (
                    vec![Span::raw(" Legality")],
                    Vec::new(),
                    self.legality_lines(),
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
                    vec![Span::raw(" Power and runes")],
                    Vec::new(),
                    self.domain_lines(),
                ),
                (
                    vec![Span::raw(" Opening hand")],
                    hint("d", "draw"),
                    self.hand_lines(w),
                ),
            ],
        );
    }

    /// The main deck's curve along `axis`: a type grid, then bars
    /// `bar_height` rows tall.
    fn curve_lines(&self, axis: curve::Axis, bar_height: i32) -> Vec<Line<'static>> {
        let Some(deck) = &self.deck else {
            return Vec::new();
        };
        let d = deckview::curve(axis, deck, &self.cards);
        let mut lines: Vec<Line<'static>> = d.grid().into_iter().map(indent).collect();
        lines.push(Line::default());
        lines.extend(d.bars(bar_height).into_iter().map(indent));
        lines
    }

    /// Per domain: main-deck cards, the cards that cost power and their
    /// total power, and the runes in the rune deck.
    fn domain_lines(&self) -> Vec<Line<'static>> {
        if self.domains.is_empty() {
            return vec![Line::styled(
                " Add a legend to set the deck's domains",
                theme::COMMENT_STYLE,
            )];
        }
        const NAME_W: usize = 8;
        const COL_W: usize = 7;
        let mut lines = vec![Line::from(vec![
            Span::styled(format!("   {}", fit("", NAME_W)), theme::LABEL),
            Span::styled(pad_left("Cards", COL_W), theme::LABEL),
            Span::styled(pad_left("Power", COL_W), theme::LABEL),
            Span::styled(pad_left("Σ", COL_W), theme::LABEL),
            Span::styled(pad_left("Runes", COL_W), theme::LABEL),
        ])];
        for row in &self.domains {
            let color = Style::new().fg(theme::domain_color(&row.domain));
            lines.push(Line::from(vec![
                Span::styled(format!(" {} ", theme::domain_symbol(&row.domain)), color),
                Span::styled(fit(row.domain.as_str(), NAME_W), color),
                Span::styled(pad_left(&row.cards.to_string(), COL_W), theme::NUMBER),
                Span::styled(pad_left(&row.power_cards.to_string(), COL_W), theme::NUMBER),
                Span::styled(pad_left(&row.power_total.to_string(), COL_W), theme::NUMBER),
                Span::styled(pad_left(&row.runes.to_string(), COL_W), theme::NUMBER),
            ]));
        }
        lines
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

    fn hand_lines(&self, w: usize) -> Vec<Line<'static>> {
        if self.hand.is_empty() {
            return vec![Line::styled(
                format!(" Draw {OPENING_HAND} cards with d"),
                theme::COMMENT_STYLE,
            )];
        }
        self.hand.iter().map(|c| card_line(c, w)).collect()
    }
}

/// One drawn card: type, name, and energy/power/might.
pub fn card_line(c: &Card, w: usize) -> Line<'static> {
    let stats = stat_text(c);
    let name_w = w.saturating_sub(1 + 6 + stats.len() + 2);
    Line::from(vec![
        Span::raw(" "),
        Span::styled(fit(theme::card_short(c), 6), theme::card(c)),
        Span::styled(
            fit(&truncate(&c.display_name, name_w.saturating_sub(1)), name_w),
            theme::VARIABLE,
        ),
        Span::styled(format!(" {stats}"), theme::NUMBER),
    ])
}

/// "E3 P1 M4": energy, power and might (or an equipment's "M+2"), each
/// only when the card has it.
pub fn stat_text(c: &Card) -> String {
    let might = c
        .might
        .map(|m| format!("M{m}"))
        .or(c.might_bonus.map(|b| format!("M+{b}")));
    [
        c.energy.map(|e| format!("E{e}")),
        c.power.map(|p| format!("P{p}")),
        might,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ")
}

fn indent(line: Line<'static>) -> Line<'static> {
    let mut spans = vec![Span::raw(" ")];
    spans.extend(line.spans);
    Line::from(spans)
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
