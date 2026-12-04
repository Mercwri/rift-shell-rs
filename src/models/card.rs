//! Card and catalog types for the `riftbound-card-data` snapshot
//! (`data/riftbound-card-data/data/cards.json`, schema version 1).
//!
//! Each [`Card`] is one *printing*: alternate-art, signature and overnumbered
//! versions of the same card are separate records with distinct `id`s. Match
//! printings by `id` or `public_code`, never by name.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// Default location of the card snapshot, relative to the repository root.
pub const CARDS_PATH: &str = "data/riftbound-card-data/data/cards.json";

/// The snapshot schema version this model understands.
pub const SCHEMA_VERSION: u32 = 1;

/// Declares a string-backed enum: known values get their own variant, and
/// anything else found in the data is preserved verbatim in `Other`.
macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $s:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
        #[serde(from = "String")]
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
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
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
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct SetRef {
    pub id: String,
    pub name: String,
}

/// Which special printing a record is. The flags are independent and can
/// overlap (e.g. a signature printing that is also overnumbered).
///
/// `signature` here is the signature *printing* (artist-signed `*` codes),
/// unrelated to [`Supertype::Signature`] cards.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Image {
    /// Exact CDN URL from Riot. Don't rebuild it from other fields.
    pub url: String,
    pub width: u32,
    pub height: u32,
    /// Accessible description, e.g. "Riftbound Unit: Blazing Scorcher. …"
    pub alt: String,
    #[serde(default)]
    pub artists: Vec<String>,
}

/// One printing of a card.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "RawCard")]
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

    // Text
    /// Plain rules text, with icon codes like `:rb_energy_2:` and keywords
    /// like `[Accelerate]` left in.
    pub text: String,
    /// Upstream HTML rules text. Not sanitized.
    pub rich_text: String,
    pub tags: Vec<String>,

    pub printing: Printing,
    pub image: Image,
    pub orientation: Option<Orientation>,

    /// The champion this card belongs to, e.g. "Kai'Sa": a champion unit's
    /// own name, or the champion tag of a legend or signature card. Filled in
    /// by [`link_champions`]; `None` for every other card.
    pub champion: Option<String>,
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

/// The card exactly as it appears in the JSON.
#[derive(Debug, Deserialize)]
struct RawCard {
    id: String,
    gallery_id: String,
    public_code: Option<String>,
    collector_number: u32,
    name: String,
    subtitle: Option<String>,
    display_name: String,
    set: SetRef,
    #[serde(rename = "type")]
    card_type: Option<CardType>,
    supertype: Option<Supertype>,
    rarity: Rarity,
    #[serde(default)]
    domains: Vec<Domain>,
    attributes: RawAttributes,
    text: RawText,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    printing: Printing,
    image: Image,
    orientation: Option<Orientation>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawAttributes {
    energy: Option<u8>,
    power: Option<u8>,
    might: Option<u8>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawText {
    plain: Option<String>,
    rich: Option<String>,
}

impl From<RawCard> for Card {
    fn from(raw: RawCard) -> Self {
        let types = card_types(raw.card_type.as_ref(), &raw.image.alt);
        Card {
            // Every record has a code today. Fall back to the ID so the field
            // stays usable as a unique key if that ever changes.
            public_code: raw.public_code.unwrap_or_else(|| raw.id.clone()),
            id: raw.id,
            gallery_id: raw.gallery_id,
            collector_number: raw.collector_number,
            name: raw.name,
            subtitle: raw.subtitle,
            display_name: raw.display_name,
            set: raw.set,
            types,
            supertype: raw.supertype,
            rarity: raw.rarity,
            domains: raw.domains,
            energy: raw.attributes.energy,
            power: raw.attributes.power,
            might: raw.attributes.might,
            text: raw.text.plain.unwrap_or_default(),
            rich_text: raw.text.rich.unwrap_or_default(),
            tags: raw.tags,
            printing: raw.printing,
            image: raw.image,
            orientation: raw.orientation,
            champion: None,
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

/// The whole snapshot file.
#[derive(Debug, Clone, Deserialize)]
pub struct Catalog {
    pub schema_version: u32,
    /// e.g. "en_US"
    pub locale: String,
    /// ISO 8601 timestamp of the upstream fetch.
    pub fetched_at: String,
    pub total: u32,
    pub sets: Vec<SetInfo>,
    pub cards: Vec<Card>,
}

impl Catalog {
    pub fn from_slice(data: &[u8]) -> Result<Catalog> {
        let mut catalog: Catalog = serde_json::from_slice(data).context("decode card catalog")?;
        if catalog.schema_version != SCHEMA_VERSION {
            bail!(
                "unsupported card data schema version {} (expected {SCHEMA_VERSION})",
                catalog.schema_version
            );
        }
        link_champions(&mut catalog.cards);
        Ok(catalog)
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Catalog> {
        let path = path.as_ref();
        let data = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
        Self::from_slice(&data).with_context(|| format!("load {}", path.display()))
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
