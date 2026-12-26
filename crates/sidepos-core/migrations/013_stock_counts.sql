-- Stock counts (inventaire). A count snapshots what the system expects for every active product;
-- people then type what they really counted. Applying it turns each difference into an
-- 'adjustment' stock movement, in one transaction. Applied and cancelled counts are history.
CREATE TABLE stock_counts (
    id         INTEGER PRIMARY KEY,
    number     TEXT NOT NULL DEFAULT '',          -- SC-0001, filled in right after insert
    status     TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','applied','cancelled')),
    note       TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    created_by INTEGER REFERENCES users(id),
    applied_at TEXT,
    applied_by INTEGER REFERENCES users(id)
);
CREATE UNIQUE INDEX idx_sc_number ON stock_counts(number) WHERE number <> '';
CREATE TRIGGER sc_number_actor AFTER INSERT ON stock_counts BEGIN
    UPDATE stock_counts
       SET number = printf('SC-%04d', NEW.id), created_by = (SELECT user_id FROM session_actor)
     WHERE id = NEW.id;
END;
CREATE TRIGGER sc_frozen BEFORE UPDATE ON stock_counts WHEN OLD.status <> 'draft' BEGIN
    SELECT RAISE(ABORT, 'an applied or cancelled stock count cannot be changed');
END;
CREATE TRIGGER sc_no_delete BEFORE DELETE ON stock_counts BEGIN
    SELECT RAISE(ABORT, 'stock counts cannot be deleted');
END;

CREATE TABLE stock_count_lines (
    id         INTEGER PRIMARY KEY,
    count_id   INTEGER NOT NULL REFERENCES stock_counts(id),
    product_id INTEGER NOT NULL REFERENCES products(id),
    expected   INTEGER NOT NULL,                  -- the system's stock when the count started
    cost       INTEGER NOT NULL DEFAULT 0,        -- the product's cost then, to value the differences
    counted    INTEGER CHECK (counted IS NULL OR counted >= 0),   -- NULL = not counted yet
    UNIQUE (count_id, product_id)
);
-- Only the counted quantity of a draft changes; nothing else about a line, and nothing once applied.
CREATE TRIGGER scl_frozen_ins BEFORE INSERT ON stock_count_lines
WHEN (SELECT status FROM stock_counts WHERE id = NEW.count_id) <> 'draft' BEGIN
    SELECT RAISE(ABORT, 'an applied or cancelled stock count cannot be changed');
END;
CREATE TRIGGER scl_frozen_upd BEFORE UPDATE ON stock_count_lines
WHEN (SELECT status FROM stock_counts WHERE id = OLD.count_id) <> 'draft' BEGIN
    SELECT RAISE(ABORT, 'an applied or cancelled stock count cannot be changed');
END;
CREATE TRIGGER scl_frozen_del BEFORE DELETE ON stock_count_lines BEGIN
    SELECT RAISE(ABORT, 'stock count lines cannot be deleted');
END;

ALTER TABLE stock_movements ADD COLUMN count_id INTEGER REFERENCES stock_counts(id);
