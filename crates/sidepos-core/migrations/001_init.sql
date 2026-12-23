CREATE TABLE products (
    id                  INTEGER PRIMARY KEY,
    sku                 TEXT NOT NULL UNIQUE,
    barcode             TEXT UNIQUE,
    name                TEXT NOT NULL,
    price               INTEGER NOT NULL CHECK (price >= 0),
    cost                INTEGER NOT NULL DEFAULT 0 CHECK (cost >= 0),
    stock               INTEGER NOT NULL DEFAULT 0,
    low_stock_threshold INTEGER NOT NULL DEFAULT 0,
    active              INTEGER NOT NULL DEFAULT 1,
    created_at          TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX idx_products_name ON products(name);

CREATE TABLE sales (
    id              INTEGER PRIMARY KEY,
    receipt_no      TEXT NOT NULL UNIQUE,
    idempotency_key TEXT NOT NULL UNIQUE,
    total           INTEGER NOT NULL CHECK (total >= 0),
    paid            INTEGER NOT NULL CHECK (paid >= 0),
    change_given    INTEGER NOT NULL CHECK (change_given >= 0),
    status          TEXT NOT NULL DEFAULT 'completed' CHECK (status IN ('completed','voided','refunded')),
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE sale_items (
    id         INTEGER PRIMARY KEY,
    sale_id    INTEGER NOT NULL REFERENCES sales(id),
    product_id INTEGER NOT NULL REFERENCES products(id),
    name       TEXT NOT NULL,          -- snapshot at time of sale
    unit_price INTEGER NOT NULL,       -- snapshot
    unit_cost  INTEGER NOT NULL,       -- snapshot, for profit reports
    qty        INTEGER NOT NULL CHECK (qty > 0),
    discount   INTEGER NOT NULL DEFAULT 0 CHECK (discount >= 0),
    line_total INTEGER NOT NULL
);
CREATE INDEX idx_sale_items_sale ON sale_items(sale_id);

CREATE TABLE payments (
    id      INTEGER PRIMARY KEY,
    sale_id INTEGER NOT NULL REFERENCES sales(id),
    method  TEXT NOT NULL CHECK (method IN ('cash','card')),
    amount  INTEGER NOT NULL CHECK (amount > 0)
);

CREATE TABLE stock_movements (
    id         INTEGER PRIMARY KEY,
    product_id INTEGER NOT NULL REFERENCES products(id),
    delta      INTEGER NOT NULL,
    reason     TEXT NOT NULL CHECK (reason IN ('initial','sale','refund','adjustment','purchase')),
    sale_id    INTEGER REFERENCES sales(id),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX idx_stock_movements_product ON stock_movements(product_id);

CREATE TABLE audit_log (
    id         INTEGER PRIMARY KEY,
    action     TEXT NOT NULL,
    detail     TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
