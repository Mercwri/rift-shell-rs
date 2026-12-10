//! Card types, and the card data snapshot (`data/cards.json`) they're
//! loaded from.
//!
//! A [`Snapshot`] is the card data as fetched from Riot's card gallery (see
//! [`crate::gallery`]), one [`CardRecord`] per printing. A [`Catalog`] is the
//! snapshot ready to use: each record turned into a [`Card`], with
//! corrections applied and champions linked.
//!
//! Each [`Card`] is one *printing*: alternate-art, signature and overnumbered
//! versions of the same card are separate records with distinct `id`s. Match
//! printings by `id` or `public_code`, never by name.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::corrections::apply_corrections;

/// Default location of the card snapshot, relative to the repository root.
pub const CARDS_PATH: &str = "data/cards.json";

/// The snapshot schema version written. Version 1 (the format of the
/// `riftbound-card-data` repository) lacks a card's granted effect and might
/// bonus; it still loads.
pub const SCHEMA_VERSION: u32 = 2;

/// Declares a string-backed enum: known values get their own variant, and
/// anything else found in the data is preserved verbatim in `Other`.
macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $s:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, Serialize)]
        #[serde(from = "String", into = "String")]
        pub enum $name {
            $($variant,)+
            Other(String),
        }

        impl $name {
            /// Every known variant, in declaration order.
            pub const KNOWN: &[$name] = &[$($name::$variant),+];

            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $s,)+
                    Self::Other(s) => s,
                }
            }

            pub fn is_known(&self) -> bool {
                !matches!(self, Self::Other(_))
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::Other(String::new())
            }
        }

        impl From<&str> for $name {
            fn from(s: &str) -> Self {
                match s {
                    $($s => Self::$variant,)+
                    other => Self::Other(other.to_string()),
                }
            }
        }

        impl From<String> for $name {
            fn from(s: String) -> Self {
                Self::from(s.as_str())
            }
        }

        impl From<$name> for String {
            fn from(v: $name) -> String {
                match v {
                    $name::Other(s) => s,
                    known => known.as_str().to_string(),
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

string_enum!(CardType {
    Legend => "Legend",
    Unit => "Unit",
    Spell => "Spell",
    Gear => "Gear",
    Rune => "Rune",
    Battlefield => "Battlefield",
});

string_enum!(Supertype {
    Champion => "Champion",
    Signature => "Signature",
    Basic => "Basic",
    Token => "Token",
});

string_enum!(Rarity {
    Common => "Common",
    Uncommon => "Uncommon",
    Rare => "Rare",
    Epic => "Epic",
    Showcase => "Showcase",
});

string_enum!(Domain {
    Fury => "Fury",
    Calm => "Calm",
    Mind => "Mind",
    Body => "Body",
    Chaos => "Chaos",
    Order => "Order",
    Colorless => "Colorless",
});

string_enum!(Orientation {
    Portrait => "portrait",
    Landscape => "landscape",
});

/// A set as listed in the snapshot's top-level `sets` array.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct SetInfo {
    /// e.g. "OGN"
    pub id: String,
    /// e.g. "Origins"
    pub name: String,
    /// Highest standard collector number per Riot. Not a printing count.
    pub collector_number_max: Option<u32>,
    /// Number of records for this set in the snapshot.
    pub known_printings: u32,
}

/// A set as stored in the database.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardSet {
    /// e.g. "OGN"
    pub code: String,
    /// e.g. "Origins"
    pub name: String,
    pub collector_number_max: Option<u32>,
}

/// The set a card belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct SetRef {
    pub id: String,
    pub name: String,
}

/// Which special printing a record is. The flags are independent and can
/// overlap (e.g. a signature printing that is also overnumbered).
///
/// `signature` here is the signature *printing* (artist-signed `*` codes),
/// unrelated to [`Supertype::Signature`] cards.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Printing {
    pub alternate_art: bool,
    pub signature: bool,
    pub overnumbered: bool,
}

impl Printing {
    /// True for the regular printing: no alt art, signature or overnumbering.
    pub fn is_standard(&self) -> bool {
        !(self.alternate_art || self.signature || self.overnumbered)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Image {
    /// Exact CDN URL from Riot. Don't rebuild it from other fields.
    pub url: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    /// Accessible description, e.g. "Riftbound Unit: Blazing Scorcher. …"
    pub alt: String,
    #[serde(default)]
    pub artists: Vec<String>,
}

/// One printing of a card.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "CardRecord")]
pub struct Card {
    // Identity
    /// Normalized gallery ID, e.g. "ogn-001-298" or "ogn-299*-298". Unique.
    pub id: String,
    /// Upstream gallery ID, unchanged, e.g. "ogn-299-star-298".
    pub gallery_id: String,
    /// Printed code, e.g. "OGN-001/298", "OGN-007a/298", "UNL-T04". Unique.
    pub public_code: String,
    pub collector_number: u32,
    pub name: String,
    pub subtitle: Option<String>,
    /// Name plus subtitle, e.g. "Kai'Sa - Survivor". Shared by every
    /// printing and reprint of the same card.
    pub display_name: String,
    pub set: SetRef,

    // Classification
    /// The card's types. Usually one, but some cards have two (e.g.
    /// "Unit, Gear"). Empty for a few tokens. See [`card_types`] for where
    /// these come from.
    pub types: Vec<CardType>,
    pub supertype: Option<Supertype>,
    pub rarity: Rarity,
    /// Empty for some records the upstream feed left incomplete.
    pub domains: Vec<Domain>,

    // Stats. `None` means not applicable or unknown; 0 is a real value.
    /// Energy cost.
    pub energy: Option<u8>,
    /// Power cost, paid with domain runes. A separate resource from energy.
    pub power: Option<u8>,
    /// Unit strength. Not a cost.
    pub might: Option<u8>,
    /// Might an equipment gear gives the unit it's attached to.
    pub might_bonus: Option<u8>,

    // Text
    /// Plain rules text, with icon codes like `:rb_energy_2:` and keywords
    /// like `[Accelerate]` left in.
    pub text: String,
    /// Upstream HTML rules text. Not sanitized.
    pub rich_text: String,
    /// What an equipment gear gives the unit it's attached to, which speaks
    /// as that unit ("deal 4 to me"). Empty for most cards.
    pub effect: String,
    /// Upstream HTML of `effect`. Not sanitized.
    pub rich_effect: String,
    pub tags: Vec<String>,

    pub printing: Printing,
    pub image: Image,
    pub orientation: Option<Orientation>,

    /// The champion this card belongs to, e.g. "Kai'Sa": a champion unit's
    /// own name, or the champion tag of a legend or signature card. Filled in
    /// by [`link_champions`]; `None` for every other card.
    pub champion: Option<String>,

    /// The latest market price, if prices have been fetched and TCGplayer
    /// lists this printing.
    pub price: Option<Price>,
}

/// A printing's latest price and the one before it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Price {
    /// TCGplayer market price, in US cents.
    pub cents: i64,
    /// Only a foil price was listed, so this is it.
    pub foil: bool,
    /// The day it was fetched, YYYY-MM-DD.
    pub date: String,
    /// The price fetched on the day before `date` that has one, for the
    /// change since.
    pub previous: Option<i64>,
}

impl Price {
    /// The change since the previous price, in cents.
    pub fn change(&self) -> Option<i64> {
        self.previous.map(|p| self.cents - p)
    }
}

impl Card {
    pub fn has_type(&self, t: &CardType) -> bool {
        self.types.contains(t)
    }

    pub fn has_domain(&self, d: &Domain) -> bool {
        self.domains.contains(d)
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }

    pub fn is_legend(&self) -> bool {
        self.has_type(&CardType::Legend)
    }

    pub fn is_battlefield(&self) -> bool {
        self.has_type(&CardType::Battlefield)
    }

    pub fn is_rune(&self) -> bool {
        self.has_type(&CardType::Rune)
    }

    /// A champion card (mostly champion units, plus a few legends).
    pub fn is_champion(&self) -> bool {
        self.supertype == Some(Supertype::Champion)
    }

    pub fn is_token(&self) -> bool {
        self.supertype == Some(Supertype::Token)
    }

    pub fn is_unit(&self) -> bool {
        self.has_type(&CardType::Unit)
    }

    /// A champion unit: the kind that can be a deck's chosen champion.
    pub fn is_champion_unit(&self) -> bool {
        self.is_champion() && self.is_unit()
    }

    /// A signature card (a champion's signature spell, gear or unit). Not
    /// the same as a signature printing; see [`Printing::signature`].
    pub fn is_signature(&self) -> bool {
        self.supertype == Some(Supertype::Signature)
    }

    /// The first type, for grouping and display.
    pub fn primary_type(&self) -> Option<&CardType> {
        self.types.first()
    }

    /// Type and supertype as printed, e.g. "Champion Unit", "Signature Spell".
    pub fn type_line(&self) -> String {
        let types = self
            .types
            .iter()
            .map(CardType::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        match &self.supertype {
            Some(s) if !types.is_empty() => format!("{s} {types}"),
            Some(s) => s.to_string(),
            None => types,
        }
    }
}

/// Sets each card's [`Card::champion`]. Champion units belong to the champion
/// they're named after. Legends and signature cards carry that name as one of
/// their tags (alongside region or trait tags like "Yordle"), so a tag that
/// names a champion unit links them.
///
/// A legend's own name is only its title ("Gloomist"), so its display name
/// gains the champion in front, as the cards are known: "Vex, Gloomist".
pub fn link_champions(cards: &mut [Card]) {
    let champions: std::collections::HashSet<String> = cards
        .iter()
        .filter(|c| c.is_champion_unit())
        .map(|c| c.name.clone())
        .collect();
    for card in cards {
        card.champion = if card.is_champion_unit() {
            Some(card.name.clone())
        } else if card.is_legend() || card.is_signature() {
            card.tags.iter().find(|t| champions.contains(*t)).cloned()
        } else {
            None
        };
        if card.is_legend()
            && let Some(champion) = &card.champion
        {
            card.display_name = format!("{champion}, {}", card.display_name);
        }
    }
}

/// One printing as stored in a [`Snapshot`]: Riot's gallery record,
/// normalized but otherwise as Riot has it, errors included.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct CardRecord {
    pub id: String,
    pub gallery_id: String,
    pub public_code: Option<String>,
    #[serde(default)]
    pub collector_number: Option<u32>,
    pub name: String,
    pub subtitle: Option<String>,
    pub display_name: String,
    pub set: SetRef,
    #[serde(rename = "type")]
    pub card_type: Option<CardType>,
    pub supertype: Option<Supertype>,
    pub rarity: Option<Rarity>,
    #[serde(default)]
    pub domains: Vec<Domain>,
    #[serde(default)]
    pub attributes: Attributes,
    #[serde(default)]
    pub text: Text,
    /// Added in schema version 2.
    #[serde(default)]
    pub effect: Text,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub printing: Printing,
    pub image: Image,
    pub orientation: Option<Orientation>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Attributes {
    pub energy: Option<u8>,
    pub power: Option<u8>,
    pub might: Option<u8>,
    /// Added in schema version 2.
    pub might_bonus: Option<u8>,
}

/// Card text in two forms.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Text {
    /// Plain text, with icon codes like `:rb_might:` left in.
    pub plain: String,
    /// Upstream HTML. Not sanitized.
    pub rich: String,
}

impl From<CardRecord> for Card {
    fn from(raw: CardRecord) -> Self {
        let types = card_types(raw.card_type.as_ref(), &raw.image.alt);
        Card {
            // Every record has a code today. Fall back to the ID so the field
            // stays usable as a unique key if that ever changes.
            public_code: raw.public_code.unwrap_or_else(|| raw.id.clone()),
            id: raw.id,
            gallery_id: raw.gallery_id,
            collector_number: raw.collector_number.unwrap_or(0),
            name: raw.name,
            subtitle: raw.subtitle,
            display_name: raw.display_name,
            set: raw.set,
            types,
            supertype: raw.supertype,
            rarity: raw.rarity.unwrap_or_default(),
            domains: raw.domains,
            energy: raw.attributes.energy,
            power: raw.attributes.power,
            might: raw.attributes.might,
            might_bonus: raw.attributes.might_bonus,
            text: raw.text.plain,
            rich_text: raw.text.rich,
            effect: raw.effect.plain,
            rich_effect: raw.effect.rich,
            tags: raw.tags,
            printing: raw.printing,
            image: raw.image,
            orientation: raw.orientation,
            champion: None,
            price: None,
        }
    }
}

/// Works out a card's types.
///
/// The upstream `type` field is missing or wrong for a number of Radiance
/// cards (e.g. RAD-059 Supernova, a spell, is listed as a Unit). The image
/// alt text, "Riftbound Spell: Supernova. …", matches the rules text, and it
/// is also the only place dual types like "Unit, Gear" appear. So the alt
/// text wins when it names at least one known type, and the `type` field is
/// the fallback.
pub fn card_types(listed: Option<&CardType>, alt: &str) -> Vec<CardType> {
    let from_alt: Vec<CardType> = alt
        .strip_prefix("Riftbound ")
        .and_then(|rest| rest.split_once(':'))
        .map(|(types, _)| {
            types
                .split(',')
                .map(|t| CardType::from(t.trim()))
                .filter(CardType::is_known)
                .collect()
        })
        .unwrap_or_default();
    if !from_alt.is_empty() {
        return from_alt;
    }
    listed
        .into_iter()
        .filter(|t| t.is_known())
        .cloned()
        .collect()
}

/// Where a snapshot came from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Source {
    pub name: String,
    pub page: String,
    pub cards: String,
    pub sets: String,
}

/// The card data file: Riot's gallery as fetched, one record per printing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Snapshot {
    pub schema_version: u32,
    /// e.g. "en_US"
    pub locale: String,
    /// ISO 8601 timestamp of the fetch.
    pub fetched_at: String,
    #[serde(default)]
    pub source: Source,
    pub total: u32,
    pub sets: Vec<SetInfo>,
    pub cards: Vec<CardRecord>,
}

impl Snapshot {
    pub fn from_slice(data: &[u8]) -> Result<Snapshot> {
        let snapshot: Snapshot = serde_json::from_slice(data).context("decode card data")?;
        if !(1..=SCHEMA_VERSION).contains(&snapshot.schema_version) {
            bail!(
                "unsupported card data schema version {} (expected 1 to {SCHEMA_VERSION})",
                snapshot.schema_version
            );
        }
        Ok(snapshot)
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Snapshot> {
        let path = path.as_ref();
        let data = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
        Self::from_slice(&data).with_context(|| format!("load {}", path.display()))
    }

    /// Writes the snapshot as indented JSON to `path`, through a temporary
    /// file so a failure never leaves it half written.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        let mut json = serde_json::to_string_pretty(self).context("encode card data")?;
        json.push('\n');
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let result = std::fs::write(&tmp, json)
            .and_then(|()| std::fs::rename(&tmp, path))
            .with_context(|| format!("write {}", path.display()));
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }
}

/// The card data, ready to use.
#[derive(Debug, Clone)]
pub struct Catalog {
    pub schema_version: u32,
    /// e.g. "en_US"
    pub locale: String,
    /// ISO 8601 timestamp of the fetch.
    pub fetched_at: String,
    pub total: u32,
    pub sets: Vec<SetInfo>,
    pub cards: Vec<Card>,
}

impl From<Snapshot> for Catalog {
    /// Turns each record into a [`Card`], corrects Riot's known errors (see
    /// [`corrections`](crate::models::corrections)) and links champions.
    fn from(s: Snapshot) -> Catalog {
        let mut cards: Vec<Card> = s.cards.into_iter().map(Card::from).collect();
        apply_corrections(&mut cards);
        link_champions(&mut cards);
        Catalog {
            schema_version: s.schema_version,
            locale: s.locale,
            fetched_at: s.fetched_at,
            total: s.total,
            sets: s.sets,
            cards,
        }
    }
}

impl Catalog {
    pub fn from_slice(data: &[u8]) -> Result<Catalog> {
        Snapshot::from_slice(data).map(Catalog::from)
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Catalog> {
        Snapshot::load(path).map(Catalog::from)
    }

    pub fn card(&self, id: &str) -> Option<&Card> {
        self.cards.iter().find(|c| c.id == id)
    }

    pub fn by_code(&self, public_code: &str) -> Option<&Card> {
        self.cards.iter().find(|c| c.public_code == public_code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_text_type_overrides_listed_type() {
        let types = card_types(
            Some(&CardType::Unit),
            "Riftbound Spell: Supernova. Deal 10.",
        );
        assert_eq!(types, vec![CardType::Spell]);
    }

    #[test]
    fn alt_text_can_name_two_types() {
        let types = card_types(
            Some(&CardType::Unit),
            "Riftbound Unit, Gear: Patched Porobot.",
        );
        assert_eq!(types, vec![CardType::Unit, CardType::Gear]);
    }

    #[test]
    fn falls_back_to_listed_type_when_alt_has_none() {
        assert_eq!(
            card_types(Some(&CardType::Gear), "Riftbound : Buff."),
            vec![CardType::Gear]
        );
        assert_eq!(
            card_types(Some(&CardType::Gear), "something else"),
            vec![CardType::Gear]
        );
        assert!(card_types(None, "Riftbound None: XP Tracker.").is_empty());
    }

    #[test]
    fn unknown_strings_are_preserved() {
        assert_eq!(Domain::from("Fury"), Domain::Fury);
        assert_eq!(Domain::from("Void"), Domain::Other("Void".into()));
        assert_eq!(Domain::from("Void").as_str(), "Void");
    }

    #[test]
    fn deserializes_a_card() {
        let json = r#"{
            "id": "ogn-001-298", "gallery_id": "ogn-001-298",
            "public_code": "OGN-001/298", "collector_number": 1,
            "name": "Blazing Scorcher", "subtitle": null,
            "display_name": "Blazing Scorcher",
            "set": {"id": "OGN", "name": "Origins"},
            "type": "Unit", "supertype": null, "rarity": "Common",
            "domains": ["Fury"],
            "attributes": {"energy": 5, "power": null, "might": 0},
            "text": {"plain": "[Accelerate]", "rich": "<p>[Accelerate]</p>"},
            "tags": ["Dragon"],
            "printing": {"alternate_art": false, "signature": false, "overnumbered": false},
            "image": {"url": "https://example.invalid/x.png", "width": 744, "height": 1039,
                      "alt": "Riftbound Unit: Blazing Scorcher.", "artists": ["Someone"]},
            "orientation": "portrait"
        }"#;
        let card: Card = serde_json::from_str(json).unwrap();
        assert_eq!(card.types, vec![CardType::Unit]);
        assert_eq!(card.domains, vec![Domain::Fury]);
        assert_eq!(card.energy, Some(5));
        assert_eq!(card.power, None);
        assert_eq!(card.might, Some(0));
        assert_eq!(card.text, "[Accelerate]");
        assert!(card.printing.is_standard());
        assert_eq!(card.orientation, Some(Orientation::Portrait));
    }
}
