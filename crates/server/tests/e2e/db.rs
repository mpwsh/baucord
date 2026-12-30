//! The database of a test, read directly, beside the running server.

use std::time::{Duration, Instant};

use protocol::UserId;

/// Rows in `messages` of the database at `dir`, read directly.
pub fn stored_message_count(dir: &std::path::Path) -> i64 {
    let conn = rusqlite::Connection::open(dir.join("baucord.db")).expect("open db");
    conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
        .expect("count")
}

/// `stored_rows`, once the persistence thread (real time, not the
/// simulated clock) has caught up to `want`; the count either way.
pub fn rows_become(
    dir: &std::path::Path,
    table: &str,
    filter: &str,
    user: &UserId,
    want: i64,
) -> i64 {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let n = stored_rows(dir, table, filter, user);
        if n == want || Instant::now() >= deadline {
            return n;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Count rows in `table` of the database at `dir` matching `filter`.
pub fn stored_rows(dir: &std::path::Path, table: &str, filter: &str, user: &UserId) -> i64 {
    let conn = rusqlite::Connection::open(dir.join("baucord.db")).expect("open db");
    conn.query_row(
        &format!("SELECT COUNT(*) FROM {table} WHERE {filter}"),
        rusqlite::params![user.as_slice()],
        |r| r.get(0),
    )
    .expect("count")
}
