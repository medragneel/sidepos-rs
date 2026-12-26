-- Suppliers and purchasing. Receiving a purchase order adds the goods to stock; what the shop owes a
-- supplier is the SUM of an append-only ledger (positive = we owe more), like customer debts.
CREATE TABLE suppliers (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL,
    name_key   TEXT NOT NULL UNIQUE,            -- lower-cased name: no two suppliers with the same name
    phone      TEXT NOT NULL DEFAULT '',
    note       TEXT NOT NULL DEFAULT '',
    active     INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE purchase_orders (
    id          INTEGER PRIMARY KEY,
    number      TEXT NOT NULL DEFAULT '',        -- PO-0001, filled in right after insert
    supplier_id INTEGER NOT NULL REFERENCES suppliers(id),
    status      TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','received','cancelled')),
    note        TEXT NOT NULL DEFAULT '',
    total       INTEGER NOT NULL DEFAULT 0 CHECK (total >= 0),   -- frozen when received
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    created_by  INTEGER REFERENCES users(id),
    received_at TEXT,
    received_by INTEGER REFERENCES users(id)
);
CREATE UNIQUE INDEX idx_po_number ON purchase_orders(number) WHERE number <> '';
CREATE INDEX idx_po_supplier ON purchase_orders(supplier_id);
CREATE TRIGGER po_number_actor AFTER INSERT ON purchase_orders BEGIN
    UPDATE purchase_orders
       SET number = printf('PO-%04d', NEW.id), created_by = (SELECT user_id FROM session_actor)
     WHERE id = NEW.id;
END;
-- Only a draft can change; received and cancelled orders are history.
CREATE TRIGGER po_frozen BEFORE UPDATE ON purchase_orders WHEN OLD.status <> 'draft' BEGIN
    SELECT RAISE(ABORT, 'a received or cancelled purchase cannot be changed');
END;
CREATE TRIGGER po_no_delete BEFORE DELETE ON purchase_orders BEGIN
    SELECT RAISE(ABORT, 'purchases cannot be deleted');
END;

CREATE TABLE purchase_lines (
    id         INTEGER PRIMARY KEY,
    order_id   INTEGER NOT NULL REFERENCES purchase_orders(id),
    product_id INTEGER NOT NULL REFERENCES products(id),
    qty        INTEGER NOT NULL CHECK (qty > 0),
    unit_cost  INTEGER NOT NULL CHECK (unit_cost >= 0),
    UNIQUE (order_id, product_id)
);
CREATE TRIGGER pl_frozen_ins BEFORE INSERT ON purchase_lines
WHEN (SELECT status FROM purchase_orders WHERE id = NEW.order_id) <> 'draft' BEGIN
    SELECT RAISE(ABORT, 'a received or cancelled purchase cannot be changed');
END;
CREATE TRIGGER pl_frozen_upd BEFORE UPDATE ON purchase_lines
WHEN (SELECT status FROM purchase_orders WHERE id = OLD.order_id) <> 'draft' BEGIN
    SELECT RAISE(ABORT, 'a received or cancelled purchase cannot be changed');
END;
CREATE TRIGGER pl_frozen_del BEFORE DELETE ON purchase_lines
WHEN (SELECT status FROM purchase_orders WHERE id = OLD.order_id) <> 'draft' BEGIN
    SELECT RAISE(ABORT, 'a received or cancelled purchase cannot be changed');
END;

-- Which purchase brought stock in.
ALTER TABLE stock_movements ADD COLUMN purchase_id INTEGER REFERENCES purchase_orders(id);

CREATE TABLE supplier_ledger (
    id          INTEGER PRIMARY KEY,
    supplier_id INTEGER NOT NULL REFERENCES suppliers(id),
    kind        TEXT NOT NULL CHECK (kind IN ('purchase','payment','adjustment')),
    amount      INTEGER NOT NULL CHECK (amount <> 0),   -- + we owe more, - we owe less
    method      TEXT CHECK (method IS NULL OR method IN ('cash','bank')),   -- payments only
    order_id    INTEGER REFERENCES purchase_orders(id),
    shift_id    INTEGER REFERENCES shifts(id),          -- set for payments made while a shift is open
    note        TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    user_id     INTEGER REFERENCES users(id)
);
CREATE INDEX idx_supplier_ledger ON supplier_ledger(supplier_id);
CREATE TRIGGER supplier_ledger_actor AFTER INSERT ON supplier_ledger BEGIN
    UPDATE supplier_ledger SET user_id = (SELECT user_id FROM session_actor) WHERE id = NEW.id;
END;
CREATE TRIGGER supplier_ledger_no_delete BEFORE DELETE ON supplier_ledger BEGIN
    SELECT RAISE(ABORT, 'supplier ledger entries cannot be deleted');
END;
CREATE TRIGGER supplier_ledger_no_update BEFORE UPDATE ON supplier_ledger
WHEN NOT (OLD.user_id IS NULL AND NEW.id = OLD.id AND NEW.amount = OLD.amount AND NEW.kind = OLD.kind
          AND NEW.supplier_id = OLD.supplier_id AND NEW.created_at = OLD.created_at)
BEGIN
    SELECT RAISE(ABORT, 'supplier ledger entries cannot be edited');
END;
