CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
INSERT INTO settings (key, value) VALUES
    ('shop_name', 'My Shop'),
    ('receipt_footer', 'Thank you!');
