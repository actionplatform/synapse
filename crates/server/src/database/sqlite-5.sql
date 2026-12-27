CREATE TABLE applications (
    cluster_id TEXT NOT NULL REFERENCES clusters (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    digest TEXT NOT NULL UNIQUE,
    rules TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    day INTEGER NOT NULL,
    spent_ms INTEGER NOT NULL,
    PRIMARY KEY (cluster_id, name)
) STRICT;

PRAGMA user_version = 5;
