//! The deck list: every saved deck, with a preview of the selected one.
//! Decks are opened, created, renamed, cloned, deleted, imported and
//! exported here; cards are added in the library.

pub(crate) mod export;
pub(crate) mod import;
mod note;
mod shareimage;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use crate::models::{Card, Deck, Domain, ValidationResult, Zone, domain_identity, validate_deck};
use crate::store::SharedStore;
use crate::ui::commands::{EXPORT_KINDS, ExportKind};
use crate::ui::deckview::{self, DeckWindow, Problems, domain_dots, summary};
use crate::ui::keys::{Key, decks as keys, nav};
use crate::ui::msg::{Cmd, DecksLoaded, ExportOutcome, Msg, PromptKind, err_string};
use crate::ui::text::{fit, pad_left, width};
use crate::ui::theme;
use crate::ui::widgets::{
    Picked, Select, cursor_line, end_of_buffer, line_number, render_lines, scroll, vsep, winbar,
};

pub use self::import::{json_files, txt_files};

/// A picker float open over the list.
enum Menu {
    Import { select: Select, files: Vec<String> },
    Export { select: Select, deck: Deck },
}

pub struct Model {
    store: SharedStore,
    decks: Vec<Deck>,
    /// Every deck's cards, by code.
    cards: HashMap<String, Card>,
    /// Rule check results by deck id.
    validation: HashMap<String, ValidationResult>,

    cursor: usize,
    list_offset: Cell<usize>,
    list_height: Cell<usize>,
    preview_offset: Cell<usize>,
    /// Rows the preview shows, for paging it.
    preview_height: Cell<usize>,
    /// The preview has focus: motions scroll it.
    preview_focus: bool,

    /// The deck open in the library, marked in the list.
    active_id: Option<String>,
    menu: Option<Menu>,

    loaded: bool,
    err: Option<String>,
    /// Local directory for cached card images, used by PNG export.
    image_dir: Option<PathBuf>,
}

impl Model {
    pub fn new(store: SharedStore, image_dir: Option<PathBuf>) -> Self {
        Self {
            store,
            decks: Vec::new(),
            cards: HashMap::new(),
            validation: HashMap::new(),
            cursor: 0,
            list_offset: Cell::new(0),
            list_height: Cell::new(0),
            preview_offset: Cell::new(0),
            preview_height: Cell::new(0),
            preview_focus: false,
            active_id: None,
            menu: None,
            loaded: false,
            err: None,
            image_dir,
        }
    }

    /// Loads the decks, restoring the previously active deck from the
    /// saved session.
    pub fn init(&self) -> Cmd {
        self.load_decks(true)
    }

    pub fn reload(&self) -> Cmd {
        self.load_decks(false)
    }

    /// Reloads the decks and reopens the session's active deck, if it
    /// still exists.
    pub fn reload_session(&self) -> Cmd {
        self.load_decks(true)
    }

    pub fn set_active(&mut self, id: Option<String>) {
        self.active_id = id;
    }

    /// Whether a picker float is taking every key.
    pub fn capturing(&self) -> bool {
        self.menu.is_some()
    }

    pub fn deck_names(&self) -> Vec<String> {
        self.decks.iter().map(|d| d.name.clone()).collect()
    }

    /// (cursor, first visible line, window height, line count), for the
    /// statusline ruler.
    pub fn ruler(&self) -> (usize, usize, usize, usize) {
        (
            self.cursor,
            self.list_offset.get(),
            self.list_height.get(),
            self.decks.len(),
        )
    }

    /// Finds a deck by name for `:e`: an exact match, else the only deck
    /// whose name starts with (or contains) `name`, ignoring case.
    pub fn find(&self, name: &str) -> Result<Deck, String> {
        if let Some(d) = self.decks.iter().find(|d| d.name == name) {
            return Ok(d.clone());
        }
        let lower = name.to_lowercase();
        let prefix: Vec<&Deck> = self
            .decks
            .iter()
            .filter(|d| d.name.to_lowercase().starts_with(&lower))
            .collect();
        let found = if prefix.is_empty() {
            self.decks
                .iter()
                .filter(|d| d.name.to_lowercase().contains(&lower))
                .collect()
        } else {
            prefix
        };
        match found.as_slice() {
            [d] => return Ok((*d).clone()),
            [] => {}
            _ => return Err(format!("More than one deck matches \"{name}\"")),
        }
        Err(format!("No deck named \"{name}\""))
    }

    /// The domains a deck's legend allows; empty without a legend.
    pub fn identity(&self, deck: &Deck) -> Vec<Domain> {
        domain_identity(deck, &self.cards)
    }

    fn selected(&self) -> Option<&Deck> {
        self.decks.get(self.cursor)
    }

    // ── Commands for the app ────────────────────────────────────────────────

    pub fn export(&self, deck: &Deck, kind: ExportKind) -> Cmd {
        let list = || export::format_deck_list(deck, &self.cards);
        match kind {
            ExportKind::Txt => export::export_deck_cmd(deck.clone(), list()),
            ExportKind::Clip => {
                export::copy_to_clipboard_cmd(list(), "Decklist copied to the clipboard")
            }
            ExportKind::Code => export::copy_deck_code_cmd(deck),
            ExportKind::Note => note::export_note_cmd(deck.clone(), self.store.clone()),
            ExportKind::Png => shareimage::export_image_cmd(
                deck.clone(),
                self.store.clone(),
                self.image_dir.clone(),
            ),
        }
    }

    /// `:import {file}`: a decklist file, or `:import {code}`, a deck code.
    pub fn import(&self, arg: &str) -> Cmd {
        if crate::models::deckcode::looks_like_code(arg) && !std::path::Path::new(arg).exists() {
            return import::import_code_cmd(self.store.clone(), arg.trim().to_string());
        }
        import::import_deck_cmd(self.store.clone(), arg.to_string())
    }

    pub fn open_import_menu(&mut self) {
        let files = txt_files();
        let mut items = vec![(
            "From clipboard".to_string(),
            "a copied decklist or deck code".to_string(),
        )];
        items.extend(files.iter().map(|f| (f.clone(), String::new())));
        self.menu = Some(Menu::Import {
            select: Select::new("Import deck", items),
            files,
        });
    }

    pub fn open_export_menu(&mut self, deck: Deck) {
        let items = EXPORT_KINDS
            .iter()
            .map(|(_, name, desc)| (name.to_string(), desc.to_string()))
            .collect();
        self.menu = Some(Menu::Export {
            select: Select::new(format!("Export {}", deck.name), items),
            deck,
        });
    }

    pub fn rename(&self, id: String, name: String) -> Cmd {
        let store = self.store.clone();
        Cmd::task(move || {
            let result = store.lock().rename_deck(&id, &name).map_err(err_string);
            Msg::Renamed { id, name, result }
        })
    }

    pub fn delete(&self, id: String) -> Cmd {
        let store = self.store.clone();
        Cmd::task(move || {
            Msg::DeckDeleted(
                store
                    .lock()
                    .delete_deck(&id)
                    .map(|()| id)
                    .map_err(err_string),
            )
        })
    }

    /// Saves a copy of `d` under `name` as a new deck.
    pub fn clone_deck(&self, d: Deck, name: String) -> Cmd {
        let store = self.store.clone();
        Cmd::task(move || {
            let mut clone = Deck {
                name,
                description: d.description,
                champion: d.champion,
                entries: d.entries,
                sideboard: d.sideboard,
                tokens: d.tokens,
                ..Default::default()
            };
            let result = store.lock().save_deck(&mut clone).map(|()| clone);
            Msg::DeckCloned(result.map_err(err_string))
        })
    }

    // ── Update ──────────────────────────────────────────────────────────────

    pub fn update(&mut self, msg: Msg) -> Cmd {
        match msg {
            Msg::DecksLoaded(result) => {
                self.loaded = true;
                let loaded = match result {
                    Err(e) => {
                        self.err = Some(e);
                        return Cmd::None;
                    }
                    Ok(l) => l,
                };
                // Keep the cursor on the same deck across reloads.
                let current = self.selected().map(|d| d.id.clone());
                self.decks = loaded.decks;
                self.cards = loaded.cards;
                self.validation = loaded.validation;
                self.cursor = current
                    .and_then(|id| self.decks.iter().position(|d| d.id == id))
                    .unwrap_or(self.cursor)
                    .min(self.decks.len().saturating_sub(1));
                if !loaded.active_deck_id.is_empty()
                    && let Some(i) = self
                        .decks
                        .iter()
                        .position(|d| d.id == loaded.active_deck_id)
                {
                    self.cursor = i;
                    return Cmd::msg(Msg::OpenDeck(self.decks[i].clone()));
                }
                Cmd::None
            }
            Msg::Renamed { id, name, result } => match result {
                Err(e) => Cmd::error(format!("Rename failed: {e}")),
                Ok(()) => {
                    if let Some(d) = self.decks.iter_mut().find(|d| d.id == id) {
                        d.name = name.clone();
                    }
                    Cmd::echo(format!("Renamed to \"{name}\""))
                }
            },
            Msg::DeckCloned(result) => match result {
                Err(e) => Cmd::error(format!("Clone failed: {e}")),
                Ok(deck) => {
                    let name = deck.name.clone();
                    self.decks.insert(0, deck);
                    self.cursor = 0;
                    Cmd::batch([
                        Cmd::echo(format!("Cloned to \"{name}\"")),
                        self.load_decks(false),
                    ])
                }
            },
            Msg::Exported(result) => match result {
                Err(e) => Cmd::error(format!("Export failed: {e}")),
                Ok(ExportOutcome::File(path)) => Cmd::echo(format!("\"{path}\" written")),
                Ok(ExportOutcome::Copied(note)) => Cmd::echo(note),
            },
            Msg::DeckImported(result) => match result {
                Err(e) => Cmd::error(format!("Import failed: {e}")),
                Ok(name) => Cmd::batch([
                    Cmd::echo(format!("Imported \"{name}\"")),
                    self.load_decks(false),
                ]),
            },
            Msg::DeckDeleted(Err(e)) => Cmd::error(format!("Delete failed: {e}")),
            Msg::DeckDeleted(Ok(_)) => self.load_decks(false),
            _ => Cmd::None,
        }
    }

    pub fn handle_key(&mut self, key: &Key) -> Cmd {
        if let Some(menu) = &mut self.menu {
            let select = match menu {
                Menu::Import { select, .. } | Menu::Export { select, .. } => select,
            };
            let picked = select.handle_key(key);
            if picked == Picked::None {
                return Cmd::None;
            }
            let menu = self.menu.take().expect("checked above");
            let Picked::Item(i) = picked else {
                return Cmd::None;
            };
            return match menu {
                Menu::Import { files, .. } => match i.checked_sub(1) {
                    None => import::import_clipboard_cmd(self.store.clone()),
                    Some(f) => self.import(&files[f]),
                },
                Menu::Export { deck, .. } => self.export(&deck, EXPORT_KINDS[i].0),
            };
        }

        if key.is(&keys::FOCUS_LIST) {
            self.preview_focus = false;
            return Cmd::None;
        }
        if key.is(&keys::FOCUS_PREVIEW) {
            self.preview_focus = self.selected().is_some();
            return Cmd::None;
        }
        if key.is(&keys::FOCUS_SWAP) {
            self.preview_focus = !self.preview_focus && self.selected().is_some();
            return Cmd::None;
        }
        let moved = if self.preview_focus {
            self.scroll_preview(key)
        } else {
            self.handle_motion(key)
        };
        if let Some(cmd) = moved {
            return cmd;
        }
        if key.is(&keys::NEW) {
            return Cmd::prompt("New deck", "", PromptKind::NewDeck);
        }
        if key.is(&keys::IMPORT) {
            self.open_import_menu();
            return Cmd::None;
        }
        if key.is(&keys::SCROLL_DOWN) {
            self.preview_offset
                .set(self.preview_offset.get() + key.times());
            return Cmd::None;
        }
        if key.is(&keys::SCROLL_UP) {
            self.preview_offset
                .set(self.preview_offset.get().saturating_sub(key.times()));
            return Cmd::None;
        }
        let Some(deck) = self.selected().cloned() else {
            return Cmd::None;
        };
        if key.is(&keys::OPEN) {
            // ⏎ on the open deck toggles it closed.
            if self.active_id.as_ref() == Some(&deck.id) {
                Cmd::msg(Msg::CloseDeck)
            } else {
                Cmd::msg(Msg::OpenDeck(deck))
            }
        } else if key.is(&keys::RENAME) {
            Cmd::prompt(
                "Rename",
                deck.name.clone(),
                PromptKind::Rename { id: deck.id },
            )
        } else if key.is(&keys::CLONE) {
            Cmd::prompt(
                "Clone as",
                format!("{} (copy)", deck.name),
                PromptKind::Clone {
                    deck: Box::new(deck),
                },
            )
        } else if key.is(&keys::DELETE) {
            Cmd::prompt(
                format!("Delete \"{}\"?", deck.name),
                "",
                PromptKind::ConfirmDelete { id: deck.id },
            )
        } else if key.is(&keys::EXPORT) {
            self.open_export_menu(deck);
            Cmd::None
        } else {
            Cmd::None
        }
    }

    /// Whether the preview has focus.
    pub fn preview_focused(&self) -> bool {
        self.preview_focus
    }

    /// Motions with the preview focused scroll it; the deck window clamps
    /// the offset as it renders.
    fn scroll_preview(&mut self, key: &Key) -> Option<Cmd> {
        let off = self.preview_offset.get();
        let n = key.times();
        let half = (self.preview_height.get() / 2).max(1);
        let page = self.preview_height.get().saturating_sub(2).max(1);
        let next = if key.is(&nav::UP) {
            off.saturating_sub(n)
        } else if key.is(&nav::DOWN) {
            off + n
        } else if key.is(&nav::TOP) {
            0
        } else if key.is(&nav::BOTTOM) {
            usize::MAX / 2
        } else if key.is(&nav::HALF_DOWN) {
            off + half
        } else if key.is(&nav::HALF_UP) {
            off.saturating_sub(half)
        } else if key.is(&nav::PAGE_DOWN) {
            off + page
        } else if key.is(&nav::PAGE_UP) {
            off.saturating_sub(page)
        } else {
            return None;
        };
        self.preview_offset.set(next);
        Some(Cmd::None)
    }

    fn handle_motion(&mut self, key: &Key) -> Option<Cmd> {
        let len = self.decks.len();
        if len == 0 {
            return None;
        }
        let last = len - 1;
        let half = (self.list_height.get() / 2).max(1);
        let n = key.times();
        let cur = self.cursor;
        let next = if key.is(&nav::UP) {
            cur.saturating_sub(n)
        } else if key.is(&nav::DOWN) {
            (cur + n).min(last)
        } else if key.is(&nav::TOP) {
            key.count.map_or(0, |c| c.saturating_sub(1).min(last))
        } else if key.is(&nav::BOTTOM) {
            key.count.map_or(last, |c| c.saturating_sub(1).min(last))
        } else if key.is(&nav::HALF_DOWN) || key.is(&nav::PAGE_DOWN) {
            (cur + half).min(last)
        } else if key.is(&nav::HALF_UP) || key.is(&nav::PAGE_UP) {
            cur.saturating_sub(half)
        } else {
            return None;
        };
        if next != cur {
            self.preview_offset.set(0);
        }
        self.cursor = next;
        Some(Cmd::None)
    }

    // ── View ────────────────────────────────────────────────────────────────

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let list_w = (area.width * 40 / 100).clamp(30.min(area.width), 60);
        let list = Rect {
            width: list_w,
            ..area
        };
        let right = Rect {
            x: area.x + list_w + 1,
            width: area.width.saturating_sub(list_w + 1),
            ..area
        };
        self.render_list(frame, list);
        vsep(frame, area.x + list_w, area.y, area.height);

        if let Some(deck) = self.selected() {
            let empty = ValidationResult::default();
            let validation = self.validation.get(&deck.id).unwrap_or(&empty);
            let diags = deckview::diagnostics(validation);
            DeckWindow {
                deck,
                cards: &self.cards,
                cursor: None,
                focused: self.preview_focus,
                diagnostics: &diags,
                problems: Problems::of(validation),
                offset: &self.preview_offset,
                tag: (self.active_id.as_ref() == Some(&deck.id))
                    .then(|| Span::styled("[open]", theme::FUNCTION)),
            }
            .render(frame, right);
            self.preview_height
                .set(right.height.saturating_sub(1).into());
        } else {
            winbar(frame, right, Vec::new(), Vec::new(), false);
        }

        if let Some(menu) = &self.menu {
            match menu {
                Menu::Import { select, .. } | Menu::Export { select, .. } => {
                    select.render(frame, area)
                }
            }
        }
    }

    fn render_list(&self, frame: &mut Frame, area: Rect) {
        if area.height == 0 {
            return;
        }
        winbar(
            frame,
            area,
            vec![Span::raw(" Decks")],
            vec![Span::styled(
                format!("{} ", self.decks.len()),
                theme::NUMBER,
            )],
            !self.preview_focus,
        );
        let body = Rect {
            y: area.y + 1,
            height: area.height - 1,
            ..area
        };
        let h = body.height as usize;
        self.list_height.set(h);
        let message = if let Some(err) = &self.err {
            Some(Line::styled(
                format!(" Error loading decks: {err}"),
                theme::MSG_ERROR,
            ))
        } else if !self.loaded {
            Some(Line::styled(" Loading decks…", theme::COMMENT_STYLE))
        } else if self.decks.is_empty() {
            Some(Line::styled(
                " No decks yet. n creates one, i imports one",
                theme::COMMENT_STYLE,
            ))
        } else {
            None
        };
        if let Some(msg) = message {
            render_lines(frame, body, vec![msg], theme::NORMAL);
            return;
        }

        let w = body.width as usize;
        let num_w = self.decks.len().to_string().len().max(2);
        let offset = scroll(self.list_offset.get(), self.cursor, h, self.decks.len());
        self.list_offset.set(offset);
        let now = Utc::now();
        let empty = ValidationResult::default();
        let mut lines: Vec<Line<'static>> = self
            .decks
            .iter()
            .enumerate()
            .skip(offset)
            .take(h)
            .map(|(i, d)| {
                let active = self.active_id.as_ref() == Some(&d.id);
                let problems = Problems::of(self.validation.get(&d.id).unwrap_or(&empty));
                let mut spans = vec![line_number(i, self.cursor, num_w, true), Span::raw(" ")];
                spans.push(if active {
                    Span::styled("●", theme::FUNCTION)
                } else {
                    Span::raw(" ")
                });
                let dots = domain_dots(&deckview::deck_domains(d, &self.cards));
                let sum = summary(d.zone_count(Zone::Main, &self.cards), problems);
                let age = d.updated_at.map(|t| ago(t, now)).unwrap_or_default();
                let tail_w =
                    3 + sum.iter().map(|s| width(&s.content)).sum::<usize>().max(5) + 1 + 5;
                let name_w = w.saturating_sub(num_w + 3 + tail_w + 1);
                let name_style = if active {
                    theme::VARIABLE.add_modifier(Modifier::BOLD)
                } else {
                    theme::VARIABLE
                };
                spans.push(Span::styled(
                    format!(" {}", fit(&d.name, name_w)),
                    name_style,
                ));
                let dots_w = dots.len();
                spans.extend(dots);
                spans.push(Span::raw(" ".repeat(3usize.saturating_sub(dots_w))));
                let sum_w: usize = sum.iter().map(|s| width(&s.content)).sum();
                spans.push(Span::raw(" ".repeat(5usize.saturating_sub(sum_w) + 1)));
                spans.extend(sum);
                spans.push(Span::styled(pad_left(&age, 5), theme::COMMENT_STYLE));
                let line = Line::from(spans);
                if i == self.cursor {
                    cursor_line(line, w)
                } else {
                    line
                }
            })
            .collect();
        end_of_buffer(&mut lines, h);
        render_lines(frame, body, lines, theme::NORMAL);
    }

    // ── Loading ─────────────────────────────────────────────────────────────

    fn load_decks(&self, restore_session: bool) -> Cmd {
        let store = self.store.clone();
        Cmd::task(move || {
            let store = store.lock();
            let result = store.list_decks().map(|decks| {
                let codes: Vec<String> = decks
                    .iter()
                    // Every card: the chosen champion and sideboard too.
                    .flat_map(Deck::unique_codes)
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect();
                let cards = store.get_cards_by_code_map(&codes).unwrap_or_default();
                let validation = decks
                    .iter()
                    .map(|d| (d.id.clone(), validate_deck(Some(d), &cards)))
                    .collect();
                let active_deck_id = if restore_session {
                    store
                        .get_session_value("active_deck_id")
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                DecksLoaded {
                    decks,
                    cards,
                    validation,
                    active_deck_id,
                }
            });
            Msg::DecksLoaded(result.map_err(err_string))
        })
    }
}

/// A short relative age: "now", "5m", "3h", "2d", "Jan 4".
fn ago(t: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = (now - t).num_seconds().max(0);
    match secs {
        0..60 => "now".into(),
        60..3600 => format!("{}m", secs / 60),
        3600..86400 => format!("{}h", secs / 3600),
        86400..2_592_000 => format!("{}d", secs / 86400),
        _ => t.format("%b %-d").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn ages() {
        let now = Utc::now();
        assert_eq!(ago(now, now), "now");
        assert_eq!(ago(now - Duration::minutes(5), now), "5m");
        assert_eq!(ago(now - Duration::hours(3), now), "3h");
        assert_eq!(ago(now - Duration::days(2), now), "2d");
    }
}
