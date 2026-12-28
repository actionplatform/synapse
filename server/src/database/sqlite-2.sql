ALTER TABLE clusters ADD COLUMN email TEXT;
ALTER TABLE clusters ADD COLUMN password TEXT;
ALTER TABLE clusters ADD COLUMN join_token TEXT;

CREATE UNIQUE INDEX clusters_email ON clusters (email);

CREATE TABLE sessions (
    id TEXT PRIMARY KEY,
    cluster_id TEXT NOT NULL REFERENCES clusters (id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL
) STRICT;

PRAGMA user_version = 2;
