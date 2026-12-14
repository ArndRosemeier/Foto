//! The catalog: one SQLite file at `<library>/.foto/catalog.db`.
//!
//! `media.hash` is UNIQUE: the database itself refuses a second copy of any
//! photo, so a bug elsewhere can never store a duplicate silently.

use anyhow::Result;
use rusqlite::Connection;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS media (
    id            INTEGER PRIMARY KEY,
    hash          TEXT NOT NULL UNIQUE,
    quick         TEXT NOT NULL,
    size          INTEGER NOT NULL,
    rel_path      TEXT NOT NULL UNIQUE COLLATE NOCASE,
    original_name TEXT NOT NULL,
    kind          TEXT NOT NULL,
    taken_at      TEXT NOT NULL,
    camera        TEXT,
    source        TEXT NOT NULL,
    imported_at   TEXT NOT NULL,
    missing       INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS media_quick ON media(size, quick);
CREATE INDEX IF NOT EXISTS media_taken ON media(taken_at DESC);

CREATE TABLE IF NOT EXISTS uploads (
    id            TEXT PRIMARY KEY,
    client_key    TEXT NOT NULL UNIQUE,
    name          TEXT NOT NULL,
    size          INTEGER NOT NULL,
    last_modified INTEGER,
    quick         TEXT NOT NULL,
    device        TEXT NOT NULL,
    received      INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);

-- A move planned by a reorganize, kept until the catalog agrees with the disk.
CREATE TABLE IF NOT EXISTS moves (
    media_id INTEGER PRIMARY KEY,
    from_rel TEXT NOT NULL,
    to_rel   TEXT NOT NULL
);

-- What each device or watched folder has already given us, so a second
-- import skips those files without reading them again.
CREATE TABLE IF NOT EXISTS device_files (
    device TEXT NOT NULL,
    key    TEXT NOT NULL,
    size   INTEGER NOT NULL,
    hash   TEXT NOT NULL,
    PRIMARY KEY (device, key, size)
);

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

pub fn open(path: &std::path::Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.execute_batch(SCHEMA)?;
    Ok(conn)
}
