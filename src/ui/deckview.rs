//! The deck window shared by the library and the deck list: entries grouped
//! by zone and type under fold-style headers, rule diagnostics in the sign
//! column, zone counts, and an energy sparkline at the bottom.

use std::cell::Cell;
use std::collections::HashMap;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::curve;
use super::text::{fit, pad_left, truncate};
use super::theme;
use super::widgets::{cursor_line, end_of_buffer, render_lines, scroll, winbar};
use crate::models::{
    Board, Card, CardType, Deck, Domain, MAIN_DECK_MIN, MAX_COPIES_PER_CARD, SIDEBOARD_MAX, Slot,
    ValidationResult, Zone, legend,
};

/// The deck's cards, by code.
pub type Cards = HashMap<String, Card>;

/// Display groups, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Legend,
    ChosenChampion,
    Unit,
    Spell,
    Gear,
    Battlefield,
    Rune,
    Other,
    Sideboard,
}

impl Group {
    /// A slot's group: the chosen champion and the sideboard have their
    /// own; any other card goes by its type (champion units are units).
    fn of(slot: &Slot, card: Option<&Card>) -> Group {
        match slot.board {
            Board::Champion => return Group::ChosenChampion,
            Board::Sideboard => return Group::Sideboard,
            Board::Main => {}
        }
        let Some(card) = card else {
            return Group::Other;
        };
        if card.is_token() {
            return Group::Other;
        }
        match card.primary_type() {
            Some(CardType::Legend) => Group::Legend,
            Some(CardType::Unit) => Group::Unit,
            Some(CardType::Spell) => Group::Spell,
            Some(CardType::Gear) => Group::Gear,
            Some(CardType::Battlefield) => Group::Battlefield,
            Some(CardType::Rune) => Group::Rune,
            _ => Group::Other,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Group::Legend => "Legend",
            Group::ChosenChampion => "Chosen Champion",
            Group::Unit => "Units",
            Group::Spell => "Spells",
            Group::Gear => "Gear",
            Group::Battlefield => "Battlefields",
            Group::Rune => "Runes",
            Group::Other => "Other",
            Group::Sideboard => "Sideboard",
        }
    }

    fn style(self) -> Style {
        let t = match self {
            Group::Legend => Some(CardType::Legend),
            Group::ChosenChampion | Group::Unit => Some(CardType::Unit),
            Group::Spell => Some(CardType::Spell),
            Group::Gear => Some(CardType::Gear),
            Group::Battlefield => Some(CardType::Battlefield),
            Group::Rune => Some(CardType::Rune),
            Group::Other | Group::Sideboard => None,
        };
        if self == Group::ChosenChampion {
            return theme::CHOSEN_CHAMPION;
        }
        theme::card_type(t.as_ref())
    }
}

/// The deck's slots in display order: by group, then energy, then code.
pub fn ordered(deck: &Deck, cards: &Cards) -> Vec<Slot> {
    let mut slots: Vec<(Slot, Group, u8)> = deck
        .slots()
        .into_iter()
        .map(|s| {
            let card = cards.get(&s.card_code);
            let g = Group::of(&s, card);
            (s, g, card.and_then(|c| c.energy).unwrap_or(0))
        })
        .collect();
    slots.sort_by(|a, b| (a.1, a.2, &a.0.card_code).cmp(&(b.1, b.2, &b.0.card_code)));
    slots.into_iter().map(|(s, _, _)| s).collect()
}

/// Each card a validation error names, with that error's message, as
/// LSP-style diagnostics.
pub fn diagnostics(result: &ValidationResult) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for err in &result.errors {
        for code in &err.cards {
            out.entry(code.clone())
                .or_insert_with(|| err.message.clone());
        }
    }
    out
}

/// How far a deck is from legal: errors about missing pieces (a short main
/// deck, no legend) and errors about cards that break a rule.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Problems {
    pub missing: usize,
    pub violations: usize,
}

impl Problems {
    pub fn of(result: &ValidationResult) -> Problems {
        let violations = result.errors.iter().filter(|e| !e.cards.is_empty()).count();
        Problems {
            missing: result.errors.len() - violations,
            violations,
        }
    }
}

/// The domains a deck plays: its legend's, or without a legend, every
/// domain among its cards (Colorless aside), in deck order.
pub fn deck_domains(deck: &Deck, cards: &Cards) -> Vec<Domain> {
    if let Some(legend) = legend(deck, cards) {
        return legend.domains.clone();
    }
    let mut out: Vec<Domain> = Vec::new();
    for d in deck
        .entries
        .iter()
        .filter_map(|e| cards.get(&e.card_code))
        .flat_map(|c| c.domains.iter())
    {
        if *d != Domain::Colorless && !out.contains(d) {
            out.push(d.clone());
        }
    }
    out
}

/// Domain swatches, each in its own shape.
pub fn domain_dots(domains: &[Domain]) -> Vec<Span<'static>> {
    domains
        .iter()
        .map(|d| {
            Span::styled(
                theme::domain_symbol(d),
                Style::new().fg(theme::domain_color(d)),
            )
        })
        .collect()
}

/// The "38/40 ✓" summary of the main deck: green and ticked when the whole
/// deck is legal, red with a count when cards break a rule.
pub fn summary(main: i32, problems: Problems) -> Vec<Span<'static>> {
    let legal = problems.missing == 0 && problems.violations == 0;
    let count_style = if legal {
        theme::DIAG_OK.add_modifier(Modifier::BOLD)
    } else {
        theme::NUMBER
    };
    let mut spans = vec![
        Span::styled(main.to_string(), count_style),
        Span::styled(format!("/{MAIN_DECK_MIN}"), theme::LABEL),
    ];
    if problems.violations > 0 {
        spans.push(Span::styled(
            format!(" ✗ {}", problems.violations),
            theme::DIAG_ERROR,
        ));
    } else if legal {
        spans.push(Span::styled(" ✓", theme::DIAG_OK));
    }
    spans
}

/// Legend, rune and battlefield counts against what a deck needs, e.g.
/// "Legend 1/1  Runes 6/12  Battlefields 3/3", and the sideboard's, e.g.
/// "Sideboard 4/10".
pub fn zone_counts(deck: &Deck, cards: &Cards) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    for zone in [Zone::Legend, Zone::Rune, Zone::Battlefield] {
        let need = zone.required().expect("fixed-size zone");
        let have = deck.zone_count(zone, cards);
        let style = match have.cmp(&need) {
            std::cmp::Ordering::Equal => theme::DIAG_OK,
            std::cmp::Ordering::Greater => theme::DIAG_ERROR,
            std::cmp::Ordering::Less => theme::NUMBER,
        };
        spans.push(Span::styled(format!(" {} ", zone.label()), theme::LABEL));
        spans.push(Span::styled(have.to_string(), style));
        spans.push(Span::styled(format!("/{need}"), theme::LABEL));
    }
    let side = deck.sideboard_total();
    if side > 0 {
        let style = if side > SIDEBOARD_MAX {
            theme::DIAG_ERROR
        } else {
            theme::NUMBER
        };
        spans.push(Span::styled(" Sideboard ", theme::LABEL));
        spans.push(Span::styled(side.to_string(), style));
        spans.push(Span::styled(format!("/{SIDEBOARD_MAX}"), theme::LABEL));
    }
    spans
}

/// The main deck's curve along `axis` (energy or power), chosen champion
/// included. Cards without the cost count as 0.
pub fn curve(axis: curve::Axis, deck: &Deck, cards: &Cards) -> curve::Data {
    curve::Data::compute(axis, &deck.main_entries(), |code| {
        let card = cards.get(code)?;
        if Zone::of(card) != Zone::Main {
            return None;
        }
        let t = card.primary_type()?.clone();
        let cost = if axis == curve::POWER {
            card.power
        } else {
            card.energy
        };
        Some((t, cost.map_or(0, i32::from)))
    })
}

pub struct DeckWindow<'a> {
    pub deck: &'a Deck,
    pub cards: &'a Cards,
    /// Index into [`ordered`] of the cursor; `None` draws no cursor.
    pub cursor: Option<usize>,
    pub focused: bool,
    pub diagnostics: &'a HashMap<String, String>,
    pub problems: Problems,
    /// Remembered scroll position, updated as the cursor moves.
    pub offset: &'a Cell<usize>,
    /// Extra winbar text before the summary (e.g. "[active]").
    pub tag: Option<Span<'static>>,
}

enum Row<'a> {
    Header(Group, i32),
    Entry(usize, &'a Slot),
}

impl DeckWindow<'_> {
    pub fn render(&self, frame: &mut Frame, area: Rect) {
        if area.height == 0 {
            return;
        }
        let body = Rect {
            y: area.y + 1,
            height: area.height - 1,
            ..area
        };
        let w = body.width as usize;
        if self.deck.slots().is_empty() {
            self.winbar(frame, area, (false, false));
            render_lines(
                frame,
                body,
                vec![Line::styled(
                    " Empty deck: add cards from the library",
                    theme::COMMENT_STYLE,
                )],
                theme::NORMAL,
            );
            return;
        }

        let order = ordered(self.deck, self.cards);
        let group_of = |s: &Slot| Group::of(s, self.cards.get(&s.card_code));
        let mut rows = Vec::new();
        let mut group: Option<Group> = None;
        for (i, e) in order.iter().enumerate() {
            let g = group_of(e);
            if group != Some(g) {
                group = Some(g);
                let count = order
                    .iter()
                    .filter(|o| group_of(o) == g)
                    .map(|o| o.quantity)
                    .sum();
                rows.push(Row::Header(g, count));
            }
            rows.push(Row::Entry(i, e));
        }

        // Zone counts, and the sparkline when there's room for it, sit at
        // the bottom.
        let footer = 2;
        let spark = body.height as usize >= rows.len().min(8) + curve::SPARK_LINES + footer + 2;
        let list_h = if spark {
            body.height as usize - curve::SPARK_LINES - footer - 1
        } else {
            (body.height as usize).saturating_sub(footer)
        };

        let cursor_row = self.cursor.and_then(|c| {
            rows.iter()
                .position(|r| matches!(r, Row::Entry(i, _) if *i == c))
        });
        let offset = match cursor_row {
            // Keep the group header in view at the top.
            Some(r) => scroll(self.offset.get(), r, list_h, rows.len()),
            None => self.offset.get().min(rows.len().saturating_sub(list_h)),
        };
        self.offset.set(offset);
        self.winbar(frame, area, (offset > 0, offset + list_h < rows.len()));

        let mut lines: Vec<Line<'static>> = rows
            .iter()
            .skip(offset)
            .take(list_h)
            .map(|row| match row {
                Row::Header(g, n) => Line::from(vec![
                    Span::styled(" ▾ ", theme::NON_TEXT),
                    Span::styled(g.label(), g.style().add_modifier(Modifier::BOLD)),
                    Span::styled(format!(" {n}"), theme::LABEL),
                ]),
                Row::Entry(i, e) => {
                    let line = self.entry_line(e, w);
                    if Some(*i) == self.cursor {
                        if self.focused {
                            cursor_line(line, w)
                        } else {
                            line.patch_style(Modifier::BOLD)
                        }
                    } else {
                        line
                    }
                }
            })
            .collect();

        end_of_buffer(&mut lines, list_h);
        lines.push(Line::default());
        lines.push(Line::from(zone_counts(self.deck, self.cards)));
        if spark {
            lines.push(Line::default());
            lines.extend(curve(curve::ENERGY, self.deck, self.cards).spark());
        }
        render_lines(frame, body, lines, theme::NORMAL);
    }

    /// The title row: domains and name on the left; on the right, whether
    /// rows are scrolled out of view (`hidden`: above, below), the tag and
    /// the summary.
    fn winbar(&self, frame: &mut Frame, area: Rect, hidden: (bool, bool)) {
        let mut right = Vec::new();
        let arrows = match hidden {
            (false, false) => "",
            (true, true) => "▲▼",
            (true, false) => "▲",
            (false, true) => "▼",
        };
        if !arrows.is_empty() {
            // Without a cursor the window scrolls by itself; say how.
            let how = if self.cursor.is_none() { " j k" } else { "" };
            let hint = if self.focused || self.cursor.is_some() {
                how
            } else {
                " l"
            };
            right.push(Span::styled(format!("{arrows}{hint} "), theme::LABEL));
        }
        if let Some(tag) = &self.tag {
            right.push(tag.clone());
            right.push(Span::raw(" "));
        }
        right.extend(summary(
            self.deck.zone_count(Zone::Main, self.cards),
            self.problems,
        ));
        right.push(Span::raw(" "));
        let mut left = vec![Span::raw(" ")];
        left.extend(domain_dots(&deck_domains(self.deck, self.cards)));
        if left.len() > 1 {
            left.push(Span::raw(" "));
        }
        left.push(Span::raw(self.deck.name.clone()));
        winbar(frame, area, left, right, self.focused);
    }

    fn entry_line(&self, e: &Slot, w: usize) -> Line<'static> {
        let card = self.cards.get(&e.card_code);
        let sign = if self.diagnostics.contains_key(&e.card_code) {
            Span::styled("✗ ", theme::DIAG_ERROR)
        } else {
            Span::raw("  ")
        };
        let at_max = e.quantity >= MAX_COPIES_PER_CARD && !card.is_some_and(Card::is_rune);
        let qty_style = if at_max {
            theme::NUMBER.add_modifier(Modifier::BOLD)
        } else {
            theme::NUMBER
        };
        const CODE_W: usize = 12;
        let show_code = w >= 48;
        let tail_w = if show_code { CODE_W + 1 } else { 0 } + 3;
        let name_w = w.saturating_sub(2 + 4 + tail_w + 1);
        let name = card.map_or(e.card_code.as_str(), |c| c.display_name.as_str());
        let mut spans = vec![
            sign,
            Span::styled(pad_left(&format!("{}× ", e.quantity), 4), qty_style),
            Span::styled(fit(&truncate(name, name_w), name_w), theme::VARIABLE),
        ];
        if show_code {
            spans.push(Span::styled(
                format!(" {}", fit(&e.card_code, CODE_W)),
                theme::CONSTANT,
            ));
        }
        let energy = card
            .and_then(|c| c.energy)
            .map_or(String::new(), |n| n.to_string());
        spans.push(Span::styled(pad_left(&energy, 3), theme::NUMBER));
        Line::from(spans)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{DeckEntry, Supertype, ValidationError};

    fn cards() -> Cards {
        let card = |code: &str, t: CardType, energy: Option<u8>| Card {
            public_code: code.into(),
            display_name: code.into(),
            types: vec![t],
            energy,
            ..Default::default()
        };
        let mut champ = card("C1", CardType::Unit, Some(4));
        champ.supertype = Some(Supertype::Champion);
        [
            card("U1", CardType::Unit, Some(3)),
            card("U2", CardType::Unit, Some(1)),
            card("S1", CardType::Spell, Some(2)),
            card("L1", CardType::Legend, None),
            card("R1", CardType::Rune, None),
            champ,
        ]
        .into_iter()
        .map(|c| (c.public_code.clone(), c))
        .collect()
    }

    #[test]
    fn orders_by_group_then_energy() {
        let deck = Deck {
            champion: Some("C1".into()),
            entries: ["R1", "S1", "X9", "U1", "C1", "L1", "U2"]
                .iter()
                .map(|c| DeckEntry::new(*c, 1))
                .collect(),
            sideboard: vec![DeckEntry::new("S1", 2)],
            ..Default::default()
        };
        let order = ordered(&deck, &cards());
        let rows: Vec<(&str, Board)> = order
            .iter()
            .map(|s| (s.card_code.as_str(), s.board))
            .collect();
        // The chosen champion is set apart; its other copy is a unit.
        assert_eq!(
            rows,
            [
                ("L1", Board::Main),
                ("C1", Board::Champion),
                ("U2", Board::Main),
                ("U1", Board::Main),
                ("C1", Board::Main),
                ("S1", Board::Main),
                ("R1", Board::Main),
                ("X9", Board::Main),
                ("S1", Board::Sideboard),
            ]
        );
    }

    #[test]
    fn diagnostics_and_problems() {
        let result = ValidationResult {
            valid: false,
            errors: vec![
                ValidationError {
                    code: "too_many_copies".into(),
                    message: "U1: 4 copies".into(),
                    cards: vec!["U1".into()],
                },
                ValidationError {
                    code: "no_legend".into(),
                    message: "No legend".into(),
                    cards: Vec::new(),
                },
            ],
        };
        let d = diagnostics(&result);
        assert_eq!(d.len(), 1);
        assert_eq!(d["U1"], "U1: 4 copies");
        assert_eq!(
            Problems::of(&result),
            Problems {
                missing: 1,
                violations: 1
            }
        );
    }
}
