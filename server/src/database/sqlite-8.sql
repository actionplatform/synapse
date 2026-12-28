ALTER TABLE tasks ADD COLUMN lease TEXT;

PRAGMA user_version = 8;
