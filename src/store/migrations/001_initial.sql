-- Migration 001: initial schema
-- Applied by Store::migrate() on startup.

CREATE TABLE IF NOT EXISTS card_sets (
    code                 TEXT PRIMARY KEY,  -- "OGN"
    name                 TEXT NOT NULL,     -- "Origins"
    collector_number_max INTEGER,           -- from Riot; not a printing count
    sort_order           INTEGER NOT NULL DEFAULT 0
);

-- One row per printing: alternate-art, signature and overnumbered printings
-- are separate rows.
CREATE TABLE IF NOT EXISTS cards (
    -- Identity
    card_code        TEXT PRIMARY KEY,      -- printed code, "OGN-001/298"
    id               TEXT NOT NULL UNIQUE,  -- normalized gallery ID, "ogn-001-298"
    gallery_id       TEXT NOT NULL,
    collector_number INTEGER NOT NULL,
    set_code         TEXT NOT NULL REFERENCES card_sets(code),
    name             TEXT NOT NULL,
    subtitle         TEXT,
    display_name     TEXT NOT NULL,         -- name and subtitle

    -- Classification
    supertype        TEXT,                  -- Champion | Signature | Basic | Token
    rarity           TEXT NOT NULL,         -- Common | Uncommon | Rare | Epic | Showcase
    champion         TEXT,                  -- the champion a card belongs to, e.g. "Kai'Sa"

    -- Stats (NULL when not applicable; 0 is a real value)
    energy           INTEGER,
    power            INTEGER,
    might            INTEGER,

    -- Text
    text             TEXT NOT NULL DEFAULT '',
    rich_text        TEXT NOT NULL DEFAULT '',

    -- Printing
    alternate_art    INTEGER NOT NULL DEFAULT 0,
    signature_print  INTEGER NOT NULL DEFAULT 0,
    overnumbered     INTEGER NOT NULL DEFAULT 0,
    orientation      TEXT,

    -- Image
    image_url        TEXT NOT NULL DEFAULT '',
    image_width      INTEGER NOT NULL DEFAULT 0,
    image_height     INTEGER NOT NULL DEFAULT 0,
    image_alt        TEXT NOT NULL DEFAULT ''
);

-- Card types: usually one per card, sometimes two ("Unit, Gear").
CREATE TABLE IF NOT EXISTS card_types (
    card_code  TEXT NOT NULL REFERENCES cards(card_code) ON DELETE CASCADE,
    type       TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (card_code, type)
);

CREATE TABLE IF NOT EXISTS card_domains (
    card_code  TEXT NOT NULL REFERENCES cards(card_code) ON DELETE CASCADE,
    domain     TEXT NOT NULL,  -- Fury | Calm | Mind | Body | Chaos | Order | Colorless
    sort_order INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (card_code, domain)
);

-- Regions, traits and champion names.
CREATE TABLE IF NOT EXISTS card_tags (
    card_code  TEXT NOT NULL REFERENCES cards(card_code) ON DELETE CASCADE,
    tag        TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (card_code, tag)
);

CREATE TABLE IF NOT EXISTS card_artists (
    card_code  TEXT NOT NULL REFERENCES cards(card_code) ON DELETE CASCADE,
    artist     TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (card_code, artist)
);

-- Decks
CREATE TABLE IF NOT EXISTS decks (
    id          TEXT PRIMARY KEY,  -- UUID generated on creation
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

-- Deck entries: one row per printing in a deck. Up to 12 copies, for runes.
CREATE TABLE IF NOT EXISTS deck_entries (
    deck_id    TEXT NOT NULL REFERENCES decks(id) ON DELETE CASCADE,
    card_code  TEXT NOT NULL REFERENCES cards(card_code),
    quantity   INTEGER NOT NULL DEFAULT 1 CHECK (quantity BETWEEN 1 AND 12),
    sort_order INTEGER NOT NULL DEFAULT 0,  -- player-defined order
    PRIMARY KEY (deck_id, card_code)
);

-- Lightweight key-value store for persisting UI state across restarts.
CREATE TABLE IF NOT EXISTS session (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL DEFAULT ''
);

CREATE INDEX IF NOT EXISTS idx_cards_set_code     ON cards(set_code);
CREATE INDEX IF NOT EXISTS idx_cards_rarity       ON cards(rarity);
CREATE INDEX IF NOT EXISTS idx_cards_energy       ON cards(energy);
CREATE INDEX IF NOT EXISTS idx_cards_champion     ON cards(champion);
CREATE INDEX IF NOT EXISTS idx_cards_display_name ON cards(display_name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_card_types_type     ON card_types(type);
CREATE INDEX IF NOT EXISTS idx_card_domains_domain ON card_domains(domain);
CREATE INDEX IF NOT EXISTS idx_card_tags_tag       ON card_tags(tag);
CREATE INDEX IF NOT EXISTS idx_deck_entries_deck   ON deck_entries(deck_id);
