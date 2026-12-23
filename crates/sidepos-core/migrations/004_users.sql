CREATE TABLE users (
    id              INTEGER PRIMARY KEY,
    name            TEXT NOT NULL UNIQUE COLLATE NOCASE,
    pin_hash        TEXT NOT NULL,
    role            TEXT NOT NULL CHECK (role IN ('owner','manager','cashier')),
    active          INTEGER NOT NULL DEFAULT 1,
    failed_attempts INTEGER NOT NULL DEFAULT 0,
    locked_until    TEXT,
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

-- Single-row table holding who is currently logged in on this (single) connection.
-- Triggers below stamp the actor onto financial/audit rows without touching call sites.
CREATE TABLE session_actor (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    user_id INTEGER REFERENCES users(id)
);
INSERT INTO session_actor (id, user_id) VALUES (1, NULL);

ALTER TABLE sales     ADD COLUMN user_id  INTEGER REFERENCES users(id);
ALTER TABLE refunds   ADD COLUMN user_id  INTEGER REFERENCES users(id);
ALTER TABLE audit_log ADD COLUMN actor_id INTEGER REFERENCES users(id);

CREATE TRIGGER sales_actor AFTER INSERT ON sales BEGIN
    UPDATE sales SET user_id = (SELECT user_id FROM session_actor) WHERE id = NEW.id;
END;
CREATE TRIGGER refunds_actor AFTER INSERT ON refunds BEGIN
    UPDATE refunds SET user_id = (SELECT user_id FROM session_actor) WHERE id = NEW.id;
END;
CREATE TRIGGER audit_actor AFTER INSERT ON audit_log BEGIN
    UPDATE audit_log SET actor_id = (SELECT user_id FROM session_actor) WHERE id = NEW.id;
END;
