CREATE INDEX sessions_expires ON sessions (expires_at);
CREATE INDEX sessions_cluster ON sessions (cluster_id);
CREATE INDEX nodes_seen ON nodes (seen_at);

PRAGMA user_version = 7;
