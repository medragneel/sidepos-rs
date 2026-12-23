CREATE TABLE shifts (
    id            INTEGER PRIMARY KEY,
    opened_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    closed_at     TEXT,
    opening_cash  INTEGER NOT NULL CHECK (opening_cash >= 0),
    expected_cash INTEGER,
    counted_cash  INTEGER,
    status        TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open','closed'))
);
-- At most one open shift at any time.
CREATE UNIQUE INDEX idx_one_open_shift ON shifts(status) WHERE status = 'open';

ALTER TABLE sales ADD COLUMN shift_id INTEGER REFERENCES shifts(id);

CREATE TABLE refunds (
    id          INTEGER PRIMARY KEY,
    sale_id     INTEGER NOT NULL UNIQUE REFERENCES sales(id),
    shift_id    INTEGER REFERENCES shifts(id),
    cash_amount INTEGER NOT NULL CHECK (cash_amount >= 0),
    card_amount INTEGER NOT NULL CHECK (card_amount >= 0),
    reason      TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
