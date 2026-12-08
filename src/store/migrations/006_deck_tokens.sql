-- Migration 006: tokens kept with a deck.

-- Entries gain a 'token' board for the tokens a deck's cards make. SQLite
-- can't change a CHECK constraint, so the table is recreated.
CREATE TABLE deck_entries_new (
    deck_id    TEXT NOT NULL REFERENCES decks(id) ON DELETE CASCADE,
    card_code  TEXT NOT NULL REFERENCES cards(card_code),
    board      TEXT NOT NULL DEFAULT 'main' CHECK (board IN ('main', 'side', 'token')),
    quantity   INTEGER NOT NULL DEFAULT 1 CHECK (quantity BETWEEN 1 AND 12),
    sort_order INTEGER NOT NULL DEFAULT 0,  -- player-defined order
    PRIMARY KEY (deck_id, board, card_code)
);

INSERT INTO deck_entries_new (deck_id, card_code, board, quantity, sort_order)
    SELECT deck_id, card_code, board, quantity, sort_order FROM deck_entries;

DROP TABLE deck_entries;

ALTER TABLE deck_entries_new RENAME TO deck_entries;

CREATE INDEX IF NOT EXISTS idx_deck_entries_deck ON deck_entries(deck_id);
