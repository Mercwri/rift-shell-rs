-- Migration 003: what equipment gives the unit it's attached to.

ALTER TABLE cards ADD COLUMN might_bonus INTEGER;  -- NULL when the card has none
ALTER TABLE cards ADD COLUMN effect      TEXT NOT NULL DEFAULT '';
ALTER TABLE cards ADD COLUMN rich_effect TEXT NOT NULL DEFAULT '';
