//! The filter picker: one float with Domain, Type, Rarity and Set columns.
//! `h`/`l` move between columns, space toggles, Enter applies.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::models::{CardFilter, CardSet, CardType, Domain, Rarity};
use crate::ui::keys::{Key, menu};
use crate::ui::text::fit;
use crate::ui::theme;
use crate::ui::widgets::{float, render_lines, scroll};

const DOMAINS: [Domain; 7] = [
    Domain::Fury,
    Domain::Calm,
    Domain::Mind,
    Domain::Body,
    Domain::Chaos,
    Domain::Order,
    Domain::Colorless,
];

/// `None` is "any".
const TYPES: [(Option<CardType>, &str); 7] = [
    (None, "Any"),
    (Some(CardType::Legend), "Legend"),
    (Some(CardType::Unit), "Unit"),
    (Some(CardType::Spell), "Spell"),
    (Some(CardType::Gear), "Gear"),
    (Some(CardType::Battlefield), "Battlefield"),
    (Some(CardType::Rune), "Rune"),
];

const RARITIES: [Rarity; 5] = [
    Rarity::Common,
    Rarity::Uncommon,
    Rarity::Rare,
    Rarity::Epic,
    Rarity::Showcase,
];

const COLS: usize = 4;
const SET_COL: usize = 3;
const COL_TITLES: [&str; COLS] = ["Domain", "Type", "Rarity", "Set"];
const COL_W: [usize; COLS] = [14, 14, 11, 24];

pub enum Picked {
    None,
    Close,
    /// The chosen domains, types, rarities and sets (other fields unset).
    Apply(Box<CardFilter>),
}

pub struct FilterPicker {
    col: usize,
    cursors: [usize; COLS],
    domains: Vec<Domain>,
    rarities: Vec<Rarity>,
    /// Index into `TYPES`.
    card_type: usize,
    /// Checked sets; none checked means every set.
    sets: Vec<String>,
    all_sets: Vec<CardSet>,
}

impl FilterPicker {
    pub fn new(current: &CardFilter, all_sets: Vec<CardSet>) -> Self {
        let card_type = match current.types.as_slice() {
            [t] => TYPES
                .iter()
                .position(|(k, _)| k.as_ref() == Some(t))
                .unwrap_or(0),
            _ => 0,
        };
        Self {
            col: 0,
            cursors: [0, card_type, 0, 0],
            domains: current.domains.clone(),
            rarities: current.rarities.clone(),
            card_type,
            sets: current.set_codes.clone(),
            all_sets,
        }
    }

    fn len(&self, col: usize) -> usize {
        match col {
            0 => DOMAINS.len(),
            1 => TYPES.len(),
            2 => RARITIES.len(),
            _ => self.all_sets.len(),
        }
    }

    pub fn handle_key(&mut self, key: &Key) -> Picked {
        if key.is(&menu::CLOSE) {
            return Picked::Close;
        }
        if key.is(&menu::SELECT) {
            return Picked::Apply(Box::new(self.filter()));
        }
        let len = self.len(self.col);
        let cur = &mut self.cursors[self.col];
        if key.is(&menu::UP) {
            *cur = cur.saturating_sub(1);
        } else if key.is(&menu::DOWN) {
            *cur = (*cur + 1).min(len.saturating_sub(1));
        } else if key.is(&menu::LEFT) || key.name == "shift+tab" {
            self.col = self.col.saturating_sub(1);
        } else if key.is(&menu::RIGHT) || key.name == "tab" {
            self.col = (self.col + 1).min(COLS - 1);
        } else if key.is(&menu::TOGGLE) {
            self.toggle();
        } else if key.is(&menu::CLEAR) {
            self.domains.clear();
            self.card_type = 0;
            self.rarities.clear();
            self.sets.clear();
        }
        Picked::None
    }

    fn toggle(&mut self) {
        let i = self.cursors[self.col];
        match self.col {
            0 => {
                let d = &DOMAINS[i];
                if let Some(p) = self.domains.iter().position(|x| x == d) {
                    self.domains.remove(p);
                } else {
                    self.domains.push(d.clone());
                }
            }
            1 => self.card_type = i,
            2 => {
                let r = &RARITIES[i];
                if let Some(p) = self.rarities.iter().position(|x| x == r) {
                    self.rarities.remove(p);
                } else {
                    self.rarities.push(r.clone());
                }
            }
            _ => {
                let Some(set) = self.all_sets.get(i) else {
                    return;
                };
                if let Some(p) = self.sets.iter().position(|s| *s == set.code) {
                    self.sets.remove(p);
                } else {
                    self.sets.push(set.code.clone());
                }
            }
        }
    }

    fn filter(&self) -> CardFilter {
        // Listed in picker order; every rarity checked is the same as none.
        let rarities: Vec<Rarity> = if self.rarities.len() < RARITIES.len() {
            RARITIES
                .iter()
                .filter(|r| self.rarities.contains(r))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        // Listed in picker order; every domain checked is the same as none.
        let domains: Vec<Domain> = if self.domains.len() < DOMAINS.len() {
            DOMAINS
                .iter()
                .filter(|d| self.domains.contains(d))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let mut f = CardFilter {
            domains,
            rarities,
            ..Default::default()
        };
        if let Some(t) = &TYPES[self.card_type].0 {
            f.types = vec![t.clone()];
        }
        // Every set checked is the same as none.
        if self.sets.len() < self.all_sets.len() {
            let mut sets: Vec<String> = self
                .all_sets
                .iter()
                .map(|s| s.code.clone())
                .filter(|c| self.sets.contains(c))
                .collect();
            sets.dedup();
            f.set_codes = sets;
        }
        f
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let rows = self.len(SET_COL).max(TYPES.len()).max(DOMAINS.len());
        let w: usize = COL_W.iter().sum::<usize>() + 2 * (COLS - 1) + 2;
        let h = (rows + 1).min(area.height.saturating_sub(4) as usize) + 2 + 1;
        let inner = float(frame, area, "Filters", w as u16 + 2, h as u16);
        let body_h = (inner.height as usize).saturating_sub(2);

        let mut x = inner.x + 1;
        for col in 0..COLS {
            let cw = COL_W[col];
            let active = col == self.col;
            let title_style = if active {
                theme::TITLE.bg(theme::BG_DARK)
            } else {
                theme::LABEL.bg(theme::BG_DARK)
            };
            let mut lines = vec![Line::styled(fit(COL_TITLES[col], cw), title_style)];
            let offset = scroll(0, self.cursors[col], body_h, self.len(col));
            for i in (0..self.len(col)).skip(offset).take(body_h) {
                let (mark, label) = self.item(col, i);
                let selected = active && i == self.cursors[col];
                let base = if selected {
                    theme::PMENU_SEL
                } else {
                    theme::PMENU
                };
                let mut spans = vec![Span::styled(mark, base.patch(theme::DIAG_OK))];
                for s in label {
                    spans.push(Span::styled(s.content, base.patch(s.style)));
                }
                let line = crate::ui::text::fit_line(Line::from(spans), cw, base);
                lines.push(line);
            }
            let rect = Rect::new(x, inner.y, cw as u16, inner.height.saturating_sub(1));
            render_lines(frame, rect, lines, theme::FLOAT);
            x += cw as u16 + 2;
        }

        let hint = if self.sets.is_empty() { "all sets" } else { "" };
        let foot = Line::from(vec![
            Span::styled(" space", theme::FUNCTION.bg(theme::BG_DARK)),
            Span::styled(" toggle  ", theme::PMENU_EXTRA.bg(theme::BG_DARK)),
            Span::styled("C", theme::FUNCTION.bg(theme::BG_DARK)),
            Span::styled(" clear  ", theme::PMENU_EXTRA.bg(theme::BG_DARK)),
            Span::styled("enter", theme::FUNCTION.bg(theme::BG_DARK)),
            Span::styled(" apply  ", theme::PMENU_EXTRA.bg(theme::BG_DARK)),
            Span::styled(hint, theme::COMMENT_STYLE.bg(theme::BG_DARK)),
        ]);
        let foot_rect = Rect::new(
            inner.x,
            inner.y + inner.height.saturating_sub(1),
            inner.width,
            1,
        );
        render_lines(frame, foot_rect, vec![foot], theme::FLOAT);
    }

    /// The checkbox/radio mark and label spans for an item.
    fn item(&self, col: usize, i: usize) -> (String, Vec<Span<'static>>) {
        match col {
            0 => {
                let d = &DOMAINS[i];
                let mark = if self.domains.contains(d) {
                    "✓ "
                } else {
                    "  "
                };
                (
                    mark.into(),
                    vec![
                        Span::styled(
                            format!("{} ", theme::domain_symbol(d)),
                            Style::new().fg(theme::domain_color(d)),
                        ),
                        Span::raw(d.to_string()),
                    ],
                )
            }
            1 => {
                let (t, label) = &TYPES[i];
                let mark = if self.card_type == i { "● " } else { "○ " };
                let style = t
                    .as_ref()
                    .map_or(theme::VARIABLE, |t| theme::card_type(Some(t)));
                (mark.into(), vec![Span::styled(label.to_string(), style)])
            }
            2 => {
                let r = &RARITIES[i];
                let mark = if self.rarities.contains(r) {
                    "✓ "
                } else {
                    "  "
                };
                (
                    mark.into(),
                    vec![Span::styled(r.to_string(), theme::rarity(r))],
                )
            }
            _ => {
                let set = &self.all_sets[i];
                let mark = if self.sets.contains(&set.code) {
                    "✓ "
                } else {
                    "  "
                };
                let name = set.name.clone();
                (
                    mark.into(),
                    vec![
                        Span::styled(
                            format!("{:<5}", set.code),
                            theme::CONSTANT.add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(name, theme::COMMENT_STYLE),
                    ],
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked(p: Picked) -> CardFilter {
        match p {
            Picked::Apply(f) => *f,
            _ => panic!("expected Apply"),
        }
    }

    fn sets(codes: &[&str]) -> Vec<CardSet> {
        codes
            .iter()
            .map(|c| CardSet {
                code: c.to_string(),
                name: format!("Set {c}"),
                collector_number_max: None,
            })
            .collect()
    }

    #[test]
    fn domains_toggle_in_picker_order() {
        let mut p = FilterPicker::new(&CardFilter::default(), Vec::new());
        p.handle_key(&Key::named("j"));
        p.handle_key(&Key::named(" "));
        p.handle_key(&Key::named("k"));
        p.handle_key(&Key::named(" "));
        assert_eq!(
            picked(p.handle_key(&Key::named("enter"))).domains,
            vec![Domain::Fury, Domain::Calm]
        );
    }

    #[test]
    fn rarities_toggle_and_reopen() {
        let mut p = FilterPicker::new(&CardFilter::default(), Vec::new());
        p.handle_key(&Key::named("l"));
        p.handle_key(&Key::named("l"));
        // Check Showcase, then Epic: the filter lists them in picker order.
        for _ in 0..4 {
            p.handle_key(&Key::named("j"));
        }
        p.handle_key(&Key::named(" "));
        p.handle_key(&Key::named("k"));
        p.handle_key(&Key::named(" "));
        let f = picked(p.handle_key(&Key::named("enter")));
        assert_eq!(f.rarities, vec![Rarity::Epic, Rarity::Showcase]);
        assert_eq!(FilterPicker::new(&f, Vec::new()).rarities, f.rarities);
    }

    #[test]
    fn every_rarity_is_no_filter() {
        let mut p = FilterPicker::new(&CardFilter::default(), Vec::new());
        p.handle_key(&Key::named("l"));
        p.handle_key(&Key::named("l"));
        for _ in 0..RARITIES.len() {
            p.handle_key(&Key::named(" "));
            p.handle_key(&Key::named("j"));
        }
        assert!(
            picked(p.handle_key(&Key::named("enter")))
                .rarities
                .is_empty()
        );
    }

    #[test]
    fn type_is_one_choice() {
        let mut p = FilterPicker::new(&CardFilter::default(), Vec::new());
        p.handle_key(&Key::named("l"));
        p.handle_key(&Key::named("j"));
        p.handle_key(&Key::named("j"));
        p.handle_key(&Key::named(" "));
        let f = picked(p.handle_key(&Key::named("enter")));
        assert_eq!(f.types, vec![CardType::Unit]);
        // Reopening shows Unit selected.
        assert_eq!(FilterPicker::new(&f, Vec::new()).card_type, 2);
    }

    #[test]
    fn sets_in_set_order_and_all_means_none() {
        let mut p = FilterPicker::new(&CardFilter::default(), sets(&["OGN", "OGS", "SFD"]));
        for _ in 0..SET_COL {
            p.handle_key(&Key::named("l"));
        }
        p.handle_key(&Key::named("j"));
        p.handle_key(&Key::named("j"));
        p.handle_key(&Key::named(" "));
        p.handle_key(&Key::named("k"));
        p.handle_key(&Key::named("k"));
        p.handle_key(&Key::named(" "));
        assert_eq!(
            picked(p.handle_key(&Key::named("enter"))).set_codes,
            ["OGN", "SFD"]
        );
        p.handle_key(&Key::named("j"));
        p.handle_key(&Key::named(" "));
        assert!(
            picked(p.handle_key(&Key::named("enter")))
                .set_codes
                .is_empty()
        );
        p.handle_key(&Key::named("C"));
        assert!(p.sets.is_empty() && p.domains.is_empty());
    }
}
