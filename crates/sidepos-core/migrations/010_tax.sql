-- TVA. Shop prices are tax-INCLUSIVE; tax is extracted per line from the amount actually charged.
-- products.tax_rate_bp: NULL = use the shop default. Rates are in basis points (1900 = 19%).
-- sale_items.tax_rate_bp: the rate applied at the time of sale (0 = untaxed / before TVA was enabled).
ALTER TABLE products ADD COLUMN tax_rate_bp INTEGER CHECK (tax_rate_bp IS NULL OR (tax_rate_bp BETWEEN 0 AND 10000));
ALTER TABLE sale_items ADD COLUMN tax_rate_bp INTEGER NOT NULL DEFAULT 0 CHECK (tax_rate_bp BETWEEN 0 AND 10000);
INSERT OR IGNORE INTO settings (key, value) VALUES ('tax_enabled', '0');
INSERT OR IGNORE INTO settings (key, value) VALUES ('tax_default_bp', '1900');
