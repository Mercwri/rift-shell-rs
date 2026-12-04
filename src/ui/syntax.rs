//! "Treesitter" highlighting for card text, and a span-aware word wrapper.
//!
//! Card text has a small, regular grammar, so a hand-written scanner maps it
//! onto capture groups the way a treesitter query would:
//!
//! | Text                          | Capture        |
//! |-------------------------------|----------------|
//! | `[Accelerate]`, `[Shield 2]`  | `@keyword` (its number as `@number`) |
//! | `[Action]`, `[Reaction]`      | `@function` (when it can be played) |
//! | `[>]`, `[>>]`                 | `@punctuation`, drawn as `→`, `⇒` |
//! | `:rb_energy_2:`, `:rb_might:` | an icon glyph (see [`icon`]) |
//! | `(+1 might while attacking.)` | `@comment` (reminder text) |
//! | `3`, `+2`                     | `@number`      |
//! | `—`, `:` after a cost         | `@punctuation` |

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::theme;
use crate::models::Domain;

/// Keywords that say when a card can be played, rather than what it does.
const TIMING: [&str; 2] = ["Action", "Reaction"];

/// Highlights card text, with `base` for plain prose.
pub fn highlight(text: &str, base: Style) -> Vec<Span<'static>> {
    let mut out = Hl::default();
    scan(&mut out, text, base, false);
    out.spans
}

/// Scans `text` into `out`. Inside reminder text (`reminder`), keywords and
/// numbers keep the dimmed style and only icons stand out.
fn scan(out: &mut Hl, text: &str, base: Style, reminder: bool) {
    let mut rest = text;
    while !rest.is_empty() {
        // An icon code, e.g. ":rb_energy_2:".
        if let Some(after) = rest.strip_prefix(":rb_")
            && let Some(end) = after.find(':')
            && let Some((glyph, style)) = icon(&after[..end])
        {
            out.push(glyph, style);
            rest = &after[end + 1..];
            // The colon that ends a cost, e.g. ":rb_exhaust:: Draw 1."
            if let Some(r) = rest.strip_prefix(':')
                && !r.starts_with("rb_")
            {
                out.push(":", theme::PUNCT);
                rest = r;
            }
            continue;
        }
        let c = rest.chars().next().expect("not empty");
        let close = match c {
            '[' => Some(']'),
            '(' => Some(')'),
            _ => None,
        };
        if let Some(close) = close
            && let Some(len) = rest[1..].find(close)
        {
            let inner = &rest[1..1 + len];
            match c {
                '[' if reminder => out.push(format!("[{inner}]"), base),
                '[' => bracket(out, inner),
                _ => {
                    let dim = theme::COMMENT_STYLE.add_modifier(Modifier::ITALIC);
                    out.push("(", dim);
                    scan(out, inner, dim, true);
                    out.push(")", dim);
                }
            }
            rest = &rest[len + 2..];
            continue;
        }
        // Plain prose up to the next bracket or icon.
        let end = rest[c.len_utf8()..]
            .find(['[', '(', ':'])
            .map_or(rest.len(), |i| i + c.len_utf8());
        if reminder {
            out.push(&rest[..end], base);
        } else {
            inline(out, &rest[..end], base);
        }
        rest = &rest[end..];
    }
}

/// `[…]`: a keyword (with an optional number), a timing keyword, or an
/// arrow.
fn bracket(out: &mut Hl, inner: &str) {
    match inner {
        ">" => return out.push("→", theme::PUNCT),
        ">>" => return out.push("⇒", theme::PUNCT),
        _ => {}
    }
    let style = if TIMING.contains(&inner) {
        theme::FUNCTION
    } else {
        theme::KEYWORD
    };
    out.push("[", theme::PUNCT);
    match inner.rsplit_once(' ') {
        Some((word, n)) if n.chars().all(|c| c.is_ascii_digit()) => {
            out.push(format!("{word} "), style);
            out.push(n, theme::NUMBER);
        }
        _ => out.push(inner, style),
    }
    out.push("]", theme::PUNCT);
}

/// The glyph and style for an icon code (the part between `:rb_` and `:`).
pub fn icon(code: &str) -> Option<(String, Style)> {
    if let Some(n) = code.strip_prefix("energy_") {
        let n: u32 = n.parse().ok()?;
        return Some((energy_glyph(n), theme::ICON.add_modifier(Modifier::BOLD)));
    }
    if let Some(domain) = code.strip_prefix("rune_") {
        if domain == "rainbow" {
            return Some(("✦".into(), theme::ICON));
        }
        let mut name = domain.to_string();
        name[..1].make_ascii_uppercase();
        let d = Domain::from(name);
        if !d.is_known() {
            return None;
        }
        return Some((
            theme::domain_symbol(&d).into(),
            Style::new().fg(theme::domain_color(&d)),
        ));
    }
    match code {
        "might" => Some(("⚔".into(), theme::ICON)),
        "exhaust" => Some(("↷".into(), theme::ICON)),
        _ => None,
    }
}

/// An energy cost as a circled number: ⓪ to ⑳.
fn energy_glyph(n: u32) -> String {
    match n {
        0 => "⓪".into(),
        1..=20 => char::from_u32(0x2460 + n - 1).map_or(n.to_string(), String::from),
        _ => format!("({n})"),
    }
}

/// Numbers (with a leading + or -) and dashes within a run of prose.
fn inline(out: &mut Hl, text: &str, base: Style) {
    let mut buf = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let signed = matches!(c, '+' | '-') && chars.peek().is_some_and(char::is_ascii_digit);
        if c.is_ascii_digit() || signed {
            out.push(std::mem::take(&mut buf), base);
            let mut num = c.to_string();
            while let Some(&d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                num.push(d);
                chars.next();
            }
            out.push(num, theme::NUMBER);
        } else if matches!(c, '—' | '–') {
            out.push(std::mem::take(&mut buf), base);
            out.push(c.to_string(), theme::PUNCT);
        } else {
            buf.push(c);
        }
    }
    out.push(buf, base);
}

/// Accumulates spans, merging neighbours that share a style.
#[derive(Default)]
struct Hl {
    spans: Vec<Span<'static>>,
}

impl Hl {
    fn push(&mut self, text: impl Into<String>, style: Style) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.spans.last_mut()
            && last.style == style
        {
            last.content.to_mut().push_str(&text);
            return;
        }
        self.spans.push(Span::styled(text, style));
    }
}

// ── Wrapping ─────────────────────────────────────────────────────────────────

/// Wraps styled text to `width` cells at word boundaries. Words longer than
/// a line are split. Newlines start new lines.
pub fn wrap(spans: &[Span<'static>], width: usize) -> Vec<Line<'static>> {
    let width = width.max(1);
    let mut lines: Vec<Line<'static>> = vec![Line::default()];
    let mut w = 0;
    for token in tokens(spans) {
        match token {
            Token::Newline => {
                lines.push(Line::default());
                w = 0;
            }
            Token::Space(style) => {
                if w > 0 && w < width {
                    push_span(lines.last_mut().unwrap(), " ", style);
                    w += 1;
                }
            }
            Token::Word(frags) => {
                let ww: usize = frags
                    .iter()
                    .map(|(t, _)| UnicodeWidthStr::width(t.as_str()))
                    .sum();
                if w > 0 && w + ww > width {
                    trim_end(lines.last_mut().unwrap());
                    lines.push(Line::default());
                    w = 0;
                }
                for (text, style) in frags {
                    for ch in text.chars() {
                        let cw = ch.width().unwrap_or(0);
                        // Hard-split a word longer than the line.
                        if w + cw > width {
                            lines.push(Line::default());
                            w = 0;
                        }
                        push_span(
                            lines.last_mut().unwrap(),
                            ch.encode_utf8(&mut [0; 4]),
                            style,
                        );
                        w += cw;
                    }
                }
            }
        }
    }
    for line in &mut lines {
        trim_end(line);
    }
    lines
}

enum Token {
    Newline,
    Space(Style),
    /// The styled fragments of one unbreakable run.
    Word(Vec<(String, Style)>),
}

/// Splits styled text into words, spaces and newlines, across span
/// boundaries.
fn tokens(spans: &[Span<'static>]) -> Vec<Token> {
    let mut out = Vec::new();
    let mut word: Vec<(String, Style)> = Vec::new();
    let flush = |word: &mut Vec<(String, Style)>, out: &mut Vec<Token>| {
        if !word.is_empty() {
            out.push(Token::Word(std::mem::take(word)));
        }
    };
    for span in spans {
        for c in span.content.chars() {
            if c == '\n' {
                flush(&mut word, &mut out);
                out.push(Token::Newline);
            } else if c.is_whitespace() {
                flush(&mut word, &mut out);
                out.push(Token::Space(span.style));
            } else {
                match word.last_mut() {
                    Some((t, s)) if *s == span.style => t.push(c),
                    _ => word.push((c.to_string(), span.style)),
                }
            }
        }
    }
    flush(&mut word, &mut out);
    out
}

fn trim_end(line: &mut Line<'static>) {
    while let Some(last) = line.spans.last_mut() {
        let trimmed = last.content.trim_end().len();
        if trimmed == 0 {
            line.spans.pop();
        } else {
            last.content.to_mut().truncate(trimmed);
            break;
        }
    }
}

fn push_span(line: &mut Line<'static>, text: &str, style: Style) {
    if let Some(last) = line.spans.last_mut()
        && last.style == style
    {
        last.content.to_mut().push_str(text);
        return;
    }
    line.spans.push(Span::styled(text.to_string(), style));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The highlighted text, unstyled.
    fn plain(text: &str) -> String {
        highlight(text, Style::new())
            .into_iter()
            .map(|s| s.content.into_owned())
            .collect()
    }

    fn caps(text: &str) -> Vec<(String, Style)> {
        highlight(text, theme::VARIABLE)
            .into_iter()
            .map(|s| (s.content.into_owned(), s.style))
            .collect()
    }

    #[test]
    fn keywords_and_numbers() {
        let c = caps("[Accelerate] Deal 3. [Shield 2] Give +1.");
        assert_eq!(c[0], ("[".into(), theme::PUNCT));
        assert_eq!(c[1], ("Accelerate".into(), theme::KEYWORD));
        assert!(c.contains(&("3".into(), theme::NUMBER)));
        assert!(c.contains(&("Shield ".into(), theme::KEYWORD)));
        assert!(c.contains(&("2".into(), theme::NUMBER)));
        assert!(c.contains(&("+1".into(), theme::NUMBER)));
        let c = caps("[Action][>] Draw 1 — then [Reaction]");
        assert_eq!(c[1], ("Action".into(), theme::FUNCTION));
        assert!(c.contains(&("]→".into(), theme::PUNCT)));
        assert!(c.contains(&("—".into(), theme::PUNCT)));
    }

    #[test]
    fn icons() {
        let text = plain(
            ":rb_exhaust:: Give +2 :rb_might:. Pay :rb_energy_1::rb_rune_fury::rb_rune_rainbow:.",
        );
        assert_eq!(text, "↷: Give +2 ⚔. Pay ①▲✦.");
        assert_eq!(plain(":rb_energy_0: :rb_energy_12:"), "⓪ ⑫");
        let c = caps(":rb_rune_mind:");
        assert_eq!(c[0].1.fg, Some(theme::domain_color(&Domain::Mind)));
        // Unknown codes stay as written.
        assert_eq!(plain(":rb_unknown: a:b"), ":rb_unknown: a:b");
    }

    #[test]
    fn reminder_text() {
        let c = caps("[Assault] (+1 :rb_might: while I'm an attacker.)");
        let dim = theme::COMMENT_STYLE.add_modifier(Modifier::ITALIC);
        assert!(c.contains(&("(+1 ".into(), dim)));
        assert!(c.contains(&("⚔".into(), theme::ICON)));
        assert!(c.contains(&(" while I'm an attacker.)".into(), dim)));
    }

    #[test]
    fn unclosed_brackets_are_prose() {
        let text: String = caps("a (b [c").into_iter().map(|(t, _)| t).collect();
        assert_eq!(text, "a (b [c");
    }

    #[test]
    fn wraps_at_words() {
        let spans = highlight("[Action][>] Draw 2 cards", theme::VARIABLE);
        let lines: Vec<String> = wrap(&spans, 12).iter().map(|l| l.to_string()).collect();
        assert_eq!(lines, ["[Action]→", "Draw 2 cards"]);
        assert_eq!(wrap(&[Span::raw("abcdefgh")], 3).len(), 3);
        assert_eq!(wrap(&[Span::raw("a\nb")], 10).len(), 2);
        // A word split across spans stays whole.
        let lines = wrap(
            &[
                Span::raw("ab "),
                Span::raw("cd"),
                Span::styled("ef", theme::NUMBER),
            ],
            5,
        );
        assert_eq!(
            lines.iter().map(|l| l.to_string()).collect::<Vec<_>>(),
            ["ab", "cdef"]
        );
    }
}
