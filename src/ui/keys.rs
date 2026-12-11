//! Key events and bindings.
//!
//! Keys are named the way Vim users write them ("ctrl+d", "G", "pgdown").
//! The app assembles multi-key sequences before components see them: a
//! count prefix ("12") rides along on the key, and chords arrive as one key
//! named for the whole sequence ("gg", "gd", "ctrl+w l").

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyKind {
    Enter,
    Esc,
    Backspace,
    Delete,
    /// Printable text (a typed character, including space, or a paste).
    Text(String),
    Other,
}

/// A key press (or a bracketed paste) delivered to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// The name bindings match against.
    pub name: String,
    pub kind: KeyKind,
    /// A count typed before the key, e.g. the 5 of "5j".
    pub count: Option<usize>,
}

impl Key {
    pub fn from_event(ev: &KeyEvent) -> Key {
        let ctrl = ev.modifiers.contains(KeyModifiers::CONTROL);
        let alt = ev.modifiers.contains(KeyModifiers::ALT);
        let shift = ev.modifiers.contains(KeyModifiers::SHIFT);

        let mut prefix = String::new();
        if alt {
            prefix.push_str("alt+");
        }

        let (base, kind) = match ev.code {
            KeyCode::Char(c) if ctrl => {
                let c = if c == ' ' {
                    '@'
                } else {
                    c.to_ascii_lowercase()
                };
                (format!("ctrl+{c}"), KeyKind::Other)
            }
            KeyCode::Char(c) if alt => (c.to_string(), KeyKind::Other),
            KeyCode::Char(c) => (c.to_string(), KeyKind::Text(c.to_string())),
            KeyCode::Enter => ("enter".into(), KeyKind::Enter),
            KeyCode::Esc => ("esc".into(), KeyKind::Esc),
            KeyCode::Backspace => ("backspace".into(), KeyKind::Backspace),
            KeyCode::Delete => ("delete".into(), KeyKind::Delete),
            other => {
                let name = match other {
                    KeyCode::Up => "up".to_string(),
                    KeyCode::Down => "down".into(),
                    KeyCode::Left => "left".into(),
                    KeyCode::Right => "right".into(),
                    KeyCode::PageUp => "pgup".into(),
                    KeyCode::PageDown => "pgdown".into(),
                    KeyCode::Home => "home".into(),
                    KeyCode::End => "end".into(),
                    KeyCode::Tab => "tab".into(),
                    KeyCode::BackTab => "shift+tab".into(),
                    KeyCode::Insert => "insert".into(),
                    KeyCode::F(n) => format!("f{n}"),
                    _ => String::new(),
                };
                let mods = match (ctrl, shift) {
                    (true, true) => "ctrl+shift+",
                    (true, false) => "ctrl+",
                    (false, true) if other != KeyCode::BackTab => "shift+",
                    _ => "",
                };
                (format!("{mods}{name}"), KeyKind::Other)
            }
        };
        Key {
            name: prefix + &base,
            kind,
            count: None,
        }
    }

    /// A bracketed paste. Its name never matches a binding, so pasted text
    /// can't trigger hotkeys.
    pub fn paste(text: String) -> Key {
        Key {
            name: format!("[{text}]"),
            kind: KeyKind::Text(text),
            count: None,
        }
    }

    /// The key a terminal sends for `name` (e.g. "enter", "q", "ctrl+d").
    pub fn named(name: &str) -> Key {
        let kind = match name {
            "enter" => KeyKind::Enter,
            "esc" => KeyKind::Esc,
            "backspace" => KeyKind::Backspace,
            "delete" => KeyKind::Delete,
            s if s.chars().count() == 1 => KeyKind::Text(s.into()),
            _ => KeyKind::Other,
        };
        Key {
            name: name.into(),
            kind,
            count: None,
        }
    }

    /// The sequence `prefix` then `next`, as one key ("g"+"g" → "gg",
    /// "ctrl+w"+"l" → "ctrl+w l").
    pub fn chord(prefix: &str, next: &Key) -> Key {
        let name = if prefix.chars().count() == 1 {
            format!("{prefix}{}", next.name)
        } else {
            format!("{prefix} {}", next.name)
        };
        Key {
            name,
            kind: KeyKind::Other,
            count: next.count,
        }
    }

    pub fn is(&self, binding: &Binding) -> bool {
        binding.0.contains(&self.name.as_str())
    }

    /// The typed count, or 1.
    pub fn times(&self) -> usize {
        self.count.unwrap_or(1).max(1)
    }

    /// A single digit typed in normal mode, which starts or extends a count.
    /// "0" only extends one, as in Vim.
    pub fn count_digit(&self, pending: Option<usize>) -> Option<usize> {
        let d = self
            .name
            .parse::<usize>()
            .ok()
            .filter(|_| self.name.len() == 1)?;
        match (d, pending) {
            (0, None) => None,
            (d, None) => Some(d),
            (d, Some(p)) => p.checked_mul(10).and_then(|p| p.checked_add(d)),
        }
    }
}

/// The key names that trigger an action.
#[derive(Debug, Clone, Copy)]
pub struct Binding(pub &'static [&'static str]);

/// Keys that begin a chord rather than acting on their own.
pub const CHORD_PREFIXES: &[&str] = &["g", "Z", "ctrl+w"];

pub mod global {
    use super::Binding;
    pub const QUIT: Binding = Binding(&["ctrl+c", "ZZ", "ZQ"]);
    pub const CMDLINE: Binding = Binding(&[":"]);
    pub const HELP: Binding = Binding(&["?", "f1"]);
    pub const NEXT_VIEW: Binding = Binding(&["tab", "gt"]);
    pub const PREV_VIEW: Binding = Binding(&["shift+tab", "gT"]);
    pub const VIEW_LIBRARY: Binding = Binding(&["!"]);
    pub const VIEW_DECKS: Binding = Binding(&["@"]);
    pub const VIEW_ANALYSIS: Binding = Binding(&["#"]);
    pub const VIEW_COLLECTION: Binding = Binding(&["$"]);
    pub const VIEW_ASSIGNMENTS: Binding = Binding(&["%"]);
    pub const UNDO: Binding = Binding(&["u"]);
    pub const REDO: Binding = Binding(&["ctrl+r"]);
}

/// List motions shared by every window with a cursor.
pub mod nav {
    use super::Binding;
    pub const UP: Binding = Binding(&["up", "k"]);
    pub const DOWN: Binding = Binding(&["down", "j"]);
    pub const TOP: Binding = Binding(&["gg", "home"]);
    pub const BOTTOM: Binding = Binding(&["G", "end"]);
    pub const HALF_UP: Binding = Binding(&["ctrl+u"]);
    pub const HALF_DOWN: Binding = Binding(&["ctrl+d"]);
    pub const PAGE_UP: Binding = Binding(&["pgup", "ctrl+b"]);
    pub const PAGE_DOWN: Binding = Binding(&["pgdown", "ctrl+f"]);
}

pub mod library {
    use super::Binding;
    pub const SEARCH: Binding = Binding(&["/"]);
    pub const CLEAR_SEARCH: Binding = Binding(&["esc"]);
    pub const FILTER: Binding = Binding(&["f"]);
    pub const CLEAR_FILTERS: Binding = Binding(&["C"]);
    pub const TOGGLE_FILTERS: Binding = Binding(&["F"]);
    pub const LINKS: Binding = Binding(&["gd"]);
    pub const JUMP_BACK: Binding = Binding(&["ctrl+o"]);
    pub const HOVER: Binding = Binding(&["K"]);
    /// In the art float: card text over the art on / off.
    pub const HOVER_TEXT: Binding = Binding(&["t"]);
    pub const PRINTINGS: Binding = Binding(&["P"]);
    /// The selected card's price graph.
    pub const PRICE_GRAPH: Binding = Binding(&["gp"]);
    pub const OWNED_ONLY: Binding = Binding(&["o"]);
    /// Scroll the card detail's text.
    pub const SCROLL_DOWN: Binding = Binding(&["ctrl+e"]);
    pub const SCROLL_UP: Binding = Binding(&["ctrl+y"]);
    pub const ADD: Binding = Binding(&["enter", "a", "+", "ctrl+a"]);
    pub const REMOVE: Binding = Binding(&["x", "-", "delete", "backspace", "ctrl+x"]);
    pub const SIDEBOARD_ADD: Binding = Binding(&["s"]);
    pub const SIDEBOARD_REMOVE: Binding = Binding(&["S"]);
    pub const FOCUS_LIST: Binding = Binding(&["h", "left", "ctrl+w h"]);
    pub const FOCUS_DECK: Binding = Binding(&["l", "right", "ctrl+w l"]);
    pub const FOCUS_SWAP: Binding = Binding(&["ctrl+w w", "ctrl+w ctrl+w"]);
}

pub mod decks {
    use super::Binding;
    pub const OPEN: Binding = Binding(&["enter", "o"]);
    pub const NEW: Binding = Binding(&["n"]);
    pub const RENAME: Binding = Binding(&["r"]);
    pub const CLONE: Binding = Binding(&["c"]);
    pub const DELETE: Binding = Binding(&["x", "D"]);
    pub const EXPORT: Binding = Binding(&["e"]);
    pub const IMPORT: Binding = Binding(&["i"]);
    pub const SCROLL_DOWN: Binding = Binding(&["ctrl+e"]);
    pub const SCROLL_UP: Binding = Binding(&["ctrl+y"]);
    pub const FOCUS_LIST: Binding = Binding(&["h", "left", "ctrl+w h"]);
    pub const FOCUS_PREVIEW: Binding = Binding(&["l", "right", "ctrl+w l"]);
    pub const FOCUS_SWAP: Binding = Binding(&["ctrl+w w", "ctrl+w ctrl+w"]);
}

pub mod collection {
    use super::Binding;
    pub const ADD: Binding = Binding(&["a", "+", "ctrl+a"]);
    pub const REMOVE: Binding = Binding(&["x", "-", "delete", "backspace", "ctrl+x"]);
    pub const SHORT_ONLY: Binding = Binding(&["m"]);
    /// Only the deck's cards; with no deck, opens `:compare `.
    pub const DECK_ONLY: Binding = Binding(&["d"]);
    pub const OWNED_ONLY: Binding = Binding(&["o"]);
    pub const CLEAR_SEARCH: Binding = Binding(&["esc"]);
    pub const FILTER: Binding = Binding(&["f"]);
    pub const CLEAR_FILTERS: Binding = Binding(&["C"]);
    pub const QUICK_ENTRY: Binding = Binding(&["i"]);
    pub const PRICE_GRAPH: Binding = Binding(&["gp"]);
}

/// In the `gp` price graph float. Floats take raw keys: no counts or chords.
pub mod graph {
    use super::Binding;
    pub const ZOOM_IN: Binding = Binding(&["+", "=", "i", "k", "up"]);
    pub const ZOOM_OUT: Binding = Binding(&["-", "_", "o", "j", "down"]);
    /// A quarter of the view earlier / later.
    pub const SCROLL_BACK: Binding = Binding(&["h", "left"]);
    pub const SCROLL_FORWARD: Binding = Binding(&["l", "right"]);
    /// A whole view earlier / later.
    pub const PAGE_BACK: Binding = Binding(&["H", "pgup", "ctrl+b"]);
    pub const PAGE_FORWARD: Binding = Binding(&["L", "pgdown", "ctrl+f"]);
    /// The first / latest prices, at the same zoom.
    pub const START: Binding = Binding(&["0", "^", "home"]);
    pub const END: Binding = Binding(&["$", "end"]);
    /// Zoom out to the whole history.
    pub const ALL: Binding = Binding(&["a", "f"]);
    pub const CLOSE: Binding = Binding(&["esc", "q", "enter"]);
}

pub mod assignments {
    use super::Binding;
    pub const FOCUS_BOXES: Binding = Binding(&["h", "left", "ctrl+w h"]);
    pub const FOCUS_CARDS: Binding = Binding(&["l", "right", "ctrl+w l"]);
    pub const FOCUS_SWAP: Binding = Binding(&["ctrl+w w", "ctrl+w ctrl+w"]);
    /// In the box list: show its cards.
    pub const OPEN: Binding = Binding(&["enter"]);
    /// The previous / next box, from either window.
    pub const PREV_BOX: Binding = Binding(&["["]);
    pub const NEXT_BOX: Binding = Binding(&["]"]);
    pub const NEW: Binding = Binding(&["n"]);
    pub const RENAME: Binding = Binding(&["r"]);
    pub const DELETE: Binding = Binding(&["D", "x"]);
    /// Opens `:link ` on the command line.
    pub const LINK: Binding = Binding(&["L"]);
    pub const FILL: Binding = Binding(&["F"]);
    /// In the card list: put a copy in the box, or take one out.
    pub const PUT: Binding = Binding(&["a", "+", "ctrl+a"]);
    pub const TAKE: Binding = Binding(&["x", "-", "delete", "backspace", "ctrl+x"]);
    pub const OWNED: Binding = Binding(&["o"]);
    pub const SHORT_ONLY: Binding = Binding(&["m"]);
    pub const FILTER: Binding = Binding(&["f"]);
    pub const CLEAR_FILTERS: Binding = Binding(&["C"]);
    pub const CLEAR_SEARCH: Binding = Binding(&["esc"]);
}

pub mod analysis {
    use super::Binding;
    pub const DRAW_HAND: Binding = Binding(&["d"]);
}

/// Floating menus and pickers.
pub mod menu {
    use super::Binding;
    pub const CLOSE: Binding = Binding(&["esc", "q"]);
    pub const SELECT: Binding = Binding(&["enter"]);
    pub const UP: Binding = Binding(&["up", "k", "ctrl+p"]);
    pub const DOWN: Binding = Binding(&["down", "j", "ctrl+n"]);
    pub const LEFT: Binding = Binding(&["left", "h"]);
    pub const RIGHT: Binding = Binding(&["right", "l"]);
    pub const TOGGLE: Binding = Binding(&[" ", "x"]);
    pub const CLEAR: Binding = Binding(&["C"]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(code: KeyCode, mods: KeyModifiers) -> Key {
        Key::from_event(&KeyEvent::new(code, mods))
    }

    #[test]
    fn key_names() {
        assert_eq!(ev(KeyCode::Char('c'), KeyModifiers::CONTROL).name, "ctrl+c");
        assert_eq!(ev(KeyCode::Char('G'), KeyModifiers::SHIFT).name, "G");
        assert_eq!(ev(KeyCode::PageDown, KeyModifiers::NONE).name, "pgdown");
        assert_eq!(ev(KeyCode::Char(' '), KeyModifiers::NONE).name, " ");
        assert!(ev(KeyCode::Char('c'), KeyModifiers::CONTROL).is(&global::QUIT));
        assert!(!Key::paste("ZZ".into()).is(&global::QUIT));
    }

    #[test]
    fn chords_and_counts() {
        assert_eq!(Key::chord("g", &Key::named("g")).name, "gg");
        assert_eq!(Key::chord("ctrl+w", &Key::named("l")).name, "ctrl+w l");
        assert_eq!(Key::named("5").count_digit(None), Some(5));
        assert_eq!(Key::named("0").count_digit(None), None);
        assert_eq!(Key::named("0").count_digit(Some(1)), Some(10));
        assert_eq!(Key::named("j").count_digit(Some(1)), None);
        let mut k = Key::named("j");
        assert_eq!(k.times(), 1);
        k.count = Some(4);
        assert_eq!(k.times(), 4);
    }
}
