CREATE TABLE IF NOT EXISTS synapse_schema (
    digest TEXT PRIMARY KEY
);

CREATE TABLE IF NOT EXISTS synapse_servers (
    id TEXT PRIMARY KEY,
    address TEXT NOT NULL,
    seen_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS synapse_parts (
    part INTEGER PRIMARY KEY,
    server TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS synapse_secret (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    secret TEXT NOT NULL
);
