//! The command line: `:` commands, `/` search, and prompts, edited with
//! readline-ish keys, with history and a Tab-completion popup menu.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use super::commands::Candidate;
use super::keys::{Key, KeyKind};
use super::msg::Prompt;
use super::text::{truncate, width};
use super::theme;
use super::widgets::{menu_line, render_lines, scroll};

/// Rows the completion menu shows at most.
const PUM_HEIGHT: usize = 10;

#[derive(Debug, Clone)]
pub enum Kind {
    Command,
    Search,
    Prompt(Prompt),
}

/// What a key press did to the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    None,
    /// The text changed (for live search).
    Changed,
    Cancel,
    Submit(String),
    /// Tab was pressed with no menu open: the caller supplies candidates.
    Complete,
}

struct Completion {
    /// Char index the completed word starts at.
    start: usize,
    items: Vec<Candidate>,
    selected: Option<usize>,
    /// The text before completion started, restored by cycling past the end.
    original: Vec<char>,
}

pub struct CmdLine {
    pub kind: Kind,
    text: Vec<char>,
    /// Char index of the cursor.
    cursor: usize,
    history: Vec<String>,
    /// Position while browsing history; `None` when editing.
    hist_pos: Option<usize>,
    /// What was typed before browsing history (it filters by prefix).
    hist_prefix: String,
    completion: Option<Completion>,
}

impl CmdLine {
    pub fn new(kind: Kind, history: Vec<String>) -> Self {
        let text: Vec<char> = match &kind {
            Kind::Prompt(p) => p.text.chars().collect(),
            _ => Vec::new(),
        };
        Self {
            kind,
            cursor: text.len(),
            text,
            history,
            hist_pos: None,
            hist_prefix: String::new(),
            completion: None,
        }
    }

    /// Starts the line with `text`, the cursor after it.
    pub fn with_text(mut self, text: &str) -> Self {
        self.text = text.chars().collect();
        self.cursor = self.text.len();
        self
    }

    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    pub fn before_cursor(&self) -> String {
        self.text[..self.cursor].iter().collect()
    }

    fn is_confirm(&self) -> bool {
        matches!(&self.kind, Kind::Prompt(p) if p.kind.is_confirm())
    }

    pub fn handle_key(&mut self, key: &Key) -> Action {
        if self.is_confirm() {
            return match key.name.as_str() {
                "y" | "Y" => Action::Submit("y".into()),
                _ => Action::Cancel,
            };
        }

        // The completion menu takes Tab and arrows; anything else accepts
        // the current choice and carries on.
        if self.completion.is_some() {
            match key.name.as_str() {
                "tab" | "ctrl+n" | "down" => {
                    self.cycle(1);
                    return Action::Changed;
                }
                "shift+tab" | "ctrl+p" | "up" => {
                    self.cycle(-1);
                    return Action::Changed;
                }
                "ctrl+e" => {
                    let c = self.completion.take().expect("checked above");
                    self.text = c.original;
                    self.cursor = self.text.len();
                    return Action::Changed;
                }
                "ctrl+y" => {
                    self.completion = None;
                    return Action::None;
                }
                _ => self.completion = None,
            }
        }

        match &key.kind {
            KeyKind::Esc => return Action::Cancel,
            KeyKind::Enter => return Action::Submit(self.text()),
            KeyKind::Backspace => {
                if self.text.is_empty() && !matches!(self.kind, Kind::Prompt(_)) {
                    return Action::Cancel;
                }
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.text.remove(self.cursor);
                }
                return self.edited();
            }
            KeyKind::Delete => {
                if self.cursor < self.text.len() {
                    self.text.remove(self.cursor);
                }
                return self.edited();
            }
            KeyKind::Text(t) => {
                for c in t.chars().filter(|c| !c.is_control()) {
                    self.text.insert(self.cursor, c);
                    self.cursor += 1;
                }
                return self.edited();
            }
            KeyKind::Other => {}
        }

        match key.name.as_str() {
            "ctrl+c" => Action::Cancel,
            "left" => {
                self.cursor = self.cursor.saturating_sub(1);
                Action::None
            }
            "right" => {
                self.cursor = (self.cursor + 1).min(self.text.len());
                Action::None
            }
            "home" | "ctrl+b" => {
                self.cursor = 0;
                Action::None
            }
            "end" | "ctrl+e" => {
                self.cursor = self.text.len();
                Action::None
            }
            "ctrl+w" => {
                let mut i = self.cursor;
                while i > 0 && self.text[i - 1].is_whitespace() {
                    i -= 1;
                }
                while i > 0 && !self.text[i - 1].is_whitespace() {
                    i -= 1;
                }
                self.text.drain(i..self.cursor);
                self.cursor = i;
                self.edited()
            }
            "ctrl+u" => {
                self.text.drain(..self.cursor);
                self.cursor = 0;
                self.edited()
            }
            "up" => {
                self.history_step(true);
                Action::Changed
            }
            "down" => {
                self.history_step(false);
                Action::Changed
            }
            "tab" if matches!(self.kind, Kind::Command) => Action::Complete,
            _ => Action::None,
        }
    }

    fn edited(&mut self) -> Action {
        self.hist_pos = None;
        Action::Changed
    }

    /// Opens the completion menu, or completes directly when there is just
    /// one candidate.
    pub fn set_completions(&mut self, start: usize, items: Vec<Candidate>) {
        if items.is_empty() {
            return;
        }
        let original = self.text.clone();
        if items.len() == 1 {
            self.replace_word(start, &items[0].0);
            return;
        }
        self.completion = Some(Completion {
            start,
            items,
            selected: None,
            original,
        });
        self.cycle(1);
    }

    #[cfg(test)]
    pub fn completion_open(&self) -> bool {
        self.completion.is_some()
    }

    /// Moves through the menu; past either end returns to what was typed.
    fn cycle(&mut self, dir: i32) {
        let Some(c) = &mut self.completion else {
            return;
        };
        let n = c.items.len() as i32;
        let next = match c.selected {
            None if dir > 0 => Some(0),
            None => Some(n - 1),
            Some(i) => {
                let j = i as i32 + dir;
                (0..n).contains(&j).then_some(j)
            }
        };
        c.selected = next.map(|i| i as usize);
        let start = c.start;
        let original = c.original.clone();
        match c.selected.map(|i| c.items[i].0.clone()) {
            Some(word) => {
                self.text = original;
                self.cursor = self.text.len();
                self.replace_word(start, &word);
            }
            None => {
                self.text = original;
                self.cursor = self.text.len();
            }
        }
    }

    /// Replaces the text from `start` to the cursor with `word`.
    fn replace_word(&mut self, start: usize, word: &str) {
        let start = start.min(self.cursor);
        let rest: Vec<char> = self.text[self.cursor..].to_vec();
        self.text.truncate(start);
        self.text.extend(word.chars());
        self.cursor = self.text.len();
        self.text.extend(rest);
    }

    /// Recalls the previous/next history entry that starts with what was
    /// typed, as in Vim.
    fn history_step(&mut self, back: bool) {
        if self.hist_pos.is_none() {
            self.hist_prefix = self.text();
        }
        let matches = |s: &String| s.starts_with(&self.hist_prefix);
        let found = if back {
            let end = self.hist_pos.unwrap_or(self.history.len());
            self.history[..end].iter().rposition(matches)
        } else {
            let from = self.hist_pos.map_or(self.history.len(), |p| p + 1);
            self.history
                .get(from..)
                .and_then(|h| h.iter().position(matches))
                .map(|i| i + from)
        };
        match found {
            Some(i) => {
                self.hist_pos = Some(i);
                self.text = self.history[i].chars().collect();
            }
            None if !back => {
                self.hist_pos = None;
                self.text = self.hist_prefix.chars().collect();
            }
            None => {}
        }
        self.cursor = self.text.len();
    }

    fn prefix(&self) -> String {
        match &self.kind {
            Kind::Command => ":".into(),
            Kind::Search => "/".into(),
            Kind::Prompt(p) if p.kind.is_confirm() => format!("{} [y/N] ", p.label),
            Kind::Prompt(p) => format!("{}: ", p.label),
        }
    }

    /// Draws the line into a one-row `area`, with a block cursor.
    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let prefix = self.prefix();
        let mut spans = vec![Span::styled(prefix.clone(), self.prefix_style())];
        let avail = (area.width as usize).saturating_sub(width(&prefix) + 1);
        // Keep the cursor in view on long lines.
        let skip = self.cursor.saturating_sub(avail);
        let before: String = self.text[skip..self.cursor].iter().collect();
        let at: String = self
            .text
            .get(self.cursor)
            .map_or(" ".into(), |c| c.to_string());
        let after: String = self
            .text
            .get(self.cursor + 1..)
            .unwrap_or(&[])
            .iter()
            .collect();
        spans.push(Span::raw(before));
        if !self.is_confirm() {
            spans.push(Span::styled(
                at,
                theme::NORMAL.add_modifier(Modifier::REVERSED),
            ));
        }
        spans.push(Span::raw(after));
        render_lines(frame, area, vec![Line::from(spans)], theme::NORMAL);
    }

    fn prefix_style(&self) -> ratatui::style::Style {
        match &self.kind {
            Kind::Prompt(p) if p.kind.is_confirm() => theme::MSG_WARN,
            Kind::Prompt(_) => theme::MORE_MSG,
            _ => theme::NORMAL,
        }
    }

    /// Draws the completion menu above the command line at `line_y`,
    /// aligned under the word being completed.
    pub fn render_menu(&self, frame: &mut Frame, screen: Rect, line_y: u16) {
        let Some(c) = &self.completion else {
            return;
        };
        let label_w = c.items.iter().map(|(n, _)| width(n)).max().unwrap_or(0);
        let desc_w = c.items.iter().map(|(_, d)| width(d)).max().unwrap_or(0);
        let w = (label_w + if desc_w > 0 { desc_w + 3 } else { 0 } + 2).min(screen.width as usize);
        let h = c.items.len().min(PUM_HEIGHT);
        let prefix_w = width(&self.prefix());
        let x = (prefix_w + c.start).min((screen.width as usize).saturating_sub(w));
        let rect = Rect::new(
            screen.x + x as u16,
            line_y.saturating_sub(h as u16),
            w as u16,
            h as u16,
        );
        let sel = c.selected.unwrap_or(0);
        let offset = scroll(0, sel, h, c.items.len());
        let lines: Vec<Line<'static>> = c
            .items
            .iter()
            .enumerate()
            .skip(offset)
            .take(h)
            .map(|(i, (name, desc))| {
                let label = vec![Span::raw(super::text::pad_right(name, label_w))];
                menu_line(label, &truncate(desc, w), w, Some(i) == c.selected)
            })
            .collect();
        frame.render_widget(ratatui::widgets::Clear, rect);
        render_lines(frame, rect, lines, theme::PMENU);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::msg::PromptKind;

    fn typed(c: &mut CmdLine, s: &str) {
        for ch in s.chars() {
            c.handle_key(&Key::named(&ch.to_string()));
        }
    }

    #[test]
    fn editing_keys() {
        let mut c = CmdLine::new(Kind::Command, Vec::new());
        typed(&mut c, "edit Zeon Aggro");
        c.handle_key(&Key::named("ctrl+w"));
        assert_eq!(c.text(), "edit Zeon ");
        c.handle_key(&Key::named("home"));
        c.handle_key(&Key::named("delete"));
        assert_eq!(c.text(), "dit Zeon ");
        c.handle_key(&Key::named("end"));
        c.handle_key(&Key::named("ctrl+u"));
        assert_eq!(c.text(), "");
        // Backspace on an empty line leaves it, as in Vim.
        assert_eq!(c.handle_key(&Key::named("backspace")), Action::Cancel);
    }

    #[test]
    fn history_filters_by_prefix() {
        let hist = vec!["edit A".into(), "write".into(), "edit B".into()];
        let mut c = CmdLine::new(Kind::Command, hist);
        typed(&mut c, "e");
        c.handle_key(&Key::named("up"));
        assert_eq!(c.text(), "edit B");
        c.handle_key(&Key::named("up"));
        assert_eq!(c.text(), "edit A");
        c.handle_key(&Key::named("down"));
        c.handle_key(&Key::named("down"));
        assert_eq!(c.text(), "e");
    }

    #[test]
    fn completion_cycles_and_restores() {
        let mut c = CmdLine::new(Kind::Command, Vec::new());
        typed(&mut c, "e");
        assert_eq!(c.handle_key(&Key::named("tab")), Action::Complete);
        c.set_completions(
            0,
            vec![
                ("edit".into(), String::new()),
                ("export".into(), String::new()),
            ],
        );
        assert_eq!(c.text(), "edit");
        c.handle_key(&Key::named("tab"));
        assert_eq!(c.text(), "export");
        c.handle_key(&Key::named("tab"));
        assert_eq!(
            c.text(),
            "e",
            "cycling past the end restores the typed text"
        );
        c.handle_key(&Key::named("tab"));
        typed(&mut c, " ");
        assert!(!c.completion_open());
        assert_eq!(c.text(), "edit ");
        // A single candidate completes without a menu.
        c.set_completions(5, vec![("Zeon Aggro".into(), String::new())]);
        assert_eq!(c.text(), "edit Zeon Aggro");
    }

    #[test]
    fn confirm_takes_one_key() {
        let p = Prompt {
            label: "Delete?".into(),
            text: String::new(),
            kind: PromptKind::ConfirmDelete { id: "x".into() },
        };
        let mut c = CmdLine::new(Kind::Prompt(p.clone()), Vec::new());
        assert_eq!(c.handle_key(&Key::named("y")), Action::Submit("y".into()));
        let mut c = CmdLine::new(Kind::Prompt(p), Vec::new());
        assert_eq!(c.handle_key(&Key::named("n")), Action::Cancel);
    }
}
