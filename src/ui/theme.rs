//! The colour scheme, expressed as Neovim-style highlight groups.
//!
//! The palette follows the Bloomberg Terminal: amber text on black, navy
//! header bars, white and yellow for figures, and the terminal's red, green,
//! blue and cyan accents. Editor chrome uses the names Neovim gives its
//! highlight groups (`CursorLine`, `WinSeparator`, `Pmenu`, …) and card text
//! uses treesitter capture names (`@keyword`, `@string`, …) so the screens
//! read like a highlighted buffer.

use ratatui::style::{Color, Modifier, Style};

use crate::models::{Card, CardType, Domain, Rarity};

const fn hex(v: u32) -> Color {
    Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

// ── Palette ──────────────────────────────────────────────────────────────────

pub const BG: Color = hex(0x000000);
/// Floats, the tabline and the statusline: just off black.
pub const BG_DARK: Color = hex(0x121212);
/// The cursor line: a dark navy band.
pub const BG_HIGHLIGHT: Color = hex(0x14254a);
pub const BG_SEL: Color = hex(0x1f3d78);
/// Header bars.
pub const NAVY: Color = hex(0x0a2456);
/// Amber, the terminal's text colour.
pub const FG: Color = hex(0xfb8b1e);
pub const FG_DARK: Color = hex(0xf5b56a);
pub const FG_GUTTER: Color = hex(0x4a3418);
pub const COMMENT: Color = hex(0x8a7558);
/// Grey labels.
pub const DARK5: Color = hex(0xa6a6a6);
pub const WHITE: Color = hex(0xffffff);
pub const BLUE: Color = hex(0x4c9aff);
pub const BLUE1: Color = hex(0x6fb4ff);
pub const BLUE5: Color = hex(0xa3ccff);
pub const CYAN: Color = hex(0x4af6c3);
pub const MAGENTA: Color = hex(0xe36bff);
pub const ORANGE: Color = hex(0xff5f1f);
pub const YELLOW: Color = hex(0xffe500);
pub const GREEN: Color = hex(0x3ddc6b);
pub const RED: Color = hex(0xff433d);
pub const BORDER_HL: Color = FG;

const BOLD: Modifier = Modifier::BOLD;

// ── Editor chrome ────────────────────────────────────────────────────────────

pub const NORMAL: Style = Style::new().bg(BG).fg(FG);
pub const CURSOR_LINE: Style = Style::new().bg(BG_HIGHLIGHT);
pub const LINE_NR: Style = Style::new().fg(FG_GUTTER);
pub const CURSOR_LINE_NR: Style = Style::new().fg(YELLOW).add_modifier(BOLD);
pub const WIN_SEPARATOR: Style = Style::new().bg(BG).fg(FG_GUTTER);
/// The title row of the focused window: white on a navy bar.
pub const WINBAR: Style = Style::new().bg(NAVY).fg(WHITE).add_modifier(BOLD);
/// The title row of an unfocused window.
pub const WINBAR_NC: Style = Style::new().bg(BG_DARK).fg(DARK5);
pub const NON_TEXT: Style = Style::new().fg(FG_GUTTER);
pub const TITLE: Style = Style::new().fg(YELLOW).add_modifier(BOLD);

pub const TABLINE: Style = Style::new().bg(BG_DARK).fg(DARK5);
/// The current view's tab: black on amber, like a function key.
pub const TABLINE_SEL: Style = Style::new().bg(FG).fg(BG).add_modifier(BOLD);
pub const TABLINE_INDICATOR: Style = Style::new().bg(FG).fg(ORANGE);

pub const STATUS_LINE: Style = Style::new().bg(BG_DARK).fg(FG_DARK);
/// Lualine's "b" section, beside the mode block.
pub const STATUS_B: Style = Style::new().bg(NAVY).fg(WHITE);
pub const STATUS_DIM: Style = Style::new().bg(BG_DARK).fg(DARK5);

pub const PMENU: Style = Style::new().bg(BG_DARK).fg(FG);
pub const PMENU_SEL: Style = Style::new().bg(BG_SEL).fg(WHITE).add_modifier(BOLD);
pub const PMENU_EXTRA: Style = Style::new().fg(COMMENT);
pub const FLOAT: Style = Style::new().bg(BG_DARK).fg(FG);
pub const FLOAT_BORDER: Style = Style::new().bg(BG_DARK).fg(BORDER_HL);
pub const FLOAT_TITLE: Style = Style::new().bg(BG_DARK).fg(YELLOW).add_modifier(BOLD);

pub const MSG_ERROR: Style = Style::new().fg(RED);
pub const MSG_WARN: Style = Style::new().fg(YELLOW);
pub const MORE_MSG: Style = Style::new().fg(BLUE);

// ── Treesitter captures ──────────────────────────────────────────────────────

pub const COMMENT_STYLE: Style = Style::new().fg(COMMENT);
pub const KEYWORD: Style = Style::new().fg(MAGENTA);
pub const FUNCTION: Style = Style::new().fg(BLUE);
pub const STRING: Style = Style::new().fg(GREEN);
pub const TYPE: Style = Style::new().fg(BLUE1);
/// Figures read in white, as prices do.
pub const NUMBER: Style = Style::new().fg(WHITE);
pub const CONSTANT: Style = Style::new().fg(DARK5);
pub const PUNCT: Style = Style::new().fg(BLUE5);
pub const LABEL: Style = Style::new().fg(DARK5);
/// A figure that leads, like a chart's counts.
pub const FG_BOLD: Style = Style::new().fg(WHITE).add_modifier(BOLD);
pub const VARIABLE: Style = Style::new().fg(FG);
/// Game icons in card text: energy, might, exhaust and rune symbols.
pub const ICON: Style = Style::new().fg(YELLOW);

// ── Diagnostics ──────────────────────────────────────────────────────────────

pub const DIAG_ERROR: Style = Style::new().fg(RED);
pub const DIAG_WARN: Style = Style::new().fg(YELLOW);
pub const DIAG_OK: Style = Style::new().fg(GREEN);
/// A price that went up, or down.
pub const PRICE_UP: Style = Style::new().fg(GREEN);
pub const PRICE_DOWN: Style = Style::new().fg(RED);
/// The `gp` graph: the price line (green over a period it rose, red over
/// one it fell), and amber axes and labels.
pub const PRICE_LINE_UP: Style = Style::new().bg(BG_DARK).fg(GREEN);
pub const PRICE_LINE_DOWN: Style = Style::new().bg(BG_DARK).fg(RED);
pub const CHART_AXIS: Style = Style::new().bg(BG_DARK).fg(FG_GUTTER);
pub const FG_DARK_STYLE: Style = Style::new().bg(BG_DARK).fg(FG);

/// The swatch shape for a domain. Each domain has its own shape so the
/// swatches can be told apart without relying on hue.
pub fn domain_symbol(d: &Domain) -> &'static str {
    match d {
        Domain::Fury => "▲",
        Domain::Calm => "■",
        Domain::Mind => "●",
        Domain::Body => "◆",
        Domain::Chaos => "★",
        Domain::Order => "✚",
        Domain::Colorless => "○",
        Domain::Other(_) => "?",
    }
}

/// Foreground for a domain's swatch (see [`domain_symbol`]).
pub fn domain_color(d: &Domain) -> Color {
    match d {
        Domain::Fury => RED,
        Domain::Calm => GREEN,
        Domain::Mind => BLUE,
        Domain::Body => ORANGE,
        Domain::Chaos => MAGENTA,
        Domain::Order => YELLOW,
        Domain::Colorless | Domain::Other(_) => DARK5,
    }
}

pub fn rarity(r: &Rarity) -> Style {
    match r {
        Rarity::Common => Style::new().fg(COMMENT),
        Rarity::Uncommon => Style::new().fg(CYAN),
        Rarity::Rare => Style::new().fg(MAGENTA),
        Rarity::Epic => Style::new().fg(ORANGE),
        Rarity::Showcase => Style::new().fg(YELLOW).add_modifier(BOLD),
        Rarity::Other(_) => Style::new().fg(DARK5),
    }
}

/// A one-letter rarity, for narrow columns.
pub fn rarity_short(r: &Rarity) -> &'static str {
    match r {
        Rarity::Common => "C",
        Rarity::Uncommon => "U",
        Rarity::Rare => "R",
        Rarity::Epic => "E",
        Rarity::Showcase => "S",
        Rarity::Other(_) => "?",
    }
}

/// Each card type reads in its own colour, like a node type.
pub fn card_type(t: Option<&CardType>) -> Style {
    match t {
        Some(CardType::Unit) => Style::new().fg(BLUE),
        Some(CardType::Spell) => Style::new().fg(YELLOW),
        Some(CardType::Gear) => Style::new().fg(GREEN),
        Some(CardType::Legend) => Style::new().fg(ORANGE),
        Some(CardType::Battlefield) => Style::new().fg(MAGENTA),
        Some(CardType::Rune) => Style::new().fg(CYAN),
        Some(CardType::Other(_)) | None => Style::new().fg(COMMENT),
    }
}

/// The chosen champion's group header.
pub const CHOSEN_CHAMPION: Style = Style::new().fg(ORANGE);

/// A card's type colour.
pub fn card(c: &Card) -> Style {
    card_type(c.primary_type())
}

/// A short fixed-width label for a card: its type, or "Token"/"Champ"/"Sig"
/// where the supertype says more.
pub fn card_short(c: &Card) -> &'static str {
    if c.is_token() {
        return "Token";
    }
    if c.is_champion_unit() {
        return "Champ";
    }
    if c.is_signature() {
        return "Sig";
    }
    type_short(c.primary_type())
}

/// A short fixed-width label for a card type.
pub fn type_short(t: Option<&CardType>) -> &'static str {
    match t {
        Some(CardType::Unit) => "Unit",
        Some(CardType::Spell) => "Spell",
        Some(CardType::Gear) => "Gear",
        Some(CardType::Legend) => "Legnd",
        Some(CardType::Battlefield) => "Field",
        Some(CardType::Rune) => "Rune",
        Some(CardType::Other(_)) | None => "?",
    }
}

/// The statusline mode block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Command,
    Insert,
    Picker,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Command => "COMMAND",
            Mode::Insert => "INSERT",
            Mode::Picker => "PICKER",
        }
    }

    pub fn style(self) -> Style {
        let bg = match self {
            Mode::Normal => FG,
            Mode::Command => YELLOW,
            Mode::Insert => GREEN,
            Mode::Picker => MAGENTA,
        };
        Style::new().bg(bg).fg(BG_DARK).add_modifier(BOLD)
    }
}
