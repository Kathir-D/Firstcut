//! Owner: core-store. The `Session` object (docs/contracts/session-api.md).
//!
//! One object that ties the ladder together: firstcut-meta scans, firstcut-batching orders and
//! batches, firstcut-catalog persists, and `firstcut-xmp` mirrors every rating into a sidecar. It
//! owns the session database and is the only thing that writes SQL through it. Ported verbatim
//! from v1 `firstcut_core::session` at the M1 port; only the imports moved to the ladder crates.
//!
//! The three rules that shape the design:
//!
//! * **A rating keystroke returns in under a millisecond** (docs/contracts/session-api.md). The
//!   rating goes into the WAL in one synchronous transaction; the sidecar is handed to
//!   [`XmpWriter`], which debounces it onto a background thread. Nothing on the caller's thread
//!   touches a photo file.
//! * **Originals are never modified.** No code path in this file opens a photo for writing. A
//!   rating can only reach a sidecar, which is a separate file Firstcut creates.
//! * **A renamed file keeps its rating** (REV-68). `PhotoId` is a hash of the path, so a rename
//!   would lose the rating; [`Session::reconcile`] reattaches rows by content fingerprint when it
//!   finds a row whose path is gone and a new path with the same bytes.
//!
//! The session is shared across threads — the UI calls it while the XMP writer runs — so every
//! mutation goes through the same `Mutex`. The catalog's `Db` has its own connection lock inside,
//! and `firstcut_catalog::records` keeps each of its statements to one lock acquisition so the two
//! never deadlock.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use firstcut_batching::batch::visual::VisualSig;
use firstcut_batching::batch::{Batch, batch_mode};
use firstcut_catalog::records::{BatchRow, HistoryEntry, PhotoRow, RatingRow, RatingWrite, VisitedRow};
use firstcut_catalog::{Db, MatchKind, StoreError, records};
use firstcut_meta::meta::{PhotoMeta, ScanResult, scan_folder};
use firstcut_types::{BatchId, BatchingMode, PhotoId, Rating, RatingMode, Tier};
use firstcut_xmp::xmp::writer::{ErrorSink, PendingWrite, XmpWriter};
use firstcut_xmp::xmp::{XmpMapping, read_sidecar, sidecar_path};

pub type Result<T> = std::result::Result<T, SessionError>;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("{0}")]
    Store(#[from] StoreError),

    #[error("no such folder: {0}")]
    FolderNotFound(PathBuf),

    #[error("not a folder: {0}")]
    NotAFolder(PathBuf),

    #[error("cannot scan {path}: {reason}")]
    Scan { path: PathBuf, reason: String },

    /// Undo Finish was asked for a run that cannot be reversed.
    #[error("{0}")]
    CannotUndo(String),

    /// The session database was written by a newer Firstcut. Refused rather than downgraded.
    #[error("session database is schema version {found}, this build only understands up to {max}")]
    NewerSchema { found: i64, max: i64 },
}

impl From<ScanErrorLike> for SessionError {
    fn from(err: ScanErrorLike) -> SessionError {
        match err {
            ScanErrorLike::FolderNotFound(path) => SessionError::FolderNotFound(path),
            ScanErrorLike::NotAFolder(path) => SessionError::NotAFolder(path),
            ScanErrorLike::Io { path, reason } => SessionError::Scan { path, reason },
        }
    }
}

/// The scanner's error, flattened so `Session` does not have to name the scan module's type in
/// its own error enum, which would leak it into the FFI surface.
#[derive(Debug)]
pub enum ScanErrorLike {
    FolderNotFound(PathBuf),
    NotAFolder(PathBuf),
    Io { path: PathBuf, reason: String },
}

impl From<firstcut_meta::meta::ScanError> for ScanErrorLike {
    fn from(err: firstcut_meta::meta::ScanError) -> Self {
        use firstcut_meta::meta::ScanError;
        match err {
            ScanError::FolderNotFound(path) => ScanErrorLike::FolderNotFound(path),
            ScanError::NotAFolder(path) => ScanErrorLike::NotAFolder(path),
            ScanError::Io { path, source } => ScanErrorLike::Io { path, reason: source.to_string() },
        }
    }
}

/// Where the user is: which batch, which photo inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub batch: BatchId,
    pub photo: PhotoId,
}

/// One rating change, with everything undo needs to put it back (todo.md §6.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    /// Monotonic across the session, so the app can order changes it has already seen.
    pub id: u64,
    pub photo: PhotoId,
    pub batch: BatchId,
    /// The batch position the change was made in, so `undo` can navigate back across batches.
    pub batch_index: u32,
    pub before: Rating,
    pub after: Rating,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionSnapshot {
    pub folder: String,
    /// In capture order, which is `ordinal`, not `rel_path`.
    pub photos: Vec<PhotoMeta>,
    pub batches: Vec<Batch>,
    pub ratings: HashMap<u64, Rating>,
    pub visited: HashSet<u64>,
    pub cursor: Option<Cursor>,
    pub last_photo_in_batch: HashMap<u64, u64>,
    /// Files found but not understood, with the reason (todo.md §8).
    pub skipped: Vec<firstcut_meta::meta::Skipped>,
}

/// What one reconcile pass over a fresh scan found.
#[derive(Debug, Default)]
pub struct Reconciled {
    /// (old id, new id) for every file recognised as a rename: its state has already been carried
    /// to the new id (REV-68).
    pub moved: Vec<(u64, u64)>,
    /// A *different* capture that arrived under a name the session already knew, keyed by the id
    /// (which is the name). The departed photograph's rating has been dropped; `Swapped` keeps
    /// just enough of it to recognise its own sidecar and refuse to re-import that as if it were
    /// the new capture's.
    pub swapped: HashMap<u64, Swapped>,
}

/// The departed photograph's stars and label, held only for the sidecar-import pass that follows
/// the reconcile that reset it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Swapped {
    pub stars: u8,
    pub label: Option<firstcut_types::ColorLabel>,
}

/// What the session tells the app about (docs/contracts/session-api.md).
pub trait SessionListener: Send + Sync {
    /// Only unvisited batches can differ: a batch the user has been in is frozen. Called with the
    /// session's lock held, so a listener must not call back into the session.
    fn batches_changed(&self, batches: Vec<Batch>);
    /// FSEvents: files were added or removed.
    fn files_changed(&self);
    fn xmp_error(&self, photo: PhotoId, message: String);
    /// The folder moved since the last time this shoot was opened.
    fn session_moved(&self, from: String) {
        let _ = from;
    }
}

/// A listener that does nothing, for tests and for a session opened without one.
pub struct NoListener;

impl SessionListener for NoListener {
    fn batches_changed(&self, _batches: Vec<Batch>) {}
    fn files_changed(&self) {}
    fn xmp_error(&self, _photo: PhotoId, _message: String) {}
}

/// Whether and how ratings are mirrored to `.xmp` sidecars (Settings → Metadata, todo.md §9.8).
///
/// Sidecars are the only thing Firstcut ever writes beside a photo, and never into the photo
/// itself, so these switches decide *whether* a sidecar appears, never whether an original changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmpSettings {
    /// Off: ratings live only in the session database.
    pub write_sidecars: bool,
    /// JPEG/HEIF/PNG/TIFF photos get a sidecar too. Off leaves them without one.
    pub sidecars_for_non_raw: bool,
}

impl Default for XmpSettings {
    fn default() -> XmpSettings {
        XmpSettings { write_sidecars: true, sidecars_for_non_raw: true }
    }
}

/// What the app's settings say about a session, applied before the session does any work. The
/// settings file is the record (v1 `AppModel.open`), so these must be in place before the open
/// re-queues a sidecar: "write sidecars off" has to hold from the first write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSettings {
    /// On open, the starting modes of a folder whose first-open prompt has not been answered; a
    /// folder that has its own answer keeps it. `None` keeps what the session's database has
    /// (tools that have no settings file).
    pub rating_mode: Option<RatingMode>,
    pub batching_mode: Option<BatchingMode>,
    pub keep_stars: u8,
    pub xmp: XmpSettings,
    pub mapping: XmpMapping,
}

impl Default for SessionSettings {
    fn default() -> SessionSettings {
        SessionSettings {
            rating_mode: None,
            batching_mode: None,
            keep_stars: firstcut_types::KEEP_STARS,
            xmp: XmpSettings::default(),
            mapping: XmpMapping::default(),
        }
    }
}

/// The state behind the `Mutex`. Split out so the lock is held for one operation at a time and the
/// public methods stay readable.
struct State {
    db: Db,
    /// The scan, by id, so `snapshot` and the batcher can look a photo up without re-reading.
    photos: HashMap<u64, PhotoMeta>,
    /// Capture order, as ids. The `photos` map is unordered, so this is what "in order" means.
    order: Vec<PhotoId>,
    /// Batch rows in index order, kept in step with the database.
    batches: Vec<Batch>,
    /// Signatures submitted by the pipeline so far. Never persisted: they are re-derived from
    /// the thumbnails on the next open.
    sigs: HashMap<PhotoId, VisualSig>,
    skipped: Vec<firstcut_meta::meta::Skipped>,
    /// One `Change` per rating call, handed out in order so the app can detect a stale one.
    change_seq: u64,
    rating_mode: RatingMode,
    batching_mode: BatchingMode,
    /// Stars that make a keep in stars mode (4 or 5). Set by the app from Settings on open and on
    /// every change; not persisted, the app's setting is the record.
    keep_stars: u8,
    mapping: XmpMapping,
    xmp: XmpSettings,
}

pub struct Session {
    folder: PathBuf,
    state: Mutex<State>,
    listener: Arc<dyn SessionListener>,
    writer: Arc<XmpWriter>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("folder", &self.folder)
            .field("photos", &self.state().photos.len())
            .field("batches", &self.state().batches.len())
            .finish()
    }
}

/// Forwards writer failures to the listener, which is where `SessionListener::xmp_error` lives.
struct ListenerSink(Arc<dyn SessionListener>);

impl ErrorSink for ListenerSink {
    fn xmp_error(&self, photo_id: u64, message: String) {
        self.0.xmp_error(PhotoId(photo_id), message);
    }
}

impl Session {
    /// Opens a shoot: scan, order, provisional batches, restore the database.
    ///
    /// `sessions_dir` is where the database lives; the app passes
    /// `store::sessions_dir()`. Tests pass a temporary directory so they never touch the user's
    /// real sessions.
    pub fn open_in(folder: &Path, sessions_dir: &Path, listener: Arc<dyn SessionListener>) -> Result<Session> {
        Session::open_with(folder, sessions_dir, listener, &SessionSettings::default())
    }

    /// [`Session::open_in`] with the app's settings in force from the first write.
    pub fn open_with(folder: &Path, sessions_dir: &Path, listener: Arc<dyn SessionListener>, settings: &SessionSettings) -> Result<Session> {
        let scan = scan_folder(folder).map_err(ScanErrorLike::from)?;
        let session = Session::from_scan_with(scan, folder, sessions_dir, listener, settings)?;
        if session.tidy_killed_finish()? {
            session.rescan()?;
        }
        Ok(session)
    }

    /// [`Session::open_in`] against the user's real sessions directory.
    pub fn open(folder: &Path, listener: Arc<dyn SessionListener>) -> Result<Session> {
        let sessions = firstcut_catalog::sessions_dir()?;
        Session::open_in(folder, &sessions, listener)
    }

    /// Opens a session from a scan that has already been made.
    ///
    /// [`Session::open_in`] scans the folder itself; this is the seam for a caller that has the
    /// scan already and wants it timed, counted or checked separately — `firstcut bench --folder`
    /// splits its phases along this line, so "scan" and "session" there add up to one open with
    /// nothing counted twice. Everything from the database down is the production path:
    /// `Db::open_in` (create or match), `reconcile` (the insert, and the rename reconciliation a
    /// re-open does), the one-shot sidecar import a first open does, and `rebatch` (order, batch,
    /// the batch rows).
    pub fn from_scan(scan: ScanResult, folder: &Path, sessions_dir: &Path, listener: Arc<dyn SessionListener>) -> Result<Session> {
        Session::from_scan_with(scan, folder, sessions_dir, listener, &SessionSettings::default())
    }

    /// [`Session::from_scan`] with the app's settings in force from the first write.
    pub fn from_scan_with(
        scan: ScanResult,
        folder: &Path,
        sessions_dir: &Path,
        listener: Arc<dyn SessionListener>,
        settings: &SessionSettings,
    ) -> Result<Session> {
        let db = Db::open_in(sessions_dir, folder)?;
        if !db.setup_done()? {
            if let Some(mode) = settings.rating_mode
                && db.rating_mode()? != mode
            {
                db.set_rating_mode(mode)?;
            }
            if let Some(mode) = settings.batching_mode
                && db.batching_mode()? != mode
            {
                db.set_batching_mode(mode)?;
            }
        }
        if let MatchKind::Moved { from } = db.matched() {
            listener.session_moved(from.display().to_string());
        }

        let writer = Arc::new(XmpWriter::new(Arc::new(ListenerSink(Arc::clone(&listener)))));
        let mut state = State {
            rating_mode: db.rating_mode()?,
            batching_mode: db.batching_mode()?,
            keep_stars: firstcut_types::clamp_keep_stars(settings.keep_stars),
            db,
            photos: HashMap::new(),
            order: Vec::new(),
            batches: Vec::new(),
            sigs: HashMap::new(),
            skipped: scan.skipped,
            change_seq: 0,
            mapping: settings.mapping.clone(),
            xmp: settings.xmp.clone(),
        };
        // `reconcile` rather than `ingest`: a file renamed in Finder while the app was closed must
        // keep its rating, exactly as one renamed while it is open does. (For a new database there
        // is nothing to match, and `reconcile` is `ingest`.) It also refuses to lend a rating to a
        // *different* capture that arrived under a known name.
        let reconciled = state.reconcile(scan.photos)?;
        // A photograph rated outside Firstcut (Lightroom, an earlier Firstcut whose database is
        // gone) has its rating in a sidecar. Read it for every photograph this session has no
        // rating of its own for — on a first open that is all of them, and on a re-open it is
        // whatever arrived or was rated elsewhere since (todo.md §11, §0.5's bug review).
        let photos: Vec<PhotoMeta> = state.photos.values().cloned().collect();
        import_new_ratings_from_sidecars(&state.db, folder, &photos, &reconciled.swapped)?;

        // The session is shared across threads — the UI calls it while the XMP writer runs — so
        // every mutation goes through this one lock. A public method that needs the lock twice
        // must take it once and work from the guard, or it deadlocks against itself.
        let session =
            Session { folder: std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf()), state: Mutex::new(state), listener, writer };
        // Provisional batches from metadata alone, restored against anything the previous session
        // already froze. Without this the app would open a shoot with no batches at all.
        {
            let mut state = session.state();
            state.batches = state.rebatch().unwrap_or_default();
        }
        // A sidecar write the last session was interrupted between is re-queued here, so at most
        // one debounce window of work is repeated and never lost.
        session.requeue_pending_writes()?;
        Ok(session)
    }

    /// The canonical shoot folder.
    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// New, the same place, or re-matched after a move. Swift shows a note when it is `Moved`.
    #[must_use]
    pub fn matched(&self) -> MatchKind {
        self.state().db.matched().clone()
    }

    #[must_use]
    pub fn rating_mode(&self) -> RatingMode {
        self.state().rating_mode
    }

    /// The keep threshold in stars mode: 4 ("4 and 5 stars") or 5 ("only 5 stars"). Finish and
    /// the tier counts use it, so they agree with what the filmstrip shows.
    pub fn keep_stars(&self) -> u8 {
        self.state().keep_stars
    }

    /// Sets the keep threshold; clamped to 4…5.
    pub fn set_keep_stars(&self, stars: u8) {
        self.state().keep_stars = firstcut_types::clamp_keep_stars(stars);
    }

    /// Switches modes. Existing data is preserved and mapped, never rewritten
    /// (todo.md §6): the stored rating keeps both the stars and the keep flag, and only the display
    /// changes. See `store::rating::display_rating`.
    pub fn set_rating_mode(&self, mode: RatingMode) -> Result<()> {
        {
            let mut state = self.state();
            state.db.set_rating_mode(mode)?;
            state.rating_mode = mode;
        }
        // Ratings written under the old mode may have sidecars with the old spelling, so they are
        // re-queued rather than left showing a stale value in Lightroom. This has to happen after
        // the lock is released, because re-queueing takes it again.
        self.requeue_pending_writes()?;
        Ok(())
    }

    /// How this folder is cut into batches.
    #[must_use]
    pub fn batching_mode(&self) -> BatchingMode {
        self.state().batching_mode
    }

    /// Switches between plays and bursts and re-cuts the batches the user has not been in.
    /// Visited batches stay as they are, and no rating is touched.
    pub fn set_batching_mode(&self, mode: BatchingMode) -> Result<()> {
        let mut state = self.state();
        if state.batching_mode == mode {
            return Ok(());
        }
        state.db.set_batching_mode(mode)?;
        state.batching_mode = mode;
        if let Some(batches) = state.rebatch() {
            state.batches = batches;
        }
        Ok(())
    }

    /// Whether this folder has its own answer to the first-open prompt.
    #[must_use]
    pub fn setup_done(&self) -> bool {
        // An unreadable flag must not put a prompt in front of a shoot that was culled before.
        self.state().db.setup_done().unwrap_or(true)
    }

    /// Records the answer to the first-open prompt. The batch on screen counts as seen from the
    /// moment the folder opens, so a different cut has to forget that first: until the prompt is
    /// answered nothing was culled.
    ///
    /// The cut is made again even when the mode is the same: a folder that was closed at the
    /// prompt can hold a batch that an earlier default made.
    pub fn complete_setup(&self, batching: BatchingMode, rating: RatingMode) -> Result<()> {
        if self.state().db.setup_done()? {
            self.set_batching_mode(batching)?;
        } else {
            let mut state = self.state();
            records::clear_visited(&state.db)?;
            state.db.set_batching_mode(batching)?;
            state.batching_mode = batching;
            if let Some(batches) = state.rebatch() {
                state.batches = batches;
            }
        }
        if self.rating_mode() != rating {
            self.set_rating_mode(rating)?;
        }
        self.state().db.set_setup_done()?;
        Ok(())
    }

    /// How ratings are spelled in XMP (docs/contracts/session-api.md `XmpMapping`).
    pub fn set_xmp_mapping(&self, mapping: XmpMapping) {
        let changed = {
            let mut state = self.state();
            let changed = state.mapping != mapping;
            state.mapping = mapping;
            changed
        };
        // A different spelling of a Keep changes what the existing sidecars should say.
        if changed {
            let _ = self.write_all_sidecars();
        }
    }

    /// Brings an open session in line with the app's settings. Only what differs is changed, so
    /// calling it with the settings the session already has writes nothing.
    pub fn apply_settings(&self, settings: &SessionSettings) -> Result<()> {
        self.set_keep_stars(settings.keep_stars);
        if let Some(mode) = settings.rating_mode
            && self.rating_mode() != mode
        {
            self.set_rating_mode(mode)?;
        }
        if let Some(mode) = settings.batching_mode {
            self.set_batching_mode(mode)?;
        }
        self.set_xmp_mapping(settings.mapping.clone());
        self.set_xmp_settings(settings.xmp.clone())
    }

    /// Whether sidecars are written at all, and for which kinds of file. Ratings already in the
    /// database are re-queued, so turning sidecars on writes the ones that were skipped.
    pub fn set_xmp_settings(&self, settings: XmpSettings) -> Result<()> {
        let changed = {
            let mut state = self.state();
            let changed = state.xmp != settings;
            state.xmp = settings;
            changed
        };
        if changed {
            self.write_all_sidecars()?;
        }
        Ok(())
    }

    /// Queues a sidecar for every photo that has a rating. Idempotent (a write merges), which is
    /// what makes it safe to run whenever a setting that could add sidecars changes: the pending
    /// flag is cleared when a write is *queued*, so a skipped one has to be rebuilt from the
    /// ratings themselves rather than from the queue.
    fn write_all_sidecars(&self) -> Result<()> {
        let (ratings, mode, mapping, keep_stars) = {
            let state = self.state();
            (records::ratings(&state.db)?, state.rating_mode, state.mapping.clone(), state.keep_stars)
        };
        for (id, rating) in ratings {
            if rating.is_neutral() {
                continue;
            }
            // The rating as displayed, exactly as `record_rating` writes it: the raw value would
            // write a keep made in keep mode as 0 stars in stars mode.
            let shown = firstcut_types::display_rating_at(&rating, mode, keep_stars);
            self.queue_sidecar(PhotoId(id), &mapping.values_for(shown, mode));
        }
        Ok(())
    }

    /// Everything the UI draws from, in one value.
    pub fn snapshot(&self) -> SessionSnapshot {
        let state = self.state();
        let by_id: HashMap<u64, &PhotoMeta> = state.photos.iter().map(|(id, meta)| (*id, meta)).collect();
        let photos: Vec<PhotoMeta> = state.order.iter().filter_map(|id| by_id.get(&id.0).map(|meta| (*meta).clone())).collect();
        SessionSnapshot {
            folder: self.folder.display().to_string(),
            photos,
            batches: state.batches.clone(),
            ratings: records::ratings(&state.db).unwrap_or_default(),
            visited: records::visited_batch_ids(&state.db).unwrap_or_default(),
            cursor: read_cursor(&state.db).ok().flatten(),
            last_photo_in_batch: records::visited(&state.db)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|row: VisitedRow| row.last_photo_id.map(|id| (row.batch_id, id)))
                .collect(),
            skipped: state.skipped.clone(),
        }
    }

    /// The photos that could not be read, with the reason (todo.md §8).
    #[must_use]
    pub fn skipped(&self) -> Vec<firstcut_meta::meta::Skipped> {
        self.state().skipped.clone()
    }

    /// Submits visual signatures from the pipeline, which may re-batch the unvisited batches.
    ///
    /// The pipeline sends them in chunks as thumbnails finish, so this is called repeatedly and
    /// only fires the listener when the boundaries actually moved. Visited batches are frozen
    /// (todo.md §5.4): a batch the user is in is never re-cut under them.
    pub fn submit_visual_sigs(&self, sigs: Vec<(PhotoId, VisualSig)>) {
        let mut state = self.state();
        for (id, sig) in sigs {
            state.sigs.insert(id, sig);
        }
        let Some(batches) = state.rebatch() else {
            return;
        };
        if batches == state.batches {
            return;
        }
        state.batches = batches.clone();
        // Told while the lock is held, so the listener hears re-batches in the order they happened.
        self.listener.batches_changed(batches);
    }

    /// How many photos have a visual signature so far.
    #[must_use]
    pub fn visual_sig_count(&self) -> usize {
        self.state().sigs.len()
    }

    /// Records a rating. Returns the change, which carries what undo needs.
    ///
    /// The database write is synchronous and the sidecar write is debounced, so this returns in
    /// the time one WAL transaction takes. A photo that is not in this session is still rated: the
    /// contract says the "only rate in the current batch" rule is enforced by app-logic, not here.
    pub fn set_rating(&self, photo: PhotoId, rating: Rating) -> Result<Change> {
        self.set_rating_with(photo, rating, None, None)
    }

    /// The `PhotoMeta`-shaped form the FFI layer uses, so Swift can set stars, flag, label and
    /// keep in one call.
    pub fn set_rating_with(
        &self,
        photo: PhotoId,
        rating: Rating,
        flag: Option<firstcut_types::Flag>,
        label: Option<firstcut_types::ColorLabel>,
    ) -> Result<Change> {
        let mut state = self.state();
        let mut rating = rating;
        if let Some(flag) = flag {
            rating.flag = flag;
        }
        if label.is_some() {
            rating.label = label;
        }
        let (change, values, _) = Self::record_rating(&mut state, photo, rating, None)?;
        drop(state);

        // A rating that clears everything removes the sidecar's values rather than leaving a
        // stale rating behind, so the queued write still happens.
        self.queue_sidecar(photo, &values);
        Ok(change)
    }

    /// Rates several photos as **one** change: one undo puts every one of them back.
    ///
    /// This is what "Reject whole batch" (an opt-in setting, off by default) writes. Each photo is
    /// still its own rating, sidecar and history row; the rows share a group so that undo and redo
    /// treat them as the single action the user took. A photo whose rating would not change is
    /// left out, so undoing never "restores" a value that was never replaced.
    pub fn set_ratings(&self, ratings: &[(PhotoId, Rating)]) -> Result<Vec<Change>> {
        let mut state = self.state();
        let mut changes = Vec::with_capacity(ratings.len());
        let mut sidecars = Vec::with_capacity(ratings.len());
        let mut group = None;
        for &(photo, rating) in ratings {
            let before = records::rating_of(&state.db, photo.0)?.map_or_else(Rating::neutral, |row| row.rating);
            if before == rating {
                continue;
            }
            let (change, values, seq) = Self::record_rating(&mut state, photo, rating, group)?;
            if group.is_none() {
                records::start_history_group(&state.db, seq)?;
                group = Some(seq);
            }
            changes.push(change);
            sidecars.push((photo, values));
        }
        drop(state);
        for (photo, values) in &sidecars {
            self.queue_sidecar(*photo, values);
        }
        Ok(changes)
    }

    /// Writes one rating and its history row, and returns the change, the sidecar values and the
    /// row's `seq`. The caller queues the sidecar once the state lock is released.
    fn record_rating(
        state: &mut State,
        photo: PhotoId,
        rating: Rating,
        group_id: Option<i64>,
    ) -> Result<(Change, firstcut_xmp::xmp::document::XmpValues, i64)> {
        let before = records::rating_of(&state.db, photo.0)?.map_or_else(Rating::neutral, |row| row.rating);
        let (batch, batch_index) = state.batch_of(photo);

        // The XMP values are decided here and stored with the rating, so the pending row already
        // says exactly what the sidecar should end up as. That is what makes a crash between the
        // commit and the write recoverable: the value is in the database, not in memory.
        // The sidecar is the interoperability copy, so it gets the rating *as displayed* in the
        // current mode: a keep with no stars is 5 stars to Lightroom (todo.md §6). What is stored
        // stays as the user gave it — the display is a projection and writing it back would
        // persist a mode the user is not in (`store::rating::display_rating`).
        let shown = firstcut_types::display_rating_at(&rating, state.rating_mode, state.keep_stars);
        let values = state.mapping.values_for(shown, state.rating_mode);
        records::write_rating(&state.db, &RatingWrite { photo_id: photo.0, rating, xmp_rating: values.rating, xmp_label: values.label.clone() })?;

        state.change_seq += 1;
        let change = Change { id: state.change_seq, photo, batch, batch_index, before, after: rating };
        let seq = records::push_history(
            &state.db,
            &HistoryEntry {
                seq: 0,
                photo_id: photo.0,
                batch_id: batch.0,
                batch_index: i64::from(batch_index),
                before,
                after: rating,
                at_ms: firstcut_catalog::now_ms(),
                undone: false,
                group_id,
            },
        )?;
        Ok((change, values, seq))
    }

    /// Reverts the newest change, or `None` when there is nothing to undo.
    ///
    /// A grouped change ([`Self::set_ratings`]) is reverted whole; this reports the last photo of
    /// it. Callers that show ratings should use [`Self::undo_step`], which reports every photo.
    pub fn undo(&self) -> Option<Change> {
        self.undo_step().pop()
    }

    /// Re-applies the newest undone change, or `None` when there is nothing to redo. Grouped
    /// changes as in [`Self::undo`].
    pub fn redo(&self) -> Option<Change> {
        self.redo_step().pop()
    }

    /// Reverts one step — a single rating, or every rating of one grouped change — and reports
    /// each photo it put back, in the order it did so. Empty when there is nothing to undo.
    pub fn undo_step(&self) -> Vec<Change> {
        self.apply_history(firstcut_catalog::records::next_undo_step, true)
    }

    /// Re-applies one undone step, as [`Self::undo_step`].
    pub fn redo_step(&self) -> Vec<Change> {
        self.apply_history(firstcut_catalog::records::next_redo_step, false)
    }

    fn apply_history(&self, pick: fn(&Db) -> firstcut_catalog::Result<Vec<HistoryEntry>>, undoing: bool) -> Vec<Change> {
        let entries = {
            let state = self.state();
            let entries = pick(&state.db).unwrap_or_default();
            // The user cannot see these photos, and their sidecars moved with them. The step stays
            // in the history, so it is there again after Undo Finish.
            if self.finish_took_one_of(&state, &entries) {
                return Vec::new();
            }
            entries
        };
        let mut changes = Vec::with_capacity(entries.len());
        for entry in entries {
            match self.apply_history_entry(entry, undoing) {
                Some(change) => changes.push(change),
                None => break,
            }
        }
        changes
    }

    /// Whether a Finish run moved one of these photos out of the shoot, and it is still away.
    fn finish_took_one_of(&self, state: &State, entries: &[HistoryEntry]) -> bool {
        let away: Vec<u64> = entries.iter().map(|entry| entry.photo_id).filter(|id| !state.order.contains(&PhotoId(*id))).collect();
        if away.is_empty() {
            return false;
        }
        let taken = records::sources_moved_by_finish(&state.db).unwrap_or_default();
        records::photos_in_order(&state.db).unwrap_or_default().iter().filter(|row| away.contains(&row.id)).any(|row| {
            let path = self.folder.join(&row.rel_path);
            taken.iter().any(|src| Path::new(src) == path)
        })
    }

    fn apply_history_entry(&self, entry: HistoryEntry, undoing: bool) -> Option<Change> {
        let mut state = self.state();
        // Undo puts the "before" value back; redo puts the "after" value back. The change reports
        // what the rating was when this call found it, which is the other end of the same pair.
        let after = if undoing { entry.before } else { entry.after };
        let current = records::rating_of(&state.db, entry.photo_id).ok().flatten().map_or_else(Rating::neutral, |row| row.rating);
        let shown = firstcut_types::display_rating_at(&after, state.rating_mode, state.keep_stars);
        let values = state.mapping.values_for(shown, state.rating_mode);
        records::write_rating(
            &state.db,
            &RatingWrite { photo_id: entry.photo_id, rating: after, xmp_rating: values.rating, xmp_label: values.label.clone() },
        )
        .ok()?;
        records::set_history_undone(&state.db, entry.seq, undoing).ok()?;
        state.change_seq += 1;
        let change = Change {
            id: state.change_seq,
            photo: PhotoId(entry.photo_id),
            batch: BatchId(entry.batch_id),
            batch_index: entry.batch_index.max(0) as u32,
            before: current,
            after,
        };
        drop(state);
        // The sidecar follows the database, so an undo also undoes what Lightroom would show.
        self.queue_sidecar(PhotoId(entry.photo_id), &values);
        Some(change)
    }

    /// Records where the user is, so reopening the shoot lands in the same place.
    pub fn set_cursor(&self, cursor: Cursor) -> Result<()> {
        let state = self.state();
        let batch_index = state.batches.iter().find(|b| b.id == cursor.batch).map_or(0, |b| b.index);
        records::set_cursor(
            &state.db,
            &records::CursorRow {
                batch_id: Some(cursor.batch.0),
                photo_id: Some(cursor.photo.0),
                batch_index: Some(i64::from(batch_index)),
                view: None,
                updated_at_ms: firstcut_catalog::now_ms(),
            },
        )?;
        // Leaving a batch is what freezes it: the user has seen it and has rated inside it.
        records::mark_visited(&state.db, cursor.batch.0, i64::from(batch_index), Some(cursor.photo.0))?;
        Ok(())
    }

    /// Marks a batch as seen, which also freezes it against re-batching (todo.md §5.4).
    ///
    /// Deliberately records no position: "seen" is not "the user was looking at the end of it",
    /// and writing the batch's last photo here would send them back to a frame they never
    /// reached. `set_cursor` is what records where they are.
    pub fn mark_visited(&self, batch: BatchId) -> Result<()> {
        let state = self.state();
        let index = state.batches.iter().find(|b| b.id == batch).map_or(0, |b| b.index);
        records::mark_visited(&state.db, batch.0, i64::from(index), None)?;
        Ok(())
    }

    /// Flushes the sidecar queue and checkpoints the WAL. Called on quit and on batch change.
    pub fn flush(&self) {
        self.writer.flush();
        let _ = self.state().db.checkpoint();
    }

    /// Re-reads the folder and reconciles by identity (REV-68).
    ///
    /// A `PhotoId` is a hash of the path, so a renamed file comes back from the scan as a brand new
    /// photo. Left alone its rating would be orphaned on the row for the old name, and the user
    /// would see their cull disappear because they renamed a file in Finder. The fix is to
    /// recognise that the file is the same one: `st_dev` + `st_ino` survive a rename within a
    /// volume, and the camera's `ShutterCount` plus size survive it anywhere. Whichever matches
    /// carries the rating, the history and the visited position over to the new id.
    pub fn rescan(&self) -> Result<ScanResult> {
        let scan = scan_folder(&self.folder).map_err(ScanErrorLike::from)?;
        let mut state = self.state();
        state.skipped = scan.skipped.clone();
        let photos = scan.photos.clone();
        let reconciled = state.reconcile(photos)?;
        // A card copied into the open shoot arrives rated — its sidecars travel with its files,
        // and not reading them here was the bug: the import used to run only when a session was
        // first created (todo.md §0.5, the bug review).
        let photos: Vec<PhotoMeta> = state.photos.values().cloned().collect();
        import_new_ratings_from_sidecars(&state.db, &self.folder, &photos, &reconciled.swapped)?;
        state.batches = state.rebatch().unwrap_or_else(|| state.batches.clone());
        if !reconciled.moved.is_empty() {
            // A rename moved photos, so the batches that referenced the old ids are stale.
            self.listener.batches_changed(state.batches.clone());
        }
        drop(state);
        self.listener.files_changed();
        Ok(scan)
    }

    /// Stops the writer, writing anything still pending. Called when the app quits.
    pub fn close(&self) {
        self.flush();
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Queues the sidecar write for one photo, and points the debouncer at its sidecar path.
    ///
    /// The rating itself is already committed; this only schedules the mirror, so a failure here
    /// is reported to the listener and nothing more.
    fn queue_sidecar(&self, photo: PhotoId, values: &firstcut_xmp::xmp::document::XmpValues) {
        let rel = {
            let state = self.state();
            // `photos` still knows a photo that left the folder; `order` does not. A sidecar for one
            // would be a stray file, and it would be in the way when Undo Finish brings its own back.
            let wanted = state.xmp.write_sidecars
                && state.order.contains(&photo)
                && state
                    .photos
                    .get(&photo.0)
                    .is_some_and(|meta| state.xmp.sidecars_for_non_raw || matches!(meta.kind, firstcut_meta::meta::FileKind::Raw(_)));
            if wanted { state.photos.get(&photo.0).map(|meta| meta.rel_path.clone()) } else { None }
        };
        let Some(rel) = rel else {
            // A photo the session has never seen has no path to write next to. The rating is safe
            // in the database, which is the source of truth.
            return;
        };
        self.writer.submit(PendingWrite { photo_id: photo.0, sidecar: self.folder.join(sidecar_path(&rel)), values: values.clone() });
    }

    /// Re-queues every rating the database still marks as unwritten.
    ///
    /// This is the crash-recovery path: a write that was pending when the app died is still in the
    /// database, so at most one debounce window of work is repeated and nothing is lost.
    fn requeue_pending_writes(&self) -> Result<()> {
        let pending = {
            let state = self.state();
            records::pending_xmp_writes(&state.db)?
        };
        for row in pending {
            self.queue_pending_row(row);
        }
        Ok(())
    }

    /// Rebuilds the queued write from a stored row, clearing the pending flag once it is queued.
    ///
    /// The row is marked written *before* the write happens, because the queue is in memory and
    /// the database is the thing that survives a crash. If the app dies between the two, the next
    /// open finds nothing pending and the sidecar is one rating behind — which the app repairs
    /// from the database when it next changes that photo. The reverse order would risk losing a
    /// rating entirely.
    fn queue_pending_row(&self, row: RatingRow) {
        let rating_mode = self.state().rating_mode;
        let mapping = self.state().mapping.clone();
        let values = firstcut_xmp::xmp::document::XmpValues { rating: row.xmp_rating, label: row.xmp_label.clone() };
        // A row with no stored values means "remove the rating"; the mapping still decides what
        // that is for the current mode.
        let values = if row.xmp_rating.is_none() && row.xmp_label.is_none() {
            let stored = row.rating;
            if rating_mode == RatingMode::Stars || stored.is_neutral() { values } else { mapping.values_for(stored, rating_mode) }
        } else {
            values
        };
        self.queue_sidecar(PhotoId(row.photo_id), &values);
        let _ = records::mark_xmp_written(&self.state().db, row.photo_id);
    }
}

/// The batches without the photos that left the folder. A batch that lost every photo is left out.
fn present_only(mut batches: Vec<Batch>, present: &std::collections::HashSet<PhotoId>) -> Vec<Batch> {
    for batch in &mut batches {
        batch.photo_ids.retain(|id| present.contains(id));
    }
    batches.retain(|batch| !batch.photo_ids.is_empty());
    batches
}

impl State {
    /// Folds a scan into the database, the id map and the ordinals.
    fn ingest(&mut self, photos: Vec<PhotoMeta>) -> firstcut_catalog::Result<()> {
        let now = firstcut_catalog::now_ms();
        let rows: Vec<PhotoRow> = photos.iter().map(|meta| photo_row(meta, now)).collect();
        records::upsert_photos(&self.db, &rows)?;
        self.absorb_missing(&photos);
        self.remember(photos);
        self.assign_ordinals();
        Ok(())
    }

    /// Marks the rows the scan did not see as absent, so a rating outlives a file that is
    /// temporarily off the card.
    fn absorb_missing(&mut self, photos: &[PhotoMeta]) {
        let present: Vec<u64> = photos.iter().map(|meta| meta.id.0).collect();
        let Ok(missing) = records::photos_not_in(&self.db, &present) else {
            return;
        };
        for row in missing {
            let _ = records::set_photo_present(&self.db, row.id, false);
        }
    }

    fn remember(&mut self, photos: Vec<PhotoMeta>) {
        for meta in &photos {
            self.photos.insert(meta.id.0, meta.clone());
        }
        self.order = firstcut_batching::order::order(&photos);
    }

    fn assign_ordinals(&mut self) {
        let ordinals: Vec<(u64, i64)> = self.order.iter().enumerate().map(|(position, id)| (id.0, position as i64)).collect();
        let _ = records::set_photo_ordinals(&self.db, &ordinals);
    }

    /// Recognises renamed files and carries their state to the new id (REV-68), and refuses to lend
    /// a departed photograph's rating to a *different* capture that arrived under its name.
    ///
    /// A file is "the same one" when it is the same inode on the same volume, which is what a
    /// rename in Finder produces. The shutter count and file size are the fallback for a file that
    /// came back from a card, because both are properties of the capture rather than of the name.
    /// Anything matched moves its rating, its history and its visited position; anything
    /// unmatched is simply a new photo, which is the common case and costs nothing.
    ///
    /// The mirror case is the swap: `IMG_0001.CR3` is gone and a *different* photograph — another
    /// card whose counter restarted, a second shoot under the same names — is saved under that
    /// name. The id is a hash of the path, so nothing about the id says the file changed, and left
    /// alone the new capture silently inherits the old one's rating. A known id whose every
    /// identity disagrees — the inode, the shutter count and the size, all three — is a different
    /// capture, and its rating row and undo history are dropped rather than lent.
    fn reconcile(&mut self, photos: Vec<PhotoMeta>) -> firstcut_catalog::Result<Reconciled> {
        let present: Vec<u64> = photos.iter().map(|meta| meta.id.0).collect();
        // Only the rows the scan did not see are candidates for a rename. A row the scan *did*
        // see is the same file under the same name, whatever the previous scan thought.
        let vanished: Vec<PhotoRow> = records::photos_not_in(&self.db, &present)?;
        // Every row the database holds, keyed by id: the swap check below needs the ones the
        // scan *did* see, which is exactly what `photos_not_in` leaves out.
        let rows: Vec<PhotoRow> = records::photos_in_order(&self.db)?;
        let by_id: HashMap<u64, &PhotoRow> = rows.iter().map(|row| (row.id, row)).collect();

        // A different capture under a known name must not inherit the departed photograph's
        // rating (todo.md §0.5, the bug review). The test is deliberately conservative — it fires
        // only when *every* identity disagrees:
        //
        // * the inode, so a file edited in place is still itself;
        // * the shutter count, so the same capture copied back from a card is still itself;
        // * the file size, so a same-sized coincidence of the first two is not a swap either.
        //
        // Any partial agreement keeps the rating: destroying a rating on a guess is worse than
        // lending one on a coincidence. This runs before `ingest` overwrites the stored identity
        // with the new file's.
        let mut swapped: HashMap<u64, Swapped> = HashMap::new();
        for meta in &photos {
            let Some(row) = by_id.get(&meta.id.0) else {
                continue;
            };
            // The inode short-hand claims "same file" only when the size agrees too: file systems
            // reuse inode numbers after a delete (ext4 often hands a recreated file the just-freed
            // number; exFAT and FAT cards derive the number from the directory slot), so a re-shot
            // file can land on the departed capture's number. A file touched in place is still
            // itself — and if it changed size (a DNG re-save, say), the shutter check below gets
            // the say.
            let same_file = meta.device.zip(meta.ino) == row.device.zip(row.ino) && row.file_size == meta.file_size;
            if same_file {
                continue;
            }
            let stored_shutter =
                row.meta_json.as_deref().and_then(|json| serde_json::from_str::<PhotoMeta>(json).ok()).and_then(|stored| stored.shutter_count);
            if stored_shutter.is_some() && stored_shutter == meta.shutter_count {
                continue; // the same capture, back under the same name
            }
            if row.file_size == meta.file_size {
                continue; // sizes agree, so the identities above did not all disagree
            }
            if let Some(rating) = records::rating_of(&self.db, meta.id.0)? {
                records::delete_rating(&self.db, meta.id.0)?;
                records::clear_history_for(&self.db, meta.id.0)?;
                swapped.insert(meta.id.0, Swapped { stars: rating.rating.stars, label: rating.rating.label });
            }
        }

        let mut moved = Vec::new();
        if !vanished.is_empty() {
            moved = self.match_renames(vanished, &photos, &rows)?;
        }
        self.ingest(photos)?;
        Ok(Reconciled { moved, swapped })
    }

    /// The rename half of [`Session::reconcile`] (REV-68): vanished rows are matched to files the
    /// scan has not seen before, by the two identities that survive a rename.
    fn match_renames(&mut self, vanished: Vec<PhotoRow>, photos: &[PhotoMeta], rows: &[PhotoRow]) -> firstcut_catalog::Result<Vec<(u64, u64)>> {
        // Index the vanished rows by the two identities that survive a rename.
        let mut by_inode: HashMap<(i64, i64), Vec<PhotoRow>> = HashMap::new();
        let mut by_capture: HashMap<(Option<u64>, u64), Vec<PhotoRow>> = HashMap::new();
        for row in vanished {
            if let (Some(device), Some(ino)) = (row.device, row.ino) {
                by_inode.entry((device, ino)).or_default().push(row.clone());
            }
            // At open nothing is in memory yet, so the stored metadata is where the shutter count
            // of a file that vanished while the app was closed comes from.
            let shutter = self.photos.get(&row.id).and_then(|meta| meta.shutter_count).or_else(|| {
                row.meta_json.as_deref().and_then(|json| serde_json::from_str::<PhotoMeta>(json).ok()).and_then(|meta| meta.shutter_count)
            });
            by_capture.entry((shutter, row.file_size)).or_default().push(row);
        }

        let mut moved = Vec::new();
        let mut renames: Vec<(PhotoMeta, PhotoRow)> = Vec::new();
        // Each vanished row is claimed at most once: two new files must never both inherit one
        // photo's rating.
        let mut claimed: std::collections::HashSet<u64> = std::collections::HashSet::new();
        let unclaimed = |rows: Option<&Vec<PhotoRow>>, claimed: &std::collections::HashSet<u64>| {
            rows.and_then(|rows| rows.iter().find(|row| !claimed.contains(&row.id))).cloned()
        };
        // Only a file with no row of its own can be a renamed one. The database, not memory, is
        // what knows that: at open, memory is still empty.
        let known: std::collections::HashSet<u64> = rows.iter().map(|row| row.id).collect();
        for meta in photos {
            if known.contains(&meta.id.0) {
                continue;
            }
            // A rename never changes the size. The inode alone is not enough: file systems reuse
            // inode numbers after a delete (exFAT and FAT cards derive them from the directory
            // slot), so a new photo can land on a deleted one's number.
            let mut row =
                meta.device.zip(meta.ino).and_then(|key| unclaimed(by_inode.get(&key), &claimed)).filter(|row| row.file_size == meta.file_size);
            // The capture fallback needs a shutter count: size alone is not an identity (uncompressed
            // RAWs from one body are often byte-for-byte the same size).
            if row.is_none() && meta.shutter_count.is_some() {
                row = unclaimed(by_capture.get(&(meta.shutter_count, meta.file_size)), &claimed);
            }
            if let Some(row) = row {
                claimed.insert(row.id);
                renames.push((meta.clone(), row));
            }
        }

        // The new row has to exist before anything points at it: `ratings`, `batch_photos` and
        // `cursor` all carry foreign keys into `photos`, and the pragmas have them enforced, so
        // moving a rating to an id with no row yet is a constraint failure rather than a lost row.
        let now = firstcut_catalog::now_ms();
        let fresh: Vec<PhotoRow> = renames.iter().map(|(meta, _)| photo_row(meta, now)).collect();
        records::upsert_photos(&self.db, &fresh)?;

        for (meta, old) in &renames {
            move_state(&self.db, old.id, meta.id.0)?;
            moved.push((old.id, meta.id.0));
        }
        // The old ids go last: a row that is about to be re-pointed must not be mistaken for a
        // vanished file while the new ones are being written.
        for (meta, _) in &renames {
            let _ = records::set_photo_present(&self.db, meta.id.0, true);
        }
        for (old_id, _) in &moved {
            self.photos.remove(old_id);
        }
        Ok(moved)
    }

    /// Runs the batcher over the current photos and signatures, honouring visited batches.
    ///
    /// Returns `None` when there is nothing to batch, so a caller can tell "no change" from
    /// "changed to nothing".
    fn rebatch(&mut self) -> Option<Vec<Batch>> {
        if self.photos.is_empty() {
            return None;
        }
        // Only a batch the user has been in is frozen. A photo that left the folder is no longer in
        // the batch on screen, but its row still names it, so the undo of a Finish puts it back in
        // the batch it left.
        let visited = records::visited_batch_ids(&self.db).ok()?;
        let stored: Vec<Batch> = records::batches(&self.db).ok()?.into_iter().filter(|row| visited.contains(&row.id)).map(batch_from_row).collect();
        let present: std::collections::HashSet<PhotoId> = self.order.iter().copied().collect();
        let frozen = present_only(stored.clone(), &present);
        let ordered: Vec<&PhotoMeta> = self.order.iter().filter_map(|id| self.photos.get(&id.0)).collect();
        let outcome = batch_mode(&ordered, &self.sigs, &frozen, Default::default(), Default::default(), self.batching_mode);

        let mut rows: Vec<BatchRow> = outcome
            .batches
            .iter()
            .map(|batch| BatchRow {
                id: batch.id.0,
                index: batch.index,
                provisional: batch.provisional,
                first_ordinal: batch.photo_ids.first().and_then(|id| self.ordinal_of(*id)).unwrap_or(0),
                last_ordinal: batch.photo_ids.last().and_then(|id| self.ordinal_of(*id)).unwrap_or(0),
                photo_ids: batch.photo_ids.iter().map(|id| id.0).collect(),
            })
            .collect();
        // A batch is named after its first photo. A visited batch that lost that photo, or got it
        // back, has a new name, and it is still a batch the user has been in.
        let mut renamed: Vec<(u64, u64)> = Vec::new();
        for batch in stored {
            let gone = batch.photo_ids.iter().filter(|id| !present.contains(id)).map(|id| id.0);
            let here = batch.photo_ids.iter().find(|id| present.contains(id));
            match here.and_then(|first| rows.iter_mut().find(|row| row.photo_ids.contains(&first.0))) {
                Some(row) => {
                    row.photo_ids.extend(gone);
                    if row.id != batch.id.0 {
                        renamed.push((batch.id.0, row.id));
                    }
                }
                // Every photo left. The row waits behind the others; no screen shows it.
                None => {
                    let photo_ids: Vec<u64> = gone.collect();
                    let index = u32::try_from(rows.len()).unwrap_or(u32::MAX);
                    rows.push(BatchRow { id: batch.id.0, index, provisional: false, first_ordinal: 0, last_ordinal: 0, photo_ids });
                }
            }
        }
        records::replace_batches(&self.db, &rows).ok()?;
        for (from, to) in renamed {
            records::rename_visited(&self.db, from, to).ok()?;
        }
        // Read back rather than trusting the outcome: the database is the source of truth, and it
        // is the only thing that knows which batches are frozen.
        Some(present_only(records::batches(&self.db).ok()?.into_iter().map(batch_from_row).collect(), &present))
    }

    fn ordinal_of(&self, id: PhotoId) -> Option<i64> {
        self.order.iter().position(|other| *other == id).map(|at| at as i64)
    }

    /// Which batch a photo is in, and where. A photo the session has not seen reports batch 0,
    /// because the contract says the API accepts any photo.
    fn batch_of(&self, photo: PhotoId) -> (BatchId, u32) {
        for batch in &self.batches {
            if batch.photo_ids.contains(&photo) {
                return (batch.id, batch.index);
            }
        }
        (BatchId(0), 0)
    }
}

/// Moves everything attached to a photo id over to a new one, for a renamed file (REV-68).
///
/// Four tables hold state keyed by photo id: the rating, the undo log, the batch membership and the
/// "where the user was" row. All four move together in one transaction, because a half-moved
/// rename is worse than no rename: the user would see a rating on a photo with no way to undo it.
///
/// The old row is left in place and marked absent rather than deleted, so undoing a rename of a
/// rename is still possible, and so a file that comes back under its old name finds its history.
fn move_state(db: &Db, from: u64, to: u64) -> firstcut_catalog::Result<()> {
    if from == to {
        return Ok(());
    }
    let from = firstcut_catalog::db::id_to_i64(from);
    let to = firstcut_catalog::db::id_to_i64(to);
    db.transaction(|tx| {
        // The rating row moves, but only if the new id does not already have one: a photo that was
        // rated under both names keeps the rating it had.
        tx.execute(
            "UPDATE ratings SET photo_id = ?2
              WHERE photo_id = ?1
                AND NOT EXISTS (SELECT 1 FROM ratings WHERE photo_id = ?2)",
            rusqlite::params![from, to],
        )?;
        // The undo log is a history of what happened, not of what a photo is called, so every
        // entry moves: undoing a rename has to be able to walk back through it.
        tx.execute("UPDATE history SET photo_id = ?2 WHERE photo_id = ?1", rusqlite::params![from, to])?;
        // Batch membership cannot have two rows for the same pair, so the new one wins.
        tx.execute(
            "DELETE FROM batch_photos WHERE photo_id = ?1
               AND EXISTS (SELECT 1 FROM batch_photos WHERE photo_id = ?2 AND batch_id = batch_photos.batch_id)",
            rusqlite::params![from, to],
        )?;
        tx.execute("UPDATE batch_photos SET photo_id = ?2 WHERE photo_id = ?1", rusqlite::params![from, to])?;
        tx.execute(
            "UPDATE visited SET last_photo_id = ?2
              WHERE last_photo_id = ?1
                AND NOT EXISTS (SELECT 1 FROM visited WHERE last_photo_id = ?2 AND batch_id = visited.batch_id)",
            rusqlite::params![from, to],
        )?;
        tx.execute("UPDATE cursor SET photo_id = ?2 WHERE photo_id = ?1", rusqlite::params![from, to])?;
        Ok(())
    })
}

fn batch_from_row(row: BatchRow) -> Batch {
    Batch { id: BatchId(row.id), index: row.index, photo_ids: row.photo_ids.into_iter().map(PhotoId).collect(), provisional: row.provisional }
}

fn photo_row(meta: &PhotoMeta, now: i64) -> PhotoRow {
    // The scanner owns this definition, and `photos_group_key` is an index over it. Re-deriving the
    // stem here instead meant splitting on the first dot in the whole path, so every file in a
    // folder called `Sat.1` was keyed `Sat` and the index could not separate them.
    let group_key = firstcut_meta::meta::group_key(&meta.rel_path);
    let meta_json = serde_json::to_string(meta).ok();
    PhotoRow {
        id: meta.id.0,
        rel_path: meta.rel_path.clone(),
        group_key,
        companions: meta.companions.clone(),
        file_size: meta.file_size,
        mtime_ms: None,
        // The stat identity. A rename leaves both of these alone, which is what lets a rescan
        // recognise the file and carry its rating over (REV-68).
        device: meta.device,
        ino: meta.ino,
        meta_json,
        ordinal: None,
        first_seen_at_ms: now,
        last_seen_at_ms: now,
        present: true,
    }
}

fn read_cursor(db: &Db) -> firstcut_catalog::Result<Option<Cursor>> {
    Ok(records::cursor(db)?.and_then(|row| Some(Cursor { batch: BatchId(row.batch_id?), photo: PhotoId(row.photo_id?) })))
}

/// Imports the ratings a folder already carries in its sidecars (docs/contracts/session-api.md).
///
/// A folder rated in Lightroom and then opened in Firstcut has no session database, and its
/// ratings live only in the sidecars. Importing them is what stops the first cull from silently
/// discarding a shoot that was already rated. A sidecar that is not XMP is reported through the
/// listener and never overwritten.
pub fn import_ratings_from_sidecars(folder: &Path, photos: &[PhotoMeta]) -> Vec<(PhotoId, Rating)> {
    let mapping = XmpMapping::default();
    let mut imported = Vec::new();
    for meta in photos {
        let sidecar = firstcut_xmp::xmp::existing_sidecar(folder, &meta.rel_path);
        let Ok(Some(values)) = read_sidecar(&sidecar) else {
            continue;
        };
        let Some(rating) = mapping.rating_from(&values, RatingMode::Stars) else {
            continue;
        };
        if rating.is_neutral() {
            continue;
        }
        imported.push((meta.id, rating));
    }
    imported
}

/// Writes the sidecar ratings of photographs the session has no rating of its own for.
///
/// This replaces two behaviours that were each a bug (todo.md §0.5, the bug review):
///
/// 1. The import used to run only when a session was *created*, so a Lightroom-rated card copied
///    into an open shoot never had its ratings read — nor did a photo rated in Lightroom while
///    Firstcut was closed, if Firstcut had never rated it. The rule now: a sidecar is read
///    whenever the session has no rating row for the photograph, at every open and every rescan.
///    A row is Firstcut's own say about the photo, and it always wins — so nothing Firstcut rated
///    (or explicitly cleared) can be overwritten from outside.
/// 2. A *different* capture that arrived under a known name had the departed photograph's rating
///    dropped by [`Session::reconcile`], but its stale sidecar would immediately re-import that
///    rating as if it were the new capture's. `swapped` carries what the departed photograph's row
///    said, and a sidecar still holding exactly that is recognised as the departed one's.
pub fn import_new_ratings_from_sidecars(
    db: &Db,
    folder: &Path,
    photos: &[PhotoMeta],
    swapped: &HashMap<u64, Swapped>,
) -> firstcut_catalog::Result<()> {
    let known: HashSet<u64> = records::ratings(db)?.into_keys().collect();
    for (id, rating) in import_ratings_from_sidecars(folder, photos) {
        if known.contains(&id.0) {
            continue; // Firstcut has its own say about this photograph.
        }
        if let Some(departed) = swapped.get(&id.0) {
            let stars = rating.stars;
            let label = rating.label.map(|label| label.as_str());
            if stars == departed.stars && label == departed.label.map(|label| label.as_str()) {
                // The sidecar still holds the departed photograph's rating — Firstcut's own
                // write, most likely — so it is not the new capture's and must not be lent to it.
                continue;
            }
        }
        records::write_rating(db, &RatingWrite { photo_id: id.0, rating, xmp_rating: None, xmp_label: None })?;
        // The sidecar already says this. Leaving the row pending would queue a write of
        // "no values", which reads as "remove the rating" and would wipe what was imported.
        records::mark_xmp_written(db, id.0)?;
    }
    Ok(())
}

/// Tier counts for the Finish summary, in the current mode (todo.md §6.1).
#[must_use]
pub fn tier_counts(snapshot: &SessionSnapshot, mode: RatingMode) -> HashMap<Tier, usize> {
    tier_counts_at(snapshot, mode, firstcut_types::KEEP_STARS)
}

/// [`tier_counts`] with the user's keep threshold.
#[must_use]
pub fn tier_counts_at(snapshot: &SessionSnapshot, mode: RatingMode, keep_stars: u8) -> HashMap<Tier, usize> {
    let mut counts: HashMap<Tier, usize> = Tier::ALL.into_iter().map(|tier| (tier, 0)).collect();
    for rating in snapshot.ratings.values() {
        *counts.entry(rating.tier_at(mode, keep_stars)).or_insert(0) += 1;
    }
    counts
}

// ─────────────────────────────────────────────────────────── finish cull (todo.md §9.7)

/// What a Finish marker says, line by line. It is on disk, so Undo Finish still knows after the app
/// is quit and reopened which markers and folders the run made.
struct MarkerNote {
    /// The runs that put photos in the folder, each named by the time in its log rows. The marker
    /// goes when undo has taken the last one off. More than one session can use a folder: `Day1`
    /// opened alone and the whole shoot, or two computers with one disk. Empty for a marker from
    /// before the runs were written down.
    runs: Vec<i64>,
    /// How many folders the first run made: this one and the ones above it. Zero when it was there.
    made: usize,
}

const MARKER_MADE_BY_RUN: &str = "Firstcut made this folder, so Undo Finish removes it when it is empty again.";
const MARKER_RUN: &str = "Finish run: ";
const MARKER_MADE: &str = "Folders made by the run: ";

impl MarkerNote {
    fn write(&self, marker: &Path) -> std::io::Result<()> {
        let mut text = String::from("Firstcut moved photos here in a Finish Cull run, so this folder is skipped when the shoot is scanned.\n");
        for run in &self.runs {
            text.push_str(&format!("{MARKER_RUN}{run}\n"));
        }
        if self.made > 0 {
            text.push_str(&format!("{MARKER_MADE_BY_RUN}\n{MARKER_MADE}{}\n", self.made));
        }
        fs::write(marker, text)
    }

    /// The note, or `None` when there is no marker that can be read.
    fn read(marker: &Path) -> Option<MarkerNote> {
        let text = fs::read_to_string(marker).ok()?;
        let runs = text.lines().filter_map(|line| line.strip_prefix(MARKER_RUN)?.parse().ok()).collect();
        let made = text.lines().find_map(|line| line.strip_prefix(MARKER_MADE)?.parse().ok());
        Some(MarkerNote { runs, made: made.unwrap_or_else(|| usize::from(text.lines().any(|line| line == MARKER_MADE_BY_RUN))) })
    }
}

/// How far a Finish run (or its undo) is, shared between the thread that moves the files and the
/// window that shows it.
#[derive(Debug, Default)]
pub struct FinishProgress {
    done: AtomicUsize,
    total: AtomicUsize,
    cancelled: AtomicBool,
}

impl FinishProgress {
    fn start(&self, total: usize) {
        self.total.store(total, Ordering::Relaxed);
    }

    fn advance(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    /// `(files handled, files in the run)`.
    pub fn counts(&self) -> (usize, usize) {
        (self.done.load(Ordering::Relaxed), self.total.load(Ordering::Relaxed))
    }

    /// Asks the run to stop. It stops after the file it is on, never in the middle of one.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

/// A logged operation as undo needs it. `None` for a kind this version does not know.
///
/// A row that still says "planned" is from a run that was stopped. A move whose file is gone from
/// the old path and present at the new one did happen, so it counts as done. Anything else is left
/// alone: a half-written copy cannot be told from a file somebody else put there.
fn executed_op(row: &records::FileOpRow) -> Option<firstcut_fileops::ExecutedOp> {
    let kind = firstcut_fileops::FileOpKind::parse(&row.kind)?;
    let landed = || {
        row.status == records::FILE_OP_PLANNED
            && kind == firstcut_fileops::FileOpKind::Move
            && !Path::new(&row.src).exists()
            && row.dst.as_deref().is_some_and(|dst| Path::new(dst).exists())
    };
    let status = if row.status == "done" || landed() { "done" } else { "failed" };
    Some(firstcut_fileops::ExecutedOp {
        kind,
        src: row.src.clone(),
        dst: row.dst.clone(),
        size_bytes: row.size_bytes,
        status,
        error: row.error.clone(),
    })
}

/// What a Finish run did, for the report the app shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinishRun {
    /// Which run this was; `undo_finish` reverses the highest one.
    pub finish_id: i64,
    pub summary: firstcut_fileops::ExecutionSummary,
    /// Every operation, in order, including the ones that failed and why.
    pub executed: Vec<firstcut_fileops::ExecutedOp>,
    /// Operations a cancelled run did not start. Zero for a run that went to the end.
    pub skipped: usize,
}

/// What an Undo Finish did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinishUndo {
    pub finish_id: Option<i64>,
    pub summary: firstcut_fileops::ExecutionSummary,
    /// True when there has been no Finish run to undo.
    pub nothing_to_undo: bool,
}

impl Session {
    /// The dry run: what Finish *would* do, without touching anything.
    ///
    /// The rating mode is the session's own, not the caller's, so the preview cannot disagree with
    /// the filmstrip about what a keep is (REV-78). Every "kept" decision goes through
    /// [`Rating::tier`], the same function the rings and the tier counts use.
    pub fn plan_finish(&self, options: &firstcut_fileops::FinishOptions) -> Result<firstcut_fileops::FinishPlan> {
        // Queued sidecar writes are flushed first: a plan is built from, and then moves, the files
        // the writer is about to touch.
        self.writer.flush();
        let state = self.state();
        let rows: Vec<PhotoRow> = records::photos_in_order(&state.db)?.into_iter().filter(|row| row.present).collect();
        let ratings = records::ratings(&state.db)?;
        let visited = records::visited_batch_ids(&state.db)?;
        let unvisited = state.batches.iter().filter(|batch| !visited.contains(&batch.id.0)).count();
        let options = firstcut_fileops::FinishOptions { rating_mode: state.rating_mode, keep_stars: state.keep_stars, ..options.clone() };
        Ok(firstcut_fileops::plan_finish(&self.folder, &rows, &ratings, &options, unvisited))
    }

    /// Does what the plan says and logs every operation, so it can be undone even after a
    /// relaunch: the log is in the session database, not in memory.
    ///
    /// The plan is not re-decided here. It is walked one operation at a time and the only judgement
    /// made is the safety one: a destination that has become occupied fails that operation instead
    /// of overwriting the file that is there.
    ///
    /// The whole plan is logged *before* the first file moves, and each row is updated as its file
    /// is handled. An app that is stopped halfway (a crash, a full disk, a force quit) therefore
    /// leaves a log of what it did, and Undo Finish still puts those files back.
    pub fn execute_finish(&self, plan: &firstcut_fileops::FinishPlan) -> Result<FinishRun> {
        self.execute_finish_with(plan, &FinishProgress::default())
    }

    /// [`Session::execute_finish`], reporting to `progress` after each file and stopping before the
    /// next one when it is cancelled. The files a cancelled run did not reach stay where they are.
    pub fn execute_finish_with(&self, plan: &firstcut_fileops::FinishPlan, progress: &FinishProgress) -> Result<FinishRun> {
        progress.start(plan.ops.len());
        let _lock = self.hold_finish_lock();
        self.writer.flush();
        let kept_names =
            if plan.ops.iter().any(|op| op.kind == firstcut_fileops::FileOpKind::WriteList) { self.kept_file_names()? } else { Vec::new() };

        let now = firstcut_catalog::now_ms();
        let (finish_id, row_ids) = {
            let state = self.state();
            let finish_id = records::last_finish_id(&state.db)?.unwrap_or(0) + 1;
            let rows: Vec<records::FileOpRow> = plan
                .ops
                .iter()
                .enumerate()
                .map(|(seq, op)| records::FileOpRow {
                    id: 0,
                    finish_id,
                    seq: seq as i64,
                    kind: op.kind.as_str().to_string(),
                    src: op.from.clone(),
                    dst: op.to.clone(),
                    size_bytes: 0,
                    status: records::FILE_OP_PLANNED.to_string(),
                    error: None,
                    at_ms: now,
                })
                .collect();
            (finish_id, records::log_file_ops(&state.db, &rows)?)
        };

        // The folders are marked before a file goes into them, for the same reason: a run that was
        // stopped must not bring the photos it moved back into the cull at the next open.
        let marked = self.mark_finish_folders(plan.ops.iter().filter_map(|op| Some((&op.kind, op.to.as_deref()?))), now);

        let mut executed = Vec::with_capacity(plan.ops.len());
        let mut log_error = None;
        for (op, row_id) in plan.ops.iter().zip(row_ids) {
            if progress.is_cancelled() {
                break;
            }
            for done in firstcut_fileops::execute_ops_with_list(std::slice::from_ref(op), &kept_names) {
                // A log that cannot be written stops the run: the files that follow could not be
                // put back. The row of this file still says "planned", which undo can read.
                if let Err(err) =
                    records::finish_file_op(&self.state().db, row_id, done.status, done.dst.as_deref(), done.size_bytes, done.error.as_deref())
                {
                    log_error = Some(err);
                }
                executed.push(done);
            }
            progress.advance();
            if log_error.is_some() {
                break;
            }
        }
        let skipped = plan.ops.len().saturating_sub(executed.len());
        if skipped > 0 && log_error.is_none() {
            records::skip_planned_file_ops(&self.state().db, finish_id)?;
        }

        self.unmark_unused_finish_folders(marked, &executed, now);
        self.after_files_moved();
        if let Some(err) = log_error {
            return Err(err.into());
        }
        Ok(FinishRun { finish_id, summary: firstcut_fileops::summarize(&executed), executed, skipped })
    }

    /// The file names of the kept photos, in shoot order, for a kept list: the same rule
    /// `plan_finish` uses (session mode and keep threshold).
    fn kept_file_names(&self) -> Result<Vec<String>> {
        let state = self.state();
        let ratings = records::ratings(&state.db)?;
        Ok(records::photos_in_order(&state.db)?
            .into_iter()
            .filter(|row| row.present)
            .filter(|row| ratings.get(&row.id).copied().unwrap_or_default().is_kept_at(state.rating_mode, state.keep_stars))
            .map(|row| std::path::Path::new(&row.rel_path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or(row.rel_path))
            .collect())
    }

    /// Walks the last Finish run backwards.
    ///
    /// Reads the log from the database rather than from anything held in memory, so "Undo Finish"
    /// still works after the app has been quit and reopened, which is when somebody who has just
    /// moved a shoot actually reaches for it.
    ///
    /// Each row is updated as its file goes back, so an undo that is stopped halfway carries on
    /// from there the next time.
    pub fn undo_finish(&self) -> Result<FinishUndo> {
        self.undo_finish_with(&FinishProgress::default())
    }

    /// [`Session::undo_finish`], reporting to `progress` after each file and stopping before the
    /// next one when it is cancelled. The rest of the run stays in the log for the next undo.
    pub fn undo_finish_with(&self, progress: &FinishProgress) -> Result<FinishUndo> {
        let _lock = self.hold_finish_lock();
        self.writer.flush();
        let (finish_id, rows) = {
            let state = self.state();
            let Some(finish_id) = records::last_finish_id(&state.db)? else {
                return Ok(FinishUndo { finish_id: None, summary: firstcut_fileops::ExecutionSummary::default(), nothing_to_undo: true });
            };
            (finish_id, records::file_ops(&state.db, finish_id)?)
        };

        // Only operations that happened can be reversed, and the log's `dst` is where the file is
        // now, which is exactly what has to be put back.
        let logged: Vec<(i64, firstcut_fileops::ExecutedOp)> = rows.iter().filter_map(|row| Some((row.id, executed_op(row)?))).collect();
        if logged.iter().any(|(_, op)| op.is_done() && !op.kind.is_undoable()) {
            return Err(SessionError::CannotUndo("the last Finish run included a permanent delete, which cannot be undone".to_string()));
        }

        progress.start(logged.iter().filter(|(_, op)| op.is_done()).count());
        let mut undone = Vec::new();
        // The run is consumed, so a second "Undo Finish" reverses the one before it instead of
        // trying the same files again; except a reversal that failed for a reason that can go away
        // (a file back at the old path, a disk that was not mounted). Those stay in the log, as the
        // same run, so the next "Undo Finish" retries them. A sidecar change can never be undone,
        // so keeping it would pin the run forever.
        let mut keep_run = false;
        for (row_id, op) in logged.iter().rev() {
            if !op.is_done() {
                continue;
            }
            if progress.is_cancelled() {
                keep_run = true;
                break;
            }
            for result in firstcut_fileops::undo_ops(std::slice::from_ref(op)) {
                let retry = !result.is_done() && result.dst.is_some() && op.kind != firstcut_fileops::FileOpKind::MarkRejected;
                if retry {
                    keep_run = true;
                } else {
                    records::set_file_op_status(&self.state().db, *row_id, records::FILE_OP_UNDONE, None)?;
                }
                undone.push(result);
            }
            progress.advance();
        }
        // Read again, for what undo did to each row.
        let rows = records::file_ops(&self.state().db, finish_id)?;
        self.unmark_undone_finish_folders(&rows, |dst, _| dst.symlink_metadata().is_ok());
        if !keep_run {
            records::clear_file_ops(&self.state().db, finish_id)?;
        }
        self.after_files_moved();
        Ok(FinishUndo { finish_id: Some(finish_id), summary: firstcut_fileops::summarize(&undone), nothing_to_undo: false })
    }

    /// Whether Undo Finish has a file to put back: the last run is in the log, moved or wrote a
    /// file, and did not delete permanently. True after a relaunch too, and after a run that was stopped.
    pub fn can_undo_finish(&self) -> bool {
        let rows = {
            let state = self.state();
            let Ok(Some(finish_id)) = records::last_finish_id(&state.db) else {
                return false;
            };
            records::file_ops(&state.db, finish_id).unwrap_or_default()
        };
        let done: Vec<firstcut_fileops::ExecutedOp> = rows.iter().filter_map(executed_op).filter(firstcut_fileops::ExecutedOp::is_done).collect();
        done.iter().all(|op| op.kind.is_undoable()) && done.iter().any(|op| op.dst.is_some() && op.kind != firstcut_fileops::FileOpKind::MarkRejected)
    }

    /// Marks the folders Finish is about to put photos into *inside the shoot*, so a rescan does not
    /// find the photos it moved and bring them back into the cull. Returns the folders this call
    /// marked.
    fn mark_finish_folders<'a>(&self, destinations: impl Iterator<Item = (&'a firstcut_fileops::FileOpKind, &'a str)>, run: i64) -> Vec<PathBuf> {
        let mut marked = Vec::new();
        for folder in self.finish_folders(destinations) {
            let marker = folder.join(firstcut_meta::meta::FINISH_MARKER);
            let note = if marker.exists() {
                match MarkerNote::read(&marker) {
                    Some(mut note) if !note.runs.is_empty() && !note.runs.contains(&run) => {
                        note.runs.push(run);
                        note
                    }
                    _ => continue,
                }
            } else {
                let made = folder.ancestors().take_while(|above| *above != self.folder && !above.exists()).count();
                MarkerNote { runs: vec![run], made }
            };
            // A folder that cannot be made or marked is not an error here: the operations that need
            // it fail next, each with its own reason.
            if fs::create_dir_all(&folder).is_ok() && note.write(&marker).is_ok() {
                marked.push(folder);
            }
        }
        marked
    }

    /// Takes the run off each folder that no file reached (every operation failed, or the run was
    /// cancelled first). Without this, photos the user already had in that folder would drop out of
    /// the cull.
    fn unmark_unused_finish_folders(&self, marked: Vec<PathBuf>, executed: &[firstcut_fileops::ExecutedOp], run: i64) {
        let used = self.finish_folders(Self::done_destinations(executed));
        self.unmark_finish_folders(marked.into_iter().filter(|folder| !used.contains(folder)), run);
    }

    /// Takes `run` off the marker of each folder. A marker without another run goes, and so do the
    /// empty folders the run made. Returns whether a marker went, so a scan now finds more.
    fn unmark_finish_folders(&self, folders: impl Iterator<Item = PathBuf>, run: i64) -> bool {
        let mut unmarked = false;
        let mut made_by_run = std::collections::BTreeSet::new();
        for folder in folders {
            let marker = folder.join(firstcut_meta::meta::FINISH_MARKER);
            let Some(mut note) = MarkerNote::read(&marker) else { continue };
            if note.runs.is_empty() {
                // It can belong to an earlier run, so it goes only when it hides nothing.
                if !fs::read_dir(&folder).is_ok_and(|entries| entries.count() == 1) {
                    continue;
                }
            } else if !note.runs.contains(&run) {
                continue;
            }
            note.runs.retain(|other| *other != run);
            if !note.runs.is_empty() {
                let _ = note.write(&marker);
            } else if fs::remove_file(&marker).is_ok() {
                unmarked = true;
                made_by_run.extend(folder.ancestors().take_while(|above| *above != self.folder).take(note.made).map(Path::to_path_buf));
            }
        }
        // A folder sorts before the folders in it, so the innermost ones go first.
        for folder in made_by_run.iter().rev() {
            let _ = fs::remove_dir(folder); // only ever removes an empty folder
        }
        unmarked
    }

    /// Where the operations that finished put their files.
    fn done_destinations(executed: &[firstcut_fileops::ExecutedOp]) -> impl Iterator<Item = (&firstcut_fileops::FileOpKind, &str)> {
        executed.iter().filter(|op| op.is_done()).filter_map(|op| Some((&op.kind, op.dst.as_deref()?)))
    }

    /// The folders inside the shoot that these operations put photos straight into. It is the photo's
    /// own folder and not one above it: a marker on `Day1` would hide the whole day because
    /// `Day1/Rejects` got a photo. A kept list is no photo, so its folder is not one of them.
    fn finish_folders<'a>(
        &self,
        destinations: impl Iterator<Item = (&'a firstcut_fileops::FileOpKind, &'a str)>,
    ) -> std::collections::BTreeSet<PathBuf> {
        use firstcut_fileops::FileOpKind;
        let parents: std::collections::BTreeSet<&Path> = destinations
            .filter(|(kind, _)| matches!(kind, FileOpKind::Move | FileOpKind::Copy))
            .filter_map(|(_, dst)| Path::new(dst).parent())
            .collect();
        let mut folders = std::collections::BTreeSet::new();
        for parent in parents {
            // A folder the user picked can spell the way to the shoot differently: through a
            // symlink, without the `\\?\` that Windows puts in front of a resolved path, or with
            // other capitals on a disk that ignores them. Only the folder is resolved: the photo can
            // be a symlink itself, to a file somewhere else.
            let resolved = firstcut_fileops::resolved_path(parent);
            let in_shoot = resolved.as_deref().and_then(|real| real.strip_prefix(&self.folder).ok());
            let Some(relative) = in_shoot.or_else(|| parent.strip_prefix(&self.folder).ok()) else {
                continue;
            };
            if relative.as_os_str().is_empty() {
                continue; // a file straight in the shoot folder is not inside a new folder
            }
            folders.insert(self.folder.join(relative));
        }
        folders
    }

    /// Tidies each folder of a run that has none of the run's photos left, so the shoot looks as it
    /// did before: the run goes off the marker (a later scan reads the folder again, with the photos
    /// the user had there), and an empty folder the run made goes with it. `rows` are all the rows of
    /// the run and not only the ones that were done, because a run or an undo that was killed can
    /// have marked a folder that no file is in. `there` says whether the photo of a row that undo has
    /// not reversed can still be at its destination.
    fn unmark_undone_finish_folders(&self, rows: &[records::FileOpRow], there: impl Fn(&Path, &records::FileOpRow) -> bool) -> bool {
        let Some(run) = rows.first().map(|row| row.at_ms) else { return false };
        let kinds: Vec<_> = rows.iter().filter_map(|row| Some((row, firstcut_fileops::FileOpKind::parse(&row.kind)?, row.dst.as_deref()?))).collect();
        let left = self.finish_folders(
            kinds
                .iter()
                .filter(|(row, _, dst)| (row.status == "done" || row.status == records::FILE_OP_PLANNED) && there(Path::new(dst), row))
                .map(|(_, kind, dst)| (kind, *dst)),
        );
        let all = self.finish_folders(kinds.iter().map(|(_, kind, dst)| (kind, *dst)));
        self.unmark_finish_folders(all.into_iter().filter(|folder| !left.contains(folder)), run)
    }

    /// A file lock that a Finish run and an undo share while they work, so that another app that opens
    /// the same folder does not take the run for a killed one. The system frees it when an app ends,
    /// in any way. `None` when the lock cannot be had: the run itself does not need it.
    fn finish_lock_file(&self) -> Option<fs::File> {
        // Not the name of the database: that changes with the files in the folder, so with each run.
        let path = {
            let state = self.state();
            state.db.path().with_file_name(format!("{}finish.lock", state.db.identity().db_file_prefix()))
        };
        fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).ok()
    }

    fn hold_finish_lock(&self) -> Option<fs::File> {
        self.finish_lock_file().filter(|lock| lock.lock_shared().is_ok())
    }

    /// Cleans up after an app that was killed in a Finish run or in its undo: a folder that was
    /// marked and got no file is read again, and a run with nothing to put back leaves the log, so
    /// Undo Finish offers the run before it. Returns whether the folder has to be scanned again.
    fn tidy_killed_finish(&self) -> Result<bool> {
        if !self.can_have_killed_finish()? {
            return Ok(false);
        }
        // Without the lock the run can still be at work, in this app or in another one.
        let Some(_lock) = self.finish_lock_file().filter(|lock| lock.try_lock().is_ok()) else {
            return Ok(false);
        };
        let state = self.state();
        let Some(finish_id) = records::last_finish_id(&state.db)? else { return Ok(false) };
        use firstcut_fileops::FileOpKind;
        let here = |path: &str| Path::new(path).symlink_metadata().is_ok();
        // A file that is not at a place in the shoot is gone. At a place outside, its disk can be away.
        let in_shoot = |dst: &str| !self.finish_folders(std::iter::once((&FileOpKind::Move, dst))).is_empty();
        let mut rows = records::file_ops(&state.db, finish_id)?;
        // Undo can have reversed a file and been killed before it wrote that down. A run that no undo
        // has touched is never changed here.
        if rows.iter().any(|row| row.status == records::FILE_OP_UNDONE) {
            for row in rows.iter_mut().filter(|row| row.status == "done") {
                let reversed = match (FileOpKind::parse(&row.kind), row.dst.as_deref()) {
                    (Some(FileOpKind::Move), Some(dst)) => here(&row.src) && !here(dst) && in_shoot(dst),
                    (Some(FileOpKind::Trash), Some(dst)) => here(&row.src) && !here(dst),
                    (Some(FileOpKind::Copy), Some(dst)) => !here(dst) && in_shoot(dst),
                    _ => false,
                };
                if reversed {
                    records::set_file_op_status(&state.db, row.id, records::FILE_OP_UNDONE, None)?;
                    row.status = records::FILE_OP_UNDONE.to_string();
                }
            }
        }
        // The log goes only when no file can still be put back. A planned move whose file is at
        // neither place can be on a disk that is not connected now, so its row stays.
        let over = rows.iter().all(|row| match (row.status.as_str(), FileOpKind::parse(&row.kind), row.dst.as_deref()) {
            ("done", ..) => false,
            (records::FILE_OP_PLANNED, Some(FileOpKind::Move | FileOpKind::Copy), Some(dst)) => !here(dst) && (here(&row.src) || in_shoot(dst)),
            _ => true,
        });
        if over {
            records::clear_file_ops(&state.db, finish_id)?;
        }
        drop(state);
        // A finished move counts even when the file has gone: the user can have renamed it there.
        Ok(self.unmark_undone_finish_folders(&rows, |dst, row| row.status == "done" || dst.symlink_metadata().is_ok()))
    }

    /// Whether the last run can have been killed, or its undo. Most folders have no run at all, and
    /// then an open makes no lock file.
    fn can_have_killed_finish(&self) -> Result<bool> {
        let state = self.state();
        Ok(records::last_finish_id(&state.db)?.is_some())
    }

    /// Re-reads the folder after files have moved: the session's idea of where things are is
    /// wrong, and a second plan built on it would move files that are not there. A Finish run can
    /// empty the folder, which is the run succeeding rather than the folder breaking, so a failed
    /// re-read is not an error here.
    fn after_files_moved(&self) {
        let _ = self.rescan();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use firstcut_meta::meta::{AfInfo, CaptureTime, EmbeddedPreview, FileKind, RawFormat, TimeSource};
    use firstcut_types::{ColorLabel, Flag};
    use std::fs;

    /// A photo with no file behind it, so a test can drive a session without a RAW corpus.
    ///
    /// Every field the batcher reads is real; only the path is invented, which is what makes the
    /// ordering and batching assertions in these tests mean anything.
    fn photo(index: u32, ms: i64) -> PhotoMeta {
        let rel_path = format!("IMG_{index:04}.CR3");
        PhotoMeta {
            id: firstcut_batching::batch::photo_id(&rel_path),
            companions: Vec::new(),
            kind: FileKind::Raw(RawFormat::Cr3),
            file_size: 1_000,
            capture_time: Some(CaptureTime { unix_ms: ms, subsec_resolution_ms: 10, offset_minutes: Some(-360), source: TimeSource::Exif }),
            shutter_count: Some(1_000 + u64::from(index)),
            file_number: Some(index),
            camera_make: Some("Canon".to_string()),
            camera_model: Some("Canon EOS R8".to_string()),
            camera_serial: Some("122022006902".to_string()),
            lens_model: Some("EF70-200mm f/2.8L IS II USM".to_string()),
            focal_length_mm: Some(200.0),
            exposure_time_s: Some(0.0005),
            f_number: Some(2.8),
            iso: Some(800),
            exposure_comp_ev: Some(0.0),
            metering_mode: Some("Evaluative".to_string()),
            drive_mode: Some("Continuous, High+".to_string()),
            shutter_mode: Some("Electronic First Curtain".to_string()),
            orientation: 1,
            width: 6000,
            height: 4000,
            af: Some(AfInfo {
                area_mode: Some("AF Point Expansion (8 point)".to_string()),
                image_width: 6000,
                image_height: 4000,
                points: Vec::new(),
                points_in_focus: Vec::new(),
            }),
            // A distinct inode per photo, so a rename in a test is a rename and not a coincidence.
            device: Some(1),
            ino: Some(9_000 + i64::from(index)),
            preview: Some(EmbeddedPreview { range: firstcut_meta::meta::ByteRange { offset: 1000, len: 200_000 }, width: 1620, height: 1080 }),
            full_preview: Some(EmbeddedPreview {
                range: firstcut_meta::meta::ByteRange { offset: 201_000, len: 3_000_000 },
                width: 6000,
                height: 4000,
            }),
            warnings: Vec::new(),
            rel_path,
        }
    }

    /// A shoot of `count` photos, `interval_ms` apart, so the batcher finds one burst.
    fn burst(count: u32, interval_ms: i64) -> Vec<PhotoMeta> {
        (0..count).map(|i| photo(i, 1_000_000 + i64::from(i) * interval_ms)).collect()
    }

    /// A real CR3 on disk, so the scanner, the session database and the fingerprint all see
    /// something the production path can actually read. The 42 GB corpus is not available to a
    /// unit test, and a file of placeholder bytes would be (correctly) rejected as unparseable.
    fn write_cr3(folder: &Path, name: &str, index: u32) {
        let seconds = 10 + index;
        fs::write(folder.join(name), firstcut_meta::meta::cr3::SyntheticCr3::r8().at(&format!("2026:08:27 19:54:{seconds:02}")).build()).unwrap();
    }

    /// A session over photos that exist only in memory, with a real database and a real folder.
    ///
    /// `Session::open` scans the disk, so a test that wants particular metadata builds it here and
    /// hands it to the same ingest path the scanner feeds. Everything below that line — ordering,
    /// batching, the database, the XMP writer — is the production code.
    fn session_with(photos: Vec<PhotoMeta>) -> (tempfile::TempDir, tempfile::TempDir, Session) {
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let mut photos = photos;
        for (index, meta) in photos.iter_mut().enumerate() {
            // A real, parseable CR3, so a reopen or a rescan in a later test goes through the
            // scanner rather than finding a folder of files it correctly refuses.
            write_cr3(folder.path(), &meta.rel_path, index as u32 + 1);
            // The ingested identity has to match what a rescan's `scan` will produce, or every
            // reopen would read as "all three identities disagree" and drop the ratings
            // (todo.md §0.5 rule: the swap fires only when everything disagrees). `stat_identity`
            // is the scanner's own definition, so unix inodes and Windows file ids both match.
            let path = folder.path().join(&meta.rel_path);
            let stat = fs::metadata(&path).unwrap();
            meta.file_size = stat.len();
            let (device, ino) = firstcut_meta::meta::stat_identity(&path, &stat);
            meta.device = Some(device);
            meta.ino = Some(ino);
        }
        let scan = firstcut_meta::meta::ScanResult { skipped: Vec::new(), photos };
        let session = Session::from_scan(scan, folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        // The tests here are about batches the user walks through, so they want many small ones.
        session.set_batching_mode(BatchingMode::Bursts).unwrap();
        (sessions, folder, session)
    }

    /// A synthetic CR3 whose bytes depend on `index`, so two folders holding the same file names
    /// have the same sizes but different contents — which is what a copy of a shoot looks like.
    fn synthetic_bytes(index: u32) -> Vec<u8> {
        firstcut_meta::meta::cr3::SyntheticCr3::r8().subsec(&format!("{index:02}")).build()
    }

    fn empty_session() -> (tempfile::TempDir, tempfile::TempDir, Session) {
        session_with(burst(12, 90))
    }

    #[test]
    fn opening_a_shoot_orders_and_batches_it() {
        let (_s, _f, session) = empty_session();
        let snapshot = session.snapshot();
        assert_eq!(snapshot.photos.len(), 12);
        assert_eq!(snapshot.folder, session.folder().display().to_string());
        // 12 frames 90 ms apart is one burst, and the batcher's own thresholds are what decide it.
        assert_eq!(snapshot.batches.len(), 1, "{:?}", snapshot.batches);
        assert_eq!(snapshot.batches[0].photo_ids.len(), 12);
        // The snapshot's photos are in capture order, not path order.
        let ordinals: Vec<u32> = snapshot.photos.iter().map(|meta| meta.file_number.expect("a number")).collect();
        assert_eq!(ordinals, (0..12).collect::<Vec<_>>());
    }

    #[test]
    fn a_rating_reaches_the_sidecar_and_the_original_is_untouched() {
        // The two promises in docs/contracts/session-api.md, in one test: the rating lands in the
        // sidecar within the debounce, and the RAW is byte-for-byte what it was.
        let (_s, folder, session) = empty_session();
        let meta = session.snapshot().photos[0].clone();
        let original = folder.path().join(&meta.rel_path);
        let before = fs::metadata(&original).unwrap();
        let before_bytes = fs::read(&original).unwrap();

        session.set_rating(meta.id, Rating::stars(4)).unwrap();
        session.flush();

        let sidecar = folder.path().join(firstcut_xmp::xmp::sidecar_path(&meta.rel_path));
        let values = firstcut_xmp::xmp::read_sidecar(&sidecar).unwrap().expect("a sidecar");
        assert_eq!(values.rating, Some(4), "the rating reached Lightroom's copy");

        let after = fs::metadata(&original).unwrap();
        assert_eq!(fs::read(&original).unwrap(), before_bytes, "the RAW is unchanged");
        assert_eq!(before.len(), after.len());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
    }

    #[test]
    fn a_rating_is_in_the_snapshot_and_survives_a_reopen() {
        let (sessions, folder, session) = empty_session();
        let meta = session.snapshot().photos[3].clone();
        session.set_rating(meta.id, Rating::stars(5)).unwrap();
        session.flush();
        drop(session);

        // Reopening the same folder finds the same database, so the rating is still there.
        let reopened = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let snapshot = reopened.snapshot();
        assert_eq!(snapshot.ratings.get(&meta.id.0), Some(&Rating::stars(5)));
        assert_eq!(snapshot.folder, folder.path().canonicalize().unwrap().display().to_string());
    }

    #[test]
    fn a_rejected_rating_writes_minus_one() {
        // todo.md §6.2: an explicit reject is `xmp:Rating="-1"`, which is what Lightroom shows.
        let (_s, folder, session) = empty_session();
        let meta = session.snapshot().photos[0].clone();
        session.set_rating_with(meta.id, Rating::neutral(), Some(Flag::Reject), None).unwrap();
        session.flush();

        let sidecar = folder.path().join(firstcut_xmp::xmp::sidecar_path(&meta.rel_path));
        let values = firstcut_xmp::xmp::read_sidecar(&sidecar).unwrap().expect("a sidecar");
        assert_eq!(values.rating, Some(-1));
    }

    #[test]
    fn a_colour_label_reaches_the_sidecar() {
        let (_s, folder, session) = empty_session();
        let meta = session.snapshot().photos[0].clone();
        session.set_rating_with(meta.id, Rating::new(2, Flag::Pick, Some(ColorLabel::Green), false), None, None).unwrap();
        session.flush();

        let sidecar = folder.path().join(firstcut_xmp::xmp::sidecar_path(&meta.rel_path));
        let values = firstcut_xmp::xmp::read_sidecar(&sidecar).unwrap().expect("a sidecar");
        assert_eq!(values.rating, Some(2));
        assert_eq!(values.label.as_deref(), Some("Green"));
    }

    #[test]
    fn undo_and_redo_walk_the_same_log() {
        let (_s, folder, session) = empty_session();
        let meta = session.snapshot().photos[0].clone();

        session.set_rating(meta.id, Rating::stars(1)).unwrap();
        session.set_rating(meta.id, Rating::stars(4)).unwrap();
        assert_eq!(session.snapshot().ratings.get(&meta.id.0), Some(&Rating::stars(4)));

        let undone = session.undo().expect("something to undo");
        assert_eq!(undone.after, Rating::stars(1), "undo goes back one step");
        assert_eq!(session.snapshot().ratings.get(&meta.id.0), Some(&Rating::stars(1)));

        let redone = session.redo().expect("something to redo");
        assert_eq!(redone.after, Rating::stars(4));
        assert_eq!(session.snapshot().ratings.get(&meta.id.0), Some(&Rating::stars(4)));

        // The sidecar follows the database, so Lightroom sees the same value the app does.
        session.flush();
        let sidecar = folder.path().join(firstcut_xmp::xmp::sidecar_path(&meta.rel_path));
        assert_eq!(firstcut_xmp::xmp::read_sidecar(&sidecar).unwrap().unwrap().rating, Some(4));
    }

    #[test]
    fn undo_past_the_start_returns_nothing_rather_than_failing() {
        let (_s, _f, session) = empty_session();
        assert!(session.undo().is_none());
        assert!(session.redo().is_none());
    }

    #[test]
    fn undo_carries_the_batch_it_was_made_in() {
        // §6.3: a change records the batch position so undo can navigate back across batches.
        let (_s, _f, session) = session_with(photo_run());
        let snapshot = session.snapshot();
        assert!(snapshot.batches.len() > 2, "the fixture needs several batches");
        let target = &snapshot.photos[9];
        let change = session.set_rating(target.id, Rating::stars(3)).unwrap();
        let undone = session.undo().expect("an undo");
        assert_eq!(undone.photo, target.id);
        assert_eq!(undone.batch, change.batch);
        assert_eq!(undone.batch_index, change.batch_index);
    }

    /// "Reject whole batch": every frame of a burst rejected in one call, and one undo puts every
    /// one of them back — not just the last frame, which is what a log of single changes would do.
    #[test]
    fn a_batch_rejected_at_once_is_undone_and_redone_at_once() {
        let (_s, folder, session) = session_with(photo_run());
        let snapshot = session.snapshot();
        let batch = &snapshot.batches[1];
        let frames: Vec<PhotoId> = batch.photo_ids.clone();
        assert!(frames.len() > 1, "the fixture's bursts have several frames");

        // One frame was rated before: undo must put that rating back, not clear it.
        session.set_rating(frames[0], Rating::stars(3)).unwrap();
        let reject = Rating { flag: Flag::Reject, ..Rating::neutral() };
        let ratings: Vec<_> = frames.iter().map(|&p| (p, reject)).collect();
        let changes = session.set_ratings(&ratings).unwrap();
        assert_eq!(changes.len(), frames.len());
        assert!(frames.iter().all(|p| session.snapshot().ratings.get(&p.0) == Some(&reject)));

        let undone = session.undo_step();
        assert_eq!(undone.len(), frames.len(), "the whole batch is one step");
        let after_undo = session.snapshot().ratings;
        assert_eq!(after_undo.get(&frames[0].0), Some(&Rating::stars(3)));
        for frame in &frames[1..] {
            assert_eq!(after_undo.get(&frame.0).copied().unwrap_or_else(Rating::neutral), Rating::neutral());
        }
        // The single rating made before the batch is the next step, on its own.
        let earlier = session.undo_step();
        assert_eq!(earlier.len(), 1);
        assert_eq!(earlier[0].photo, frames[0]);

        assert_eq!(session.redo_step().len(), 1);
        let redone = session.redo_step();
        assert_eq!(redone.len(), frames.len());
        assert!(frames.iter().all(|p| session.snapshot().ratings.get(&p.0) == Some(&reject)));

        // Every sidecar follows, so Lightroom sees each frame rejected.
        session.flush();
        for frame in &frames {
            let meta = snapshot.photos.iter().find(|m| m.id == *frame).unwrap();
            let sidecar = folder.path().join(firstcut_xmp::xmp::sidecar_path(&meta.rel_path));
            assert_eq!(firstcut_xmp::xmp::read_sidecar(&sidecar).unwrap().unwrap().rating, Some(-1));
        }
    }

    /// A frame already rejected is left out of the step, so undo cannot "restore" it to the value
    /// it already had — and a batch with nothing left to reject records nothing at all.
    #[test]
    fn rejecting_a_batch_skips_frames_already_rejected() {
        let (_s, _f, session) = session_with(photo_run());
        let frames = session.snapshot().batches[0].photo_ids.clone();
        let reject = Rating { flag: Flag::Reject, ..Rating::neutral() };
        session.set_rating(frames[0], reject).unwrap();
        let ratings: Vec<_> = frames.iter().map(|&p| (p, reject)).collect();
        assert_eq!(session.set_ratings(&ratings).unwrap().len(), frames.len() - 1);
        assert!(session.set_ratings(&ratings).unwrap().is_empty());
        assert_eq!(session.undo_step().len(), frames.len() - 1);
        assert_eq!(session.undo_step().len(), 1);
        assert!(session.undo_step().is_empty());
    }

    /// `undo()` still works over a grouped change, and reverts all of it.
    #[test]
    fn plain_undo_reverts_a_whole_group_too() {
        let (_s, _f, session) = session_with(photo_run());
        let frames = session.snapshot().batches[2].photo_ids.clone();
        let ratings: Vec<_> = frames.iter().map(|&p| (p, Rating::stars(1))).collect();
        session.set_ratings(&ratings).unwrap();
        assert!(session.undo().is_some());
        let now = session.snapshot().ratings;
        assert!(frames.iter().all(|p| now.get(&p.0).copied().unwrap_or_else(Rating::neutral) == Rating::neutral()));
        assert!(session.undo().is_none());
    }

    /// Twelve bursts three seconds apart: a shoot with real boundaries between them.
    fn photo_run() -> Vec<PhotoMeta> {
        (0..12u32).flat_map(|run| (0..5u32).map(move |frame| photo(run * 5 + frame, 3_000 * i64::from(run) + 90 * i64::from(frame)))).collect()
    }

    #[test]
    fn rapid_changes_to_one_photo_collapse_into_a_single_sidecar_write() {
        // The debounce is per photo, not per keystroke: five stars pressed in a second is one
        // file write with the last value (docs/contracts/session-api.md).
        let (_s, folder, session) = empty_session();
        let meta = session.snapshot().photos[0].clone();
        for stars in 1..=5u8 {
            session.set_rating(meta.id, Rating::stars(stars)).unwrap();
        }
        session.flush();
        let sidecar = folder.path().join(firstcut_xmp::xmp::sidecar_path(&meta.rel_path));
        let text = fs::read_to_string(&sidecar).unwrap();
        assert_eq!(text.matches("xmp:Rating").count(), 1, "one attribute, one write");
        assert!(text.contains("xmp:Rating=\"5\""), "the last value wins");
    }

    #[test]
    fn a_visited_batch_is_frozen_against_re_batching() {
        // todo.md §5.4: a batch the user has been in is never re-cut under them. A signature that
        // would otherwise merge it into its neighbour must not.
        let (_s, _f, session) = session_with(photo_run());
        let before = session.snapshot().batches;
        let batch = before[0].clone();
        session.mark_visited(batch.id).unwrap();

        // Identical signatures say "these frames look the same", which is exactly the evidence
        // that would otherwise collapse the boundary.
        let sig = VisualSig { dhash: 0, hist: [0; 48] };
        let sigs: Vec<(PhotoId, VisualSig)> = before.iter().flat_map(|b| b.photo_ids.iter().map(|id| (*id, sig))).collect();
        session.submit_visual_sigs(sigs);

        let after = session.snapshot().batches;
        let frozen = after.iter().find(|b| b.id == batch.id).expect("the visited batch is still there");
        assert_eq!(frozen.photo_ids, batch.photo_ids, "a visited batch must not change");
    }

    #[test]
    fn marking_a_batch_visited_does_not_invent_a_position() {
        let (_s, _f, session) = session_with(photo_run());
        let batch = session.snapshot().batches[1].clone();
        session.mark_visited(batch.id).unwrap();
        let snapshot = session.snapshot();
        assert!(snapshot.visited.contains(&batch.id.0));
        // "Seen" is not "the user reached the end of it". Recording the batch's last photo here
        // would put them back on a frame they never looked at, so only `set_cursor` writes a
        // position.
        assert!(!snapshot.last_photo_in_batch.contains_key(&batch.id.0), "marking a batch seen must not claim a position in it");
    }

    #[test]
    fn setting_the_cursor_records_the_position_in_the_batch() {
        let (sessions, folder, session) = session_with(photo_run());
        let batch = session.snapshot().batches[1].clone();
        let photo = batch.photo_ids[0];
        session.set_cursor(Cursor { batch: batch.id, photo }).unwrap();
        let snapshot = session.snapshot();
        assert_eq!(snapshot.last_photo_in_batch.get(&batch.id.0).copied(), Some(photo.0), "set_cursor is what records where the user is");
        drop(session);

        // And it is the position that comes back on reopen, not a later `mark_visited` clobbering it.
        let reopened = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        assert_eq!(reopened.snapshot().last_photo_in_batch.get(&batch.id.0).copied(), Some(photo.0));
    }

    #[test]
    fn the_cursor_survives_a_reopen() {
        let (sessions, folder, session) = session_with(photo_run());
        let snapshot = session.snapshot();
        let batch = snapshot.batches[2].clone();
        let photo = batch.photo_ids[1];
        session.set_cursor(Cursor { batch: batch.id, photo }).unwrap();
        drop(session);

        let reopened = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let cursor = reopened.snapshot().cursor.expect("the cursor");
        assert_eq!(cursor.batch, batch.id);
        assert_eq!(cursor.photo, photo);
    }

    #[test]
    fn switching_rating_mode_keeps_the_data_the_user_set() {
        // todo.md §6: switching mode is allowed and nothing is lost. A 5-star photo is a keep in
        // keep mode and 5 stars again in stars mode.
        let (_s, _f, session) = empty_session();
        let meta = session.snapshot().photos[0].clone();
        session.set_rating(meta.id, Rating::stars(5)).unwrap();
        assert_eq!(session.rating_mode(), RatingMode::Stars);

        session.set_rating_mode(RatingMode::KeepNotKeep).unwrap();
        assert_eq!(session.rating_mode(), RatingMode::KeepNotKeep);
        let stored = session.snapshot().ratings[&meta.id.0];
        assert_eq!(stored.stars, 5, "the stars are still there underneath");
        assert!(firstcut_types::display_rating(&stored, RatingMode::KeepNotKeep).keep, "and it displays as a keep");

        session.set_rating_mode(RatingMode::Stars).unwrap();
        assert_eq!(session.snapshot().ratings[&meta.id.0], Rating::stars(5));
    }

    #[test]
    fn redo_replays_changes_in_order_and_a_new_change_clears_it() {
        let (_s, _f, session) = empty_session();
        let photo = session.snapshot().photos[0].id;
        let rating = |session: &Session| session.snapshot().ratings.get(&photo.0).copied();
        session.set_rating(photo, Rating::stars(3)).unwrap();
        session.set_rating(photo, Rating::stars(5)).unwrap();

        session.undo().unwrap();
        session.undo().unwrap();
        assert_eq!(rating(&session).unwrap_or_default(), Rating::neutral());
        session.redo().unwrap();
        assert_eq!(rating(&session), Some(Rating::stars(3)), "the first change comes back first");
        session.redo().unwrap();
        assert_eq!(rating(&session), Some(Rating::stars(5)));
        assert!(session.redo().is_none());

        // Undo, then rate something new: the undone 5 stars cannot be redone over it.
        session.undo().unwrap();
        session.set_rating(photo, Rating::stars(1)).unwrap();
        assert!(session.redo().is_none());
        assert_eq!(rating(&session), Some(Rating::stars(1)));
    }

    #[test]
    fn the_sidecar_follows_the_keep_threshold() {
        // "Only 5 stars" in keep mode: a 4-star photo is shown as not kept, so the sidecar must
        // not tell Lightroom it is a keep.
        let (_s, folder, session) = empty_session();
        session.set_rating_mode(RatingMode::KeepNotKeep).unwrap();
        session.set_keep_stars(5);
        let photos = session.snapshot().photos;
        session.set_rating(photos[0].id, Rating::stars(4)).unwrap();
        session.set_rating(photos[1].id, Rating::stars(5)).unwrap();
        session.flush();
        let read = |meta: &PhotoMeta| {
            firstcut_xmp::xmp::read_sidecar(&folder.path().join(firstcut_xmp::xmp::sidecar_path(&meta.rel_path))).unwrap().unwrap()
        };
        assert_ne!(read(&photos[0]), read(&photos[1]), "4 and 5 stars are no longer the same tier");
    }

    #[test]
    fn a_keep_writes_one_star_in_stars_mode() {
        // todo.md §6: a keep is one star, so Lightroom shows the same decision — and so a keep
        // arriving from Lightroom is not confused with a 5-star rating made in stars mode.
        let (_s, folder, session) = empty_session();
        let meta = session.snapshot().photos[0].clone();
        session.set_rating(meta.id, Rating::keep()).unwrap();
        session.flush();
        let sidecar = folder.path().join(firstcut_xmp::xmp::sidecar_path(&meta.rel_path));
        assert_eq!(firstcut_xmp::xmp::read_sidecar(&sidecar).unwrap().unwrap().rating, Some(i64::from(firstcut_types::Rating::KEEP_DISPLAY_STARS)));
        // Explicit, because "1" and "5" are the two values this rule has had and the test above is
        // what stops it drifting back.
        assert_eq!(firstcut_xmp::xmp::read_sidecar(&sidecar).unwrap().unwrap().rating, Some(1), "a keep is one star, not five");
    }

    #[test]
    fn tier_counts_add_up_to_the_number_of_ratings() {
        let (_s, _f, session) = empty_session();
        let photos = session.snapshot().photos;
        session.set_rating(photos[0].id, Rating::stars(5)).unwrap();
        session.set_rating(photos[1].id, Rating::stars(3)).unwrap();
        session.set_rating(photos[2].id, Rating::stars(1)).unwrap();
        session.set_rating_with(photos[3].id, Rating::neutral(), Some(Flag::Reject), None).unwrap();

        let snapshot = session.snapshot();
        let counts = tier_counts(&snapshot, RatingMode::Stars);
        assert_eq!(counts[&Tier::Keep], 1);
        assert_eq!(counts[&Tier::Good], 1);
        assert_eq!(counts[&Tier::Maybe], 1);
        assert_eq!(counts[&Tier::Rejected], 1);
        assert_eq!(counts.values().sum::<usize>(), 4);
    }

    #[test]
    fn a_new_photo_does_not_inherit_a_deleted_ones_rating() {
        // Delete a rated photo, then a different one arrives. Linux (like exFAT and FAT cards on
        // macOS) often hands the new file the deleted one's inode number; a different size shows
        // it is not a rename, so the rating stays behind.
        let (_sessions, folder, session) = session_with(burst(3, 90));
        let meta = session.snapshot().photos[1].clone();
        session.set_rating(meta.id, Rating::stars(5)).unwrap();
        session.flush();

        fs::remove_file(folder.path().join(&meta.rel_path)).unwrap();
        let newcomer_path = folder.path().join("a_different_photo.CR3");
        write_cr3(folder.path(), "a_different_photo.CR3", 9);
        // Trailing bytes after the last box: still a readable CR3, a different size.
        let mut bytes = fs::read(&newcomer_path).unwrap();
        bytes.extend_from_slice(&[0u8; 64]);
        fs::write(&newcomer_path, bytes).unwrap();

        session.rescan().unwrap();
        let after = session.snapshot();
        let newcomer = after.photos.iter().find(|photo| photo.rel_path == "a_different_photo.CR3").expect("the new file is in the shoot");
        assert_eq!(after.ratings.get(&newcomer.id.0), None);
    }

    #[test]
    fn a_file_renamed_while_the_app_was_closed_keeps_its_rating() {
        let (sessions, folder, session) = session_with(burst(3, 90));
        let meta = session.snapshot().photos[1].clone();
        session.set_rating(meta.id, Rating::stars(4)).unwrap();
        session.close();
        drop(session);

        fs::rename(folder.path().join(&meta.rel_path), folder.path().join("renamed_in_finder.CR3")).unwrap();

        let reopened = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let after = reopened.snapshot();
        let renamed = after.photos.iter().find(|p| p.rel_path == "renamed_in_finder.CR3").expect("the renamed file is in the shoot");
        assert_eq!(after.ratings.get(&renamed.id.0), Some(&Rating::stars(4)), "the rating followed the file across a restart");
        assert_eq!(after.ratings.len(), 1);
    }

    #[test]
    fn a_renamed_file_keeps_its_rating() {
        // REV-68: `PhotoId` is a hash of the path, so a rename would otherwise leave the rating
        // stranded on a row nothing points at. The rescan recognises the file by its inode, which
        // a rename in Finder does not change, and carries the rating to the new id.
        let (_sessions, folder, session) = session_with(burst(3, 90));
        let before = session.snapshot();
        let meta = before.photos[1].clone();
        let change = session.set_rating(meta.id, Rating::stars(5)).unwrap();
        session.flush();

        let old = folder.path().join(&meta.rel_path);
        let new = folder.path().join("renamed_by_the_user.CR3");
        fs::rename(&old, &new).unwrap();

        let scan = session.rescan().unwrap();
        assert_eq!(scan.photos.len(), 3, "all three files are still there");
        let after = session.snapshot();
        let renamed = after.photos.iter().find(|p| p.rel_path == "renamed_by_the_user.CR3").expect("the renamed file is in the shoot");
        assert_ne!(renamed.id, meta.id, "the path really did change the id");
        assert_eq!(after.ratings.get(&renamed.id.0), Some(&Rating::stars(5)), "the rating followed the file");
        assert_eq!(after.ratings.len(), 1, "and there is still only one rating");
        // The undo log moved with it, so undo still works after the rename, and it clears the
        // rating rather than restoring a stale one.
        let undone = session.undo().expect("the change is still undoable");
        assert_eq!(undone.photo, renamed.id, "undo is against the new id");
        assert_eq!(undone.before, change.after, "it took the 5 stars off");
        assert_eq!(undone.after, Rating::neutral(), "and left nothing behind");
        assert_eq!(session.snapshot().ratings.get(&renamed.id.0), Some(&Rating::neutral()));
    }

    #[test]
    fn a_file_that_vanishes_keeps_its_row_and_its_rating() {
        // A card read error must not lose work: the row stays, marked absent, so the rating comes
        // back when the file does.
        let (_sessions, folder, session) = session_with(burst(3, 90));
        let meta = session.snapshot().photos[2].clone();
        session.set_rating(meta.id, Rating::stars(4)).unwrap();
        fs::remove_file(folder.path().join(&meta.rel_path)).unwrap();

        session.rescan().unwrap();
        let after = session.snapshot();
        assert_eq!(after.photos.len(), 2, "the scan sees two files now");
        assert_eq!(after.ratings.get(&meta.id.0), Some(&Rating::stars(4)), "the rating outlives the file");
        // The row is kept, not deleted: a file that comes back finds its history again.
        let restored = folder.path().join(&meta.rel_path);
        write_cr3(folder.path(), &meta.rel_path, 3);
        drop(restored);
        session.rescan().unwrap();
        assert_eq!(session.snapshot().photos.len(), 3, "the file came back");
        assert_eq!(session.snapshot().ratings.get(&meta.id.0), Some(&Rating::stars(4)));
    }

    #[test]
    fn a_file_the_parser_cannot_read_is_reported_not_dropped() {
        // todo.md §8, at the session level: the shoot is incomplete and the app is told why.
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("IMG_0001.CR3"), b"not a real raw file").unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let skipped = session.skipped();
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].rel_path, "IMG_0001.CR3");
        assert!(!skipped[0].reason.is_empty());
        assert!(session.snapshot().photos.is_empty());
    }

    #[test]
    fn an_empty_folder_opens_to_an_empty_session() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let snapshot = session.snapshot();
        assert!(snapshot.photos.is_empty());
        assert!(snapshot.batches.is_empty());
        assert!(snapshot.ratings.is_empty());
        // And every one of those is safe to ask about.
        assert!(session.undo().is_none());
        assert!(session.redo().is_none());
    }

    #[test]
    fn a_missing_folder_is_an_error_rather_than_an_empty_shoot() {
        let sessions = tempfile::tempdir().unwrap();
        let missing = sessions.path().join("nope");
        let err = Session::open_in(&missing, sessions.path(), Arc::new(NoListener)).expect_err("a missing folder must fail");
        assert!(matches!(err, SessionError::FolderNotFound(_)), "{err}");
    }

    #[test]
    fn a_moved_folder_keeps_its_session_and_says_so() {
        // docs/contracts/session-api.md: a moved folder is re-matched by fingerprint, and the app
        // shows a note when it happened.
        let parent = tempfile::tempdir().unwrap();
        let sessions = tempfile::tempdir().unwrap();
        let original = parent.path().join("Game1");
        fs::create_dir(&original).unwrap();
        for index in 1..=3u32 {
            write_cr3(&original, &format!("IMG_{index:04}.CR3"), index);
        }
        drop(Session::open_in(&original, sessions.path(), Arc::new(NoListener)).unwrap());

        let moved = parent.path().join("Game1 renamed");
        fs::rename(&original, &moved).unwrap();
        struct Notes(Mutex<Vec<String>>);
        impl SessionListener for Notes {
            fn batches_changed(&self, _batches: Vec<Batch>) {}
            fn files_changed(&self) {}
            fn xmp_error(&self, _photo: PhotoId, _message: String) {}
            fn session_moved(&self, from: String) {
                self.0.lock().unwrap().push(from);
            }
        }
        let notes = Arc::new(Notes(Mutex::new(Vec::new())));
        let session = Session::open_in(&moved, sessions.path(), Arc::clone(&notes) as Arc<dyn SessionListener>).unwrap();
        assert!(matches!(session.matched(), MatchKind::Moved { .. }), "{:?}", session.matched());
        assert_eq!(notes.0.lock().unwrap().len(), 1, "the app is told once");
    }

    #[test]
    fn two_copies_of_a_shoot_get_their_own_sessions() {
        // A copy is not a move: the original is still there, so the second folder is a new shoot
        // and its ratings must not leak into the first (docs/contracts/session-api.md).
        let parent = tempfile::tempdir().unwrap();
        let sessions = tempfile::tempdir().unwrap();
        let a = parent.path().join("card1");
        let b = parent.path().join("card2");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        // Same names and sizes in both folders, so only the folder path tells them apart.
        for index in 1..=3u32 {
            let name = format!("IMG_{index:04}.CR3");
            let contents = synthetic_bytes(index);
            fs::write(a.join(&name), &contents).unwrap();
            fs::write(b.join(&name), &contents).unwrap();
        }
        let first = Session::open_in(&a, sessions.path(), Arc::new(NoListener)).unwrap();
        let photo = first.snapshot().photos[0].clone();
        first.set_rating(photo.id, Rating::stars(5)).unwrap();

        let second = Session::open_in(&b, sessions.path(), Arc::new(NoListener)).unwrap();
        assert!(second.snapshot().ratings.is_empty(), "a copy must not inherit the original's ratings");
    }

    #[test]
    fn a_reshoot_in_the_same_folder_gets_its_own_session() {
        // Same path, different files: a different shoot, and the old session is left alone.
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        write_cr3(folder.path(), "IMG_0001.CR3", 1);
        let first = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let photo = first.snapshot().photos[0].clone();
        first.set_rating(photo.id, Rating::stars(5)).unwrap();
        first.flush();
        drop(first);

        // The new shoot does not inherit the old *database*. The old card's files are gone and a
        // new one's are in. (A sidecar the old session left beside `IMG_0001.CR3` is the
        // photographer's data and would be imported by design, so the stand-in for "a fresh card"
        // clears it.)
        std::fs::remove_file(folder.path().join("IMG_0001.xmp")).ok();
        std::fs::remove_file(folder.path().join("IMG_0001.CR3")).unwrap();
        write_cr3(folder.path(), "IMG_0002.CR3", 2);
        write_cr3(folder.path(), "IMG_0003.CR3", 3);
        let second = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        assert_eq!(second.matched(), firstcut_catalog::MatchKind::Created);
        assert!(second.snapshot().ratings.is_empty());
        assert_eq!(second.snapshot().photos.len(), 2);
    }

    #[test]
    fn importing_from_sidecars_recovers_a_shoot_rated_elsewhere() {
        // docs/contracts/session-api.md: a folder with sidecars but no database imports its
        // ratings, or the first cull would silently discard work done in Lightroom.
        let folder = tempfile::tempdir().unwrap();
        let photos = burst(3, 90);
        for meta in &photos {
            write_cr3(folder.path(), &meta.rel_path, 1);
            let sidecar = folder.path().join(firstcut_xmp::xmp::sidecar_path(&meta.rel_path));
            let mut values = firstcut_xmp::xmp::XmpValues::rating(4);
            values.label = Some("Green".to_string());
            firstcut_xmp::xmp::write_sidecar(&sidecar, &values).unwrap();
        }

        let imported = import_ratings_from_sidecars(folder.path(), &photos);
        assert_eq!(imported.len(), 3, "every sidecar was read");
        let (id, rating) = imported[0];
        assert_eq!(id, photos[0].id);
        assert_eq!(rating.stars, 4);
        assert_eq!(rating.label, Some(ColorLabel::Green));
    }

    #[test]
    fn an_unrated_shoot_imports_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let photos = burst(2, 90);
        for (index, meta) in photos.iter().enumerate() {
            write_cr3(folder.path(), &meta.rel_path, index as u32 + 1);
        }
        assert!(import_ratings_from_sidecars(folder.path(), &photos).is_empty());
    }

    #[test]
    fn a_sidecar_that_is_not_xmp_is_left_alone() {
        // The contract says a non-XMP file is reported, never overwritten.
        let folder = tempfile::tempdir().unwrap();
        let photos = burst(1, 90);
        let meta = &photos[0];
        write_cr3(folder.path(), &meta.rel_path, 1);
        let sidecar = folder.path().join(firstcut_xmp::xmp::sidecar_path(&meta.rel_path));
        fs::write(&sidecar, "<?xml version=\"1.0\"?>\n<photos/>").unwrap();

        assert!(import_ratings_from_sidecars(folder.path(), &photos).is_empty());
        assert_eq!(fs::read_to_string(&sidecar).unwrap(), "<?xml version=\"1.0\"?>\n<photos/>", "the file is untouched");
    }

    #[test]
    fn a_rating_is_visible_in_the_snapshot_before_the_sidecar_is_written() {
        // The < 1 ms promise: the database is the source of truth and the sidecar is the mirror,
        // so the app must never wait for the file write to show the user their own keystroke.
        let (_s, _f, session) = empty_session();
        let meta = session.snapshot().photos[0].clone();
        session.set_rating(meta.id, Rating::stars(3)).unwrap();
        assert_eq!(session.snapshot().ratings.get(&meta.id.0), Some(&Rating::stars(3)), "the rating is in the snapshot immediately, with no flush");
    }

    #[test]
    fn a_change_carries_a_monotonic_id() {
        // The app uses it to drop a change it has already seen.
        let (_s, _f, session) = empty_session();
        let photos = session.snapshot().photos;
        let first = session.set_rating(photos[0].id, Rating::stars(1)).unwrap();
        let second = session.set_rating(photos[1].id, Rating::stars(2)).unwrap();
        let third = session.undo().unwrap();
        assert!(first.id < second.id);
        assert!(second.id < third.id, "an undo is itself a change");
    }

    // ─────────────────────────────────────────────── Finish Cull, on real files (todo.md §9.7)

    /// Six JPEGs one second apart in a temp folder: real files, so Finish really moves things.
    fn six_jpegs() -> tempfile::TempDir {
        use firstcut_meta::meta::exif::fixtures::{jpeg, tiff};
        let dir = tempfile::tempdir().unwrap();
        for n in 1..=6 {
            let stamp = format!("2026:08:27 10:00:{n:02}");
            fs::write(dir.path().join(format!("IMG_{n:04}.JPG")), jpeg(&tiff(&stamp, "", 100, "TEST", None), 600, 400)).unwrap();
        }
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.ends_with(".xmp") && !n.starts_with('.'))
            .collect();
        out.sort();
        out
    }

    #[test]
    fn finish_and_the_tier_counts_follow_the_keep_threshold() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let id = |n: u32| firstcut_batching::batch::photo_id(&format!("IMG_{n:04}.JPG"));
        session.set_rating(id(1), Rating::stars(5)).unwrap();
        session.set_rating(id(2), Rating::stars(4)).unwrap();

        let kept = |session: &Session| {
            let options = firstcut_fileops::FinishOptions {
                unkept: firstcut_fileops::UnkeptAction::MoveToSubfolder("_Not kept".to_string()),
                ..Default::default()
            };
            let plan = session.plan_finish(&options).unwrap();
            let moved: Vec<String> = plan.ops.iter().map(|op| op.from.clone()).collect();
            [1, 2].into_iter().filter(|n| !moved.iter().any(|m| m.ends_with(&format!("IMG_{n:04}.JPG")))).collect::<Vec<_>>()
        };
        let keeps = |session: &Session| tier_counts_at(&session.snapshot(), RatingMode::Stars, session.keep_stars())[&Tier::Keep];

        assert_eq!(kept(&session), vec![1, 2]);
        assert_eq!(keeps(&session), 2);

        session.set_keep_stars(5);
        assert_eq!(kept(&session), vec![1], "a 4-star photo is Good, not kept");
        assert_eq!(keeps(&session), 1);

        // Out-of-range values are clamped to the two choices the app offers.
        session.set_keep_stars(0);
        assert_eq!(session.keep_stars(), 4);
        session.set_keep_stars(9);
        assert_eq!(session.keep_stars(), 5);
    }

    #[test]
    fn finish_moves_the_unkept_photos_and_undo_puts_them_back() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        assert_eq!(session.snapshot().photos.len(), 6);

        // Keep 1 and 2 (4 and 5 stars), call 3 "good"; leave 4-6 unrated.
        let id = |n: u32| firstcut_batching::batch::photo_id(&format!("IMG_{n:04}.JPG"));
        session.set_rating(id(1), Rating::stars(5)).unwrap();
        session.set_rating(id(2), Rating::stars(4)).unwrap();
        session.set_rating(id(3), Rating::stars(3)).unwrap();

        let options = firstcut_fileops::FinishOptions {
            unkept: firstcut_fileops::UnkeptAction::MoveToSubfolder("_Not kept".to_string()),
            ..Default::default()
        };
        let plan = session.plan_finish(&options).unwrap();
        // Dry run: nothing moved yet.
        assert_eq!(names(folder.path()).len(), 6);
        assert!(plan.ops.len() >= 4, "{:?}", plan.ops);

        let run = session.execute_finish(&plan).unwrap();
        assert!(run.summary.is_clean(), "{:?}", run.summary.failed);
        // Stars mode: 4 and 5 stars are the Keep tier. 3 stars is "Good", which Finish also
        // disposes of, because only the Keep tier is kept (todo.md §9.7).
        assert_eq!(names(folder.path()), vec!["IMG_0001.JPG", "IMG_0002.JPG"]);
        assert_eq!(names(&folder.path().join("_Not kept")), vec!["IMG_0003.JPG", "IMG_0004.JPG", "IMG_0005.JPG", "IMG_0006.JPG"]);

        let undo = session.undo_finish().unwrap();
        assert!(!undo.nothing_to_undo);
        assert!(undo.summary.is_clean(), "{:?}", undo.summary.failed);
        assert_eq!(names(folder.path()).len(), 6, "every file is back");
        assert_eq!(session.rescan().unwrap().photos.len(), 6, "and they are in the cull again");

        // A second undo has nothing left to reverse.
        assert!(session.undo_finish().unwrap().nothing_to_undo);
    }

    #[test]
    fn undo_removes_a_finish_folder_it_emptied_but_not_one_with_other_files() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let id = |n: u32| firstcut_batching::batch::photo_id(&format!("IMG_{n:04}.JPG"));
        session.set_rating(id(1), Rating::stars(5)).unwrap();
        let options = firstcut_fileops::FinishOptions {
            unkept: firstcut_fileops::UnkeptAction::MoveToSubfolder("_Not kept".to_string()),
            ..Default::default()
        };

        // A clean undo leaves the shoot as it was: no "_Not kept" folder with only a marker.
        let run = session.execute_finish(&session.plan_finish(&options).unwrap()).unwrap();
        assert!(run.summary.is_clean(), "{:?}", run.summary.failed);
        assert!(folder.path().join("_Not kept").join(firstcut_meta::meta::FINISH_MARKER).exists());
        assert!(session.undo_finish().unwrap().summary.is_clean());
        assert!(!folder.path().join("_Not kept").exists(), "the emptied folder is gone");
        assert_eq!(names(folder.path()).len(), 6);

        // A file the user put in the folder keeps the folder, and the file, where they are.
        let run = session.execute_finish(&session.plan_finish(&options).unwrap()).unwrap();
        assert!(run.summary.is_clean(), "{:?}", run.summary.failed);
        fs::write(folder.path().join("_Not kept").join("notes.txt"), "mine").unwrap();
        assert!(session.undo_finish().unwrap().summary.is_clean());
        assert!(folder.path().join("_Not kept").join("notes.txt").exists());
        assert_eq!(names(folder.path()).len(), 6);

        // A folder that was there before the run stays, even when undo leaves it empty.
        let before = folder.path().join("Rejects");
        fs::create_dir(&before).unwrap();
        let options =
            firstcut_fileops::FinishOptions { unkept: firstcut_fileops::UnkeptAction::MoveToSubfolder("Rejects".to_string()), ..Default::default() };
        let run = session.execute_finish(&session.plan_finish(&options).unwrap()).unwrap();
        assert!(run.summary.is_clean(), "{:?}", run.summary.failed);
        assert!(session.undo_finish().unwrap().summary.is_clean());
        assert!(before.is_dir(), "the user's own folder is not removed");
        assert!(!before.join(firstcut_meta::meta::FINISH_MARKER).exists(), "but its marker is, so a scan reads it again");
        assert_eq!(names(folder.path()).len(), 6);
    }

    #[test]
    fn undo_finish_puts_the_photos_back_in_the_batches_they_left() {
        let (_sessions, _folder, session) = session_with(photo_run());
        let before = session.snapshot().batches;
        // Each batch loses its first photo, and the second one loses every photo.
        for batch in &before {
            session.mark_visited(batch.id).unwrap();
            for id in batch.photo_ids.iter().skip(1) {
                let rating = if batch.index == 1 { Rating::default() } else { Rating::stars(5) };
                session.set_rating(*id, rating).unwrap();
            }
        }
        let run = session.execute_finish(&session.plan_finish(&subfolder_options("_Not kept")).unwrap()).unwrap();
        assert!(run.summary.is_clean(), "{:?}", run.summary.failed);
        session.rescan().unwrap();
        let during = session.snapshot();
        assert_eq!(during.batches.len(), before.len() - 1, "a batch without photos is not listed");
        assert_eq!(during.batches[0].photo_ids, before[0].photo_ids[1..]);
        assert!(during.visited.contains(&during.batches[0].id.0), "it is still a batch the user has been in");
        assert!(!during.visited.contains(&before[0].id.0), "its old name is not left behind");

        assert!(session.undo_finish().unwrap().summary.is_clean());
        session.rescan().unwrap();
        let after = session.snapshot();
        assert_eq!(after.batches, before.iter().map(|b| Batch { provisional: false, ..b.clone() }).collect::<Vec<_>>());
        assert!(before.iter().all(|batch| after.visited.contains(&batch.id.0)));
    }

    #[test]
    fn undo_after_a_finish_leaves_the_ratings_of_the_moved_photos_alone() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let ids: Vec<PhotoId> = session.snapshot().batches.iter().flat_map(|batch| batch.photo_ids.clone()).collect();
        session.set_rating(ids[0], Rating::stars(5)).unwrap();
        session.set_rating(ids[1], Rating::stars(5)).unwrap();
        session.set_rating(ids[1], Rating::stars(3)).unwrap();
        session.flush();
        let before = names(folder.path());
        assert!(session.execute_finish(&session.plan_finish(&subfolder_options("_Not kept")).unwrap()).unwrap().summary.is_clean());
        let finished = names(folder.path());

        assert!(session.undo_step().is_empty(), "the newest change is of a photo that Finish moved");
        session.flush();
        assert_eq!(names(folder.path()), finished, "no stray sidecar");
        // A rating made after the run can still be undone.
        session.set_rating(ids[0], Rating::stars(4)).unwrap();
        assert_eq!(session.undo_step().len(), 1);
        assert!(session.undo_step().is_empty());

        assert!(session.undo_finish().unwrap().summary.is_clean());
        assert_eq!(names(folder.path()), before);
        let undone = session.undo_step();
        assert_eq!(undone.first().map(|change| (change.photo, change.after)), Some((ids[1], Rating::stars(5))));
    }

    #[test]
    fn undo_of_a_photo_that_was_deleted_elsewhere_writes_no_sidecar() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let ids: Vec<PhotoId> = session.snapshot().batches.iter().flat_map(|batch| batch.photo_ids.clone()).collect();
        session.set_rating(ids[0], Rating::stars(5)).unwrap();
        session.set_rating(ids[1], Rating::stars(5)).unwrap();
        session.flush();
        for name in ["IMG_0002.JPG", "IMG_0002.xmp"] {
            fs::remove_file(folder.path().join(name)).unwrap();
        }
        session.rescan().unwrap();
        let before = names(folder.path());
        assert_eq!(session.undo_step().len(), 1, "it does not block the changes before it");
        session.flush();
        assert_eq!(names(folder.path()), before);
        assert_eq!(session.undo_step().first().map(|change| change.photo), Some(ids[0]));
    }

    fn subfolder_options(name: &str) -> firstcut_fileops::FinishOptions {
        firstcut_fileops::FinishOptions { unkept: firstcut_fileops::UnkeptAction::MoveToSubfolder(name.to_string()), ..Default::default() }
    }

    /// The app is killed after two of six files moved: the log was written before the first move, so
    /// a new session still knows the run, keeps the moved photos out of the cull, and undoes it.
    #[test]
    fn a_finish_run_that_was_killed_halfway_can_still_be_undone() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let plan = session.plan_finish(&subfolder_options("_Not kept")).unwrap();
        let run = session.execute_finish(&plan).unwrap();
        // Put the log and the disk in the state a kill leaves: the first file is recorded, the
        // second moved but its row was not updated, the rest never started.
        let rows = records::file_ops(&session.state().db, run.finish_id).unwrap();
        assert_eq!(rows.len(), 6);
        for (index, row) in rows.iter().enumerate().skip(1) {
            records::set_file_op_status(&session.state().db, row.id, records::FILE_OP_PLANNED, None).unwrap();
            if index >= 2 {
                fs::rename(row.dst.as_deref().unwrap(), &row.src).unwrap();
            }
        }
        drop(session);

        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        assert_eq!(session.snapshot().photos.len(), 4, "the two moved photos are not back in the cull");
        assert!(session.can_undo_finish());
        let undo = session.undo_finish().unwrap();
        assert_eq!(undo.summary.done, 2);
        assert!(undo.summary.is_clean(), "{:?}", undo.summary.failed);
        assert_eq!(names(folder.path()).len(), 6, "every file is back");
        assert!(!folder.path().join("_Not kept").exists());
        assert!(!session.can_undo_finish());
    }

    #[test]
    fn a_cancelled_finish_leaves_the_rest_alone_and_undoes_what_it_did() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let plan = session.plan_finish(&subfolder_options("_Not kept")).unwrap();

        // Cancelled before the first file: nothing moves, and no marked folder is left behind.
        let progress = FinishProgress::default();
        progress.cancel();
        let run = session.execute_finish_with(&plan, &progress).unwrap();
        assert_eq!((run.executed.len(), run.skipped), (0, 6));
        assert_eq!(names(folder.path()).len(), 6);
        assert!(!folder.path().join("_Not kept").exists());
        assert!(!session.can_undo_finish());

        // An undo that is cancelled keeps the run, so the next one finishes the job.
        assert!(session.execute_finish(&plan).unwrap().summary.is_clean());
        assert_eq!(session.undo_finish_with(&progress).unwrap().summary.done, 0);
        assert!(session.can_undo_finish());
        assert_eq!(session.undo_finish().unwrap().summary.done, 6);
        assert_eq!(names(folder.path()).len(), 6);
    }

    /// The marker hides a folder from the scan. If no file reached the folder, the photos the user
    /// already keeps there must stay in the cull.
    #[test]
    fn a_finish_that_moved_nothing_does_not_hide_the_folder_it_was_for() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let mine = folder.path().join("Mine");
        fs::create_dir(&mine).unwrap();
        fs::rename(folder.path().join("IMG_0001.JPG"), mine.join("IMG_0001.JPG")).unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let mut plan = session.plan_finish(&subfolder_options("Mine")).unwrap();
        for op in &mut plan.ops {
            op.from.push_str(".gone");
        }
        let run = session.execute_finish(&plan).unwrap();
        assert_eq!(run.summary.done, 0);
        assert!(!mine.join(firstcut_meta::meta::FINISH_MARKER).exists());
        assert!(mine.join("IMG_0001.JPG").exists());
    }

    #[test]
    fn a_reversal_that_failed_is_retried_by_the_next_undo() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let id = |n: u32| firstcut_batching::batch::photo_id(&format!("IMG_{n:04}.JPG"));
        session.set_rating(id(1), Rating::stars(5)).unwrap();
        let options = firstcut_fileops::FinishOptions {
            unkept: firstcut_fileops::UnkeptAction::MoveToSubfolder("_Not kept".to_string()),
            ..Default::default()
        };
        let plan = session.plan_finish(&options).unwrap();
        assert!(session.execute_finish(&plan).unwrap().summary.is_clean());

        // Something new appears where IMG_0004 was, so putting it back would overwrite it.
        let blocker = folder.path().join("IMG_0004.JPG");
        fs::write(&blocker, b"someone else's file").unwrap();
        let first = session.undo_finish().unwrap();
        assert_eq!(first.summary.failed.len(), 1, "{:?}", first.summary.failed);
        assert_eq!(fs::read(&blocker).unwrap(), b"someone else's file");

        // Once the way is clear, undo finishes the job instead of moving on to an older run.
        fs::remove_file(&blocker).unwrap();
        let second = session.undo_finish().unwrap();
        assert!(!second.nothing_to_undo);
        assert!(second.summary.is_clean(), "{:?}", second.summary.failed);
        assert_eq!(names(folder.path()).len(), 6, "every file is back");
        assert!(session.undo_finish().unwrap().nothing_to_undo);
    }

    #[test]
    fn finish_never_moves_a_photo_the_filmstrip_shows_as_kept_in_either_mode() {
        // REV-78 at the level that moves files: a keep made in keep mode is 5 stars in stars mode.
        for mode in [RatingMode::Stars, RatingMode::KeepNotKeep] {
            let folder = six_jpegs();
            let sessions = tempfile::tempdir().unwrap();
            let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
            session.set_rating_mode(mode).unwrap();
            let id = |n: u32| firstcut_batching::batch::photo_id(&format!("IMG_{n:04}.JPG"));
            let keep = match mode {
                RatingMode::Stars => Rating::stars(4),
                RatingMode::KeepNotKeep => Rating::keep(),
            };
            session.set_rating(id(2), keep).unwrap();

            let options = firstcut_fileops::FinishOptions { unkept: firstcut_fileops::UnkeptAction::MoveToTrash, ..Default::default() };
            let plan = session.plan_finish(&options).unwrap();
            assert!(plan.ops.iter().all(|op| !op.from.ends_with("IMG_0002.JPG")), "{mode}: the kept photo is in the plan: {:?}", plan.ops);
            assert_eq!(firstcut_types::display_tier(&keep, mode), Tier::Keep, "{mode}");
        }
    }

    #[test]
    fn a_permanent_delete_run_cannot_be_undone() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let id = |n: u32| firstcut_batching::batch::photo_id(&format!("IMG_{n:04}.JPG"));
        session.set_rating(id(1), Rating::stars(5)).unwrap();
        let plan = session
            .plan_finish(&firstcut_fileops::FinishOptions { unkept: firstcut_fileops::UnkeptAction::DeletePermanently, ..Default::default() })
            .unwrap();
        assert!(!plan.is_undoable());
        assert!(plan.warnings.iter().any(|w| w.contains("cannot be undone")));
        let run = session.execute_finish(&plan).unwrap();
        assert!(!run.summary.undoable);
        assert_eq!(names(folder.path()), vec!["IMG_0001.JPG"]);
        assert!(matches!(session.undo_finish(), Err(SessionError::CannotUndo(_))));
    }

    #[test]
    fn sidecar_settings_decide_whether_a_sidecar_appears() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let sidecar = folder.path().join("IMG_0001.xmp");
        let id = firstcut_batching::batch::photo_id("IMG_0001.JPG");

        // Off: the rating is in the database and nothing is written beside the photo.
        session.set_xmp_settings(XmpSettings { write_sidecars: false, sidecars_for_non_raw: true }).unwrap();
        session.set_rating(id, Rating::stars(4)).unwrap();
        session.flush();
        assert!(!sidecar.exists(), "sidecars are off");
        assert_eq!(session.snapshot().ratings[&id.0].stars, 4);

        // On, but not for a JPEG: still nothing.
        session.set_xmp_settings(XmpSettings { write_sidecars: true, sidecars_for_non_raw: false }).unwrap();
        session.flush();
        assert!(!sidecar.exists(), "no sidecars for non-RAW files");

        // Fully on: the rating that was skipped is written now.
        session.set_xmp_settings(XmpSettings::default()).unwrap();
        session.flush();
        let text = fs::read_to_string(&sidecar).expect("the skipped sidecar is backfilled");
        assert!(text.contains("xmp:Rating=\"4\""), "{text}");
    }

    #[test]
    fn a_first_open_also_reads_a_darktable_named_sidecar() {
        // No `IMG_0002.xmp`, but an `IMG_0002.JPG.xmp` from darktable (or an older Firstcut): its
        // rating is imported, and the file is left exactly as it was.
        let folder = six_jpegs();
        let legacy = folder.path().join("IMG_0002.JPG.xmp");
        firstcut_xmp::xmp::write_sidecar(&legacy, &firstcut_xmp::xmp::document::XmpValues::rating(3)).unwrap();
        let before = fs::read(&legacy).unwrap();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let id = firstcut_batching::batch::photo_id("IMG_0002.JPG");
        assert_eq!(session.snapshot().ratings.get(&id.0).map(|r| r.stars), Some(3));
        assert_eq!(fs::read(&legacy).unwrap(), before);
    }

    #[test]
    fn a_first_open_imports_the_ratings_already_in_sidecars() {
        // Rated in Lightroom, opened in Firstcut for the first time: no database, ratings only in
        // the sidecars. They must be there, and the sidecars must be left exactly as they were.
        let folder = six_jpegs();
        for (name, stars) in [("IMG_0001.JPG", 5u8), ("IMG_0003.JPG", 2)] {
            firstcut_xmp::xmp::write_sidecar(
                &folder.path().join(firstcut_xmp::xmp::sidecar_path(name)),
                &firstcut_xmp::xmp::document::XmpValues::rating(i64::from(stars)),
            )
            .unwrap();
        }
        let before = fs::read_to_string(folder.path().join("IMG_0001.xmp")).unwrap();

        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let ratings = session.snapshot().ratings;
        let stars = |n: u32| ratings.get(&firstcut_batching::batch::photo_id(&format!("IMG_{n:04}.JPG")).0).map(|r| r.stars);
        assert_eq!(stars(1), Some(5));
        assert_eq!(stars(3), Some(2));
        assert_eq!(stars(2), None, "an unrated photo stays unrated");

        session.flush();
        assert_eq!(fs::read_to_string(folder.path().join("IMG_0001.xmp")).unwrap(), before, "importing must not rewrite the sidecar");
    }

    #[test]
    fn a_rescan_after_everything_moved_away_is_not_an_error() {
        // A Finish that moves every photo out (say, "move kept photos to another folder" with
        // nothing unkept) leaves the folder empty. The app re-reads it afterwards and must get an
        // empty answer, not a failure it would have to guess the meaning of.
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let id = |n: u32| firstcut_batching::batch::photo_id(&format!("IMG_{n:04}.JPG"));
        for n in 1..=6 {
            session.set_rating(id(n), Rating::stars(5)).unwrap();
        }
        session.flush();
        for n in 1..=6 {
            fs::remove_file(folder.path().join(format!("IMG_{n:04}.JPG"))).unwrap();
            fs::remove_file(folder.path().join(format!("IMG_{n:04}.xmp"))).ok();
        }
        let scan = session.rescan().expect("an empty folder is a valid answer");
        assert!(scan.photos.is_empty());
        assert!(session.snapshot().photos.is_empty());
    }

    // ── The two bugs from todo.md §0.5's review: sidecar ratings that never arrived, and a
    //    different capture that inherited a name's rating. ─────────────────────────────────

    /// Writes a sidecar next to a photograph, the way Lightroom (or a previous Firstcut) would.
    fn rate_via_sidecar(folder: &Path, rel_path: &str, stars: i64) {
        let sidecar = folder.join(firstcut_xmp::xmp::sidecar_path(rel_path));
        firstcut_xmp::xmp::write_sidecar(&sidecar, &firstcut_xmp::xmp::XmpValues::rating(stars)).unwrap();
    }

    #[test]
    fn a_sidecar_rated_card_copied_into_an_open_shoot_is_imported() {
        // The bug: the import ran only when a session was created, so a Lightroom-rated second
        // card copied into an open shoot arrived with every rating silently missing.
        let (_sessions, folder, session) = empty_session();
        write_cr3(folder.path(), "IMG_0099.CR3", 30);
        rate_via_sidecar(folder.path(), "IMG_0099.CR3", 5);

        session.rescan().unwrap();

        let snapshot = session.snapshot();
        assert_eq!(snapshot.photos.len(), 13, "the new file is in the shoot");
        let id = firstcut_batching::batch::photo_id("IMG_0099.CR3");
        assert_eq!(snapshot.ratings.get(&id.0).map(|rating| rating.stars), Some(5), "its sidecar's rating came with it");
    }

    #[test]
    fn a_photo_rated_elsewhere_while_firstcut_was_closed_is_imported_on_reopen() {
        // The other half of the same bug: not new files, but a photo Firstcut had never rated,
        // given a rating in Lightroom between two opens.
        let (sessions, folder, session) = empty_session();
        let unrated = session.snapshot().photos[6].clone();
        session.close();
        drop(session);

        rate_via_sidecar(folder.path(), &unrated.rel_path, 4);
        let reopened = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();

        assert_eq!(reopened.snapshot().ratings.get(&unrated.id.0).map(|r| r.stars), Some(4));
    }

    #[test]
    fn a_rating_firstcut_made_is_not_overwritten_by_a_sidecar() {
        // The mirror rule, without which the import above would be a liability: a rating row is
        // Firstcut's own say about a photograph, and the sidecar only fills the silence.
        let (_sessions, folder, session) = empty_session();
        let meta = session.snapshot().photos[0].clone();
        session.set_rating(meta.id, Rating::stars(3)).unwrap();
        session.flush();

        // Lightroom (say) re-rates the same photo behind Firstcut's back.
        rate_via_sidecar(folder.path(), &meta.rel_path, 5);
        session.rescan().unwrap();

        let snapshot = session.snapshot();
        assert_eq!(snapshot.ratings.get(&meta.id.0).map(|rating| rating.stars), Some(3), "Firstcut's own rating wins over the sidecar");
    }

    #[test]
    fn a_different_capture_under_a_known_name_does_not_inherit_its_rating() {
        // The bug: `IMG_0000.CR3` is gone and a different photograph — another card whose counter
        // restarted — is saved under that name. The id is a hash of the path, so nothing about the
        // id says the file changed, and the new capture silently inherited the old one's rating.
        let (_sessions, folder, session) = empty_session();
        let meta = session.snapshot().photos[0].clone();
        session.set_rating(meta.id, Rating::stars(5)).unwrap();
        session.flush();
        assert!(folder.path().join("IMG_0000.xmp").is_file());

        // The replacement: different bytes (so a new inode), a different size, nothing that
        // agrees with the photograph that was there.
        fs::remove_file(folder.path().join("IMG_0000.CR3")).unwrap();
        let mut replacement = firstcut_meta::meta::cr3::SyntheticCr3::r8().at("2026:08:28 10:00:00").build();
        replacement.extend_from_slice(&[0u8; 64]);
        fs::write(folder.path().join("IMG_0000.CR3"), &replacement).unwrap();

        session.rescan().unwrap();

        let snapshot = session.snapshot();
        let swapped = snapshot.photos.iter().find(|photo| photo.rel_path == "IMG_0000.CR3").expect("the name still has a photograph");
        assert_eq!(snapshot.ratings.get(&swapped.id.0), None, "the new capture starts unrated, not with the departed one's five stars");
        assert!(session.undo().is_none(), "and undo cannot bring the departed photograph's rating back onto it");
        // The departed photograph's sidecar is still on disk saying five stars — that is the
        // photographer's data, not Firstcut's to delete — but it belongs to the departed capture
        // and must not be read back as the new one's.
        assert!(folder.path().join("IMG_0000.xmp").is_file());
    }

    #[test]
    fn the_same_capture_back_under_the_same_name_keeps_its_rating() {
        // The conservative side of the same check: a file deleted and restored from the card is
        // a new inode with the same content, and lending it its own rating back is what REV-68
        // is for. Only a capture that agrees on *nothing* is treated as new.
        let (_sessions, folder, session) = empty_session();
        let meta = session.snapshot().photos[0].clone();
        session.set_rating(meta.id, Rating::stars(5)).unwrap();

        let bytes = fs::read(folder.path().join("IMG_0000.CR3")).unwrap();
        fs::remove_file(folder.path().join("IMG_0000.CR3")).unwrap();
        fs::write(folder.path().join("IMG_0000.CR3"), &bytes).unwrap();

        session.rescan().unwrap();
        let snapshot = session.snapshot();
        assert_eq!(snapshot.ratings.get(&meta.id.0).map(|rating| rating.stars), Some(5), "the same capture is itself, whatever inode it landed on");
    }

    /// The folder panel can give a path through a symlink, and on Windows one without the `\\?\`
    /// of a resolved path. The moved photos must leave the cull all the same.
    #[cfg(unix)]
    #[test]
    fn a_finish_folder_picked_through_a_symlink_leaves_the_cull() {
        let folder = six_jpegs();
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("Shoot");
        std::os::unix::fs::symlink(folder.path(), &link).unwrap();
        finish_into(&folder, &link.join("Rejects"), &link);
    }

    #[cfg(windows)]
    #[test]
    fn a_finish_folder_picked_on_windows_leaves_the_cull() {
        let folder = six_jpegs();
        finish_into(&folder, &folder.path().join("Rejects"), folder.path());
    }

    fn finish_into(folder: &tempfile::TempDir, chosen: &Path, opened: &Path) {
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(opened, sessions.path(), Arc::new(NoListener)).unwrap();
        let first = firstcut_batching::batch::photo_id("IMG_0001.JPG");
        session.set_rating(first, Rating::stars(5)).unwrap();
        let run = session.execute_finish(&session.plan_finish(&subfolder_options(&chosen.display().to_string())).unwrap()).unwrap();
        assert!(run.summary.is_clean(), "{:?}", run.summary.failed);
        let left: Vec<String> = session.snapshot().photos.iter().map(|photo| photo.rel_path.clone()).collect();
        assert_eq!(left, ["IMG_0001.JPG"]);
        assert!(session.undo_finish().unwrap().summary.is_clean());
        assert_eq!(session.snapshot().photos.len(), 6);
        assert!(!folder.path().join("Rejects").exists(), "undo takes the folder it made away");
    }

    /// Finish into a folder inside a day folder: only that folder leaves the cull, and undo brings
    /// back every photo and removes the folders the run made.
    #[test]
    fn a_nested_finish_folder_does_not_hide_the_folder_above_it() {
        use firstcut_fileops::{FinishOptions, KeptAction, UnkeptAction};
        let subfolder = |path: &str| UnkeptAction::MoveToSubfolder(path.to_string());
        let list = KeptAction::WriteList("Day1/kept.txt".to_string());
        let split = KeptAction::SplitByStars("Day1/Selects".to_string());
        // What Finish does, and how many photos are in the cull after it.
        for (kept, unkept, left) in [
            (KeptAction::None, subfolder("Day1/Rejects"), 2),
            (KeptAction::None, subfolder("Day1/New/Rejects"), 2),
            (list, UnkeptAction::Nothing, 6),
            (split, UnkeptAction::Nothing, 4),
        ] {
            let folder = six_jpegs();
            let day = folder.path().join("Day1");
            fs::create_dir(&day).unwrap();
            for n in 1..=4 {
                let name = format!("IMG_{n:04}.JPG");
                fs::rename(folder.path().join(&name), day.join(&name)).unwrap();
            }
            let sessions = tempfile::tempdir().unwrap();
            let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
            for n in 1..=2 {
                session.set_rating(firstcut_batching::batch::photo_id(&format!("Day1/IMG_{n:04}.JPG")), Rating::stars(5)).unwrap();
            }
            let options = FinishOptions { kept, unkept, ..Default::default() };
            let run = session.execute_finish(&session.plan_finish(&options).unwrap()).unwrap();
            assert!(run.summary.is_clean() && run.summary.done > 0, "{options:?}: {:?}", run.summary);
            assert_eq!(session.snapshot().photos.len(), left, "{options:?}");
            assert!(session.undo_finish().unwrap().summary.is_clean());
            assert_eq!(session.snapshot().photos.len(), 6, "{options:?}");
            assert_eq!(names(&day).len(), 4, "{options:?}: {:?}", names(&day));
            assert!(!["Rejects", "New", "Selects"].iter().any(|made| day.join(made).exists()), "{options:?}");
        }
    }

    /// Photos the user already had in the Finish folder come back with an undo, but the photos of an
    /// earlier run do not.
    #[test]
    fn undo_removes_only_the_marker_of_its_own_run() {
        let folder = six_jpegs();
        let mine = folder.path().join("Mine");
        fs::create_dir(&mine).unwrap();
        fs::rename(folder.path().join("IMG_0001.JPG"), mine.join("IMG_0001.JPG")).unwrap();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        for n in 2..=5 {
            session.set_rating(firstcut_batching::batch::photo_id(&format!("IMG_{n:04}.JPG")), Rating::stars(5)).unwrap();
        }
        session.set_rating(firstcut_batching::batch::photo_id("Mine/IMG_0001.JPG"), Rating::stars(5)).unwrap();
        let finish = || session.execute_finish(&session.plan_finish(&subfolder_options("Mine")).unwrap()).unwrap();

        assert_eq!(finish().summary.done, 1);
        assert_eq!(session.snapshot().photos.len(), 4, "the whole folder is out of the cull");
        session.set_rating(firstcut_batching::batch::photo_id("IMG_0002.JPG"), Rating::default()).unwrap();
        assert_eq!(finish().summary.done, 2, "the photo and its sidecar");
        assert_eq!(session.snapshot().photos.len(), 3);

        assert!(session.undo_finish().unwrap().summary.is_clean());
        assert_eq!(session.snapshot().photos.len(), 4, "the first run still hides the folder");
        assert!(session.undo_finish().unwrap().summary.is_clean());
        assert_eq!(session.snapshot().photos.len(), 6, "the user's own photo is back too");
    }

    /// A folder `Mine` with photo 6 in it, and photo 1 kept. Finish moves the rest to `Mine`.
    fn shoot_with_mine() -> (tempfile::TempDir, tempfile::TempDir, Session) {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("Mine")).unwrap();
        fs::rename(folder.path().join("IMG_0006.JPG"), folder.path().join("Mine/IMG_0006.JPG")).unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        for name in ["IMG_0001.JPG", "Mine/IMG_0006.JPG"] {
            session.set_rating(firstcut_batching::batch::photo_id(name), Rating::stars(5)).unwrap();
        }
        (folder, sessions, session)
    }

    /// Puts the files of a run that went to `folder` back, and sets their rows, as a kill leaves them.
    fn rewind(session: &Session, run: &FinishRun, folder: &str, status: &str) {
        let rows = records::file_ops(&session.state().db, run.finish_id).unwrap();
        for row in rows.iter().filter(|row| Path::new(row.dst.as_deref().unwrap()).parent().unwrap().ends_with(folder)) {
            fs::rename(row.dst.as_deref().unwrap(), &row.src).unwrap();
            records::set_file_op_status(&session.state().db, row.id, status, None).unwrap();
        }
    }

    /// Killed before a file reached `Mine`: the user's photo in it is in the cull at the next open.
    #[test]
    fn a_folder_that_a_killed_finish_did_not_reach_is_not_hidden() {
        let (folder, sessions, session) = shoot_with_mine();
        let options = firstcut_fileops::FinishOptions { kept: firstcut_fileops::KeptAction::MoveTo("Sel".to_string()), ..subfolder_options("Mine") };
        let run = session.execute_finish(&session.plan_finish(&options).unwrap()).unwrap();
        assert_eq!(session.snapshot().photos.len(), 0);
        rewind(&session, &run, "Mine", records::FILE_OP_PLANNED);
        drop(session);

        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        assert_eq!(session.snapshot().photos.len(), 4, "only the two kept photos are out");
        assert!(!folder.path().join("Mine").join(firstcut_meta::meta::FINISH_MARKER).exists());
        assert!(session.undo_finish().unwrap().summary.is_clean());
        assert_eq!(session.snapshot().photos.len(), 6);
        assert!(!folder.path().join("Sel").exists());
    }

    /// Killed after the last file went back and before the marker went.
    #[test]
    fn an_undo_that_was_killed_does_not_leave_a_folder_hidden() {
        for status in [records::FILE_OP_UNDONE, records::FILE_OP_PLANNED] {
            let (folder, sessions, session) = shoot_with_mine();
            let run = session.execute_finish(&session.plan_finish(&subfolder_options("Mine")).unwrap()).unwrap();
            rewind(&session, &run, "Mine", status);
            drop(session);

            let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
            assert_eq!(session.snapshot().photos.len(), 6);
            assert!(!session.can_undo_finish());
            assert!(session.undo_finish().unwrap().nothing_to_undo, "the dead run does not block an earlier one");
        }
    }

    /// Undo put every file back and was killed before it wrote down the last one.
    #[test]
    fn an_undo_that_was_killed_at_its_last_row_does_not_leave_a_folder_hidden() {
        let (folder, sessions, session) = shoot_with_mine();
        let run = session.execute_finish(&session.plan_finish(&subfolder_options("Mine")).unwrap()).unwrap();
        rewind(&session, &run, "Mine", records::FILE_OP_UNDONE);
        let first = records::file_ops(&session.state().db, run.finish_id).unwrap()[0].id;
        records::set_file_op_status(&session.state().db, first, "done", None).unwrap();
        drop(session);
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        assert_eq!(session.snapshot().photos.len(), 6);
        assert!(!session.can_undo_finish());
    }

    /// The first file went to another disk, the app was killed, and the next open is without the disk.
    #[test]
    fn a_disk_that_is_away_at_open_does_not_cost_the_undo() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let disk = tempfile::tempdir().unwrap();
        let (out, away) = (disk.path().join("Volume"), disk.path().join("away"));
        fs::create_dir(&out).unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        let run = session.execute_finish(&session.plan_finish(&subfolder_options(out.to_str().unwrap())).unwrap()).unwrap();
        let rows = records::file_ops(&session.state().db, run.finish_id).unwrap();
        for (index, row) in rows.iter().enumerate() {
            if index > 0 {
                fs::rename(row.dst.as_deref().unwrap(), &row.src).unwrap();
            }
            records::set_file_op_status(&session.state().db, row.id, records::FILE_OP_PLANNED, None).unwrap();
        }
        drop(session);

        fs::rename(&out, &away).unwrap();
        drop(Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap());
        fs::rename(&away, &out).unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        assert!(session.can_undo_finish());
        assert!(session.undo_finish().unwrap().summary.is_clean());
        assert_eq!(session.snapshot().photos.len(), 6);
    }

    /// A run that ended well went to another disk. The disk is away, the card is copied in again, and
    /// the folder is opened: that looks like an undo, but no undo was started.
    #[test]
    fn a_new_copy_of_the_card_while_the_disk_is_away_does_not_cost_the_undo() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let disk = tempfile::tempdir().unwrap();
        let (out, away) = (disk.path().join("Volume"), disk.path().join("away"));
        fs::create_dir(&out).unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        // One photo stays, because an empty folder is a new shoot to the next open.
        session.set_rating(firstcut_batching::batch::photo_id("IMG_0001.JPG"), Rating::stars(5)).unwrap();
        session.execute_finish(&session.plan_finish(&subfolder_options(out.to_str().unwrap())).unwrap()).unwrap();
        drop(session);
        fs::rename(&out, &away).unwrap();
        for name in names(&away) {
            fs::copy(away.join(&name), folder.path().join(&name)).unwrap();
        }
        drop(Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap());
        for name in names(&away) {
            fs::remove_file(folder.path().join(&name)).unwrap();
        }
        fs::rename(&away, &out).unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        assert!(session.can_undo_finish());
        assert!(session.undo_finish().unwrap().summary.is_clean());
        assert_eq!(session.snapshot().photos.len(), 6);
    }

    /// An undo of copies was killed after it removed the last one and before it wrote that down.
    #[test]
    fn a_killed_undo_of_copies_does_not_leave_a_folder_hidden() {
        let (folder, sessions, session) = shoot_with_mine();
        let options = firstcut_fileops::FinishOptions {
            kept: firstcut_fileops::KeptAction::CopyTo("Mine".to_string()),
            unkept: firstcut_fileops::UnkeptAction::Nothing,
            ..Default::default()
        };
        let run = session.execute_finish(&session.plan_finish(&options).unwrap()).unwrap();
        let rows = records::file_ops(&session.state().db, run.finish_id).unwrap();
        for (index, row) in rows.iter().enumerate() {
            fs::remove_file(row.dst.as_deref().unwrap()).unwrap();
            if index > 0 {
                records::set_file_op_status(&session.state().db, row.id, records::FILE_OP_UNDONE, None).unwrap();
            }
        }
        drop(session);
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        assert_eq!(session.snapshot().photos.len(), 6);
        assert!(!session.can_undo_finish());
    }

    /// While a run holds its lock, another open leaves its log and its markers alone.
    #[test]
    fn a_second_open_does_not_tidy_a_run_that_is_at_work() {
        let (folder, sessions, session) = shoot_with_mine();
        let run = session.execute_finish(&session.plan_finish(&subfolder_options("Mine")).unwrap()).unwrap();
        rewind(&session, &run, "Mine", records::FILE_OP_PLANNED);
        let marker = folder.path().join("Mine").join(firstcut_meta::meta::FINISH_MARKER);
        // Only the lock stays: Windows does not let another open rename a database that is in use.
        let lock = session.hold_finish_lock().unwrap();
        drop(session);
        // The files change while a run works, and the database file gets another name with them.
        fs::copy(folder.path().join("IMG_0002.JPG"), folder.path().join("IMG_0007.JPG")).unwrap();
        let rows = |session: &Session| records::file_ops(&session.state().db, run.finish_id).unwrap().len();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        assert!(marker.exists());
        assert!(rows(&session) > 0);
        drop((session, lock));
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        assert!(!marker.exists());
        assert_eq!(rows(&session), 0);
    }

    /// The day folder is opened on its own, and as a part of the whole shoot. Both finish into it.
    #[test]
    fn undo_keeps_the_marker_while_a_run_of_another_session_has_photos_there() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let day_path = folder.path().join("Day1");
        fs::create_dir(&day_path).unwrap();
        for n in 1..=3 {
            let name = format!("IMG_{n:04}.JPG");
            fs::rename(folder.path().join(&name), day_path.join(&name)).unwrap();
        }
        let id = firstcut_batching::batch::photo_id;
        let day = Session::open_in(&day_path, sessions.path(), Arc::new(NoListener)).unwrap();
        for n in 2..=3 {
            day.set_rating(id(&format!("IMG_{n:04}.JPG")), Rating::stars(5)).unwrap();
        }
        assert!(day.execute_finish(&day.plan_finish(&subfolder_options("Rejects")).unwrap()).unwrap().summary.is_clean());
        let all = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        for n in 2..=3 {
            all.set_rating(id(&format!("Day1/IMG_{n:04}.JPG")), Rating::stars(5)).unwrap();
        }
        assert!(all.execute_finish(&all.plan_finish(&subfolder_options("Day1/Rejects")).unwrap()).unwrap().summary.is_clean());

        assert!(day.undo_finish().unwrap().summary.is_clean());
        assert_eq!(all.rescan().unwrap().photos.len(), 3, "photo 1 is back, and the three of the other run are not");
        assert!(all.undo_finish().unwrap().summary.is_clean());
        assert_eq!(all.snapshot().photos.len(), 6);
        assert!(!day_path.join("Rejects").exists());
    }

    /// `Out` and `out` are one folder on a disk that ignores capitals (and two on Linux).
    #[test]
    fn a_folder_spelled_two_ways_keeps_its_marker_until_every_photo_is_back() {
        let (folder, _sessions, session) = shoot_with_mine();
        let options = firstcut_fileops::FinishOptions { kept: firstcut_fileops::KeptAction::MoveTo("Out".to_string()), ..subfolder_options("out") };
        assert!(session.execute_finish(&session.plan_finish(&options).unwrap()).unwrap().summary.is_clean());
        let blocker = folder.path().join("IMG_0004.JPG");
        fs::write(&blocker, b"someone else's file").unwrap();
        assert_eq!(session.undo_finish().unwrap().summary.failed.len(), 1);
        assert!(!session.snapshot().photos.iter().any(|photo| photo.rel_path.to_lowercase().starts_with("out")));
        fs::remove_file(&blocker).unwrap();
        assert!(session.undo_finish().unwrap().summary.is_clean());
        assert_eq!(session.snapshot().photos.len(), 6);
    }

    /// A photo can be a symlink to a file outside the shoot. The folder it goes to is marked all the same.
    #[cfg(unix)]
    #[test]
    fn a_photo_that_is_a_symlink_stays_out_of_the_cull_after_finish() {
        use std::os::unix::fs::symlink;
        let real = six_jpegs();
        let shoot = tempfile::tempdir().unwrap();
        for n in 1..=6 {
            let name = format!("IMG_{n:04}.JPG");
            symlink(real.path().join(&name), shoot.path().join(&name)).unwrap();
        }
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("shoot");
        symlink(shoot.path(), &link).unwrap();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(shoot.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        session.set_rating(firstcut_batching::batch::photo_id("IMG_0001.JPG"), Rating::stars(5)).unwrap();
        let chosen = link.join("Rejects").display().to_string();
        let run = session.execute_finish(&session.plan_finish(&subfolder_options(&chosen)).unwrap()).unwrap();
        assert!(run.summary.is_clean(), "{:?}", run.summary.failed);
        assert_eq!(session.snapshot().photos.len(), 1);
        assert!(session.undo_finish().unwrap().summary.is_clean());
        assert_eq!(session.snapshot().photos.len(), 6);
    }

    #[test]
    fn the_shoot_folder_itself_is_no_finish_folder() {
        let folder = six_jpegs();
        let sessions = tempfile::tempdir().unwrap();
        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(NoListener)).unwrap();
        for chosen in [session.folder().display().to_string(), folder.path().display().to_string(), ".".to_string()] {
            let plan = session.plan_finish(&subfolder_options(&chosen)).unwrap();
            assert!(plan.ops.is_empty(), "{chosen}: {:?}", plan.ops);
            assert!(plan.warnings.iter().any(|warning| warning.contains("shoot folder")), "{:?}", plan.warnings);
        }
    }
}
