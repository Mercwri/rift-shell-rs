//! Library layout: the card list on the left; the card detail and (with a
//! deck open) the deck window stacked on the right.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use super::detail;
use super::{Focus, Model};
use crate::models::{Card, SortField};
use crate::ui::deckview::{DeckWindow, domain_dots};
use crate::ui::text::{fit, pad_left, width};
use crate::ui::theme;
use crate::ui::widgets::{
    cursor_line, end_of_buffer, line_number, render_lines, scroll, vsep, winbar,
};

/// Narrowest the deck window gets before the detail gives up rows.
const DECK_MIN_H: u16 = 10;

pub fn render(m: &Model, frame: &mut Frame, area: Rect) {
    // With no deck open the detail has the right side to itself, so it
    // gets more of the screen for a larger card.
    let large = m.active_deck.is_none();
    let min_right = if area.width < 90 {
        area.width / 2
    } else if large {
        (area.width / 2).clamp(44, 110)
    } else {
        (area.width * 38 / 100).clamp(44, 64)
    };
    // The list stops growing once names have room; the detail gets the rest.
    let price_w = if m.cards.iter().any(|c| c.price.is_some()) {
        PRICE_W
    } else {
        0
    };
    let list_max = Cols::fixed(m.cards.len()) + price_w + NAME_MAX;
    let list_w = area
        .width
        .saturating_sub(min_right + 1)
        .min(list_max as u16);
    let right_w = area.width.saturating_sub(list_w + 1);
    let list_area = Rect {
        width: list_w,
        ..area
    };
    let right = Rect {
        x: area.x + list_w + 1,
        width: right_w,
        ..area
    };
    render_list(m, frame, list_area);
    vsep(frame, area.x + list_w, area.y, area.height);

    let card = m.selected_card();
    let image = card.and_then(|c| m.image_path(c));
    let in_deck = card
        .zip(m.active_deck.as_ref())
        .map(|(c, d)| detail::InDeck {
            copies: d.card_count(&c.public_code),
            sideboard: d.sideboard_count(&c.public_code),
            tokens: d.token_count(&c.public_code),
            chosen: d.champion.as_deref() == Some(c.public_code.as_str()),
        });
    let diag = card.and_then(|c| m.diagnostics.get(&c.public_code));
    // A new card starts with its text scrolled to the top.
    let code = card.map(|c| c.public_code.clone()).unwrap_or_default();
    if *m.detail_card.borrow() != code {
        m.detail_scroll.set(0);
        *m.detail_card.borrow_mut() = code;
    }
    let view = detail::View {
        card,
        image: image.as_deref(),
        in_deck,
        diagnostic: diag.map(String::as_str),
        large,
        scroll: &m.detail_scroll,
    };

    render_windows(m, frame, view, right);

    // Floats go over the windows.
    if m.hover
        && let Some(card) = card
    {
        detail::render_hover(frame, area, card, image.as_deref(), m.hover_text);
    }
    if let Some(graph) = &m.graph {
        graph.render(frame, area);
    }
    if let Some(picker) = &m.filter_picker {
        picker.render(frame, area);
    }
}

fn render_windows(m: &Model, frame: &mut Frame, view: detail::View, right: Rect) {
    let Some(deck) = &m.active_deck else {
        view.render(frame, right);
        return;
    };

    // The detail's height depends only on the window's size (up to 60%), so
    // the deck below stays put as the selection moves; the deck gets the rest.
    let max_detail = (right.height * 60 / 100).max(right.height.saturating_sub(DECK_MIN_H));
    let detail_h = detail::docked_height(right.width)
        .min(max_detail)
        .min(right.height);
    view.render(
        frame,
        Rect {
            height: detail_h,
            ..right
        },
    );

    let deck_area = Rect {
        y: right.y + detail_h,
        height: right.height - detail_h,
        ..right
    };
    m.deck_height.set(deck_area.height.saturating_sub(1).into());
    DeckWindow {
        deck,
        cards: &m.deck_cards,
        cursor: (m.focus == Focus::Deck).then_some(m.deck_cursor),
        focused: m.focus == Focus::Deck,
        diagnostics: &m.diagnostics,
        problems: m.problems,
        offset: &m.deck_offset,
        tag: None,
    }
    .render(frame, deck_area);
}

/// Column layout for the card list.
struct Cols {
    num: usize,
    /// The code column's width; 0 when it's dropped to make room for names.
    code: usize,
    name: usize,
    /// What the price column shows, if it shows.
    price: Option<PriceCol>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PriceCol {
    Price,
    /// The change since the previous price, as a percentage.
    Change,
}

const SIGN_W: usize = 2;
const CODE_W: usize = 12;
const CAT_W: usize = 5;
const STAT_W: usize = 3;
const DOMAIN_W: usize = 3;
const RARITY_W: usize = 2;
const PRICE_W: usize = 9;
/// Widest the name column gets; longer names are rare and truncate.
const NAME_MAX: usize = 32;
/// Narrowest the name column gets before the code column makes way.
const NAME_MIN: usize = 16;

impl Cols {
    fn num(len: usize) -> usize {
        len.max(1).to_string().len().max(3) + 1
    }

    /// Every column but the name.
    fn fixed(len: usize) -> usize {
        Self::num(len) + SIGN_W + CODE_W + 1 + CAT_W + 1 + 3 * STAT_W + 1 + DOMAIN_W + RARITY_W
    }

    fn new(w: usize, len: usize, price: Option<PriceCol>) -> Cols {
        let price_w = if price.is_some() { PRICE_W } else { 0 };
        let name = w.saturating_sub(Self::fixed(len) + price_w);
        let code = if name >= NAME_MIN { CODE_W + 1 } else { 0 };
        Cols {
            num: Self::num(len),
            code,
            name: name + (CODE_W + 1 - code),
            price,
        }
    }
}

fn render_list(m: &Model, frame: &mut Frame, area: Rect) {
    if area.height == 0 {
        return;
    }
    let focused = m.focus == Focus::List;
    let w = area.width as usize;
    // Prices show once there are some; sorted by change, the change does.
    let price = m.cards.iter().any(|c| c.price.is_some()).then(|| {
        if m.sort().0 == SortField::Change {
            PriceCol::Change
        } else {
            PriceCol::Price
        }
    });
    let cols = Cols::new(w, m.cards.len(), price);

    let label = |s: &str, w: usize| Span::raw(fit(s, w));
    let label_r = |s: &str, w: usize| Span::raw(pad_left(s, w));
    let mut header = vec![
        Span::raw(" ".repeat(cols.num + SIGN_W)),
        label("Code", cols.code),
        label("Type", CAT_W + 1),
        label("Name", cols.name),
        label_r("E", STAT_W),
        label_r("P", STAT_W),
        label_r("M", STAT_W),
        Span::raw(" ".repeat(1 + DOMAIN_W)),
        label_r("R", RARITY_W),
    ];
    match cols.price {
        Some(PriceCol::Price) => header.push(label_r("Price", PRICE_W)),
        Some(PriceCol::Change) => header.push(label_r("Chg", PRICE_W)),
        None => {}
    }
    winbar(frame, area, header, Vec::new(), focused);

    let body = Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    };
    let h = body.height as usize;
    m.list_height.set(h);

    let message = if let Some(err) = &m.err {
        Some(Line::styled(
            format!(" Error loading cards: {err}"),
            theme::MSG_ERROR,
        ))
    } else if !m.loaded {
        Some(Line::styled(" Loading cards…", theme::COMMENT_STYLE))
    } else if m.cards.is_empty() {
        Some(if m.filters_active && m.filter.owned {
            Line::styled(
                " No cards owned match. o shows every card, C clears filters",
                theme::COMMENT_STYLE,
            )
        } else if m.filters_active && m.filter.has_any() {
            Line::styled(
                " No cards match. C clears filters, Esc clears the search",
                theme::COMMENT_STYLE,
            )
        } else {
            Line::styled(
                " No cards yet. Load them with :importcards",
                theme::COMMENT_STYLE,
            )
        })
    } else {
        None
    };
    if let Some(msg) = message {
        render_lines(frame, body, vec![msg], theme::NORMAL);
        return;
    }

    let offset = scroll(m.list_offset.get(), m.cursor, h, m.cards.len());
    m.list_offset.set(offset);
    let deck = m.active_deck.as_ref();
    let mut lines: Vec<Line<'static>> = m
        .cards
        .iter()
        .enumerate()
        .skip(offset)
        .take(h)
        .map(|(i, card)| {
            let qty = deck.map_or((0, 0), |d| {
                (
                    d.card_count(&card.public_code) + d.token_count(&card.public_code),
                    d.sideboard_count(&card.public_code),
                )
            });
            let line = row(card, &cols, i, m.cursor, focused, qty);
            if i != m.cursor {
                line
            } else if focused {
                cursor_line(line, w)
            } else {
                line.patch_style(Modifier::BOLD)
            }
        })
        .collect();
    end_of_buffer(&mut lines, h);
    render_lines(frame, body, lines, theme::NORMAL);
}

fn row(
    card: &Card,
    cols: &Cols,
    i: usize,
    cursor: usize,
    focused: bool,
    (qty, sideboard): (i32, i32),
) -> Line<'static> {
    let mut spans = vec![
        line_number(i, cursor, cols.num - 1, focused),
        Span::raw(" "),
    ];

    // Sign column: copies in the deck (or kept as tokens), or dimmed, in
    // the sideboard.
    spans.push(if qty > 0 {
        Span::styled(
            fit(&qty.to_string(), SIGN_W),
            theme::DIAG_OK.add_modifier(Modifier::BOLD),
        )
    } else if sideboard > 0 {
        Span::styled(fit(&sideboard.to_string(), SIGN_W), theme::COMMENT_STYLE)
    } else {
        Span::raw(" ".repeat(SIGN_W))
    });

    spans.push(Span::styled(
        fit(&card.public_code, cols.code),
        theme::CONSTANT,
    ));
    spans.push(Span::styled(
        fit(theme::card_short(card), CAT_W + 1),
        theme::card(card),
    ));
    let name_style = if qty > 0 {
        theme::VARIABLE.add_modifier(Modifier::BOLD)
    } else {
        theme::VARIABLE
    };
    spans.push(Span::styled(
        fit(&card.display_name, cols.name.saturating_sub(1)),
        name_style,
    ));
    spans.push(Span::raw(" "));

    spans.push(num_cell(card.energy, STAT_W));
    spans.push(num_cell(card.power, STAT_W));
    // Equipment shows the might it gives instead.
    spans.push(match (card.might, card.might_bonus) {
        (None, Some(bonus)) => Span::styled(pad_left(&format!("+{bonus}"), STAT_W), theme::NUMBER),
        (might, _) => num_cell(might, STAT_W),
    });

    spans.push(Span::raw(" "));
    let dots = domain_dots(&card.domains);
    let dots_w: usize = dots.iter().map(|d| width(&d.content)).sum();
    spans.extend(dots);
    spans.push(Span::raw(" ".repeat(DOMAIN_W.saturating_sub(dots_w))));
    spans.push(Span::styled(
        pad_left(theme::rarity_short(&card.rarity), RARITY_W),
        theme::rarity(&card.rarity),
    ));
    if let Some(col) = cols.price {
        spans.push(price_cell(card, col));
    }
    Line::from(spans)
}

fn price_cell(card: &Card, col: PriceCol) -> Span<'static> {
    let none = || Span::styled(pad_left("·", PRICE_W), theme::NON_TEXT);
    let Some(p) = &card.price else {
        return none();
    };
    match col {
        PriceCol::Price => Span::styled(
            pad_left(&crate::prices::dollars(p.cents), PRICE_W),
            theme::NUMBER,
        ),
        PriceCol::Change => match p.previous.filter(|&prev| prev > 0) {
            None => none(),
            Some(prev) => {
                let pct = (p.cents - prev) as f64 * 100.0 / prev as f64;
                let style = match p.cents.cmp(&prev) {
                    std::cmp::Ordering::Greater => theme::PRICE_UP,
                    std::cmp::Ordering::Less => theme::PRICE_DOWN,
                    std::cmp::Ordering::Equal => theme::LABEL,
                };
                Span::styled(pad_left(&format!("{pct:+.0}%"), PRICE_W), style)
            }
        },
    }
}

fn num_cell(n: Option<u8>, w: usize) -> Span<'static> {
    match n {
        Some(n) => Span::styled(pad_left(&n.to_string(), w), theme::NUMBER),
        None => Span::styled(pad_left("·", w), theme::NON_TEXT),
    }
}
