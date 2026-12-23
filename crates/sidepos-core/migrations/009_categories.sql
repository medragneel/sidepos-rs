-- `name_key` is the lowercased name (Unicode-aware, computed by the app) so "Épicerie" and "épicerie"
-- are the same category; SQLite's NOCASE would only fold ASCII letters.
CREATE TABLE categories (
    id       INTEGER PRIMARY KEY,
    name     TEXT NOT NULL CHECK (length(trim(name)) > 0),
    name_key TEXT NOT NULL UNIQUE
);
ALTER TABLE products ADD COLUMN category_id INTEGER REFERENCES categories(id) ON DELETE SET NULL;
CREATE INDEX idx_products_category ON products(category_id);
