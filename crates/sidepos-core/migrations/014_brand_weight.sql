-- Optional descriptive fields shown on price labels and usable as a filter.
ALTER TABLE products ADD COLUMN brand TEXT NOT NULL DEFAULT '';
ALTER TABLE products ADD COLUMN weight TEXT NOT NULL DEFAULT '';
CREATE INDEX idx_products_brand ON products(brand) WHERE brand <> '';
