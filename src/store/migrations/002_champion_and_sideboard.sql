-- Migration 002: the chosen champion and the sideboard.

-- The chosen champion's card code; '' when none is chosen.
ALTER TABLE decks ADD COLUMN champion TEXT NOT NULL DEFAULT '';

-- Entries gain a board: 'main' for the deck's entries, 'side' for the
-- sideboard. A card can be on both. SQLite can't change a primary key, so
-- the table is recreated.
CREATE TABLE deck_entries_new (
    deck_id    TEXT NOT NULL REFERENCES decks(id) ON DELETE CASCADE,
    card_code  TEXT NOT NULL REFERENCES cards(card_code),
    board      TEXT NOT NULL DEFAULT 'main' CHECK (board IN ('main', 'side')),
    quantity   INTEGER NOT NULL DEFAULT 1 CHECK (quantity BETWEEN 1 AND 12),
    sort_order INTEGER NOT NULL DEFAULT 0,  -- player-defined order
    PRIMARY KEY (deck_id, board, card_code)
);

INSERT INTO deck_entries_new (deck_id, card_code, board, quantity, sort_order)
    SELECT deck_id, card_code, 'main', quantity, sort_order FROM deck_entries;

DROP TABLE deck_entries;

ALTER TABLE deck_entries_new RENAME TO deck_entries;

CREATE INDEX IF NOT EXISTS idx_deck_entries_deck ON deck_entries(deck_id);
