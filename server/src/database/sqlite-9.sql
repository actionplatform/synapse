CREATE TABLE task_events (
    cluster_id TEXT NOT NULL,
    task_id INTEGER NOT NULL,
    number INTEGER NOT NULL,
    event TEXT NOT NULL,
    PRIMARY KEY (cluster_id, task_id, number),
    FOREIGN KEY (cluster_id, task_id) REFERENCES tasks (cluster_id, id) ON DELETE CASCADE
) STRICT;

PRAGMA user_version = 9;
