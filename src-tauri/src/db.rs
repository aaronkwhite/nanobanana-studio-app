//! The one database file. Version 1 is the app before the engine: its tables and rows are left as they are, except
//! `config`, which the engine still uses. Version 2 adds the engine's own tables.

use std::path::Path;

use rusqlite::{Connection, Result as SqliteResult};

pub const FILE: &str = "nanobanana.db";

pub fn open(data_dir: &Path) -> SqliteResult<Connection> {
    std::fs::create_dir_all(data_dir).ok();
    let mut conn = Connection::open(data_dir.join(FILE))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    // On a Mac only a full sync reaches the disk itself. Without it a power cut could forget that something was sent.
    // Deleted text is overwritten, so the old copy of the key does not linger in the file.
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA fullfsync = ON; PRAGMA secure_delete = ON;")?;
    run_migrations(&mut conn)?;
    Ok(conn)
}

/// Runs any pending migrations, gated on PRAGMA user_version. Each one commits together with its version number.
pub fn run_migrations(conn: &mut Connection) -> SqliteResult<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    for (version, sql) in [(1, V1), (2, V2)] {
        if current < version {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.execute_batch(&format!("PRAGMA user_version = {version}"))?;
            tx.commit()?;
        }
    }
    Ok(())
}

/// Installs from before the version number already have these tables, so every line has to be safe to repeat.
const V1: &str = r#"
CREATE TABLE IF NOT EXISTS jobs (
    id TEXT PRIMARY KEY,
    status TEXT NOT NULL DEFAULT 'pending',
    mode TEXT NOT NULL DEFAULT 'text-to-image',
    prompt TEXT NOT NULL,
    output_size TEXT NOT NULL DEFAULT '1K',
    temperature REAL NOT NULL DEFAULT 1,
    aspect_ratio TEXT NOT NULL DEFAULT '1:1',
    batch_job_name TEXT,
    batch_temp_file TEXT,
    total_items INTEGER NOT NULL DEFAULT 0,
    completed_items INTEGER NOT NULL DEFAULT 0,
    failed_items INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS job_items (
    id TEXT PRIMARY KEY,
    job_id TEXT NOT NULL,
    input_prompt TEXT,
    input_image_path TEXT,
    output_image_path TEXT,
    status TEXT NOT NULL DEFAULT 'pending',
    error TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    FOREIGN KEY (job_id) REFERENCES jobs(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_job_items_job_id ON job_items(job_id);
CREATE INDEX IF NOT EXISTS idx_job_items_status ON job_items(status);
CREATE INDEX IF NOT EXISTS idx_jobs_status ON jobs(status);
CREATE TABLE IF NOT EXISTS config (key TEXT PRIMARY KEY, value TEXT NOT NULL);
"#;

/// Money is whole millionths of a dollar. Times called `_ms` are milliseconds since 1970, for comparing; the others are
/// text, for showing. Lists and settings are JSON. What the app calls a job is a `run` here, because `jobs` is taken.
const V2: &str = r#"
CREATE TABLE workflows (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    steps TEXT NOT NULL,
    made_by TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE runs (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    workflow_id TEXT,
    workflow_name TEXT NOT NULL,
    steps TEXT NOT NULL,
    started_by TEXT NOT NULL,
    begun INTEGER NOT NULL,
    cancelled INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0,
    send_now INTEGER NOT NULL DEFAULT 0,
    -- The highest cost shown when an agent started it.
    cost_limit INTEGER,
    -- A person said yes to that cost.
    allowed INTEGER NOT NULL DEFAULT 0,
    -- The column a person was last told about.
    told TEXT,
    created_at TEXT NOT NULL,
    finished_at TEXT
);
CREATE TABLE cards (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES runs(id),
    position INTEGER NOT NULL,
    name TEXT NOT NULL,
    idea TEXT NOT NULL,
    prompt TEXT NOT NULL,
    guardrails TEXT NOT NULL,
    options TEXT NOT NULL,
    refs TEXT NOT NULL,
    state TEXT NOT NULL,
    step INTEGER NOT NULL,
    -- What the next picture is made from: a whole prompt, or a change to an earlier version.
    ask TEXT NOT NULL,
    error TEXT,
    -- Why it cannot be sent right now. It is tried again by itself.
    blocked TEXT,
    current TEXT,
    -- The attempt this card is waiting for. A late answer to an older one is kept but moves nothing.
    active TEXT,
    stopping INTEGER NOT NULL DEFAULT 0,
    limit_ok INTEGER NOT NULL DEFAULT 0,
    hold_until_ms INTEGER,
    undo TEXT,
    put_aside_from TEXT,
    agent_from TEXT,
    with_agent TEXT,
    with_agent_since TEXT,
    -- Who set off the next paid step.
    cause TEXT NOT NULL
);
CREATE INDEX idx_cards_run ON cards(run_id, position);
CREATE TABLE attempts (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    card_id TEXT NOT NULL,
    -- 'prompts', 'image' or 'upscale'
    kind TEXT NOT NULL,
    number INTEGER NOT NULL,
    ask TEXT NOT NULL,
    request TEXT NOT NULL,
    options TEXT NOT NULL,
    -- 'queued', 'sending', 'at_google', 'saving', 'ready', 'failed', 'unclear', 'cancelled'
    state TEXT NOT NULL,
    error TEXT,
    folder TEXT NOT NULL,
    path TEXT,
    thumb TEXT,
    width INTEGER,
    height INTEGER,
    cost INTEGER NOT NULL,
    batch_id TEXT,
    asked_by TEXT NOT NULL,
    for_agent INTEGER NOT NULL,
    day TEXT NOT NULL,
    tries INTEGER NOT NULL DEFAULT 0,
    not_before_ms INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_attempts_run ON attempts(run_id);
CREATE INDEX idx_attempts_card ON attempts(card_id);
CREATE INDEX idx_attempts_day ON attempts(day);
CREATE INDEX idx_attempts_state ON attempts(state);
CREATE TABLE batches (
    -- Also the batch's display name at Google.
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    google_name TEXT,
    kind TEXT NOT NULL,
    model TEXT NOT NULL,
    state TEXT NOT NULL,
    -- Set just before the one request that must not be repeated.
    creating INTEGER NOT NULL DEFAULT 0,
    google_state TEXT,
    cancel_wanted INTEGER NOT NULL DEFAULT 0,
    -- Which key sent it: a hash, never the key. Only that key can collect it.
    key_print TEXT,
    -- Set when the key in use cannot see it. It is left alone until the key changes.
    needs_key INTEGER NOT NULL DEFAULT 0,
    count INTEGER NOT NULL,
    cost INTEGER NOT NULL,
    tries INTEGER NOT NULL DEFAULT 0,
    checks INTEGER NOT NULL DEFAULT 0,
    sent_ms INTEGER,
    last_checked_ms INTEGER,
    next_check_ms INTEGER,
    created_ms INTEGER NOT NULL
);
CREATE INDEX idx_batches_run ON batches(run_id);
CREATE TABLE events (
    id INTEGER PRIMARY KEY,
    run_id TEXT NOT NULL,
    card_id TEXT,
    at TEXT NOT NULL,
    by TEXT NOT NULL,
    text TEXT NOT NULL,
    cost INTEGER
);
CREATE INDEX idx_events_card ON events(card_id);
CREATE INDEX idx_events_run ON events(run_id);
CREATE TABLE notes (
    id TEXT PRIMARY KEY,
    card_id TEXT NOT NULL,
    by TEXT NOT NULL,
    text TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_notes_card ON notes(card_id);
CREATE TABLE refs (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    path TEXT NOT NULL,
    thumb TEXT NOT NULL
);
CREATE TABLE requests (
    id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    agent_name TEXT NOT NULL,
    action TEXT NOT NULL,
    title TEXT NOT NULL,
    text TEXT NOT NULL,
    max_cost INTEGER NOT NULL,
    run_id TEXT,
    call TEXT NOT NULL,
    -- The versions its cards showed when it was asked.
    seen TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    state TEXT NOT NULL,
    result TEXT,
    error TEXT,
    created_ms INTEGER NOT NULL,
    expires_ms INTEGER NOT NULL,
    answered_ms INTEGER
);
CREATE INDEX idx_requests_state ON requests(state);
CREATE TABLE calls (
    actor TEXT NOT NULL,
    call_id TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    result TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY (actor, call_id)
);
CREATE TABLE agents (id TEXT PRIMARY KEY, last_active TEXT NOT NULL);
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn version(conn: &Connection) -> i64 {
        conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_new_database_goes_to_the_latest_version_and_stays_there() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&mut conn).unwrap();
        run_migrations(&mut conn).unwrap();
        assert_eq!(version(&conn), 2);
    }

    #[test]
    fn old_tables_and_rows_survive_the_upgrade() {
        // An install from before the version number: tables there, user_version still 0.
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(V1).unwrap();
        conn.execute("INSERT INTO jobs (id, prompt, status) VALUES ('old', 'keep me', 'downloading')", []).unwrap();
        conn.execute("INSERT INTO job_items (id, job_id) VALUES ('i', 'old')", []).unwrap();
        run_migrations(&mut conn).unwrap();
        assert_eq!(version(&conn), 2);
        let row: (String, String) = conn.query_row("SELECT prompt, status FROM jobs", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(row, ("keep me".into(), "downloading".into()));
        assert_eq!(conn.query_row("SELECT count(*) FROM job_items", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }
}
