use super::{Card, CardType, Domain, Rarity};

/// Criteria for querying cards from the store. Empty/`None` values mean "no
/// filter" for that field — all filters are optional and combine with AND.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CardFilter {
    /// Text search against card name (case-insensitive substring).
    pub name: String,

    // Enum filters — empty means "any".
    pub types: Vec<CardType>,
    pub rarities: Vec<Rarity>,
    /// Cards with any of these domains.
    pub domains: Vec<Domain>,

    /// Cards playable under this domain identity: every domain the card has
    /// is one of these or Colorless. Empty means "any".
    pub identity: Vec<Domain>,

    /// A tag (region, trait or champion name) — empty means "any".
    pub tag: String,

    /// Set filter — empty means "any" (all sets included).
    pub set_codes: Vec<String>,

    // Stat range filters — None means "no bound".
    pub min_energy: Option<i32>,
    pub max_energy: Option<i32>,
    pub min_power: Option<i32>,
    pub max_power: Option<i32>,
    pub min_might: Option<i32>,
    pub max_might: Option<i32>,
    /// Latest price bounds, in cents; a bound leaves out unpriced cards.
    pub min_price: Option<i64>,
    pub max_price: Option<i64>,

    /// Cards that belong to this champion: its legends, champion units and
    /// signature cards. Empty means "any".
    pub champion: String,

    /// Only cards in the collection: any printing of the name, or with
    /// every printing listed, that printing itself.
    pub owned: bool,

    /// Exclude tokens from results.
    pub exclude_tokens: bool,

    /// Include alternate-art, signature and overnumbered printings. Off, only
    /// standard printings are listed.
    pub all_printings: bool,

    /// Overrides the auto-generated status-bar summary for this filter.
    pub description: String,
}

impl CardFilter {
    pub fn has_any(&self) -> bool {
        !self.name.is_empty()
            || !self.types.is_empty()
            || !self.domains.is_empty()
            || !self.identity.is_empty()
            || !self.rarities.is_empty()
            || !self.champion.is_empty()
            || !self.set_codes.is_empty()
            || !self.tag.is_empty()
            || self.all_printings
            || self.owned
    }

    /// Whether `card` passes the filter picker's criteria (domains, types,
    /// rarities and sets), as the store's query applies them. For lists
    /// filtered in memory.
    pub fn picks(&self, card: &Card) -> bool {
        (self.domains.is_empty() || card.domains.iter().any(|d| self.domains.contains(d)))
            && (self.types.is_empty() || self.types.iter().any(|t| card.has_type(t)))
            && (self.rarities.is_empty() || self.rarities.contains(&card.rarity))
            && (self.set_codes.is_empty() || self.set_codes.contains(&card.set.id))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortField {
    Name,
    Energy,
    Power,
    Might,
    #[default]
    Code,
    Rarity,
    /// The latest price.
    Price,
    /// The change since the previous price, as a share of it.
    Change,
    /// Copies of the printing owned.
    Owned,
}

impl SortField {
    /// Every field with its `:sort` name, the default first.
    pub const ALL: &[(SortField, &str)] = &[
        (SortField::Code, "code"),
        (SortField::Name, "name"),
        (SortField::Energy, "energy"),
        (SortField::Power, "power"),
        (SortField::Might, "might"),
        (SortField::Rarity, "rarity"),
        (SortField::Price, "price"),
        (SortField::Change, "change"),
        (SortField::Owned, "owned"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(f, _)| *f == self)
            .map_or("code", |(_, n)| n)
    }

    /// The order a field sorts in when none is given: prices, changes and
    /// copies owned biggest first, everything else up.
    pub fn default_order(self) -> SortOrder {
        match self {
            SortField::Price | SortField::Change | SortField::Owned => SortOrder::Desc,
            _ => SortOrder::Asc,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortOrder {
    #[default]
    Asc,
    Desc,
}

/// A filter plus sort and pagination options.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CardQuery {
    pub filter: CardFilter,
    pub sort_by: SortField,
    pub order: SortOrder,
    /// 0 = no limit
    pub limit: i64,
    pub offset: i64,
}
