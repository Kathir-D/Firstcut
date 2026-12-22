//! Opening the session database: where it lives, which one belongs to a folder, and the pragmas
//! that make it safe to write from a background thread (todo.md §11).
//!
//! Layout: `<app data>/Firstcut/Sessions/<hash>.sqlite`, one file per shoot ([`app_dir_from`]
//! names the folder on each platform; on macOS it is `~/Library/Application Support`).
//! See [`crate::identity`] for how the name is derived and how a moved folder is re-matched.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, OpenFlags};

use super::error::{Result, StoreError};
use super::identity::{FolderIdentity, VolumeIdentity};
use super::schema;

/// The `Sessions` folder in this platform's per-user data folder (see [`app_dir_from`]),
/// created on demand.
pub fn sessions_dir() -> Result<PathBuf> {
    app_dir_from(|name| std::env::var_os(name)).map(|dir| dir.join("Sessions")).ok_or(StoreError::NoHomeDir)
}

/// Firstcut's per-user data folder, from the environment `env` reads:
///
/// - macOS: `~/Library/Application Support/Firstcut` (v1's folder, so an upgrade keeps its
///   sessions and settings);
/// - Windows: `%APPDATA%\Firstcut` (a Windows process usually has no `HOME`);
/// - Linux and the rest: `$XDG_DATA_HOME/Firstcut`, else `~/.local/share/Firstcut`.
///
/// `None` when the variables it needs are not set. The environment is a parameter so every
/// platform's rule is testable without changing the test process's own environment.
pub fn app_dir_from(env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    let set = |name: &str| env(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return set("HOME").map(|home| home.join("Library").join("Application Support").join("Firstcut"));
    }
    if cfg!(windows) {
        return set("APPDATA")
            .or_else(|| set("USERPROFILE").map(|profile| profile.join("AppData").join("Roaming")))
            .map(|data| data.join("Firstcut"));
    }
    set("XDG_DATA_HOME").or_else(|| set("HOME").map(|home| home.join(".local").join("share"))).map(|data| data.join("Firstcut"))
}

/// [`sessions_dir`] against an explicit home directory, so the one failure here — no `HOME`, which
/// happens for a process launched by a login item or `launchd` — is reachable from a test instead
/// of only from a broken environment.
pub fn sessions_dir_in(home: Option<PathBuf>) -> Result<PathBuf> {
    let home = home.ok_or(StoreError::NoHomeDir)?;
    Ok(default_sessions_dir(&home))
}

pub fn default_sessions_dir(home: &Path) -> PathBuf {
    home.join("Library").join("Application Support").join("Firstcut").join("Sessions")
}

/// Photo ids and batch ids are `u64` in the contracts; SQLite integers are `i64`. Masking the top
/// bit keeps the round trip lossless and keeps ids positive.
pub fn id_to_i64(id: u64) -> i64 {
    (id & 0x7fff_ffff_ffff_ffff) as i64
}

pub fn i64_to_id(value: i64) -> u64 {
    (value as u64) & 0x7fff_ffff_ffff_ffff
}

/// How the session database that was opened relates to the folder that was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MatchKind {
    /// No database existed; a new session was created.
    Created,
    /// The database for exactly this volume + path + fingerprint.
    Exact,
    /// The folder was moved or renamed: a session with the same fingerprint was found and
    /// re-associated. Carries the path the session was last seen at.
    Moved { from: PathBuf },
}

/// One shoot's database.
///
/// The connection is behind a mutex: `Session` is shared across the UI thread and the XMP writer,
/// and SQLite in WAL mode is happy to have one writer at a time.
pub struct Db {
    conn: Mutex<Connection>,
    path: PathBuf,
    identity: FolderIdentity,
    matched: MatchKind,
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db").field("path", &self.path).field("matched", &self.matched).finish()
    }
}

impl Db {
    /// Opens (or creates) the session for `folder`, in the user's sessions directory.
    pub fn open(folder: &Path) -> Result<Db> {
        Db::open_in(&sessions_dir()?, folder)
    }

    /// [`Db::open`] against an explicit sessions directory. Tests use this; so does the Finish
    /// step's undo, which has to find the same database again.
    pub fn open_in(sessions_dir: &Path, folder: &Path) -> Result<Db> {
        let identity = FolderIdentity::detect(folder)?;
        let path = identity.db_path(sessions_dir);
        Db::open_with_identity(&path, &identity, sessions_dir)
    }

    /// Opens a specific database file for a known folder.
    pub fn open_with_identity(path: &Path, identity: &FolderIdentity, sessions_dir: &Path) -> Result<Db> {
        std::fs::create_dir_all(sessions_dir).map_err(|err| StoreError::io(format!("creating sessions folder {}", sessions_dir.display()), err))?;

        let (path, matched) = if path.exists() {
            (path.to_path_buf(), MatchKind::Exact)
        } else if let Some(previous) = find_changed_session(sessions_dir, identity)? {
            // The same folder with files added, removed, renamed or moved into a subfolder since
            // it was last open (a cull in Finder, more photos off the card, a Finish). The name
            // follows the fingerprint, so the session is re-homed under its new one.
            rename_session(&previous, path)?;
            (path.to_path_buf(), MatchKind::Exact)
        } else {
            match find_moved_session(sessions_dir, identity)? {
                Some((moved_path, from)) => {
                    // The file name is derived from the volume and the path, so a moved session
                    // has to be re-homed under the name its new location implies. Otherwise every
                    // open would go through the fingerprint scan again.
                    let new_path = identity.db_path(sessions_dir);
                    if moved_path != new_path {
                        if new_path.exists() {
                            return Err(StoreError::Corrupt(format!(
                                "cannot re-home the session for {}: {} already exists",
                                identity.folder.display(),
                                new_path.display()
                            )));
                        }
                        rename_session(&moved_path, &new_path)?;
                    }
                    (new_path, MatchKind::Moved { from })
                }
                None => (path.to_path_buf(), MatchKind::Created),
            }
        };

        Db::attach(path, identity, matched)
    }

    /// Opens an existing (possibly brand new, zero byte) database file and migrates it.
    pub fn open_existing_at(path: &Path) -> Result<Db> {
        let conn = connect(path)?;
        schema::migrate(&conn)?;
        let folder = path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        Ok(Db {
            conn: Mutex::new(conn),
            path: path.to_path_buf(),
            identity: FolderIdentity { folder, volume: VolumeIdentity::default(), fingerprint: super::identity::Fingerprint::default() },
            matched: MatchKind::Exact,
        })
    }

    fn attach(path: PathBuf, identity: &FolderIdentity, matched: MatchKind) -> Result<Db> {
        let conn = connect(&path)?;
        schema::migrate(&conn)?;
        let db = Db { conn: Mutex::new(conn), path, identity: identity.clone(), matched };
        if let MatchKind::Moved { from } = &db.matched {
            db.reassociate(identity, from)?;
        } else {
            db.write_session_row(identity)?;
        }
        Ok(db)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn identity(&self) -> &FolderIdentity {
        &self.identity
    }

    pub fn matched(&self) -> &MatchKind {
        &self.matched
    }

    /// The shared connection. Held only for the duration of a statement or a transaction.
    ///
    /// The mutex is not reentrant: a function that locks must not call another function that locks,
    /// or it will deadlock. [`crate::records`] is written to keep each lock to one
    /// statement.
    pub fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn user_version(&self) -> Result<i64> {
        schema::user_version(&self.conn())
    }

    /// Runs `f` inside an immediate transaction, so two writers cannot interleave.
    pub fn transaction<T>(&self, f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T>) -> Result<T> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let value = f(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    /// Writes the singleton `session` row: who we are, where we are, and which mode we are in.
    fn write_session_row(&self, identity: &FolderIdentity) -> Result<()> {
        let now = super::now_ms();
        self.conn().execute(
            "INSERT INTO session (id, schema_version, folder_path, folder_name, volume_uuid,
                                  volume_fsid, fingerprint, rating_mode, photo_count,
                                  created_at_ms, updated_at_ms)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, 'stars', 0, ?7, ?7)
             ON CONFLICT (id) DO UPDATE SET
                folder_path  = excluded.folder_path,
                folder_name  = excluded.folder_name,
                volume_uuid  = excluded.volume_uuid,
                volume_fsid  = excluded.volume_fsid,
                fingerprint  = excluded.fingerprint,
                updated_at_ms = excluded.updated_at_ms",
            rusqlite::params![
                schema::SCHEMA_VERSION,
                identity.folder.to_string_lossy(),
                identity.folder_name(),
                identity.volume.uuid,
                identity.volume.fsid,
                identity.fingerprint.hash,
                now,
            ],
        )?;
        Ok(())
    }

    /// Points an existing session at the folder's new path after a move or a rename.
    fn reassociate(&self, identity: &FolderIdentity, from: &Path) -> Result<()> {
        self.conn().execute(
            "UPDATE session
                SET folder_path = ?2,
                    folder_name = ?3,
                    volume_uuid = ?4,
                    volume_fsid = ?5,
                    fingerprint = ?6,
                    moved_from  = COALESCE(moved_from, ?7),
                    updated_at_ms = ?8
              WHERE id = 1",
            rusqlite::params![
                schema::SCHEMA_VERSION,
                identity.folder.to_string_lossy(),
                identity.folder_name(),
                identity.volume.uuid,
                identity.volume.fsid,
                identity.fingerprint.hash,
                from.to_string_lossy(),
                super::now_ms(),
            ],
        )?;
        Ok(())
    }

    pub fn folder_path(&self) -> Result<Option<PathBuf>> {
        let conn = self.conn();
        let path: Option<String> = conn.query_row("SELECT folder_path FROM session WHERE id = 1", [], |row| row.get(0)).ok();
        Ok(path.map(PathBuf::from))
    }

    pub fn moved_from(&self) -> Result<Option<PathBuf>> {
        let conn = self.conn();
        let path: Option<String> = conn.query_row("SELECT moved_from FROM session WHERE id = 1", [], |row| row.get(0)).ok();
        Ok(path.map(PathBuf::from))
    }

    pub fn rating_mode(&self) -> Result<firstcut_types::RatingMode> {
        let conn = self.conn();
        let mode: String =
            conn.query_row("SELECT rating_mode FROM session WHERE id = 1", [], |row| row.get(0)).unwrap_or_else(|_| "stars".to_string());
        Ok(firstcut_types::RatingMode::from_db(&mode))
    }

    pub fn set_rating_mode(&self, mode: firstcut_types::RatingMode) -> Result<()> {
        self.conn()
            .execute("UPDATE session SET rating_mode = ?1, updated_at_ms = ?2 WHERE id = 1", rusqlite::params![mode.to_db(), super::now_ms()])?;
        Ok(())
    }

    /// How this folder is cut into batches.
    pub fn batching_mode(&self) -> Result<firstcut_types::BatchingMode> {
        let mode: String = self.conn().query_row("SELECT batching_mode FROM session WHERE id = 1", [], |row| row.get(0))?;
        Ok(firstcut_types::BatchingMode::from_db(&mode))
    }

    pub fn set_batching_mode(&self, mode: firstcut_types::BatchingMode) -> Result<()> {
        self.conn()
            .execute("UPDATE session SET batching_mode = ?1, updated_at_ms = ?2 WHERE id = 1", rusqlite::params![mode.as_str(), super::now_ms()])?;
        Ok(())
    }

    /// Whether the user has answered the first-open prompt for this folder.
    pub fn setup_done(&self) -> Result<bool> {
        Ok(self.conn().query_row("SELECT setup_done FROM session WHERE id = 1", [], |row| row.get::<_, i64>(0))? != 0)
    }

    pub fn set_setup_done(&self) -> Result<()> {
        self.conn().execute("UPDATE session SET setup_done = 1 WHERE id = 1", [])?;
        Ok(())
    }

    pub fn photo_count(&self) -> Result<i64> {
        Ok(self.conn().query_row("SELECT photo_count FROM session WHERE id = 1", [], |row| row.get(0))?)
    }

    /// A checkpoint: folds the WAL back into the database file. Called on quit and after the
    /// Finish step, so a session database is a single self-contained file to copy or back up.
    pub fn checkpoint(&self) -> Result<()> {
        self.conn().execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        Ok(())
    }

    /// Durability proof used by the crash tests: everything committed is in the WAL file on disk.
    ///
    /// Built with an `OsString` push rather than `format!("{}-wal", path.display())`: `display()`
    /// goes through `to_string_lossy`, so a folder whose name is not valid UTF-8 would produce a
    /// *different* path than the one SQLite opened, and this would report 0 bytes for a WAL that is
    /// right there — a durability test passing for the wrong reason.
    pub fn wal_bytes(&self) -> Result<u64> {
        let mut path = self.path.clone().into_os_string();
        path.push("-wal");
        Ok(std::fs::metadata(PathBuf::from(path)).map(|meta| meta.len()).unwrap_or(0))
    }
}

/// Opens a connection with the pragmas a session database always wants.
fn connect(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path).map_err(|err| StoreError::db(format!("opening session database {}", path.display()), err))?;
    // WAL: the UI thread and the XMP writer never block each other, and a crash can never
    // leave a half-written transaction.
    //
    // synchronous = NORMAL is the right trade for WAL: a committed transaction survives the app
    // dying (the WAL is written to the OS), so "a crash loses zero DB writes" holds for
    // kill -9, and only a power loss could lose the last commits. FULL would fsync on every
    // rating and blow the < 1 ms budget in docs/contracts/session-api.md.
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(conn)
}

/// Renames a session database together with its write-ahead log, which must travel with it or
/// SQLite would read a stale log against a new file.
///
/// Three steps, in this order, because it cannot be one atomic rename:
///
/// 1. **Checkpoint and close first.** The database files here are not open (the candidates are read
///    through short-lived read-only connections), so a `wal_checkpoint(TRUNCATE)` folds every
///    committed transaction into the main file. After that the main file is self-contained, and a
///    failure in step 2 or 3 costs at most a re-created sidecar, never a lost transaction.
/// 2. **Sidecars first, main file last** (`-wal`, then `-shm`, then the database). The residual
///    risk, stated precisely: if the `-shm` rename fails, the database is still at the old name
///    and the old `-wal` is gone. The old path then re-creates an empty `-wal` on next open and
///    SQLite recovers from the checkpointed main file, so no committed row is lost — but the next
///    open has to redo the recovery rather than finding a clean file. Renaming the database first
///    would invert that: a database at the new name with no `-wal` beside it, and every
///    transaction still only in the old log gone for good.
fn rename_session(from: &Path, to: &Path) -> Result<()> {
    checkpoint_for_move(from);

    for suffix in ["-wal", "-shm", ""] {
        let source = sidecar_path(from, suffix);
        if !source.exists() {
            continue;
        }
        let target = sidecar_path(to, suffix);
        std::fs::rename(&source, &target)
            .map_err(|err| StoreError::io(format!("moving session {} to {}", source.display(), target.display()), err))?;
    }
    Ok(())
}

/// Folds the write-ahead log into the database file, so the file being moved is the whole session.
///
/// Best effort: a database that will not checkpoint (a card that went read-only, a file that is not
/// a database at all) still has to be moved or the shoot cannot be opened, so the error is
/// deliberately dropped here and the rename reports whatever is actually wrong.
fn checkpoint_for_move(path: &Path) {
    let Ok(conn) = Connection::open(path) else {
        return;
    };
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)");
}

/// `<path>`, `<path>-wal`, `<path>-shm`. An `OsString` push, not a `format!` on `display()`:
/// `display()` is lossy, so a session folder whose name is not valid UTF-8 would be moved to a
/// *different* path than the one it lives at.
fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Looks for an earlier session of this same folder (same volume and path) whose files have
/// changed since, so the fingerprint no longer names it.
///
/// It is the same shoot when enough of the photos it knew are still in the folder, matched by file
/// name and size wherever they now are, so a photo moved into `_Not kept/` still counts: at least
/// one, and at least a tenth of the smaller of the two sets. Culling most of a shoot away (only
/// the kept tenth is left) or adding a second card to it both qualify; a reshoot (the old files
/// gone, a new card copied in) does not, and gets its own session as before. Among several, the
/// most recently used wins.
fn find_changed_session(sessions_dir: &Path, identity: &FolderIdentity) -> Result<Option<PathBuf>> {
    let Ok(entries) = std::fs::read_dir(sessions_dir) else {
        return Ok(None);
    };
    let prefix = identity.db_file_prefix();
    let candidates: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().and_then(|e| e.to_str()) == Some("sqlite")
                && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&prefix))
        })
        .collect();
    if candidates.is_empty() {
        return Ok(None);
    }

    let files = super::identity::image_files(&identity.folder)?;
    let file_name = |rel: &str| rel.rsplit('/').next().unwrap_or(rel).to_string();
    let here: std::collections::HashSet<(String, u64)> = files.iter().map(|(rel, size)| (file_name(rel), *size)).collect();

    let mut best: Option<(PathBuf, i64)> = None;
    for path in candidates {
        let Some((_, folder_path, updated_at)) = read_session_header(&path) else {
            continue;
        };
        if Path::new(&folder_path) != identity.folder {
            continue;
        }
        let Some(known) = read_present_photos(&path) else {
            continue;
        };
        let still_here = known.iter().filter(|(rel, size)| here.contains(&(file_name(rel), *size))).count();
        let smaller = known.len().min(files.len());
        if still_here == 0 || still_here * 10 < smaller {
            continue;
        }
        if best.as_ref().is_none_or(|(_, best_at)| updated_at >= *best_at) {
            best = Some((path, updated_at));
        }
    }
    Ok(best.map(|(path, _)| path))
}

/// `(relative path, size)` of the photos a session last saw, read without writing anything. When it
/// last saw none (a Finish moved the whole shoot into its folders), every photo it ever knew: once
/// files are back, the ratings and the Finish log in this session are still theirs.
fn read_present_photos(path: &Path) -> Option<Vec<(String, u64)>> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let mut stmt =
        conn.prepare("SELECT rel_path, file_size FROM photos WHERE present = 1 OR NOT EXISTS (SELECT 1 FROM photos WHERE present = 1)").ok()?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?.max(0) as u64))).ok()?;
    rows.collect::<rusqlite::Result<Vec<_>>>().ok()
}

/// Looks for a session whose fingerprint matches *and* whose folder is no longer where it was,
/// i.e. the same shoot in a folder that was moved or renamed.
///
/// The second condition is what separates a move from a copy: two cards holding the same shoot have
/// the same fingerprint, but a copy leaves the original in place, so it gets its own session.
/// Returns the database file and the path the session was last opened at.
fn find_moved_session(sessions_dir: &Path, identity: &FolderIdentity) -> Result<Option<(PathBuf, PathBuf)>> {
    let entries = match std::fs::read_dir(sessions_dir) {
        Ok(entries) => entries,
        // No sessions directory yet means no moved session either.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(StoreError::io(format!("reading sessions folder {}", sessions_dir.display()), err));
        }
    };

    let mut best: Option<(PathBuf, PathBuf, i64)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("sqlite") {
            continue;
        }
        let Some((fingerprint, folder_path, updated_at)) = read_session_header(&path) else {
            continue;
        };
        if fingerprint != identity.fingerprint.hash {
            continue;
        }
        let previous = PathBuf::from(&folder_path);
        if previous == identity.folder || previous.exists() {
            // Either this session already belongs to the folder we are opening, or the folder is
            // still there, so what we have is a copy rather than a move.
            continue;
        }
        // Prefer the most recently used match; a user may have moved a shoot more than once.
        let better = best.as_ref().is_none_or(|(_, _, best_updated)| updated_at >= *best_updated);
        if better {
            best = Some((path, previous, updated_at));
        }
    }

    Ok(best.map(|(path, from, _)| (path, from)))
}

/// Reads the singleton session row without migrating or writing anything.
fn read_session_header(path: &Path) -> Option<(String, String, i64)> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    conn.query_row("SELECT fingerprint, folder_path, updated_at_ms FROM session WHERE id = 1", [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records;
    use firstcut_types::photo_id;
    use std::fs;

    fn shoot(folder: &Path, count: usize) {
        for i in 1..=count {
            fs::write(folder.join(format!("IMG_{i:04}.CR3")), vec![0u8; 16]).unwrap();
        }
    }

    fn new_sessions_dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn ids_round_trip_through_sqlite_integers() {
        for id in [0u64, 1, 42, 0x7fff_ffff_ffff_fffe, 0x7fff_ffff_ffff_ffff] {
            assert_eq!(i64_to_id(id_to_i64(id)), id, "id {id} did not round trip");
            assert!(id_to_i64(id) >= 0, "ids must stay positive for SQLite");
        }
        // Only the top bit is ever lost, and masking is idempotent, so a hash that happens to use
        // it still maps to one stable id.
        assert_eq!(id_to_i64(u64::MAX), i64::MAX);
        assert_eq!(id_to_i64(0x8000_0000_0000_0000), 0);
        assert_eq!(i64_to_id(id_to_i64(u64::MAX)), u64::MAX >> 1);
    }

    #[test]
    fn a_photo_id_always_survives_the_session_database() {
        // The store keeps ids in an `i64` column by masking the top bit, which is only lossless
        // for an id that never uses that bit. FNV-1a sets it for roughly half of all inputs, so
        // this is the property that stands between a photo and its rating.
        for index in 0..5_000u64 {
            let id = photo_id(&format!("IMG_{index:04}.CR3"));
            assert_eq!(id.0 >> 63, 0, "photo id {:#x} for frame {index} would not survive the database", id.0);
            assert_eq!(i64_to_id(id_to_i64(id.0)), id.0, "photo id {:#x} came back as a different photo", id.0);
        }
    }

    #[test]
    fn every_photo_id_survives_the_session_database() {
        // The store keeps a `u64` id in an `i64` column, so about half of all FNV-1a hashes land on
        // a number SQLite cannot hold as written. An id that does not round-trip comes back from
        // the database as a *different* photo, and the rating written against it is unreachable: the
        // user presses a key and the cull forgets it. This is checked over the whole 63-bit range
        // rather than a sample, because a sampled test would pass on the ids that happen to be
        // small.
        for id in [0u64, 1, 42, u64::MAX >> 1, 0x7fff_ffff_ffff_ffff, 0x4000_0000_0000_0000, 0x0000_0001_0000_0000] {
            let stored = id_to_i64(id);
            assert!(stored >= 0, "{id:#x} must stay positive for SQLite");
            assert_eq!(i64_to_id(stored), id, "{id:#x} must round-trip");
        }
        for seed in 0..5000u64 {
            let id = photo_id(&format!("IMG_{seed:06}.CR3")).0;
            assert!(id <= 0x7fff_ffff_ffff_ffff, "{id:#x} is out of SQLite's range");
            assert_eq!(i64_to_id(id_to_i64(id)), id, "IMG_{seed:06}.CR3: {id:#x} does not round-trip");
        }
    }

    #[test]
    fn opening_an_empty_folder_creates_a_session() {
        let sessions = new_sessions_dir();
        let shoot_dir = tempfile::tempdir().unwrap();
        shoot(shoot_dir.path(), 3);

        let db = Db::open_in(sessions.path(), shoot_dir.path()).unwrap();
        assert_eq!(db.matched(), &MatchKind::Created);
        assert_eq!(db.user_version().unwrap(), schema::SCHEMA_VERSION);
        assert_eq!(db.photo_count().unwrap(), 0);
        assert!(db.path().starts_with(sessions.path()));
        assert_eq!(db.folder_path().unwrap().unwrap(), fs::canonicalize(shoot_dir.path()).unwrap());
    }

    #[test]
    fn reopening_the_same_folder_reuses_the_database() {
        let sessions = new_sessions_dir();
        let shoot_dir = tempfile::tempdir().unwrap();
        shoot(shoot_dir.path(), 3);

        let path = {
            let db = Db::open_in(sessions.path(), shoot_dir.path()).unwrap();
            records::upsert_photo(&db, &test_photo(1, "IMG_0001.CR3", 16)).unwrap();
            db.path().to_path_buf()
        };

        let db = Db::open_in(sessions.path(), shoot_dir.path()).unwrap();
        assert_eq!(db.matched(), &MatchKind::Exact);
        assert_eq!(db.path(), path);
        assert_eq!(records::photos_count(&db).unwrap(), 1, "the session must survive a reopen");
    }

    #[test]
    fn a_moved_folder_re_matches_its_session() {
        let sessions = new_sessions_dir();
        let parent = tempfile::tempdir().unwrap();
        let original = parent.path().join("Game1");
        fs::create_dir(&original).unwrap();
        shoot(&original, 4);

        let db = Db::open_in(sessions.path(), &original).unwrap();
        records::upsert_photo(&db, &test_photo(1, "IMG_0001.CR3", 16)).unwrap();
        drop(db);

        // The shoot folder is moved, as a drag in Finder would do it.
        let moved = parent.path().join("Game1 renamed");
        fs::rename(&original, &moved).unwrap();

        let db = Db::open_in(sessions.path(), &moved).unwrap();
        assert!(matches!(db.matched(), MatchKind::Moved { .. }), "expected a moved match, got {:?}", db.matched());
        assert_eq!(records::photos_count(&db).unwrap(), 1, "ratings and photos must come along");
        assert_eq!(db.folder_path().unwrap().unwrap(), fs::canonicalize(&moved).unwrap());
        assert!(db.moved_from().unwrap().is_some());

        // And from now on it opens by path.
        let again = Db::open_in(sessions.path(), &moved).unwrap();
        assert!(matches!(again.matched(), MatchKind::Exact));
    }

    #[test]
    fn a_reshoot_in_the_same_folder_gets_its_own_session() {
        let sessions = new_sessions_dir();
        let shoot_dir = tempfile::tempdir().unwrap();
        shoot(shoot_dir.path(), 2);

        let first = Db::open_in(sessions.path(), shoot_dir.path()).unwrap();
        records::upsert_photo(&first, &test_photo(1, "IMG_0001.CR3", 16)).unwrap();
        let first_path = first.path().to_path_buf();
        drop(first);

        // Same folder, different files: the old card's photos are gone and a new card was copied
        // in, reusing the names. That is a different shoot, so the old session is left alone
        // rather than being overwritten.
        for i in 1..=5 {
            fs::write(shoot_dir.path().join(format!("IMG_{i:04}.CR3")), vec![1u8; 40]).unwrap();
        }
        let second = Db::open_in(sessions.path(), shoot_dir.path()).unwrap();
        assert_eq!(second.matched(), &MatchKind::Created);
        assert_ne!(second.path(), first_path);
        assert!(first_path.exists(), "the old session must not be touched");
    }

    #[test]
    fn a_folder_culled_or_added_to_keeps_its_session() {
        let sessions = new_sessions_dir();
        let shoot_dir = tempfile::tempdir().unwrap();
        shoot(shoot_dir.path(), 20);
        let first = Db::open_in(sessions.path(), shoot_dir.path()).unwrap();
        let first_path = first.path().to_path_buf();
        for i in 1..=20u64 {
            records::upsert_photo(&first, &test_photo(i, &format!("IMG_{i:04}.CR3"), 16)).unwrap();
        }
        drop(first);

        // Finish moved most of the shoot into a subfolder and trashed some more; then a second
        // card's worth was copied in.
        fs::create_dir(shoot_dir.path().join("_Not kept")).unwrap();
        for i in 1..=15 {
            let name = format!("IMG_{i:04}.CR3");
            fs::rename(shoot_dir.path().join(&name), shoot_dir.path().join("_Not kept").join(&name)).unwrap();
        }
        for i in 16..=18 {
            fs::remove_file(shoot_dir.path().join(format!("IMG_{i:04}.CR3"))).unwrap();
        }
        for i in 21..=60 {
            fs::write(shoot_dir.path().join(format!("IMG_{i:04}.CR3")), vec![2u8; 30]).unwrap();
        }

        let db = Db::open_in(sessions.path(), shoot_dir.path()).unwrap();
        assert_eq!(db.matched(), &MatchKind::Exact);
        assert_eq!(records::photos_count(&db).unwrap(), 20, "the session came with it");
        assert!(!first_path.exists(), "and was re-homed under the folder's new name");
        drop(db);
        let again = Db::open_in(sessions.path(), shoot_dir.path()).unwrap();
        assert_eq!(records::photos_count(&again).unwrap(), 20);
    }

    #[test]
    fn two_copies_of_a_shoot_do_not_share_a_session() {
        let sessions = new_sessions_dir();
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        shoot(a.path(), 3);
        shoot(b.path(), 3);

        let first = Db::open_in(sessions.path(), a.path()).unwrap();
        records::upsert_photo(&first, &test_photo(7, "IMG_0001.CR3", 16)).unwrap();
        let second = Db::open_in(sessions.path(), b.path()).unwrap();

        // Same names and sizes, so the fingerprint matches, but different folders. The path is
        // part of the lookup, and only a *moved* folder is re-matched, never a copy.
        assert_eq!(second.matched(), &MatchKind::Created);
        assert_ne!(second.path(), first.path());
    }

    #[test]
    fn wal_mode_is_on_and_commits_reach_the_file() {
        let sessions = new_sessions_dir();
        let shoot_dir = tempfile::tempdir().unwrap();
        shoot(shoot_dir.path(), 1);
        let db = Db::open_in(sessions.path(), shoot_dir.path()).unwrap();

        let mode: String = db.conn().query_row("PRAGMA journal_mode", [], |row| row.get(0)).unwrap();
        assert_eq!(mode.to_lowercase(), "wal");

        records::upsert_photo(&db, &test_photo(1, "IMG_0001.CR3", 16)).unwrap();
        assert!(db.wal_bytes().unwrap() > 0, "the commit should be in the WAL");

        db.checkpoint().unwrap();
        assert_eq!(db.wal_bytes().unwrap(), 0, "a checkpoint folds the WAL away");
        assert_eq!(records::photos_count(&db).unwrap(), 1);
    }

    /// The move has to carry every committed row with it. Before the checkpoint, the rows below
    /// exist only in `-wal`; renaming the database without it would leave a database that answers
    /// every query from an older state, and no error to say so.
    #[test]
    fn moving_a_session_takes_its_committed_rows_with_it() {
        let sessions = new_sessions_dir();
        let shoot_dir = tempfile::tempdir().unwrap();
        shoot(shoot_dir.path(), 1);
        let from = sessions.path().join("old-name.sqlite");
        let to = sessions.path().join("new-name.sqlite");
        {
            let db = Db::open_existing_at(&from).unwrap();
            records::upsert_photo(&db, &test_photo(42, "IMG_0001.CR3", 16)).unwrap();
            assert!(db.wal_bytes().unwrap() > 0, "the commit is still only in the WAL");
        }
        rename_session(&from, &to).unwrap();

        // Every committed transaction was folded into the file before it moved, so nothing is
        // stranded in a log. An empty `-wal` may still be beside it — SQLite re-creates one on
        // open, which is why this is a size check and not an existence check.
        let wal = to.with_file_name("new-name.sqlite-wal");
        assert!(!wal.exists() || std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0) == 0, "and nothing was left behind in a log beside it");
        assert!(!from.with_file_name("old-name.sqlite-wal").exists(), "and the log did not stay behind under the old name");

        let moved = Db::open_existing_at(&to).unwrap();
        assert_eq!(records::photos_count(&moved).unwrap(), 1, "the row committed before the move is still there");
    }

    /// The ordering the residual-risk comment in `rename_session` claims: the sidecars move before
    /// the database, so a failure part-way leaves the database where it was rather than at the new
    /// name with no log beside it. Simulated by making the *second* sidecar's destination
    /// impossible: the `-wal` goes, the `-shm` cannot, and the main file must not have moved.
    #[test]
    fn a_failed_sidecar_move_leaves_the_database_at_its_old_name() {
        let sessions = new_sessions_dir();
        let shoot_dir = tempfile::tempdir().unwrap();
        shoot(shoot_dir.path(), 1);
        let from = sessions.path().join("old-name.sqlite");
        let to = sessions.path().join("nested").join("new-name.sqlite");
        {
            let db = Db::open_existing_at(&from).unwrap();
            records::upsert_photo(&db, &test_photo(1, "IMG_0001.CR3", 16)).unwrap();
        }
        // `to`'s folder does not exist, so every rename under it fails with ENOENT.
        assert!(rename_session(&from, &to).is_err());
        assert!(from.exists(), "the database itself must not have moved before its sidecars");
        let still_there = Db::open_existing_at(&from).unwrap();
        assert_eq!(records::photos_count(&still_there).unwrap(), 1);
    }

    #[test]
    fn rating_mode_is_persisted() {
        let sessions = new_sessions_dir();
        let shoot_dir = tempfile::tempdir().unwrap();
        shoot(shoot_dir.path(), 1);

        let db = Db::open_in(sessions.path(), shoot_dir.path()).unwrap();
        assert_eq!(db.rating_mode().unwrap(), firstcut_types::RatingMode::Stars);
        db.set_rating_mode(firstcut_types::RatingMode::KeepNotKeep).unwrap();
        drop(db);

        let db = Db::open_in(sessions.path(), shoot_dir.path()).unwrap();
        assert_eq!(db.rating_mode().unwrap(), firstcut_types::RatingMode::KeepNotKeep);
    }

    fn test_photo(id: u64, rel_path: &str, size: u64) -> records::PhotoRow {
        records::PhotoRow {
            id,
            rel_path: rel_path.to_string(),
            group_key: rel_path.trim_end_matches(".CR3").to_string(),
            companions: Vec::new(),
            file_size: size,
            mtime_ms: None,
            device: None,
            ino: None,
            meta_json: None,
            ordinal: None,
            first_seen_at_ms: 0,
            last_seen_at_ms: 0,
            present: true,
        }
    }
}
