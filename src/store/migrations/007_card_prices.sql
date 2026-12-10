-- Migration 007: card prices, one per printing per day, so they can be
-- followed over time.

CREATE TABLE IF NOT EXISTS card_prices (
    card_code  TEXT NOT NULL REFERENCES cards(card_code),
    date       TEXT NOT NULL,                 -- YYYY-MM-DD (UTC) it was fetched
    cents      INTEGER NOT NULL CHECK (cents >= 0),  -- TCGplayer market price
    foil       INTEGER NOT NULL DEFAULT 0,    -- only a foil price was listed
    product_id INTEGER NOT NULL,              -- TCGplayer product
    PRIMARY KEY (card_code, date)
);

CREATE INDEX IF NOT EXISTS idx_card_prices_date ON card_prices(date);
