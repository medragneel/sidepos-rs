-- Partial refunds: a sale may now have several refunds, each covering some of its lines.
-- SQLite cannot drop the old UNIQUE(sale_id), so rebuild the table (keeping ids and the actor stamp).
CREATE TABLE refunds_new (
    id          INTEGER PRIMARY KEY,
    sale_id     INTEGER NOT NULL REFERENCES sales(id),
    shift_id    INTEGER REFERENCES shifts(id),
    cash_amount INTEGER NOT NULL CHECK (cash_amount >= 0),
    card_amount INTEGER NOT NULL CHECK (card_amount >= 0),
    reason      TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    user_id     INTEGER REFERENCES users(id)
);
INSERT INTO refunds_new (id, sale_id, shift_id, cash_amount, card_amount, reason, created_at, user_id)
    SELECT id, sale_id, shift_id, cash_amount, card_amount, reason, created_at, user_id FROM refunds;
DROP TABLE refunds;
ALTER TABLE refunds_new RENAME TO refunds;
CREATE INDEX idx_refunds_sale ON refunds(sale_id);
CREATE TRIGGER refunds_actor AFTER INSERT ON refunds BEGIN
    UPDATE refunds SET user_id = (SELECT user_id FROM session_actor) WHERE id = NEW.id;
END;

-- What was given back, per sale line. `cost` is unit_cost * qty so reports can reverse profit exactly.
CREATE TABLE refund_items (
    id           INTEGER PRIMARY KEY,
    refund_id    INTEGER NOT NULL REFERENCES refunds(id),
    sale_item_id INTEGER NOT NULL REFERENCES sale_items(id),
    qty          INTEGER NOT NULL CHECK (qty > 0),
    amount       INTEGER NOT NULL CHECK (amount >= 0),
    cost         INTEGER NOT NULL CHECK (cost >= 0)
);
CREATE INDEX idx_refund_items_item ON refund_items(sale_item_id);
CREATE INDEX idx_refund_items_refund ON refund_items(refund_id);
