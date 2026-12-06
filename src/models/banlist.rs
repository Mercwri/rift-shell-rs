//! Riftbound's Constructed ban list, shipped with the app in
//! `assets/banlist.json`.
//!
//! Riot publishes the list on the Rules Hub. Only regular Constructed is
//! covered: 2v2 Constructed has its own list. Cards are named by display
//! name ("Ekko - Recurrent"), so a ban covers every printing of the card.
//! When Riot updates the list, edit the JSON and its `updated` date.

use std::sync::LazyLock;

use serde::Deserialize;

use super::Card;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BanList {
    /// The format the list is for: "Constructed".
    pub format: String,
    /// When the list last changed, e.g. "2026-11-23".
    pub updated: String,
    /// Where the list is published.
    pub source: String,
    /// Banned cards' display names.
    pub cards: Vec<String>,
}

impl BanList {
    pub fn is_banned(&self, card: &Card) -> bool {
        self.cards.contains(&card.display_name)
    }
}

static BUNDLED: LazyLock<BanList> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../assets/banlist.json"))
        .expect("assets/banlist.json is valid (checked by a test)")
});

/// The ban list that ships with the app.
pub fn banlist() -> &'static BanList {
    &BUNDLED
}

impl Card {
    /// Whether the card is banned in Constructed.
    pub fn is_banned(&self) -> bool {
        banlist().is_banned(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_banlist_parses() {
        let list = banlist();
        assert_eq!(list.format, "Constructed");
        assert!(chrono::NaiveDate::parse_from_str(&list.updated, "%Y-%m-%d").is_ok());
        assert!(!list.cards.is_empty());
    }

    #[test]
    fn bans_every_printing_by_name() {
        let card = |code: &str, name: &str| Card {
            public_code: code.into(),
            display_name: name.into(),
            ..Default::default()
        };
        assert!(card("OGN-1", "Called Shot").is_banned());
        assert!(card("OGN-1a", "Called Shot").is_banned());
        assert!(!card("OGN-2", "Calm Card").is_banned());
    }
}
