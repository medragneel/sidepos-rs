-- Customers and credit ("dette").
-- A customer's debt is the SUM of their ledger entries: positive = owes more, negative = owes less.
-- The ledger is append-only (like the audit log); mistakes are corrected with a new adjustment entry.
CREATE TABLE customers (
    id           INTEGER PRIMARY KEY,
    name         TEXT NOT NULL,
    phone        TEXT NOT NULL DEFAULT '',
    note         TEXT NOT NULL DEFAULT '',
    credit_limit INTEGER CHECK (credit_limit IS NULL OR credit_limit >= 0),  -- NULL = no limit
    active       INTEGER NOT NULL DEFAULT 1,
    created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX idx_customers_name ON customers(name);

-- The part of a sale that was put on the customer's account (0 for ordinary sales).
ALTER TABLE sales ADD COLUMN customer_id INTEGER REFERENCES customers(id);
ALTER TABLE sales ADD COLUMN credit INTEGER NOT NULL DEFAULT 0 CHECK (credit >= 0);
CREATE INDEX idx_sales_customer ON sales(customer_id);

-- How much of a refund cancelled debt instead of giving money back.
ALTER TABLE refunds ADD COLUMN credit_amount INTEGER NOT NULL DEFAULT 0 CHECK (credit_amount >= 0);

CREATE TABLE customer_ledger (
    id          INTEGER PRIMARY KEY,
    customer_id INTEGER NOT NULL REFERENCES customers(id),
    kind        TEXT NOT NULL CHECK (kind IN ('sale','payment','refund','adjustment')),
    amount      INTEGER NOT NULL CHECK (amount <> 0),
    method      TEXT CHECK (method IS NULL OR method IN ('cash','card')),   -- payments only
    sale_id     INTEGER REFERENCES sales(id),
    refund_id   INTEGER REFERENCES refunds(id),
    shift_id    INTEGER REFERENCES shifts(id),
    note        TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    user_id     INTEGER REFERENCES users(id)
);
CREATE INDEX idx_ledger_customer ON customer_ledger(customer_id);
CREATE TRIGGER ledger_actor AFTER INSERT ON customer_ledger BEGIN
    UPDATE customer_ledger SET user_id = (SELECT user_id FROM session_actor) WHERE id = NEW.id;
END;
CREATE TRIGGER customer_ledger_no_delete BEFORE DELETE ON customer_ledger BEGIN
    SELECT RAISE(ABORT, 'customer ledger entries cannot be deleted');
END;
-- The actor trigger above is the only UPDATE the ledger ever sees, and it runs right after the
-- insert; any other update is refused.
CREATE TRIGGER customer_ledger_no_update BEFORE UPDATE ON customer_ledger
WHEN NOT (OLD.user_id IS NULL AND NEW.id = OLD.id AND NEW.amount = OLD.amount AND NEW.kind = OLD.kind
          AND NEW.customer_id = OLD.customer_id AND NEW.created_at = OLD.created_at)
BEGIN
    SELECT RAISE(ABORT, 'customer ledger entries cannot be edited');
END;
