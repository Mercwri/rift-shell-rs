//! The `?` help float: key bindings for the current view, then the global
//! ones and some commands, laid out in columns like which-key.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use super::app::View;
use super::text::{fit, width};
use super::theme;
use super::widgets::{float, render_lines};

type Section = (&'static str, &'static [(&'static str, &'static str)]);

const LIBRARY: Section = (
    "Library",
    &[
        ("j k", "down / up (5j: five)"),
        ("gg G", "first / last (12G: line 12)"),
        ("C-d C-u", "half page down / up"),
        ("C-f C-b", "page down / up"),
        ("/", "search by name, live"),
        ("Esc", "clear the search"),
        ("f", "filter picker"),
        ("C", "clear all filters"),
        ("F", "filters on / off"),
        ("gd", "this card's champion cards"),
        ("C-o", "back to before gd"),
        ("K", "card art, full size"),
        ("gp", "price graph"),
        ("+ - ↑ ↓", "(in gp) zoom in / out"),
        ("h l H L", "(in gp) scroll / page through time"),
        ("0 $ a q", "(in gp) start / latest / all / close"),
        ("t", "(in K) card text over the art on / off"),
        ("P", "alternate printings on / off"),
        ("o", "only cards owned on / off"),
        ("C-e C-y", "scroll the card text"),
        ("a + ⏎", "add a copy to the deck"),
        ("x - ⌫", "remove a copy"),
        ("s S", "add to / remove from the sideboard"),
        ("a on a token", "keep it with the deck's tokens"),
        ("h l", "focus list / deck window"),
        ("C-w w", "swap window focus"),
    ],
);

const DECKS: Section = (
    "Decks",
    &[
        ("j k gg G", "move"),
        ("⏎ o", "open in the library (again: close)"),
        ("n", "new deck"),
        ("r", "rename"),
        ("c", "clone"),
        ("x D", "delete (asks first)"),
        ("e", "export (txt, clip, png, note, code)"),
        ("i", "import a file, or a list or code copied"),
        ("l h", "focus the preview / the list"),
        ("j k C-d C-u", "in the preview: scroll it"),
        ("C-e C-y", "scroll the preview"),
    ],
);

const ANALYSIS: Section = ("Analysis", &[("d", "draw a sample opening hand")]);

const COLLECTION: Section = (
    "Collection",
    &[
        ("j k gg G", "move"),
        ("a + C-a", "own one more (4a: four)"),
        ("x - C-x", "own one fewer"),
        ("/", "search by name or code"),
        ("f C", "filter picker / clear filters"),
        ("i", "quick entry: 42 42a 42x3 -42"),
        ("d", "only the deck's cards (none open: pick)"),
        ("m", "only the deck's cards to get"),
        ("o", "only cards owned"),
        ("gp", "price graph"),
        (":session", "what this session added, and its worth"),
    ],
);

const ASSIGNMENTS: Section = (
    "Assignments",
    &[
        ("h l ⏎", "focus boxes / cards"),
        ("[ ]", "previous / next box (anywhere)"),
        ("n r", "new box / rename"),
        ("D", "delete box (cards unassigned)"),
        ("L", ":link the box to a deck"),
        ("F", "fill the box from its deck"),
        ("/", "find any card to put in"),
        ("a + C-a", "put a copy in the box (4a)"),
        ("x - C-x", "take a copy out"),
        ("o", "every owned card / the box's"),
        ("m", "only the deck's cards missing"),
        ("f C", "filter / clear"),
    ],
);

const GLOBAL: Section = (
    "Everywhere",
    &[
        (":", "command line (Tab completes)"),
        ("?", "this help"),
        ("Tab S-Tab", "next / previous view"),
        ("gt gT", "next / previous view"),
        ("! @ # $ %", "library … collection / boxes"),
        ("u C-r", "undo / redo a deck change"),
        ("ZZ C-c", "quit"),
    ],
);

const COMMANDS: Section = (
    "Commands",
    &[
        (":e {deck}", "open a deck"),
        (":new [name]", "create a deck"),
        (":close", "close the open deck"),
        (":w  :q", "save / quit"),
        (":rename :clone", "the open deck"),
        (":export code", "txt, clip, png, note, code"),
        (":import {file}", "a decklist file or deck code"),
        (":domain fury mind", "filter by domain"),
        (":playable", "cards the legend allows"),
        (":type spell", "filter by card type"),
        (":energy 2-4", "also :power, :might"),
        (":price 5+", "filter by price: 0.5-2, -1"),
        (":sort price", "also name energy owned… [asc|desc]"),
        (":rarity e s", "filter by rarity"),
        (":sets OGN SFD", "filter by set"),
        (":tag Ionia", "filter by tag"),
        (":champion Jinx", "a champion's cards"),
        (":importcards", "load the card data"),
        (":updatecards", "fetch the latest from Riot"),
        (":updateprices", "record today's card prices"),
        (":tokens", "add the tokens the deck makes"),
        (":link {deck}", "the deck a box holds"),
        (":compare [deck]", "collection: a deck's cards"),
        (":push / :pull", "sync with Cloudflare D1"),
    ],
);

pub fn render(frame: &mut Frame, area: Rect, view: View) {
    let first = match view {
        View::Library => LIBRARY,
        View::Decks => DECKS,
        View::Analysis => ANALYSIS,
        View::Collection => COLLECTION,
        View::Assignments => ASSIGNMENTS,
    };
    let mut sections = vec![first];
    sections.extend(
        [LIBRARY, DECKS, ANALYSIS, COLLECTION, ASSIGNMENTS]
            .into_iter()
            .filter(|s| s.0 != first.0),
    );
    sections.push(GLOBAL);
    sections.push(COMMANDS);

    let key_w = sections
        .iter()
        .flat_map(|s| s.1.iter())
        .map(|(k, _)| width(k))
        .max()
        .unwrap_or(0)
        + 2;
    let col_w = key_w + 36;
    let max_w = area.width.saturating_sub(4) as usize;
    let cols = (max_w / (col_w + 2)).clamp(1, 3);
    // Balance the columns: start a new one when a section would pass an
    // even share of the lines.
    let total: usize = sections.iter().map(|s| s.1.len() + 2).sum();
    let target = total.div_ceil(cols);
    let mut columns: Vec<Vec<Line<'static>>> = vec![Vec::new()];
    for (title, items) in sections {
        let need = items.len() + 2;
        let col = columns.last_mut().expect("never empty");
        if !col.is_empty() && col.len() + need > target && columns.len() < cols {
            columns.push(Vec::new());
        }
        let col = columns.last_mut().expect("never empty");
        if !col.is_empty() {
            col.push(Line::default());
        }
        col.push(Line::styled(title, theme::TITLE.bg(theme::BG_DARK)));
        for (k, d) in items {
            col.push(Line::from(vec![
                Span::styled(fit(k, key_w), theme::FUNCTION.bg(theme::BG_DARK)),
                Span::styled(fit(d, col_w - key_w), theme::FLOAT),
            ]));
        }
    }

    let h = columns.iter().map(Vec::len).max().unwrap_or(0) as u16 + 2;
    let w = (columns.len() * (col_w + 2)) as u16 + 2;
    let inner = float(frame, area, "Keys  (any key closes)", w, h);
    let mut x = inner.x + 1;
    for col in columns {
        let rect = Rect::new(x, inner.y, col_w as u16, inner.height);
        render_lines(frame, rect, col, theme::FLOAT);
        x += col_w as u16 + 2;
    }
}
