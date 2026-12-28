CREATE TABLE clusters (
    id TEXT PRIMARY KEY,
    next_task INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE nodes (
    cluster_id TEXT NOT NULL REFERENCES clusters (id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    revoked INTEGER NOT NULL,
    drained INTEGER NOT NULL DEFAULT 0,
    seen_at INTEGER NOT NULL,
    PRIMARY KEY (cluster_id, key)
) STRICT;

CREATE TABLE modules (
    cluster_id TEXT NOT NULL REFERENCES clusters (id) ON DELETE CASCADE,
    sha TEXT NOT NULL,
    used_at INTEGER NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (cluster_id, sha)
) STRICT;

CREATE TABLE jobs (
    cluster_id TEXT NOT NULL REFERENCES clusters (id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (cluster_id, id)
) STRICT;

CREATE TABLE tasks (
    cluster_id TEXT NOT NULL,
    id INTEGER NOT NULL,
    job_id TEXT NOT NULL,
    spec TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('staging', 'pending', 'running', 'done', 'failed')),
    attempts INTEGER NOT NULL DEFAULT 0,
    node TEXT,
    elapsed_ms INTEGER,
    outcome TEXT,
    changed_at INTEGER NOT NULL,
    max_attempts INTEGER NOT NULL,
    retry_at INTEGER,
    quarantined INTEGER NOT NULL DEFAULT 0,
    votes TEXT NOT NULL DEFAULT '[]',
    started_at INTEGER,
    events TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY (cluster_id, id),
    FOREIGN KEY (cluster_id, job_id) REFERENCES jobs (cluster_id, id) ON DELETE CASCADE
) STRICT;

CREATE INDEX tasks_job ON tasks (cluster_id, job_id);

CREATE TABLE workflows (
    cluster_id TEXT NOT NULL REFERENCES clusters (id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    spec TEXT NOT NULL,
    progress TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    changed_at INTEGER NOT NULL,
    PRIMARY KEY (cluster_id, id)
) STRICT;

CREATE TABLE blobs (
    cluster_id TEXT NOT NULL,
    task_id INTEGER NOT NULL,
    direction TEXT NOT NULL CHECK (direction IN ('in', 'out')),
    name TEXT NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (cluster_id, task_id, direction, name),
    FOREIGN KEY (cluster_id, task_id) REFERENCES tasks (cluster_id, id) ON DELETE CASCADE
) STRICT;

CREATE TABLE trust (
    cluster_id TEXT NOT NULL,
    node TEXT NOT NULL,
    module TEXT NOT NULL,
    valid INTEGER NOT NULL,
    invalid INTEGER NOT NULL,
    PRIMARY KEY (cluster_id, node, module),
    FOREIGN KEY (cluster_id, module) REFERENCES modules (cluster_id, sha) ON DELETE CASCADE
) STRICT;

CREATE INDEX trust_module ON trust (cluster_id, module);

PRAGMA user_version = 1;
