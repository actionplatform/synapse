CREATE TABLE IF NOT EXISTS synapse_server (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    generation BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS clusters (
    id TEXT PRIMARY KEY,
    next_task BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE clusters ADD COLUMN IF NOT EXISTS email TEXT;
ALTER TABLE clusters ADD COLUMN IF NOT EXISTS password TEXT;
ALTER TABLE clusters ADD COLUMN IF NOT EXISTS join_token TEXT;

CREATE UNIQUE INDEX IF NOT EXISTS clusters_email ON clusters (email);

CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    cluster_id TEXT NOT NULL REFERENCES clusters (id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS nodes (
    cluster_id TEXT NOT NULL REFERENCES clusters (id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    revoked BOOLEAN NOT NULL,
    seen_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (cluster_id, key)
);

ALTER TABLE nodes ADD COLUMN IF NOT EXISTS drained BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE nodes ADD COLUMN IF NOT EXISTS limits TEXT;

CREATE TABLE IF NOT EXISTS modules (
    cluster_id TEXT NOT NULL REFERENCES clusters (id) ON DELETE CASCADE,
    sha TEXT NOT NULL,
    used_at TIMESTAMPTZ NOT NULL,
    data BYTEA NOT NULL,
    PRIMARY KEY (cluster_id, sha)
);

CREATE TABLE IF NOT EXISTS jobs (
    cluster_id TEXT NOT NULL REFERENCES clusters (id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (cluster_id, id)
);

CREATE TABLE IF NOT EXISTS tasks (
    cluster_id TEXT NOT NULL,
    id BIGINT NOT NULL,
    job_id TEXT NOT NULL,
    spec JSON NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('staging', 'pending', 'running', 'done', 'failed')),
    attempts INTEGER NOT NULL DEFAULT 0,
    node TEXT,
    elapsed_ms BIGINT,
    outcome TEXT,
    changed_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (cluster_id, id),
    FOREIGN KEY (cluster_id, job_id) REFERENCES jobs (cluster_id, id) ON DELETE CASCADE
);

ALTER TABLE tasks ADD COLUMN IF NOT EXISTS max_attempts INTEGER NOT NULL DEFAULT 3;
ALTER TABLE tasks ADD COLUMN IF NOT EXISTS retry_at TIMESTAMPTZ;
ALTER TABLE tasks ADD COLUMN IF NOT EXISTS quarantined BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE tasks ADD COLUMN IF NOT EXISTS votes TEXT NOT NULL DEFAULT '[]';
ALTER TABLE tasks ADD COLUMN IF NOT EXISTS started_at TIMESTAMPTZ;
ALTER TABLE tasks ADD COLUMN IF NOT EXISTS events TEXT NOT NULL DEFAULT '[]';
ALTER TABLE tasks ADD COLUMN IF NOT EXISTS losses INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS tasks_job ON tasks (cluster_id, job_id);

CREATE TABLE IF NOT EXISTS applications (
    cluster_id TEXT NOT NULL REFERENCES clusters (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    digest TEXT NOT NULL UNIQUE,
    rules TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    day BIGINT NOT NULL,
    spent_ms BIGINT NOT NULL,
    PRIMARY KEY (cluster_id, name)
);

CREATE TABLE IF NOT EXISTS workflows (
    cluster_id TEXT NOT NULL REFERENCES clusters (id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    spec JSON NOT NULL,
    progress JSON NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    changed_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (cluster_id, id)
);

CREATE TABLE IF NOT EXISTS blobs (
    cluster_id TEXT NOT NULL,
    task_id BIGINT NOT NULL,
    direction TEXT NOT NULL CHECK (direction IN ('in', 'out')),
    name TEXT NOT NULL,
    data BYTEA NOT NULL,
    PRIMARY KEY (cluster_id, task_id, direction, name),
    FOREIGN KEY (cluster_id, task_id) REFERENCES tasks (cluster_id, id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS trust (
    cluster_id TEXT NOT NULL,
    node TEXT NOT NULL,
    module TEXT NOT NULL,
    valid BIGINT NOT NULL,
    invalid BIGINT NOT NULL,
    PRIMARY KEY (cluster_id, node, module),
    FOREIGN KEY (cluster_id, module) REFERENCES modules (cluster_id, sha) ON DELETE CASCADE
);

ALTER TABLE nodes ADD COLUMN IF NOT EXISTS installs TEXT;
ALTER TABLE tasks ADD COLUMN IF NOT EXISTS lease TEXT;

CREATE TABLE IF NOT EXISTS task_events (
    cluster_id TEXT NOT NULL,
    task_id BIGINT NOT NULL,
    number BIGINT NOT NULL,
    event TEXT NOT NULL,
    PRIMARY KEY (cluster_id, task_id, number),
    FOREIGN KEY (cluster_id, task_id) REFERENCES tasks (cluster_id, id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS sessions_expires ON sessions (expires_at);
CREATE INDEX IF NOT EXISTS sessions_cluster ON sessions (cluster_id);
CREATE INDEX IF NOT EXISTS nodes_seen ON nodes (seen_at);
CREATE INDEX IF NOT EXISTS trust_module ON trust (cluster_id, module);
