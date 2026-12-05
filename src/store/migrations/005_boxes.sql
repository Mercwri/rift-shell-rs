-- Migration 005: storage boxes: where owned copies physically are.

CREATE TABLE IF NOT EXISTS boxes (
    id         TEXT PRIMARY KEY,           -- UUID generated on creation
    name       TEXT NOT NULL,
    deck_id    TEXT NOT NULL DEFAULT '',   -- the deck it holds; '' for none
    created_at TEXT NOT NULL
);

-- Copies of a printing in a box. Every box together holds no more copies
-- of a printing than the collection owns.
CREATE TABLE IF NOT EXISTS box_cards (
    box_id    TEXT NOT NULL REFERENCES boxes(id),
    card_code TEXT NOT NULL,
    quantity  INTEGER NOT NULL CHECK (quantity > 0),
    PRIMARY KEY (box_id, card_code)
);
