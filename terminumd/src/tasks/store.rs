// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! The tasks' store (AC-119): one SQLite file, each change one transaction. Called off the async
//! workers. A file that is not a database or is corrupt is set aside, never written over, and an
//! empty one is made only when the user asks; one that is busy, not permitted or newer than this
//! terminum stays as it is, said, and is tried again at the next call.

use std::panic::Location;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rusqlite::{Connection, ErrorCode, OpenFlags, Transaction, TransactionBehavior};

use crate::slow;

/// The schema's versions, oldest first: `PRAGMA user_version` says how many have run. Append only: a file's name
/// is not its place, and a database that ran a place runs it never again.
const MIGRATIONS: [&str; 73] = [include_str!("schema1.sql"), include_str!("schema2.sql"), include_str!("schema3.sql"), include_str!("schema4.sql"), include_str!("schema5.sql"), include_str!("schema6.sql"), include_str!("schema7.sql"), include_str!("schema8.sql"), include_str!("schema9.sql"), include_str!("schema10.sql"), include_str!("schema11.sql"), include_str!("schema12.sql"), include_str!("schema13.sql"), include_str!("schema14.sql"), include_str!("schema15.sql"), include_str!("schema16.sql"), include_str!("schema17.sql"), include_str!("schema18.sql"), include_str!("schema19.sql"), include_str!("schema20.sql"), include_str!("schema22.sql"), include_str!("schema23.sql"), include_str!("schema24.sql"), include_str!("schema21.sql"), include_str!("schema25.sql"), include_str!("schema26.sql"), include_str!("schema27.sql"), include_str!("schema28.sql"), include_str!("schema29.sql"), include_str!("schema30.sql"), include_str!("schema31.sql"), include_str!("schema32.sql"), include_str!("schema33.sql"), include_str!("schema34.sql"), include_str!("schema35.sql"), include_str!("schema36.sql"), include_str!("schema37.sql"), include_str!("schema38.sql"), include_str!("schema40.sql"), include_str!("schema39.sql"), include_str!("schema41.sql"), include_str!("schema42.sql"), include_str!("schema43.sql"), include_str!("schema44.sql"), include_str!("schema45.sql"), include_str!("schema46.sql"), include_str!("schema47.sql"), include_str!("schema48.sql"), include_str!("schema49.sql"), include_str!("schema50.sql"), include_str!("schema51.sql"), include_str!("schema52.sql"), include_str!("schema53.sql"), include_str!("schema54.sql"), include_str!("schema55.sql"), include_str!("schema56.sql"), include_str!("schema57.sql"), include_str!("schema58.sql"), include_str!("schema59.sql"), include_str!("schema60.sql"), include_str!("schema61.sql"), include_str!("schema62.sql"), include_str!("schema63.sql"), include_str!("schema64.sql"), include_str!("schema65.sql"), include_str!("schema66.sql"), include_str!("schema67.sql"), include_str!("schema68.sql"), include_str!("schema69.sql"), include_str!("schema70.sql"), include_str!("schema71.sql"), include_str!("schema72.sql"), include_str!("schema73.sql")];

/// Schema of the task store this binary can read.
pub(crate) const SCHEMA_VERSION: usize = MIGRATIONS.len();

/// The default project's and Dispatcher's fixed IDs, seeded by schema1.sql.
pub const DEFAULT_PROJECT: &str = "default";
pub const DISPATCHER: &str = "dispatcher";
/// The one human of a single sign-in (AC-119).
pub const HUMAN: &str = "human";

enum State {
    Open(Connection),
    /// Why it could not be used; the next call tries again.
    Failed(String),
    /// Set aside as unreadable: nothing is made until `start_empty`.
    SetAside(String),
    /// An Agent's: it keeps no tasks.
    Absent,
}

pub struct Store {
    path: PathBuf,
    state: Mutex<State>,
    slow: slow::Throttle,
}

pub(super) fn message(e: &impl std::fmt::Display) -> String {
    format!("The tasks' store: {e}")
}

pub(crate) fn schema_version(conn: &Connection) -> rusqlite::Result<usize> {
    conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).map(|v| v as usize)
}

fn is_broken(e: &rusqlite::Error) -> bool {
    matches!(e.sqlite_error_code(), Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt))
}

/// The upgrades' copies kept beside the store (AC-119): the newest BACKUPS_KEPT by version, and any younger than
/// BACKUPS_FRESH, so a migration's bug noticed days later still finds the store from before it; older ones go.
const BACKUPS_KEPT: usize = 2;
const BACKUPS_FRESH: Duration = Duration::from_secs(7 * 86_400);
const BACKUP_PREFIX: &str = "kanban.sqlite.bak-";

/// Removes the `kanban.sqlite.bak-<version>` copies beside `path` that are neither among the newest BACKUPS_KEPT nor
/// younger than BACKUPS_FRESH.
fn prune_backups(path: &Path) {
    let Some(Ok(entries)) = path.parent().map(std::fs::read_dir) else { return };
    let mut copies: Vec<(usize, PathBuf)> = entries
        .flatten()
        .filter_map(|e| Some((e.file_name().to_str()?.strip_prefix(BACKUP_PREFIX)?.parse().ok()?, e.path())))
        .collect();
    copies.sort_unstable_by_key(|c| std::cmp::Reverse(c.0));
    for (_, old) in copies.into_iter().skip(BACKUPS_KEPT) {
        let age = std::fs::metadata(&old).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|age| age > BACKUPS_FRESH) {
            let _ = std::fs::remove_file(old);
        }
    }
}

/// Brings `conn` to `migrations.len()`, after a copy of a store that has a schema already.
fn upgrade(conn: &mut Connection, path: &Path, migrations: &[&str]) -> rusqlite::Result<()> {
    let version = schema_version(conn)?;
    if version >= migrations.len() {
        return Ok(());
    }
    if version > 0 {
        let backup = path.with_file_name(format!("{BACKUP_PREFIX}{version}"));
        let _ = std::fs::remove_file(&backup);
        conn.execute("VACUUM INTO ?1", [backup.display().to_string()])?;
        prune_backups(path);
    }
    let tx = conn.transaction()?;
    for sql in &migrations[version..] {
        tx.execute_batch(sql)?;
    }
    tx.pragma_update(None, "user_version", migrations.len() as i64)?;
    // a schema's text changed in place (schema28.sql): its version moves, so no connection keeps the old one
    if migrations[version..].iter().any(|m| m.contains("writable_schema")) {
        let was: i64 = tx.query_row("PRAGMA schema_version", [], |r| r.get(0))?;
        tx.pragma_update(None, "schema_version", was + 1)?;
    }
    tx.commit()
}

fn prepare(mut conn: Connection, path: &Path) -> rusqlite::Result<Result<Connection, String>> {
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    let version = schema_version(&conn)?;
    if version > MIGRATIONS.len() {
        return Ok(Err("The tasks' store is newer than this terminum: upgrade terminum.".into()));
    }
    let _: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    // a purge means it (AC-109): freed pages are overwritten, not left in the file
    conn.pragma_update(None, "secure_delete", "ON")?;
    upgrade(&mut conn, path, &MIGRATIONS)?;
    // prefixes and IDs need code to stay unique (AC-148): every start fills what a migration or a project left
    let tx = conn.transaction()?;
    if let Err(why) = super::slugs::fill(&tx) {
        return Ok(Err(why));
    }
    // a report waiting in WAIT FOR HUMAN goes to the Inbox, once (terminum-reports.md AC-274)
    if let Err(why) = crate::reports::migrate::waiting_reports(&tx) {
        return Ok(Err(why));
    }
    tx.commit()?;
    let name = std::env::var("USER").unwrap_or_else(|_| "you".into());
    conn.execute("UPDATE users SET name = ?1 WHERE id = ?2 AND name = ''", (name, HUMAN))?;
    Ok(Ok(conn))
}

/// Beside the store while one is set aside: a restart must not make an empty one unasked (AC-119).
fn marker(path: &Path) -> PathBuf {
    path.with_file_name("kanban.sqlite.aside")
}

fn aside_message(aside: &str) -> String {
    format!("The tasks' store could not be read and was set aside as {aside}.")
}

/// The store and its -wal and -shm go aside as `kanban.sqlite.bad-<time>`; where it went.
fn set_aside(path: &Path) -> String {
    let aside = path.with_file_name(format!("kanban.sqlite.bad-{}", super::ops::now()));
    for ext in ["", "-wal", "-shm"] {
        let from = PathBuf::from(format!("{}{ext}", path.display()));
        if from.exists() {
            let to = PathBuf::from(format!("{}{ext}", aside.display()));
            if let Err(e) = std::fs::rename(&from, &to) {
                tracing::warn!(event = "tasks.setaside", error = %e);
            }
        }
    }
    let aside = aside.display().to_string();
    if let Err(e) = std::fs::write(marker(path), &aside) {
        tracing::warn!(event = "tasks.setaside", error = %e);
    }
    aside
}

fn state_of(path: &Path) -> State {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if let Ok(aside) = std::fs::read_to_string(marker(path)) {
        return State::SetAside(aside_message(&aside));
    }
    if let Some(dir) = path.parent()
        && let Err(e) = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir) {
            return State::Failed(message(&e));
        }
    // SQLite gives its -wal and -shm the main file's permissions
    if let Err(e) = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path) {
        return State::Failed(message(&e));
    }
    match Connection::open(path).and_then(|c| prepare(c, path)) {
        Ok(Ok(c)) => State::Open(c),
        Ok(Err(why)) => State::Failed(why),
        Err(e) if is_broken(&e) => {
            let aside = set_aside(path);
            tracing::warn!(event = "tasks.broken", why = %message(&e), aside = %aside);
            State::SetAside(aside_message(&aside))
        }
        Err(e) => State::Failed(message(&e)),
    }
}

impl Store {
    pub fn open(path: PathBuf) -> Store {
        let state = Mutex::new(state_of(&path));
        Store { path, state, slow: Default::default() }
    }

    /// An Agent's, which never opens a file.
    pub fn absent() -> Store {
        Store { path: PathBuf::new(), state: Mutex::new(State::Absent), slow: Default::default() }
    }

    /// One transaction: `f` commits on Ok and rolls back on Err. On a store that cannot be used,
    /// its message.
    #[track_caller]
    pub fn with<T>(&self, f: impl FnOnce(&Transaction) -> Result<T, String>) -> Result<T, String> {
        self.with_from(Location::caller(), Instant::now(), f)
    }

    /// `with` for `caller`, who asked at `asked`.
    pub fn with_from<T>(&self, caller: &'static Location<'static>, asked: Instant, f: impl FnOnce(&Transaction) -> Result<T, String>) -> Result<T, String> {
        Self::write(&self.path, &mut self.turn(caller, asked).state, f)
    }

    /// The store's turn for `caller`, who asked at `asked`: a wait for it or a hold of 100 ms or more is said (AC-195).
    fn turn(&self, caller: &'static Location<'static>, asked: Instant) -> Turn<'_> {
        let state = self.state.lock();
        Turn { state, slow: &self.slow, caller, asked, got: Instant::now() }
    }

    #[track_caller]
    fn turn_now(&self) -> Turn<'_> {
        self.turn(Location::caller(), Instant::now())
    }

    fn write<T>(path: &Path, state: &mut State, f: impl FnOnce(&Transaction) -> Result<T, String>) -> Result<T, String> {
        if let State::Failed(_) = *state {
            *state = state_of(path);
        }
        let conn = match state {
            State::Open(c) => c,
            State::Failed(why) | State::SetAside(why) => return Err(why.clone()),
            State::Absent => return Err("An agent keeps no tasks.".into()),
        };
        // it takes the write first: read and then written, a writer from outside between them would fail it at once, past the busy timeout
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| message(&e))?;
        let out = f(&tx)?;
        tx.commit().map_err(|e| message(&e))?;
        Ok(out)
    }


    /// Read a consistent snapshot without taking the store's write turn or running migrations.
    pub(crate) fn snapshot<T>(&self, version: usize, read: impl FnOnce(&Transaction) -> Result<T, String>) -> Result<T, String> {
        Self::snapshot_path(&self.path, version, read)
    }

    /// CLI replay must never call Store::open, which can migrate or repair the database.
    pub(crate) fn snapshot_path<T>(path: &Path, version: usize, read: impl FnOnce(&Transaction) -> Result<T, String>) -> Result<T, String> {
        let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| message(&e))?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(|e| message(&e))?;
        let tx = conn.transaction().map_err(|e| message(&e))?;
        let actual = schema_version(&tx).map_err(|e| message(&e))?;
        if actual != version {
            return Err(format!("The tasks' store schema is {actual}; snapshot queries require {version}."));
        }
        read(&tx)
    }

    /// Why it cannot be used, for the board's banner.
    #[track_caller]
    pub fn problem(&self) -> Option<String> {
        match &*self.turn_now().state {
            State::Open(_) | State::Absent => None,
            State::Failed(why) | State::SetAside(why) => Some(why.clone()),
        }
    }

    /// SQLite's quick check, once after the start, on a connection of its own: it holds up no
    /// list. A corrupt file goes aside.
    pub fn quick_check(&self) {
        if !matches!(*self.turn_now().state, State::Open(_)) {
            return;
        }
        let verdict = Connection::open_with_flags(&self.path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .and_then(|c| c.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0)));
        let bad = match verdict {
            Ok(v) => (v != "ok").then_some(v),
            Err(e) if is_broken(&e) => Some(e.to_string()),
            Err(e) => {
                tracing::warn!(event = "tasks.check", error = %e);
                None
            }
        };
        if let Some(why) = bad {
            let mut turn = self.turn_now();
            let state = &mut turn.state;
            **state = State::Failed(String::new());     // closes the file before it moves
            let aside = set_aside(&self.path);
            tracing::warn!(event = "tasks.broken", why = %why, aside = %aside);
            **state = State::SetAside(aside_message(&aside));
        }
    }

    /// After a purge: what the write-ahead log still holds of the old text goes too (AC-109).
    pub fn checkpoint(&self) {
        if let State::Open(conn) = &*self.turn_now().state
            && let Err(e) = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())) {
                tracing::warn!(event = "tasks.checkpoint", error = %e);
            }
    }

    /// Whether a store was set aside and waits for the user's Start empty.
    #[track_caller]
    pub fn is_set_aside(&self) -> bool {
        matches!(*self.turn_now().state, State::SetAside(_))
    }

    /// The user's press after a store went aside (AC-119).
    pub fn start_empty(&self) -> Result<(), String> {
        let mut turn = self.turn_now();
        let state = &mut turn.state;
        if !matches!(**state, State::SetAside(_)) {
            return Err("The tasks' store was not set aside.".into());
        }
        crate::config::remove_if_there(&marker(&self.path)).map_err(|e| message(&e))?;
        **state = state_of(&self.path);
        match &mut **state {
            // an older projects.json is no copy of what was set aside: the user asked for empty
            State::Open(c) => c.execute("INSERT OR IGNORE INTO meta (key, value) VALUES ('projects_imported', '1')", []).map(|_| ()).map_err(|e| message(&e)),
            State::Absent => Ok(()),
            State::Failed(why) | State::SetAside(why) => Err(why.clone()),
        }
    }
}

/// A caller's turn at the store: when it ends, a wait for it or a hold of 100 ms or more is said, one line a second (AC-195).
struct Turn<'a> {
    state: parking_lot::MutexGuard<'a, State>,
    slow: &'a slow::Throttle,
    caller: &'static Location<'static>,
    asked: Instant,
    got: Instant,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        said_slow(self.slow, self.caller, self.got - self.asked, self.got.elapsed());
    }
}

fn said_slow(slow: &slow::Throttle, caller: &Location, wait: Duration, hold: Duration) {
    if (wait >= slow::STORE_SLOW || hold >= slow::STORE_SLOW) && let Some(more) = slow.pass() {
        tracing::warn!(event = "store.slow", caller = %format_args!("{}:{}", caller.file(), caller.line()), wait_ms = slow::ms(wait), hold_ms = slow::ms(hold), more);
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "store_supervisor_tests.rs"]
mod supervisor_tests;

#[cfg(test)]
#[path = "store_failure_tests.rs"]
mod failure_tests;
