use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use std::{
    fs,
    io::{self, Read},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const LOG_FILE: &str = "diagnostics.sqlite3";
const MAX_EVENTS: usize = 100;
const REPORT_EVENTS: usize = 10;
const LOCK_WAIT: Duration = Duration::from_millis(50);
const REPEAT_INTERVAL_SECONDS: u64 = 60;
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    DbOpenFailed,
    DbSchemaFailed,
    McpStartFailed,
    McpSessionFailed,
    McpSearchFailed,
    McpLoadFailed,
    McpInstallFailed,
    McpInstallWriteFailed,
    FetchInvalidSource,
    FetchRequestFailed,
    FetchHttpFailed,
    ParseContentTooLarge,
    ParseInvalidUtf8,
    ParseFrontmatterUnclosed,
}

impl Event {
    const ALL: [Self; 14] = [
        Self::DbOpenFailed,
        Self::DbSchemaFailed,
        Self::McpStartFailed,
        Self::McpSessionFailed,
        Self::McpSearchFailed,
        Self::McpLoadFailed,
        Self::McpInstallFailed,
        Self::McpInstallWriteFailed,
        Self::FetchInvalidSource,
        Self::FetchRequestFailed,
        Self::FetchHttpFailed,
        Self::ParseContentTooLarge,
        Self::ParseInvalidUtf8,
        Self::ParseFrontmatterUnclosed,
    ];

    fn fields(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::DbOpenFailed => ("error", "database", "db_open_failed"),
            Self::DbSchemaFailed => ("error", "database", "db_schema_failed"),
            Self::McpStartFailed => ("error", "mcp_serve", "mcp_start_failed"),
            Self::McpSessionFailed => ("error", "mcp_serve", "mcp_session_failed"),
            Self::McpSearchFailed => ("error", "mcp_search", "mcp_search_failed"),
            Self::McpLoadFailed => ("error", "mcp_load", "mcp_load_failed"),
            Self::McpInstallFailed => ("error", "mcp_install", "mcp_install_failed"),
            Self::McpInstallWriteFailed => ("warning", "mcp_install", "mcp_install_write_failed"),
            Self::FetchInvalidSource => ("warning", "fetch", "fetch_invalid_source"),
            Self::FetchRequestFailed => ("error", "fetch", "fetch_request_failed"),
            Self::FetchHttpFailed => ("error", "fetch", "fetch_http_failed"),
            Self::ParseContentTooLarge => ("error", "parse", "parse_content_too_large"),
            Self::ParseInvalidUtf8 => ("error", "parse", "parse_invalid_utf8"),
            Self::ParseFrontmatterUnclosed => ("warning", "parse", "parse_frontmatter_unclosed"),
        }
    }
}

pub(crate) fn record(event: Event) {
    // Unit tests must not record incidents from synthetic fixtures in real user data.
    if cfg!(test) {
        return;
    }
    static LAST_RECORDED: [AtomicU64; Event::ALL.len()] =
        [const { AtomicU64::new(0) }; Event::ALL.len()];
    let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return;
    };
    let now = now.as_secs();
    let last = &LAST_RECORDED[event as usize];
    let mut previous = last.load(Ordering::Relaxed);
    loop {
        if previous != 0 && now >= previous && now - previous < REPEAT_INTERVAL_SECONDS {
            return;
        }
        match last.compare_exchange_weak(previous, now, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(observed) => previous = observed,
        }
    }
    let result = crate::db::data_dir()
        .map_err(anyhow::Error::from)
        .and_then(|dir| record_in(&dir, event));
    if result.is_err() {
        tracing::debug!("Local diagnostic event could not be saved");
    }
}

fn record_in(dir: &Path, event: Event) -> anyhow::Result<()> {
    fs::create_dir_all(dir)?;
    let mut conn = Connection::open(dir.join(LOG_FILE))?;
    conn.busy_timeout(LOCK_WAIT)?;
    // Bound physical pages too; writes fall back to a short-lived rollback journal.
    conn.pragma_update(None, "max_page_count", 64)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS diagnostic_events_v1 (
        id INTEGER PRIMARY KEY,
        time INTEGER NOT NULL,
        version TEXT NOT NULL,
        code TEXT NOT NULL
    );",
    )?;
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    tx.execute(
        "INSERT INTO diagnostic_events_v1 (time, version, code) VALUES (?1, ?2, ?3)",
        params![time, VERSION, event.fields().2],
    )?;
    tx.execute(
        "DELETE FROM diagnostic_events_v1 WHERE id <= (SELECT id FROM diagnostic_events_v1
         ORDER BY id DESC LIMIT 1 OFFSET ?1)",
        [MAX_EVENTS],
    )?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn database_status() -> &'static str {
    let Ok(path) = crate::db::db_path() else {
        return "UNAVAILABLE";
    };
    // Do not open the live database through SQLite: a WAL reader can create sidecars.
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return "NOT FOUND",
        Err(_) => return "UNAVAILABLE",
    };
    let mut header = [0; 16];
    if file.read_exact(&mut header).is_ok() && &header == b"SQLite format 3\0" {
        "PRESENT (header only)"
    } else {
        "UNAVAILABLE"
    }
}

pub(crate) fn print_recent() {
    let events = crate::db::data_dir()
        .map_err(anyhow::Error::from)
        .and_then(|dir| read_recent(&dir, REPORT_EVENTS));
    match events {
        Ok(lines) if lines.is_empty() => println!("Diagnostics: no recent events"),
        Ok(lines) => {
            println!("Recent diagnostics (UTC Unix seconds, newest first):");
            for line in lines {
                println!("  {line}");
            }
        }
        Err(_) => println!("Diagnostics: unavailable"),
    }
}

fn read_recent(dir: &Path, limit: usize) -> anyhow::Result<Vec<String>> {
    let path = dir.join(LOG_FILE);
    match fs::metadata(&path) {
        Ok(_) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(LOCK_WAIT)?;
    let mut stmt = conn.prepare(
        "SELECT time, CASE WHEN typeof(version) = 'text' AND length(version) <= 32 THEN version ELSE '' END,
         CASE WHEN typeof(code) = 'text' AND length(code) <= 64 THEN code ELSE '' END
         FROM diagnostic_events_v1 WHERE typeof(time) = 'integer' AND time >= 0
         ORDER BY id DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit], |row| {
        let time: u64 = row.get(0)?;
        let version: String = row.get(1)?;
        let code: String = row.get(2)?;
        let (level, operation, code) = Event::ALL
            .into_iter()
            .find(|event| event.fields().2 == code)
            .map_or(("unknown", "unknown", "unknown_event"), Event::fields);
        // Keep the numeric version core; never echo arbitrary text from the file.
        let mut segments = version
            .split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(str::parse::<u32>);
        let version = match (
            segments.next(),
            segments.next(),
            segments.next(),
            segments.next(),
        ) {
            (Some(Ok(major)), Some(Ok(minor)), Some(Ok(patch)), None) => {
                format!("{major}.{minor}.{patch}")
            }
            _ => "unknown".to_string(),
        };
        Ok(format!("{time}  {version}  {level}  {operation}  {code}"))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_only_the_latest_events() {
        let dir = tempfile::tempdir().unwrap();
        record_in(dir.path(), Event::DbOpenFailed).unwrap();
        for _ in 0..MAX_EVENTS {
            record_in(dir.path(), Event::FetchRequestFailed).unwrap();
        }
        let events = read_recent(dir.path(), MAX_EVENTS + 1).unwrap();
        assert_eq!(events.len(), MAX_EVENTS);
        assert!(events
            .iter()
            .all(|line| line.ends_with("fetch_request_failed")));
        assert_eq!(
            read_recent(dir.path(), REPORT_EVENTS).unwrap().len(),
            REPORT_EVENTS
        );
    }

    #[test]
    fn never_echoes_unrecognized_stored_text() {
        let dir = tempfile::tempdir().unwrap();
        record_in(dir.path(), Event::DbOpenFailed).unwrap();
        let conn = Connection::open(dir.path().join(LOG_FILE)).unwrap();
        conn.execute(
            "UPDATE diagnostic_events_v1 SET version = ?1, code = ?2",
            ["private-version", "private-code"],
        )
        .unwrap();
        let events = read_recent(dir.path(), REPORT_EVENTS).unwrap();
        assert!(events[0].ends_with("unknown  unknown  unknown  unknown_event"));
        assert!(!events[0].contains("private"));
    }
}
