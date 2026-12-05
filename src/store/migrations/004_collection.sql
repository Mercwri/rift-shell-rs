-- Migration 004: the card collection: how many of each printing are owned.

CREATE TABLE IF NOT EXISTS collection (
    card_code TEXT PRIMARY KEY REFERENCES cards(card_code),
    quantity  INTEGER NOT NULL CHECK (quantity > 0)
);
