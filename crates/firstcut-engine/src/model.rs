//! The model the surfaces bind to: the v1 `AppModel` port (docs/contracts/app-model.md).
//!
//! Ported from `App/Sources/Session/AppModel.swift` at M1, narrowed to what the vertical slice
//! needs — navigation, rating and undo rules are verbatim semantics; the pixel pipeline taps
//! (`updatePipelineFocus`, frame-latency spans, stand-ins) arrive with M2's decode work and are
//! not in this port. The UI never mutates engine state directly: it dispatches registry
//! commands (§4.3), which are the only callers of [`Model`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use firstcut_batching::batch::visual::VisualSig;
use firstcut_batching::batch::{Batch, BatchId, batch_id};
pub use firstcut_catalog::recents::RecentShoot;
use firstcut_meta::meta::PhotoMeta;
use firstcut_types::{BatchingMode, ColorLabel, Flag, PhotoId, Rating, RatingMode, Tier};

use crate::keymap::{KeyChord, Keymap, KeymapStore};
use crate::session::{Cursor, FinishProgress, Session, SessionListener, SessionSnapshot};

/// What phase the app is in (app-model.md). `Loading` is v1's first-photo fast path: the
/// placeholder header has been read and its preview can paint while the full scan runs in the
/// background. Actions wait until the real session is in (`can_act` is false), because ratings
/// and batch navigation need the catalog the scan builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// No folder is open; the welcome state.
    Welcome,
    /// One placeholder photograph is on screen; the full scan is still running.
    Loading,
    /// Photos, batches and ratings are all loaded; the user can act.
    Culling,
}

/// The batch-end arrow rule (app-model.md): stop, or keep swimming.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrowBehavior {
    Stop,
    ContinueIntoNextBatch,
}

/// The explicit-batch-navigation rule (‹ ›): always the first photo, or where the user last was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnteringBatchBehavior {
    FirstPhoto,
    LastViewed,
}

/// The General half of v1's settings the model reads. Defaults are v1's (SettingsModel.swift).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneralSettings {
    /// While a folder is open this and `batching_mode` are the folder's own modes. The saved
    /// defaults for new folders are [`Model::default_modes`].
    pub rating_mode: RatingMode,
    pub batching_mode: BatchingMode,
    pub auto_advance: bool,
    pub arrow_behavior: ArrowBehavior,
    pub entering_behavior: EnteringBatchBehavior,
    pub reject_whole_batch: bool,
    /// Stars that make a keep in stars mode (4 by default; the app offers 4..=5).
    pub keep_stars: u8,
    /// What Finish does with the photos that were not kept (v1's `finishUnkept`).
    pub finish_unkept: firstcut_fileops::UnkeptAction,
    /// What Finish does with the kept photos (v1's `finishKept`).
    pub finish_kept: firstcut_fileops::KeptAction,
    /// Ask before the Finish sheet opens at all (v1's `confirmBeforeFinish`).
    pub confirm_before_finish: bool,
    /// Require the typed word when a Finish run deletes permanently (v1's `confirmPermanentDelete`).
    pub confirm_permanent_delete: bool,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            rating_mode: RatingMode::Stars,
            batching_mode: BatchingMode::Plays,
            auto_advance: false,
            arrow_behavior: ArrowBehavior::ContinueIntoNextBatch,
            entering_behavior: EnteringBatchBehavior::FirstPhoto,
            reject_whole_batch: false,
            keep_stars: 4,
            // v1's `UnkeptAction.default`: not-kept photos move into `_Not kept`.
            finish_unkept: firstcut_fileops::UnkeptAction::MoveToSubfolder("_Not kept".to_string()),
            finish_kept: firstcut_fileops::KeptAction::None,
            confirm_before_finish: true,
            confirm_permanent_delete: true,
        }
    }
}

/// One photo as the surfaces see it: capture-order metadata plus the live rating.
#[derive(Clone, Debug)]
pub struct PhotoVm {
    pub meta: PhotoMeta,
    pub rating: Rating,
}

/// One batch as the surfaces see it: the v1 `BatchVM` fields.
#[derive(Clone, Debug)]
pub struct BatchVm {
    pub id: BatchId,
    /// 0-based position in the shoot.
    pub index: u32,
    /// Photo ids in capture order.
    pub photo_ids: Vec<PhotoId>,
    pub visited: bool,
    /// True until visual signatures settle the batch's boundaries (M2 fills the sigs in).
    pub provisional: bool,
}

impl BatchVm {
    fn of(batch: &Batch, visited: bool) -> Self {
        Self { id: batch.id, index: batch.index, photo_ids: batch.photo_ids.clone(), visited, provisional: batch.provisional }
    }

    pub fn count(&self) -> usize {
        self.photo_ids.len()
    }
}

/// Where in a batch to land when entering it (v1 `Selecting`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selecting {
    First,
    Last,
    LastViewed,
}

/// The model state the surfaces bind to. One at a time; the surfaces drive it through the
/// registry. Interior persistence belongs to the `Session`; everything here is the cursor and
/// view state.
pub struct Model {
    phase: Phase,
    /// Shared so a background rescan can reconcile the folder while the window keeps painting.
    session: Option<Arc<Session>>,
    folder_name: String,
    folder: Option<PathBuf>,
    /// In capture order (app-model.md).
    photos: Vec<PhotoVm>,
    /// photo id → position in `photos`, so a rating update is O(1).
    photo_index: HashMap<PhotoId, usize>,
    batches: Vec<BatchVm>,
    current_batch_index: usize,
    current_photo_index: usize,
    settings: GeneralSettings,
    /// Rating and batching mode for a folder that has not been set up: what Settings saves.
    default_modes: (RatingMode, BatchingMode),
    /// The open folder's first-open prompt has not been answered.
    setup_pending: bool,
    /// Set by `toggle_auto_advance`; `None` means the setting applies.
    auto_advance_override: Option<bool>,
    last_error: Option<String>,
    /// XMP writer failures arriving from the session between dispatches.
    pending_errors: Arc<Mutex<Vec<String>>>,
    /// Re-batches the settle pass pushed while the dispatch loop was not looking.
    pending_batches: Arc<Mutex<Vec<Vec<Batch>>>>,
    /// Present only when a surface asked for persistence; the model then seeds its General
    /// settings from the loaded file and writes back on every general setter.
    settings_store: Option<crate::settings::SettingsStore>,
    /// Bumped whenever the photo catalog changes (open, rescan). The decode pipeline rebuilds
    /// its catalog on a change and keeps its cache otherwise, which is what stops a file landing
    /// in the folder from blanking the strip.
    catalog_revision: u64,
    /// Bumped when the open shoot changes, never by a rescan; see [`Model::shoot_revision`].
    shoot_revision: u64,
    /// Thumbnails that finished while the full scan was still running: there is no `Session` to
    /// submit them to yet, so they wait here and are handed over by [`Model::load_session`].
    pending_signatures: Vec<(PhotoId, VisualSig)>,
    /// Started on the first signature; see [`SignatureWorker`].
    signature_worker: Option<SignatureWorker>,
    /// Recent shoots for the Welcome screen, read from the session databases.
    recents: Vec<RecentShoot>,
    /// Where those databases live. The app attaches it at construction; `open_folder_in` records
    /// the directory it was handed, so the CLI and tests get the list without extra wiring.
    sessions_dir: Option<PathBuf>,
    /// The keyboard map the window routes through (defaults until a store attaches).
    keymap: Keymap,
    /// Defaults + the user's own chords, and the file that holds them.
    keymap_store: Option<KeymapStore>,
    /// Wakes the window when the session queues something from another thread (a re-batch, a
    /// sidecar failure). A window that paints only on input would otherwise show it late.
    waker: Option<Waker>,
    /// The Finish sheet's stage; `Hidden` whenever the culling screen is the surface.
    finish: crate::finish::FinishStage,
    /// Whether Finish moves the files on its own thread; see [`Model::set_background_finish`].
    background_finish: bool,
    /// The run (or undo) that is moving files now.
    finish_job: Option<FinishJob>,
}

/// Why another shoot cannot be opened now: two sessions on one database would both move its files.
const FINISH_RUNNING: &str = "Finish is still moving files. Wait for it to end, or stop it, then open another shoot.";

/// A Finish run, or its undo, on its own thread.
struct FinishJob {
    session: Arc<Session>,
    progress: Arc<FinishProgress>,
    receiver: std::sync::mpsc::Receiver<Result<crate::finish::FinishReport, String>>,
    thread: std::thread::JoinHandle<()>,
}

/// What a [`FinishJob`] does.
enum FinishWork {
    Run(firstcut_fileops::FinishPlan),
    Undo,
}

impl FinishWork {
    fn perform(&self, session: &Session, progress: &FinishProgress) -> Result<crate::finish::FinishReport, String> {
        match self {
            FinishWork::Run(plan) => {
                let run = session.execute_finish_with(plan, progress).map_err(|err| err.to_string())?;
                Ok(crate::finish::FinishReport {
                    done: run.summary.done,
                    failed: run.summary.failed,
                    undoable: run.summary.undoable && run.summary.done > 0,
                    was_undo: false,
                    skipped: run.skipped,
                })
            }
            FinishWork::Undo => {
                let undone = session.undo_finish_with(progress).map_err(|err| err.to_string())?;
                let handled = undone.summary.done as usize + undone.summary.failed.len();
                Ok(crate::finish::FinishReport {
                    done: undone.summary.done,
                    failed: undone.summary.failed,
                    undoable: false,
                    was_undo: true,
                    skipped: progress.counts().1.saturating_sub(handled),
                })
            }
        }
    }
}

impl Model {
    pub fn new() -> Self {
        Self {
            phase: Phase::Welcome,
            session: None,
            folder_name: String::new(),
            folder: None,
            photos: Vec::new(),
            photo_index: HashMap::new(),
            batches: Vec::new(),
            current_batch_index: 0,
            current_photo_index: 0,
            settings: GeneralSettings::default(),
            default_modes: (RatingMode::Stars, BatchingMode::Plays),
            setup_pending: false,
            auto_advance_override: None,
            last_error: None,
            pending_errors: Arc::new(Mutex::new(Vec::new())),
            pending_batches: Arc::new(Mutex::new(Vec::new())),
            settings_store: None,
            catalog_revision: 0,
            shoot_revision: 0,
            pending_signatures: Vec::new(),
            signature_worker: None,
            recents: Vec::new(),
            sessions_dir: None,
            keymap: Keymap::defaults(),
            keymap_store: None,
            waker: None,
            finish: crate::finish::FinishStage::Hidden,
            background_finish: false,
            finish_job: None,
        }
    }

    /// Sets how the session's listener wakes the window (the app passes egui's repaint).
    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    /// Attaches the user's keymap file and makes its layered result the map the window routes.
    pub fn attach_keymap_store(&mut self, store: KeymapStore) {
        self.keymap = store.effective();
        self.keymap_store = Some(store);
    }

    /// The effective map (defaults with the user's overrides on top).
    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    /// The user's `keymap.json`, when one was attached.
    pub fn keymap_path(&self) -> Option<&Path> {
        self.keymap_store.as_ref().map(KeymapStore::path)
    }

    /// Binds `chord` to a command and saves the user's map. The command's existing modes carry
    /// over, so rebinding Stars-mode P does not make it fire in Keep mode. A command's old chords
    /// are replaced, which is v1's "write the command's complete chord set" rule.
    pub fn rebind_keymap(&mut self, command: &str, argument: Option<i64>, chord: &KeyChord) -> Result<(), String> {
        let mode = self.keymap.modes_for(command, argument).and_then(|modes| if modes.len() == 1 { modes.first().copied() } else { None });
        if let Some(store) = self.keymap_store.as_mut() {
            let mut overrides = store.overrides().clone();
            overrides.remove_command(command, argument);
            overrides.bind(chord, command, argument, mode);
            if let Err(err) = store.set_overrides(overrides) {
                let message = err.to_string();
                self.last_error = Some(message.clone());
                return Err(message);
            }
            self.keymap = store.effective();
        } else {
            self.keymap.remove_command(command, argument);
            self.keymap.bind(chord, command, argument, mode);
        }
        Ok(())
    }

    /// Throws the user's overrides away and returns to the shipped map.
    pub fn reset_keymap(&mut self) -> Result<(), String> {
        if let Some(store) = self.keymap_store.as_mut() {
            if let Err(err) = store.reset_to_defaults() {
                let message = err.to_string();
                self.last_error = Some(message.clone());
                return Err(message);
            }
            self.keymap = store.effective();
        } else {
            self.keymap = Keymap::defaults();
        }
        Ok(())
    }

    /// Replaces the user's map with an imported file (v1's `importKeymap`).
    pub fn import_keymap(&mut self, path: &Path) -> Result<(), String> {
        let outcome = if let Some(store) = self.keymap_store.as_mut() {
            match store.import(path) {
                Ok(()) => {
                    self.keymap = store.effective();
                    Ok(())
                }
                Err(err) => Err(err.to_string()),
            }
        } else {
            match std::fs::read_to_string(path) {
                Ok(text) => Keymap::from_json(&text).map(|map| self.keymap = map),
                Err(err) => Err(format!("reading {}: {err}", path.display())),
            }
        };
        if let Err(message) = &outcome {
            self.last_error = Some(message.clone());
        }
        outcome
    }

    /// Writes the effective map (defaults + overrides) to `path` (v1's `exportKeymap`).
    pub fn export_keymap(&mut self, path: &Path) -> Result<(), String> {
        let outcome = if let Some(store) = self.keymap_store.as_ref() {
            store.export(path).map_err(|err| err.to_string())
        } else {
            self.keymap
                .to_json()
                .map_err(|err| format!("writing {}: {err}", path.display()))
                .and_then(|json| std::fs::write(path, json).map_err(|err| format!("writing {}: {err}", path.display())))
        };
        if let Err(message) = &outcome {
            self.last_error = Some(message.clone());
        }
        outcome
    }

    /// Points the Welcome screen at the sessions directory and loads its recent shoots. Safe to
    /// call before any shoot is open; a missing directory just means an empty list.
    pub fn attach_sessions_dir(&mut self, sessions_dir: &Path) {
        self.sessions_dir = Some(sessions_dir.to_path_buf());
        self.refresh_recents();
    }

    /// The Welcome screen's list, newest first. `firstcut_catalog::recents::list` owns the rules
    /// (a vanished folder is not offered, an unreadable database is skipped).
    pub fn recents(&self) -> &[RecentShoot] {
        &self.recents
    }

    fn refresh_recents(&mut self) {
        if let Some(dir) = self.sessions_dir.as_deref() {
            self.recents = firstcut_catalog::recents::list(dir, 8);
        }
    }

    /// Hands the model a settings store (v1's `AppModel` construction order: load, then seed the
    /// General half from the file). A session already open — the UI's open-then-attach order —
    /// gets its keep stars re-synced the way `set_keep_stars` does it.
    pub fn attach_settings_store(&mut self, store: crate::settings::SettingsStore) {
        let general = store.general();
        self.default_modes = (general.rating_mode, general.batching_mode);
        let folder_modes = (self.settings.rating_mode, self.settings.batching_mode);
        self.settings = general;
        self.settings_store = Some(store);
        // A folder that is open already and was set up keeps its own modes.
        if self.session.is_some() && !self.setup_pending {
            (self.settings.rating_mode, self.settings.batching_mode) = folder_modes;
        }
        self.apply_session_settings();
    }

    // ---- state the surfaces read -----------------------------------------------------------

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn folder_name(&self) -> &str {
        &self.folder_name
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    pub fn photos(&self) -> &[PhotoVm] {
        &self.photos
    }

    pub fn batches(&self) -> &[BatchVm] {
        &self.batches
    }

    pub fn current_batch_index(&self) -> usize {
        self.current_batch_index
    }

    pub fn current_photo_index(&self) -> usize {
        self.current_photo_index
    }

    pub fn settings(&self) -> &GeneralSettings {
        &self.settings
    }

    /// Settings → Viewer → "Develop the sensor data, not the embedded preview" (T4).
    pub fn exact_raw(&self) -> bool {
        self.settings_store.as_ref().is_some_and(|store| store.current().viewer.exact_raw)
    }

    /// Settings → Viewer → zoom lock: keep the loupe's pixel size while stepping through photos.
    pub fn zoom_lock(&self) -> bool {
        self.settings_store.as_ref().is_some_and(|store| store.current().viewer.zoom_lock)
    }

    /// Settings → Performance, for the decode bank's budgets and worker count.
    pub fn performance_settings(&self) -> crate::settings::PerformanceJson {
        self.settings_store.as_ref().map(|store| store.current().performance.clone()).unwrap_or_default()
    }

    /// The viewer half of the settings: overlay defaults and their clipping thresholds. The app
    /// and the UI read them without reaching into the settings store.
    pub fn viewer_settings(&self) -> crate::settings::ViewerJson {
        self.settings_store.as_ref().map(|store| store.current().viewer.clone()).unwrap_or_default()
    }

    /// Offers a thumbnail decode's pixels to the batcher. The signature is computed from the same
    /// buffer the filmstrip is about to show — the pipeline never decodes a photo twice for it.
    /// Batches that move are queued on the session listener and arrive through
    /// [`Model::drain_session_messages`].
    ///
    /// During the first-photo fast path there is no session yet; the signature waits in
    /// `pending_signatures` and is submitted the moment the scan finishes, so the placeholder
    /// frame still contributes to its batch's boundary.
    pub fn submit_thumbnail_pixels(&mut self, id: PhotoId, rgba: &[u8], width: u32, height: u32) {
        let signature = firstcut_batching::batch::visual_sig(rgba, width, height);
        if self.session.is_some() {
            self.send_signatures(vec![(id, signature)]);
        } else {
            self.pending_signatures.push((id, signature));
        }
    }

    /// Hands signatures to the background batcher. A re-batch of a 900-photo shoot is ~4 ms of
    /// batching and database writes, and thumbnails land ten at a time while an arrow key is
    /// held: run on the window thread they stalled whole frames and the key repeats were lost.
    /// If the thread cannot start, the work is done here, as before.
    fn send_signatures(&mut self, sigs: Vec<(PhotoId, VisualSig)>) {
        let Some(session) = self.session.clone() else { return };
        if self.signature_worker.is_none() {
            self.signature_worker = SignatureWorker::start();
        }
        let unsent = match self.signature_worker.as_ref() {
            Some(worker) => worker.sender.send((session, sigs)).err().map(|failed| failed.0),
            None => Some((session, sigs)),
        };
        if let Some((session, sigs)) = unsent {
            self.signature_worker = None;
            session.submit_visual_sigs(sigs);
        }
    }

    /// Refuses to open another shoot while Finish moves files, and shows why. True when refused.
    pub fn refuse_open_while_finishing(&mut self) -> bool {
        if self.is_finish_running() {
            self.last_error = Some(FINISH_RUNNING.to_string());
        }
        self.is_finish_running()
    }

    /// The error the alert shows, until the user dismisses it.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// v1's `dismissError()`: the alert stays until the user says so.
    pub fn dismiss_error(&mut self) {
        self.last_error = None;
    }

    /// Photos of a batch in capture order (app-model.md `photos(inBatch:)`).
    pub fn photos_in_batch(&self, index: usize) -> Vec<&PhotoVm> {
        match self.batches.get(index) {
            Some(batch) => batch.photo_ids.iter().filter_map(|id| self.photo(*id)).collect(),
            None => Vec::new(),
        }
    }

    pub fn current_batch(&self) -> Option<&BatchVm> {
        self.batches.get(self.current_batch_index)
    }

    /// The photo the cursor sits on; `None` outside every batch (welcome phase, empty shoot).
    pub fn current_photo(&self) -> Option<&PhotoVm> {
        let batch = self.current_batch()?;
        self.photo_before(batch)
    }

    /// The image the loupe shows next (M2's priority target).
    pub fn current_photo_id(&self) -> Option<PhotoId> {
        self.current_photo().map(|photo| photo.meta.id)
    }

    /// The decode priority window (docs/v2-plan.md §4.2): the current batch, then the next
    /// batch, then the previous one — nearest-first with next before previous. Only the first
    /// three are guaranteed; the pipeline may prefetch more.
    pub fn focus_windows(&self) -> Vec<Vec<PhotoId>> {
        let mut windows = Vec::new();
        for index in [Some(self.current_batch_index), self.current_batch_index.checked_add(1), self.current_batch_index.checked_sub(1)] {
            let Some(index) = index else { continue };
            if let Some(batch) = self.batches.get(index)
                && !batch.photo_ids.is_empty()
            {
                windows.push(batch.photo_ids.clone());
            }
        }
        windows
    }

    /// The photos around the cursor in capture order, across batch edges: up to `behind`
    /// before it and `ahead` after it, the cursor's own photo included. The pipeline prefetches
    /// along this, so the next batch is never a cold start.
    pub fn focus_sequence(&self, behind: usize, ahead: usize) -> Vec<PhotoId> {
        let before: usize = self.batches.iter().take(self.current_batch_index).map(BatchVm::count).sum();
        let position = before + self.current_photo_index;
        let first = position.saturating_sub(behind);
        self.batches.iter().flat_map(|batch| batch.photo_ids.iter().copied()).skip(first).take(position - first + ahead + 1).collect()
    }

    /// Changes when the photo catalog does; the app's decode bank watches it.
    pub fn catalog_revision(&self) -> u64 {
        self.catalog_revision
    }

    /// Changes when a shoot is opened or closed, and stays the same through a rescan. A photo id
    /// is a hash of the file name, and every card starts at IMG_0001: two folders can hold the
    /// same ids for different pictures. Every cache of pixels drops its content on a change.
    pub fn shoot_revision(&self) -> u64 {
        self.shoot_revision
    }

    fn photo_before(&self, batch: &BatchVm) -> Option<&PhotoVm> {
        let id = *batch.photo_ids.get(self.current_photo_index)?;
        self.photo(id)
    }

    pub fn photo(&self, id: PhotoId) -> Option<&PhotoVm> {
        let index = self.photo_index.get(&id)?;
        self.photos.get(*index)
    }

    /// `canAct` in v1: only in the culling phase, and never mid-swap. M2 adds the first-photo
    /// fast path's provisional state; until then phase == culling is the whole rule.
    pub fn can_act(&self) -> bool {
        // Not while Finish moves the files: a rating would write a sidecar beside a photo that has
        // just left the folder.
        self.phase == Phase::Culling && self.finish_job.is_none()
    }

    /// Effective auto-advance: the on-the-fly toggle, then the setting.
    pub fn auto_advance(&self) -> bool {
        self.auto_advance_override.unwrap_or(self.settings.auto_advance)
    }

    /// Tier counts over the shoot, computed on read (v1 maintained counters; the slice recomputes).
    pub fn counts_by_tier(&self) -> HashMap<Tier, usize> {
        let mut counts = HashMap::new();
        for photo in self.photos() {
            let tier = photo.rating.tier_at(self.settings.rating_mode, self.settings.keep_stars);
            *counts.entry(tier).or_insert(0) += 1;
        }
        counts
    }

    /// Everything Finish considers reviewed.
    pub fn rated_count(&self) -> usize {
        self.photos().iter().filter(|p| is_reviewed(&p.rating)).count()
    }

    /// How many photos of one batch are rated, for the batch overview.
    pub fn rated_in_batch(&self, index: usize) -> usize {
        self.batches
            .get(index)
            .map_or(0, |batch| batch.photo_ids.iter().filter(|id| self.photo(**id).is_some_and(|photo| is_reviewed(&photo.rating))).count())
    }

    // ---- finish cull (todo.md §9.7) ---------------------------------------------------------

    /// The sheet's current stage. The UI draws this and dispatches `finish.*` commands; it never
    /// advances the stage itself (docs/v2-plan.md §4.3).
    pub fn finish_stage(&self) -> &crate::finish::FinishStage {
        &self.finish
    }

    /// Totals for the summary screen, from the same tier rule the filmstrip and HUD use.
    pub fn finish_summary(&self) -> crate::finish::FinishSummary {
        crate::finish::FinishSummary {
            counts: self.counts_by_tier(),
            unvisited_batches: self.batches.iter().filter(|batch| !batch.visited).count(),
            batch_count: self.batches.len(),
            total_photos: self.photos.len(),
            can_undo_last: self.session.as_ref().is_some_and(|session| session.can_undo_finish()),
        }
    }

    /// Asks for Finish (and its undo) to move the files on its own thread, with the `Running` stage
    /// on screen. The window turns this on: a copy to another disk takes minutes, and it must keep
    /// painting. The CLI and the tests leave it off and get the report straight back.
    pub fn set_background_finish(&mut self, on: bool) {
        self.background_finish = on;
    }

    /// Whether Finish is moving files right now.
    pub fn is_finish_running(&self) -> bool {
        self.finish_job.is_some()
    }

    fn start_finish_work(&mut self, summary: crate::finish::FinishSummary, work: FinishWork) -> Result<(), String> {
        let Some(session) = self.session.clone() else {
            return Err("finish: no shoot is open".to_string());
        };
        let progress = Arc::new(FinishProgress::default());
        if !self.background_finish {
            let result = work.perform(&session, &progress);
            return self.show_finish_result(summary, result);
        }
        let is_undo = matches!(work, FinishWork::Undo);
        let total = if let FinishWork::Run(plan) = &work { plan.ops.len() } else { 0 };
        let (sender, receiver) = std::sync::mpsc::channel();
        let (worker, shared, waker) = (Arc::clone(&session), Arc::clone(&progress), self.waker.clone());
        let thread = std::thread::Builder::new()
            .name("firstcut-finish".to_string())
            .spawn(move || {
                let _ = sender.send(work.perform(&worker, &shared));
                if let Some(waker) = waker {
                    waker();
                }
            })
            .map_err(|err| format!("finish: the file thread could not start: {err}"))?;
        self.finish_job = Some(FinishJob { session, progress, receiver, thread });
        self.finish = crate::finish::FinishStage::Running { summary, done: 0, total, is_undo, stopping: false };
        Ok(())
    }

    fn show_finish_result(
        &mut self,
        summary: crate::finish::FinishSummary,
        result: Result<crate::finish::FinishReport, String>,
    ) -> Result<(), String> {
        let outcome = match result {
            Ok(report) => {
                self.finish = crate::finish::FinishStage::Report { summary, report };
                Ok(())
            }
            Err(message) => {
                self.last_error = Some(message.clone());
                self.finish = crate::finish::FinishStage::Failed { summary, message: message.clone() };
                Err(message)
            }
        };
        // The files moved (some may have, even in a run that failed), so the catalog is re-read
        // before the sheet goes back to it.
        self.sync_from_session();
        outcome
    }

    /// Shows how far the run is, and takes its report when it ends.
    fn poll_finish_job(&mut self) {
        let Some(job) = self.finish_job.as_ref() else {
            return;
        };
        let result = match job.receiver.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                let (handled, all) = job.progress.counts();
                let cancelled = job.progress.is_cancelled();
                if let crate::finish::FinishStage::Running { done, total, stopping, .. } = &mut self.finish {
                    *done = handled;
                    *total = all.max(*total);
                    *stopping = cancelled;
                }
                return;
            }
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("Finish stopped without a report".to_string()),
        };
        let session = self.finish_job.take().map(|job| {
            let _ = job.thread.join();
            job.session
        });
        // A shoot that was closed meanwhile has no sheet to report to. Its log is in its database.
        let still_open = matches!((&self.session, &session), (Some(open), Some(ran)) if Arc::ptr_eq(open, ran));
        let summary = self.finish.summary().cloned();
        if let (true, Some(summary)) = (still_open, summary) {
            let _ = self.show_finish_result(summary, result);
        }
    }

    /// Stops a run after the file it is on, and waits for that. Called on quit, so the process never
    /// ends in the middle of a file.
    pub fn stop_finish_and_wait(&mut self) {
        if let Some(job) = self.finish_job.take() {
            job.progress.cancel();
            let _ = job.thread.join();
        }
    }

    /// Finish Cull: the confirm question or the summary, depending on the setting. Nothing is
    /// planned or touched here; this only opens the sheet.
    pub fn start_finish(&mut self) -> Result<(), String> {
        if !self.can_act() || self.photos.is_empty() || self.batches.is_empty() {
            return Err("cull.finish: the culling screen is not showing a shoot".to_string());
        }
        if self.finish.is_visible() {
            // A second press while the sheet is up must not throw away the options or dry run.
            return Ok(());
        }
        self.finish = if self.settings.confirm_before_finish {
            crate::finish::FinishStage::Confirm
        } else {
            crate::finish::FinishStage::Summary(self.finish_summary())
        };
        Ok(())
    }

    /// The answer to the confirm stage.
    pub fn confirm_finish(&mut self) -> Result<(), String> {
        if !matches!(self.finish, crate::finish::FinishStage::Confirm) {
            return Err("finish.confirm: the Finish sheet is not asking to confirm".to_string());
        }
        self.finish = crate::finish::FinishStage::Summary(self.finish_summary());
        Ok(())
    }

    /// Summary → options, seeded from Settings → General.
    pub fn show_finish_options(&mut self) -> Result<(), String> {
        let crate::finish::FinishStage::Summary(summary) = self.finish.clone() else {
            return Err("finish.options: the Finish sheet is not showing the summary".to_string());
        };
        let options = firstcut_fileops::FinishOptions {
            unkept: self.settings.finish_unkept.clone(),
            kept: self.settings.finish_kept.clone(),
            rating_mode: self.settings.rating_mode,
            keep_stars: self.settings.keep_stars,
        };
        self.finish = crate::finish::FinishStage::Options { summary, options };
        Ok(())
    }

    /// One options change. The rating mode and keep threshold are the session's and cannot be
    /// faked by a caller, exactly as v1's `updateFinishSettings` pinned `ratingMode`.
    pub fn set_finish_options(
        &mut self,
        unkept: Option<firstcut_fileops::UnkeptAction>,
        kept: Option<firstcut_fileops::KeptAction>,
    ) -> Result<(), String> {
        let crate::finish::FinishStage::Options { summary, mut options } = self.finish.clone() else {
            return Err("finish.unkept/finish.kept: the Finish sheet is not choosing options".to_string());
        };
        if let Some(unkept) = unkept {
            options.unkept = unkept;
        }
        if let Some(kept) = kept {
            options.kept = kept;
        }
        options.rating_mode = self.settings.rating_mode;
        options.keep_stars = self.settings.keep_stars;
        self.finish = crate::finish::FinishStage::Options { summary, options };
        Ok(())
    }

    /// The dry run: everything that would happen, before anything does. The typed-delete gate is
    /// decided here, where the plan, the options and the setting are all in hand.
    pub fn run_finish_dry_run(&mut self) -> Result<(), String> {
        let crate::finish::FinishStage::Options { summary, options } = self.finish.clone() else {
            return Err("finish.preview: the Finish sheet is not choosing options".to_string());
        };
        if let firstcut_fileops::UnkeptAction::MoveToSubfolder(folder) = &options.unkept
            && folder.trim().is_empty()
        {
            return Err("finish.preview: give the not-kept subfolder a name".to_string());
        }
        if crate::finish::kept_needs_path(&options.kept) {
            let path = match &options.kept {
                firstcut_fileops::KeptAction::CopyTo(path)
                | firstcut_fileops::KeptAction::MoveTo(path)
                | firstcut_fileops::KeptAction::SplitByTier(path)
                | firstcut_fileops::KeptAction::SplitByStars(path)
                | firstcut_fileops::KeptAction::WriteList(path) => path,
                firstcut_fileops::KeptAction::None => "",
            };
            if path.trim().is_empty() {
                return Err("finish.preview: give the kept destination a name".to_string());
            }
        }
        let Some(session) = self.session.as_ref() else {
            return Err("finish.preview: no shoot is open".to_string());
        };
        match session.plan_finish(&options) {
            Ok(plan) => {
                let requires_typed_confirmation = self.settings.confirm_permanent_delete && options.unkept.is_destructive() && !plan.is_empty();
                self.finish = crate::finish::FinishStage::DryRun { summary, options, plan, requires_typed_confirmation };
                Ok(())
            }
            Err(err) => {
                let message = err.to_string();
                self.last_error = Some(message.clone());
                self.finish = crate::finish::FinishStage::Failed { summary, message: message.clone() };
                Err(message)
            }
        }
    }

    /// Walks the dry run. `confirmation` is the sheet's typed word; it is checked here as well as
    /// in the view, because a command can arrive from the CLI or the control channel.
    pub fn execute_finish(&mut self, confirmation: Option<&str>) -> Result<(), String> {
        let crate::finish::FinishStage::DryRun { summary, plan, requires_typed_confirmation, .. } = self.finish.clone() else {
            return Err("finish.execute: the Finish sheet is not showing a dry run".to_string());
        };
        if requires_typed_confirmation && confirmation != Some(crate::finish::TYPED_CONFIRMATION) {
            return Err(format!("finish.execute: type {} to confirm a permanent delete", crate::finish::TYPED_CONFIRMATION));
        }
        self.start_finish_work(summary, FinishWork::Run(plan))
    }

    /// Reverses the last Finish run. One press per run: the session consumes the log, so a second
    /// press would reverse an earlier run, which is why `was_undo` exists on the report. The summary
    /// screen offers it too, for a run from before the sheet was closed or the app was relaunched.
    pub fn undo_finish(&mut self) -> Result<(), String> {
        let summary = match self.finish.clone() {
            crate::finish::FinishStage::Report { summary, report } if report.undoable && !report.was_undo => summary,
            crate::finish::FinishStage::Summary(summary) if summary.can_undo_last => summary,
            crate::finish::FinishStage::Report { .. } => return Err("finish.undo: this run cannot be undone".to_string()),
            _ => return Err("finish.undo: there is no Finish run to undo on this screen".to_string()),
        };
        self.start_finish_work(summary, FinishWork::Undo)
    }

    /// One free step back: dry run → options → summary. Nothing has touched the disk in any of
    /// these stages.
    pub fn back_finish(&mut self) -> Result<(), String> {
        match self.finish.clone() {
            crate::finish::FinishStage::Options { summary, .. } => {
                self.finish = crate::finish::FinishStage::Summary(summary);
                Ok(())
            }
            crate::finish::FinishStage::DryRun { summary, options, .. } => {
                self.finish = crate::finish::FinishStage::Options { summary, options };
                Ok(())
            }
            // "Back to Options" on the failure screen: the choices are read from Settings again.
            crate::finish::FinishStage::Failed { summary, .. } => {
                self.finish = crate::finish::FinishStage::Summary(summary);
                self.show_finish_options()
            }
            _ => Err("finish.back: there is no previous Finish screen".to_string()),
        }
    }

    /// Closes the sheet. A Finish that moved every photo out leaves nothing to cull, so the model
    /// goes back to Welcome instead of an empty viewer (v1's `cancelFinish`).
    ///
    /// While files are moving it asks the run to stop instead: the sheet stays up until it has, and
    /// then says what was done.
    pub fn cancel_finish(&mut self) {
        if let Some(job) = self.finish_job.as_ref() {
            job.progress.cancel();
            self.poll_finish_job();
            return;
        }
        self.finish = crate::finish::FinishStage::Hidden;
        if self.phase == Phase::Culling && self.photos.is_empty() {
            self.leave_folder();
        }
    }

    /// File → Close Folder: saves everything and returns to Welcome. Finish is never required.
    /// Reopening the folder resumes on the same batch and photo.
    pub fn close_folder(&mut self) -> Result<(), String> {
        if self.is_finish_running() {
            return Err("Finish is still moving files. Wait for it to end, or stop it, then close the folder.".to_string());
        }
        if self.phase == Phase::Welcome {
            return Err("no folder is open".to_string());
        }
        self.leave_folder();
        self.last_error = None;
        Ok(())
    }

    /// Back to Welcome. The rating writes and the cursor are flushed first.
    fn leave_folder(&mut self) {
        self.close_session();
        self.session = None;
        self.clear_shoot();
        self.refresh_recents();
    }

    /// Welcome's empty state, whichever way the shoot was left.
    fn clear_shoot(&mut self) {
        self.finish = crate::finish::FinishStage::Hidden;
        self.phase = Phase::Welcome;
        self.folder = None;
        self.folder_name.clear();
        self.photos.clear();
        self.photo_index.clear();
        self.batches.clear();
        self.current_batch_index = 0;
        self.current_photo_index = 0;
        self.setup_pending = false;
        (self.settings.rating_mode, self.settings.batching_mode) = self.default_modes;
        self.auto_advance_override = None;
        self.catalog_revision = self.catalog_revision.saturating_add(1);
        self.change_shoot();
    }

    /// Another shoot, or none. Work of the last one may still run, so nothing it left or still
    /// sends may reach the next: its signatures go, and its session keeps the old batch queue. The
    /// error queue stays: a rating file that could not be written is news in any folder.
    fn change_shoot(&mut self) {
        self.shoot_revision = self.shoot_revision.saturating_add(1);
        self.pending_signatures.clear();
        self.pending_batches = Arc::default();
    }

    /// Re-reads the open session's snapshot into the model without another disk pass. The Finish
    /// run already rescanned the folder after moving files; this is what makes the strip agree.
    fn sync_from_session(&mut self) {
        let Some(snapshot) = self.session.as_deref().map(Session::snapshot) else {
            return;
        };
        self.adopt_snapshot(snapshot);
    }

    // ---- open ------------------------------------------------------------------------------

    /// Opens a folder, then restores the state of the shoot from the database. On failure the
    /// model stays Welcome with `last_error` set (app-model.md); on success it drops the
    /// previous session and lands in Culling, seeded from the restored cursor and keep stars.
    pub fn open_folder(&mut self, folder: &Path) -> Result<(), String> {
        // The standard location (firstcut_catalog::sessions_dir) is inside; tests and `bench`
        // need an isolated sessions directory, hence the `open_folder_in` seam.
        let sessions = firstcut_catalog::sessions_dir().map_err(|err| {
            // A failed open reports the same way no matter which leg failed: the phase stays
            // welcome and `last_error` is set (app-model.md). A `HOME` that is gone is just as
            // much "the folder did not open" as a missing shoot folder is.
            self.last_error = Some(err.to_string());
            err.to_string()
        })?;
        self.open_folder_in(folder, &sessions)
    }

    /// `open_folder` with the sessions directory chosen (tests, `bench --folder`).
    pub fn open_folder_in(&mut self, folder: &Path, sessions_dir: &Path) -> Result<(), String> {
        if self.is_finish_running() {
            return Err(FINISH_RUNNING.to_string());
        }
        let batches = Arc::default();
        let listener = SessionForwarder { errors: self.pending_errors.clone(), batches: Arc::clone(&batches), waker: self.waker.clone() };
        let session = Session::open_with(folder, sessions_dir, Arc::new(listener), &self.session_settings()).map_err(|err| {
            self.last_error = Some(err.to_string());
            // A folder that does not open must not close a good shoot.
            if self.session.is_none() {
                self.phase = Phase::Welcome;
            }
            err.to_string()
        })?;
        self.change_shoot();
        self.pending_batches = batches;
        self.folder = Some(folder.to_path_buf());
        self.folder_name = folder.file_name().map_or_else(|| folder.to_string_lossy().to_string(), |name| name.to_string_lossy().to_string());
        self.sessions_dir = Some(sessions_dir.to_path_buf());
        self.load_session(session);
        self.drain_session_messages();
        self.refresh_recents();
        Ok(())
    }

    /// Starts the first-photo fast path: reads the placeholder header (one file), puts its
    /// preview on screen, and leaves the full scan to the caller. `finish_open` installs the real
    /// session; `fail_open` returns to Welcome with the error.
    ///
    /// A folder with no photograph returns the error before the previous session is touched.
    pub fn begin_open(&mut self, folder: &Path) -> Result<(), String> {
        if self.is_finish_running() {
            return Err(FINISH_RUNNING.to_string());
        }
        let name = firstcut_meta::meta::first_photo_name(folder).ok_or_else(|| format!("no photographs in {}", folder.display()))?;
        let meta = firstcut_meta::meta::read_photo(folder, &name)
            .ok_or_else(|| format!("could not read the first photograph ({name}) in {}", folder.display()))?;
        // Commit only after the placeholder is in hand: a bad folder must not close a good shoot.
        self.close_session();
        self.session = None;
        self.change_shoot();
        let id = meta.id;
        self.folder = Some(folder.to_path_buf());
        self.folder_name = folder.file_name().map_or_else(|| folder.to_string_lossy().to_string(), |name| name.to_string_lossy().to_string());
        self.photos = vec![PhotoVm { meta, rating: Rating::default() }];
        self.photo_index = HashMap::from([(id, 0)]);
        self.batches = vec![BatchVm { id: batch_id(id), index: 0, photo_ids: vec![id], visited: false, provisional: true }];
        self.current_batch_index = 0;
        self.current_photo_index = 0;
        (self.settings.rating_mode, self.settings.batching_mode) = self.default_modes;
        self.phase = Phase::Loading;
        self.last_error = None;
        self.catalog_revision = self.catalog_revision.saturating_add(1);
        Ok(())
    }

    /// Installs the finished scan behind the placeholder. `Session::open_in` runs on the app's
    /// thread; the model only swaps the catalog when it arrives.
    pub fn finish_open(&mut self, session: Session) {
        self.load_session(session);
        self.refresh_recents();
    }

    /// The folder could not even start to open. The shoot on screen stays, with the reason.
    pub fn refuse_open(&mut self, message: String) {
        self.last_error = Some(message);
    }

    /// The scan failed after the placeholder painted: back to Welcome, with the reason kept.
    pub fn fail_open(&mut self, message: String) {
        self.session = None;
        self.clear_shoot();
        self.last_error = Some(message);
    }

    /// A listener the app's scan thread can hand to `Session::open_in`, so re-batches and XMP
    /// failures queue on the same channels [`Model::drain_session_messages`] already drains.
    pub fn session_listener(&self) -> Arc<dyn SessionListener> {
        Arc::new(SessionForwarder { errors: Arc::clone(&self.pending_errors), batches: Arc::clone(&self.pending_batches), waker: self.waker.clone() })
    }

    /// What the app's settings say about a session that is about to open. A folder that was set up
    /// before keeps its own modes; see [`crate::session::SessionSettings`].
    pub fn session_settings(&self) -> crate::session::SessionSettings {
        let metadata = self.metadata_settings();
        crate::session::SessionSettings {
            rating_mode: Some(self.default_modes.0),
            batching_mode: Some(self.default_modes.1),
            keep_stars: self.settings.keep_stars,
            xmp: metadata.session_xmp(),
            mapping: metadata.xmp_mapping(),
        }
    }

    /// Brings the open session in line with the settings in force. A failure is shown, never
    /// silent: it means a sidecar could not be queued.
    fn apply_session_settings(&mut self) {
        let settings = crate::session::SessionSettings {
            rating_mode: Some(self.settings.rating_mode),
            batching_mode: Some(self.settings.batching_mode),
            ..self.session_settings()
        };
        let Some(session) = self.session.clone() else { return };
        let recut = session.batching_mode() != self.settings.batching_mode;
        if let Err(err) = session.apply_settings(&settings) {
            self.last_error = Some(err.to_string());
        }
        if recut {
            self.adopt_recut();
        }
    }

    /// Shows the batches after a change of batching mode; the cursor stays on its photo. A
    /// re-batch that was queued under the old mode is dropped, or it would undo the change.
    fn adopt_recut(&mut self) {
        if let Ok(mut queue) = self.pending_batches.lock() {
            queue.clear();
        }
        self.sync_from_session();
        self.mark_current_batch_visited();
        if let Some(batch) = self.current_batch().cloned() {
            self.push_cursor(&batch);
        }
    }

    /// Whether the open folder still needs the answer to "How do you want to cull?".
    pub fn setup_pending(&self) -> bool {
        self.phase == Phase::Culling && self.setup_pending
    }

    /// Answers the first-open prompt for the open folder. The defaults in Settings do not change.
    pub fn set_up_folder(&mut self, batching: BatchingMode, rating: RatingMode) -> Result<(), String> {
        let session = self.session.clone().filter(|_| self.can_act()).ok_or("no folder is open")?;
        let recut = self.setup_pending || session.batching_mode() != batching;
        session.complete_setup(batching, rating).map_err(|err| err.to_string())?;
        self.setup_pending = false;
        self.settings.rating_mode = rating;
        self.settings.batching_mode = batching;
        if recut {
            self.adopt_recut();
        }
        Ok(())
    }

    /// Seeds the model from a session (the split point `bench` also uses: scan → model).
    pub fn load_session(&mut self, session: Session) {
        // A folder that was set up keeps its own modes; a new one starts with the defaults. A
        // session opened before the settings changed (or by a caller with none) is brought in line
        // first; with the same settings this writes nothing.
        self.setup_pending = !session.setup_done();
        (self.settings.rating_mode, self.settings.batching_mode) =
            if self.setup_pending { self.default_modes } else { (session.rating_mode(), session.batching_mode()) };
        let applied = session.apply_settings(&crate::session::SessionSettings {
            rating_mode: Some(self.settings.rating_mode),
            batching_mode: Some(self.settings.batching_mode),
            ..self.session_settings()
        });
        let snapshot = session.snapshot();
        self.photo_index = snapshot.photos.iter().enumerate().map(|(position, meta)| (meta.id, position)).collect();
        self.photos =
            snapshot.photos.into_iter().map(|meta| PhotoVm { rating: snapshot.ratings.get(&meta.id.0).copied().unwrap_or_default(), meta }).collect();
        self.batches = snapshot.batches.iter().map(|batch| BatchVm::of(batch, snapshot.visited.contains(&batch.id.0))).collect();
        self.current_batch_index = 0;
        self.current_photo_index = 0;
        // Restore the cursor the database kept: the batch it points into, if re-batching has not
        // eaten it, and the photo it pointed at within that batch.
        if let Some(cursor) = snapshot.cursor
            && let Some(position) = self
                .batches
                .iter()
                .position(|b| b.id == cursor.batch && b.photo_ids.contains(&cursor.photo))
                .or_else(|| self.batches.iter().position(|b| b.photo_ids.contains(&cursor.photo)))
                .or_else(|| self.batches.iter().position(|b| b.id == cursor.batch))
        {
            self.current_batch_index = position;
            if let Some(within) = self.batches.get(position).and_then(|batch| batch_position_of(batch, cursor.photo)) {
                self.current_photo_index = within;
            }
        }
        self.session = Some(Arc::new(session));
        self.phase = Phase::Culling;
        self.finish = crate::finish::FinishStage::Hidden;
        self.last_error = applied.err().map(|err| err.to_string());
        self.catalog_revision = self.catalog_revision.saturating_add(1);
        // The batch on screen has been seen (v1 marked it on open): it is frozen against a
        // re-batch from here on, and the database knows where the user is.
        self.mark_current_batch_visited();
        if let Some(batch) = self.current_batch().cloned() {
            self.push_cursor(&batch);
        }
        // Thumbnails decoded against the placeholder catalog still count; hand their signatures
        // to the session now that one exists.
        if !self.pending_signatures.is_empty() {
            let sigs = std::mem::take(&mut self.pending_signatures);
            self.send_signatures(sigs);
        }
    }

    /// Reconciles the open folder with the disk (the watcher calls this, and `file.rescan` does).
    /// Photos that stayed keep their cache entries; the cursor follows its photo by id.
    pub fn rescan_folder(&mut self) -> Result<(), String> {
        let rescanned = match self.session.as_ref() {
            Some(session) => session.rescan().map(|_| session.snapshot()),
            None => return Ok(()),
        };
        let snapshot = match rescanned {
            Ok(snapshot) => snapshot,
            Err(err) => {
                let message = err.to_string();
                self.last_error = Some(message.clone());
                return Err(message);
            }
        };
        self.adopt_snapshot(snapshot);
        Ok(())
    }

    /// Installs a snapshot the session already produced. The cursor follows its photo by id, so a
    /// rescan or a Finish run moves the view with the files rather than jumping to the top.
    fn adopt_snapshot(&mut self, snapshot: SessionSnapshot) {
        // A re-batch that waits can be older than the snapshot, and would then take a new photo out
        // of the batches again. The session has the newest of both.
        let waiting = self.pending_batches.lock().is_ok_and(|mut queue| !std::mem::take(&mut *queue).is_empty());
        let snapshot = self.session.as_ref().filter(|_| waiting).map_or(snapshot, |session| session.snapshot());
        let current = self.current_photo_id();
        self.photo_index = snapshot.photos.iter().enumerate().map(|(position, meta)| (meta.id, position)).collect();
        self.photos = snapshot
            .photos
            .into_iter()
            .map(|meta| {
                let rating = snapshot.ratings.get(&meta.id.0).copied().unwrap_or_default();
                PhotoVm { meta, rating }
            })
            .collect();
        self.batches = snapshot.batches.iter().map(|batch| BatchVm::of(batch, snapshot.visited.contains(&batch.id.0))).collect();
        if let Some(photo) = current
            && let Some(position) = self.batches.iter().position(|batch| batch.photo_ids.contains(&photo))
        {
            self.current_batch_index = position;
            self.current_photo_index = self.batches.get(position).and_then(|batch| batch_position_of(batch, photo)).unwrap_or(0);
        }
        self.current_batch_index = self.current_batch_index.min(self.batches.len().saturating_sub(1));
        self.current_photo_index = self.current_photo_index.min(self.current_batch().map_or(0, BatchVm::count).saturating_sub(1));
        // The re-batch that waited can have put the photo on screen in another batch: the user is in
        // that one now, so a later cut must not change it.
        if waiting && let Some(batch) = self.current_batch().cloned() {
            self.mark_current_batch_visited();
            self.push_cursor(&batch);
        }
        self.catalog_revision = self.catalog_revision.saturating_add(1);
        // `last_error` is left alone: a file landing in the folder does not answer an alert the
        // user has not read yet.
        self.drain_session_messages();
    }

    /// Flushes the sidecar writer and checkpoints the database. Called on quit: the queue is
    /// debounced, so a window closing within a second of a rating would otherwise lose it.
    pub fn close_session(&self) {
        if let Some(session) = self.session.as_ref() {
            session.close();
        }
    }

    // ---- navigation ------------------------------------------------------------------------

    /// A cursor moves only through these, so "only photos in the current batch can be rated" and
    /// the visited/cursor bookkeeping hold no matter who drives (UI, CLI, remote).
    pub fn move_photo(&mut self, by: i32) {
        if !self.can_act() {
            return;
        }
        let Some(batch) = self.current_batch().cloned() else { return };
        if batch.count() == 0 {
            return;
        }
        // A photo that Finish took away keeps its place in the batch for an undo; the cursor
        // passes over it.
        let mut target = self.current_photo_index as i64 + by as i64;
        while let Some(id) = usize::try_from(target).ok().and_then(|index| batch.photo_ids.get(index)) {
            if self.photo(*id).is_some() || by == 0 {
                self.set_current_photo(target as usize);
                return;
            }
            target += i64::from(by.signum());
        }
        if self.settings.arrow_behavior == ArrowBehavior::ContinueIntoNextBatch {
            // Leaving forward lands on the next batch's first photo, backward on the previous
            // batch's last — EnteringBatchBehavior is about explicit batch navigation, not
            // rolling over an edge (app-model.md `movePhoto`).
            if by > 0 && self.move_batch_selecting(1, Selecting::First) {
                return;
            }
            if by < 0 && self.move_batch_selecting(-1, Selecting::Last) {}
        }
    }

    pub fn move_batch(&mut self, by: i32) {
        let selecting = match self.settings.entering_behavior {
            EnteringBatchBehavior::LastViewed => Selecting::LastViewed,
            EnteringBatchBehavior::FirstPhoto => Selecting::First,
        };
        self.move_batch_selecting(by, selecting);
    }

    /// The ‹ › of it: forward goes to the next batch's first frame, back to the previous batch's
    /// last — whichever way the user entered the batch they are leaving. The
    /// `enteringBatchBehavior` setting does not apply (app-model.md `jumpBatch`).
    pub fn jump_batch(&mut self, forward: bool) {
        if forward {
            self.move_batch_selecting(1, Selecting::First);
        } else {
            self.move_batch_selecting(-1, Selecting::Last);
        }
    }

    /// `index` is within the current batch.
    pub fn go_to_photo(&mut self, index: usize) {
        if !self.can_act() {
            return;
        }
        self.set_current_photo(index);
    }

    /// Puts the cursor on one photo anywhere in the shoot, in one step: a filmstrip click far
    /// away must not walk batch by batch, because each step marks a batch visited that the user
    /// never looked at. A position outside the shoot leaves the cursor where it is.
    pub fn select_photo(&mut self, batch_index: usize, photo_index: usize) {
        if !self.can_act() {
            return;
        }
        if batch_index == self.current_batch_index {
            self.set_current_photo(photo_index);
            return;
        }
        let Some(batch) = self.batches.get(batch_index).cloned() else { return };
        if photo_index >= batch.count() {
            return;
        }
        self.current_batch_index = batch_index;
        self.current_photo_index = photo_index;
        self.mark_current_batch_visited();
        self.push_cursor(&batch);
        // Leaving a batch flushes the debounced XMP queue, the same as a batch step.
        if let Some(session) = self.session.as_ref() {
            session.flush();
        }
    }

    /// Go to Batch and the batch overview: enters a batch anywhere in the shoot, in one step. The
    /// photo it lands on follows "Entering a batch", as the batch keys do.
    pub fn go_to_batch(&mut self, index: usize) {
        let Some(batch) = self.batches.get(index) else { return };
        let photo = match self.settings.entering_behavior {
            EnteringBatchBehavior::FirstPhoto => 0,
            EnteringBatchBehavior::LastViewed => self.position_of_last_viewed(batch),
        };
        self.select_photo(index, photo);
    }

    /// Steps past the current photo whatever the arrows-at-edges setting says. Auto-advance and
    /// ⇧1…⇧5 both exist so you never have to stop mid-burst, and every burst ends at the edge, so
    /// crossing into the next batch is the useful behaviour (app-model.md `advance`).
    pub fn advance(&mut self) {
        let Some(batch) = self.current_batch().cloned() else { return };
        let next = batch.photo_ids.iter().enumerate().skip(self.current_photo_index + 1).find(|(_, id)| self.photo(**id).is_some());
        if let Some((index, _)) = next {
            self.set_current_photo(index);
            return;
        }
        self.move_batch_selecting(1, Selecting::First);
    }

    fn set_current_photo(&mut self, index: usize) {
        let Some(batch) = self.current_batch().cloned() else { return };
        if index >= batch.count() {
            return;
        }
        self.current_photo_index = index;
        self.mark_current_batch_visited();
        self.push_cursor(&batch);
    }

    fn move_batch_selecting(&mut self, by: i32, selecting: Selecting) -> bool {
        // A batch that Finish emptied has nothing to show, so the step goes on to the next one.
        let mut target = self.current_batch_index as i64 + by as i64;
        let (position, batch) = loop {
            let Some(position) = usize::try_from(target).ok() else { return false };
            let Some(batch) = self.batches.get(position) else { return false };
            if by == 0 || batch.photo_ids.iter().any(|id| self.photo(*id).is_some()) {
                break (position, batch.clone());
            }
            target += i64::from(by.signum());
        };
        let is_here = |id: &PhotoId| self.photo(*id).is_some();
        let first = batch.photo_ids.iter().position(is_here).unwrap_or(0);
        let photo_index = match selecting {
            Selecting::First => first,
            Selecting::Last => batch.photo_ids.iter().rposition(is_here).unwrap_or(0),
            Selecting::LastViewed => {
                let viewed = self.position_of_last_viewed(&batch);
                if batch.photo_ids.get(viewed).is_some_and(is_here) { viewed } else { first }
            }
        };
        self.current_batch_index = position;
        self.current_photo_index = photo_index;
        self.mark_current_batch_visited();
        self.push_cursor(&batch);
        // Leaving a batch flushes the debounced XMP queue (task.md §6.3; session-api.md).
        if let Some(session) = self.session.as_ref() {
            session.flush();
        }
        true
    }

    fn position_of_last_viewed(&self, batch: &BatchVm) -> usize {
        let Some(session) = self.session.as_ref() else { return 0 };
        let Some(photo) = session.snapshot().last_photo_in_batch.get(&batch.id.0).copied().and_then(|id| self.photo(PhotoId(id))) else {
            return 0;
        };
        batch_position_of(batch, photo.meta.id).unwrap_or(0)
    }

    fn mark_current_batch_visited(&mut self) {
        let Some(session) = self.session.as_ref() else { return };
        let Some(batch) = self.batches.get_mut(self.current_batch_index) else { return };
        if !batch.visited {
            batch.visited = true;
            let _ = session.mark_visited(batch.id);
        }
    }

    fn push_cursor(&mut self, batch: &BatchVm) {
        let Some(session) = self.session.as_ref() else { return };
        if let Some(photo) = self.current_photo() {
            let _ = session.set_cursor(Cursor { batch: batch.id, photo: photo.meta.id });
        }
    }

    // ---- rating ----------------------------------------------------------------------------

    /// Every way of rating a photo funnels through `rate_photo`. The session owns persistence
    /// (DB now, XMP debounced ≤ 1 s); undo works because `set_rating` hands back the before/after
    /// pair, recorded before the local state moves (app-model.md `rateCurrent`).
    pub fn rate_current(&mut self, apply: impl FnOnce(Rating) -> Rating) -> Option<Rating> {
        let photo_id = self.current_photo_id()?;
        self.rate_photo(photo_id, apply, true)
    }

    /// The current photo, then honour auto-advance.
    fn rate_photo(&mut self, photo_id: PhotoId, apply: impl FnOnce(Rating) -> Rating, advance_after: bool) -> Option<Rating> {
        if !self.can_act() {
            return None;
        }
        let photo = self.photo(photo_id)?;
        let updated = apply(photo.rating);
        if updated == photo.rating {
            return None;
        }
        // The session owns persistence; a writer failure surfaces as `last_error`, the local
        // rating still moves — the same listener backstop v1 had.
        if let Some(session) = self.session.as_ref()
            && let Err(err) = session.set_rating(photo_id, updated)
        {
            self.last_error = Some(err.to_string());
        }
        self.apply_rating_locally(photo_id, updated);
        if advance_after && self.auto_advance() {
            self.advance();
        }
        Some(updated)
    }

    /// A change that is already persisted gets only mirrored locally (undo, reject batch).
    fn apply_rating_locally(&mut self, photo_id: PhotoId, rating: Rating) {
        if let Some(position) = self.photo_index.get(&photo_id)
            && let Some(photo) = self.photos.get_mut(*position)
        {
            photo.rating = rating;
        }
    }

    /// Switching mode mid-session is allowed and loses nothing: stars and keep are kept
    /// consistent, and the visible tier is derived at read time (todo.md §6).
    pub fn set_rating_mode(&mut self, mode: RatingMode) {
        self.settings.rating_mode = mode;
        self.default_modes.0 = mode;
        // Finish plans, split-folder names and the XMP spelling follow the session's mode.
        self.apply_session_settings();
        self.persist_settings();
    }

    /// Settings → General → Batch by: the default for new folders, and a re-cut of the open one.
    /// Batches the user has been in stay as they are.
    pub fn set_batching_mode(&mut self, mode: BatchingMode) {
        self.settings.batching_mode = mode;
        self.default_modes.1 = mode;
        self.apply_session_settings();
        self.persist_settings();
    }

    pub fn set_auto_advance(&mut self, on: bool) {
        self.settings.auto_advance = on;
        self.auto_advance_override = None;
        self.persist_settings();
    }

    /// Caps-Lock's session-scoped override: deliberately NOT persisted (v1's behaviour — it is
    /// the session's say, not the app's).
    pub fn toggle_auto_advance(&mut self) {
        self.auto_advance_override = Some(!self.auto_advance());
    }

    pub fn set_keep_stars(&mut self, stars: u8) {
        // 4..=5 are the two meanings the app offers (`clamp_keep_stars`).
        self.settings.keep_stars = clamp_keep_stars(stars);
        if let Some(session) = self.session.as_ref() {
            session.set_keep_stars(self.settings.keep_stars);
        }
        self.persist_settings();
    }

    /// The metadata half of the settings (sidecars, keep spelling, DNG writes). Settings →
    /// Metadata edits this shape; only the two sidecar switches are wired into the live session
    /// today, the rest reach the writer through the Finish/XMP plumbing.
    pub fn metadata_settings(&self) -> crate::settings::MetadataJson {
        self.settings_store.as_ref().map(|store| store.current().metadata.clone()).unwrap_or_default()
    }

    pub fn set_viewer_settings(&mut self, viewer: crate::settings::ViewerJson) {
        if let Some(store) = self.settings_store.as_mut()
            && let Err(err) = store.set_viewer(viewer)
        {
            self.last_error = Some(err.to_string());
        }
    }

    pub fn set_metadata_settings(&mut self, metadata: crate::settings::MetadataJson) {
        if let Some(session) = self.session.as_ref() {
            session.set_xmp_mapping(metadata.xmp_mapping());
            if let Err(err) = session.set_xmp_settings(metadata.session_xmp()) {
                self.last_error = Some(err.to_string());
            }
        }
        if let Some(store) = self.settings_store.as_mut()
            && let Err(err) = store.set_metadata(metadata)
        {
            self.last_error = Some(err.to_string());
        }
    }

    pub fn set_performance_settings(&mut self, performance: crate::settings::PerformanceJson) {
        if let Some(store) = self.settings_store.as_mut()
            && let Err(err) = store.set_performance(performance)
        {
            self.last_error = Some(err.to_string());
        }
    }

    /// Settings → General applies as one change: one write, and the fields with side effects
    /// (keep stars reaching the session, a new auto-advance value clearing Caps Lock's override)
    /// are honoured exactly as their individual setters would.
    pub fn set_general_settings(&mut self, general: GeneralSettings) {
        let auto_advance_changed = self.settings.auto_advance != general.auto_advance;
        // Only a mode the user changed becomes the new default: the rest of the page is saved with
        // the open folder's modes on screen.
        if self.settings.rating_mode != general.rating_mode {
            self.default_modes.0 = general.rating_mode;
        }
        if self.settings.batching_mode != general.batching_mode {
            self.default_modes.1 = general.batching_mode;
        }
        self.settings = general;
        if auto_advance_changed {
            self.auto_advance_override = None;
        }
        self.apply_session_settings();
        self.persist_settings();
    }

    /// Settings → General → "Reject Whole Batch" (off by default; v1's `rejectWholeBatch`).
    pub fn set_reject_whole_batch(&mut self, on: bool) {
        self.settings.reject_whole_batch = on;
        self.persist_settings();
    }

    pub fn set_arrow_behavior(&mut self, behavior: ArrowBehavior) {
        self.settings.arrow_behavior = behavior;
        self.persist_settings();
    }

    pub fn set_entering_behavior(&mut self, behavior: EnteringBatchBehavior) {
        self.settings.entering_behavior = behavior;
        self.persist_settings();
    }

    /// Writes the general half back through the attached store, when a surface gave the model
    /// one. Failures land in `last_error` like every other side effect the window shows; without
    /// a store (tests, `bench`) persistence is a no-op.
    fn persist_settings(&mut self) {
        let (rating_mode, batching_mode) = self.default_modes;
        let saved = GeneralSettings { rating_mode, batching_mode, ..self.settings.clone() };
        if let Some(store) = self.settings_store.as_mut()
            && let Err(err) = store.set_general_from(saved)
        {
            self.last_error = Some(err.to_string());
        }
    }

    // ---- rating primitives (the one place a field changes) ---------------------------------

    pub fn rate_stars(&mut self, stars: u8) -> Option<Rating> {
        let stars = stars.min(5);
        self.rate_current(|rating| Rating { stars, ..rating })
    }

    pub fn rate_stars_and_advance(&mut self, stars: u8) -> Option<Rating> {
        // ⇧1…⇧5 always advances, auto-advance or not (app-model.md `setStarsAndAdvance`): rate
        // without the auto step so the cursor moves once, then advance.
        let stars = stars.clamp(1, 5);
        let photo_id = self.current_photo_id()?;
        let updated = self.rate_photo(photo_id, |rating| Rating { stars, ..rating }, false);
        if updated.is_some() {
            self.advance();
        }
        updated
    }

    pub fn toggle_pick_flag(&mut self) -> Option<Rating> {
        self.rate_current(|rating| Rating { flag: if rating.flag == Flag::Pick { Flag::None } else { Flag::Pick }, ..rating })
    }

    pub fn set_keep(&mut self) -> Option<Rating> {
        // The two buttons, not a toggle: idempotent. A "Keep" button that toggled would make a
        // second click mean "not keep", which is not what the button says (app-model.md).
        self.rate_current(kept)
    }

    pub fn set_not_keep(&mut self) -> Option<Rating> {
        self.rate_current(|rating| Rating { keep: false, ..rating })
    }

    pub fn toggle_keep(&mut self) -> Option<Rating> {
        // On a rejected photo this is always a keep: the user changed their mind about it.
        self.rate_current(|rating| if rating.keep && !rating.is_rejected() { Rating { keep: false, ..rating } } else { kept(rating) })
    }

    /// A reject takes the keep away, so a photo never holds two answers. Stars stay, as in v1.
    pub fn reject_flag(&mut self) -> Option<Rating> {
        self.rate_current(|rating| Rating { flag: Flag::Reject, keep: false, ..rating })
    }

    pub fn unflag(&mut self) -> Option<Rating> {
        self.rate_current(|rating| Rating { flag: Flag::None, ..rating })
    }

    pub fn toggle_flag(&mut self) -> Option<Rating> {
        self.rate_current(|rating| Rating { flag: if rating.flag == Flag::None { Flag::Pick } else { Flag::None }, ..rating })
    }

    pub fn set_label(&mut self, label: Option<ColorLabel>) -> Option<Rating> {
        self.rate_current(|rating| Rating { label, ..rating })
    }

    /// Settings → General → "Reject Whole Batch", off by default: X for every frame of the
    /// current batch, as one step that one ⌘Z takes back, then on to the next batch. It only
    /// flags: nothing leaves the disk until Finish (app-model.md `rejectCurrentBatch`).
    pub fn reject_current_batch(&mut self) -> bool {
        if !self.settings.reject_whole_batch || !self.can_act() {
            return false;
        }
        let Some(batch) = self.current_batch().cloned() else { return false };
        let Some(session) = self.session.as_ref() else { return false };
        let updates: Vec<(PhotoId, Rating)> = batch
            .photo_ids
            .iter()
            .filter_map(|id| self.photo(*id).map(|photo| (*id, photo.rating)))
            // v1's rule (`rejectCurrentBatch`): only photos nobody has rated yet. A batch that is
            // half culled must not have its Good or 3-star calls flattened to Rejected.
            .filter(|(_, rating)| rating.is_neutral())
            .map(|(id, rating)| (id, Rating { flag: Flag::Reject, ..rating }))
            .filter(|(id, updated)| self.photo(*id).is_some_and(|photo| photo.rating != *updated))
            .collect();
        if !updates.is_empty() {
            // `set_ratings` records the batch as one undo step (session-api.md).
            if let Ok(changes) = session.set_ratings(&updates) {
                for change in changes {
                    self.apply_rating_locally(change.photo, change.after);
                }
            }
        }
        self.move_batch(1);
        true
    }

    // ---- undo ------------------------------------------------------------------------------

    /// One undo is one *step*: a single rating, or every frame of a whole-batch reject. Undo
    /// navigates to the batch the step was made in, then reverts it (app-model.md `undo`), so
    /// the only-rate-here rule still holds visibly. A step lands on the last photo it put back.
    pub fn undo(&mut self) -> bool {
        self.apply_undo(UndoSide::Before)
    }

    pub fn redo(&mut self) -> bool {
        self.apply_undo(UndoSide::After)
    }

    fn apply_undo(&mut self, side: UndoSide) -> bool {
        if !self.can_act() {
            return false;
        }
        let Some(session) = self.session.as_ref() else { return false };
        let changes = match side {
            UndoSide::Before => session.undo_step(),
            UndoSide::After => session.redo_step(),
        };
        if changes.is_empty() {
            return false;
        }
        for change in &changes {
            self.navigate_to(change.photo, change.batch);
            // `apply_history_entry` already wrote the restored value to the database: whatever
            // was found rides `before`, the restored value rides `after`, for BOTH undo and redo
            // (session.rs documents the pairing). Mirror the restored value.
            self.apply_rating_locally(change.photo, change.after);
        }
        true
    }

    /// Moves the cursor to a change's photo. Its batch may have another name by now, so the photo
    /// decides. A photo that left the folder is still reverted; the cursor simply stays put.
    fn navigate_to(&mut self, photo: PhotoId, batch: BatchId) {
        let holds = |b: &BatchVm| b.photo_ids.contains(&photo);
        let named = self.batches.iter().position(|b| b.id == batch && holds(b));
        let Some(position) = named.or_else(|| self.batches.iter().position(holds)) else { return };
        let Some(batch_vm) = self.batches.get(position).cloned() else { return };
        let Some(within) = batch_position_of(&batch_vm, photo) else { return };
        let batch_changed = position != self.current_batch_index;
        self.current_batch_index = position;
        self.current_photo_index = within;
        if batch_changed {
            self.mark_current_batch_visited();
            self.push_cursor(&batch_vm);
            if let Some(session) = self.session.as_ref() {
                session.flush();
            }
        }
    }

    // ---- session messages ------------------------------------------------------------------

    /// Pulls what the session queued between dispatches: re-batches from the settle pass, and
    /// XMP writer failures (→ `last_error`).
    pub fn drain_session_messages(&mut self) {
        self.poll_finish_job();
        if let Ok(mut errors) = self.pending_errors.lock() {
            if let Some(latest) = errors.pop() {
                self.last_error = Some(latest);
            }
            errors.clear();
        }
        let latest: Vec<Batch> = self.pending_batches.lock().map(|mut queue| queue.drain(..).next_back().unwrap_or_default()).unwrap_or_default();
        if latest.is_empty() {
            // No re-batch pending: the model's batches are already the real ones, and draining
            // them with an empty list must not blank them out.
            return;
        }
        // The photo on screen, read against the batches it was found in. Reading it after the
        // swap looked the old indexes up in the new batches, so a merge in front of the user
        // moved the cursor, and the next rating landed on a photo they were not looking at.
        let staying = self.current_photo_id();
        // The latest re-batch is authoritative. A batch the user was in is frozen, but it can have
        // been joined to the one before it just before the user went in, so it is found by its first
        // photo and not by its id.
        let visited: HashSet<PhotoId> = self.batches.iter().filter(|old| old.visited).filter_map(|old| old.photo_ids.first().copied()).collect();
        self.batches = latest.iter().map(|batch| BatchVm::of(batch, batch.photo_ids.iter().any(|id| visited.contains(id)))).collect();
        // The current photo may have moved batch; follow it by id, or reset to the first photo.
        match staying {
            Some(photo) => {
                let position = self.batches.iter().position(|batch| batch.photo_ids.contains(&photo));
                self.current_batch_index = position.unwrap_or(0);
                self.current_photo_index = position.and_then(|p| self.batches.get(p)).and_then(|batch| batch_position_of(batch, photo)).unwrap_or(0);
                if position.is_none() {
                    self.current_photo_index = 0;
                }
            }
            None => {
                self.current_batch_index = 0;
                self.current_photo_index = 0;
            }
        }
        self.current_batch_index = self.current_batch_index.min(self.batches.len().saturating_sub(1));
        // The batch under the cursor may have a new id; the database's cursor follows it.
        if let Some(batch) = self.current_batch().cloned() {
            self.push_cursor(&batch);
        }
    }

    pub fn session_root(&self) -> Option<&Session> {
        self.session.as_deref()
    }

    /// The open session, for a rescan on another thread (`Session::rescan` takes its own lock
    /// only after the folder has been read). The result comes back through
    /// [`Model::finish_background_rescan`].
    pub fn background_rescan_session(&self) -> Option<Arc<Session>> {
        if self.phase == Phase::Loading { None } else { self.session.clone() }
    }

    /// Installs what a background rescan of `session` found. A result for a session that is no
    /// longer open (the user opened another folder meanwhile) is dropped.
    pub fn finish_background_rescan(&mut self, session: &Arc<Session>, result: Result<(), String>) {
        if !self.session.as_ref().is_some_and(|open| Arc::ptr_eq(open, session)) {
            return;
        }
        if let Err(message) = result {
            self.last_error = Some(message);
            return;
        }
        self.sync_from_session();
    }
}

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

/// Runs `Session::submit_visual_sigs` off the window thread. Everything queued while one
/// re-batch runs is joined into the next, so a burst of thumbnails costs a few re-batches, not
/// one per photo. Re-batches still arrive through the session listener, so the model applies
/// them exactly where it did before.
struct SignatureWorker {
    sender: std::sync::mpsc::Sender<SignatureBatch>,
}

type SignatureBatch = (Arc<Session>, Vec<(PhotoId, VisualSig)>);

impl SignatureWorker {
    fn start() -> Option<Self> {
        let (sender, receiver) = std::sync::mpsc::channel::<SignatureBatch>();
        std::thread::Builder::new()
            .name("firstcut-batching".to_string())
            .spawn(move || {
                while let Ok((mut session, mut sigs)) = receiver.recv() {
                    while let Ok((next, more)) = receiver.try_recv() {
                        if Arc::ptr_eq(&next, &session) {
                            sigs.extend(more);
                        } else {
                            // A different shoot was opened: finish the old one's work first.
                            session.submit_visual_sigs(std::mem::take(&mut sigs));
                            session = next;
                            sigs = more;
                        }
                    }
                    session.submit_visual_sigs(sigs);
                }
            })
            .ok()?;
        Some(Self { sender })
    }
}

#[derive(Clone, Copy)]
enum UndoSide {
    Before,
    After,
}

fn clamp_keep_stars(stars: u8) -> u8 {
    stars.clamp(4, 5)
}

fn batch_position_of(batch: &BatchVm, photo: PhotoId) -> Option<usize> {
    batch.photo_ids.iter().position(|id| *id == photo)
}

/// `isReviewed`: every field that says "this photo has been looked at" (v1 `RatingRules`).
fn is_reviewed(rating: &Rating) -> bool {
    rating.stars > 0 || rating.flag != Flag::None || rating.label.is_some() || rating.keep
}

/// The listener that bridges session callbacks into the model's drain queue. v1's AppModel got
/// Swift-lane callbacks; the registry's dispatch loop drains this instead.
struct SessionForwarder {
    errors: Arc<Mutex<Vec<String>>>,
    batches: Arc<Mutex<Vec<Vec<Batch>>>>,
    waker: Option<Waker>,
}

impl SessionForwarder {
    fn wake(&self) {
        if let Some(waker) = self.waker.as_ref() {
            waker();
        }
    }
}

/// Asks the window for a frame. Called from other threads.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

impl SessionListener for SessionForwarder {
    fn batches_changed(&self, batches: Vec<Batch>) {
        if let Ok(mut queue) = self.batches.lock() {
            queue.push(batches);
        }
        self.wake();
    }

    fn files_changed(&self) {
        // The reconcile pass for FSEvents lands with M2; until then a changed folder shows up on
        // the next open, exactly as an app restart would report it.
    }

    fn xmp_error(&self, _photo: PhotoId, message: String) {
        if let Ok(mut queue) = self.errors.lock() {
            queue.push(message);
        }
        self.wake();
    }
}

/// The rating after "Keep". A reject wins over a keep everywhere, so it has to go.
fn kept(rating: Rating) -> Rating {
    Rating { keep: true, flag: if rating.is_rejected() { Flag::None } else { rating.flag }, ..rating }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn synthetic(index: u32) -> Vec<u8> {
        firstcut_meta::meta::cr3::SyntheticCr3::r8().at("2026:08:27 19:54:00").subsec(&format!("{index:02}")).build()
    }

    #[test]
    fn the_fast_path_shows_one_photo_before_the_scan_installs_the_catalog() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        for index in 1..=4u32 {
            std::fs::write(folder.path().join(format!("IMG_000{index}.CR3")), synthetic(index)).unwrap();
        }
        let mut model = Model::new();
        model.begin_open(folder.path()).expect("the placeholder header reads");
        assert_eq!(model.phase(), Phase::Loading);
        assert_eq!(model.photos().len(), 1, "one placeholder frame, not the shoot");
        let placeholder = model.current_photo_id().expect("the placeholder is the cursor");
        assert!(!model.can_act(), "actions wait for the real catalog");

        let session = Session::open_in(folder.path(), sessions.path(), Arc::new(crate::session::NoListener)).expect("the scan opens");
        model.finish_open(session);
        assert_eq!(model.phase(), Phase::Culling);
        assert_eq!(model.photos().len(), 4, "the full scan replaced the placeholder");
        assert!(model.photos().iter().any(|photo| photo.meta.id == placeholder), "the frame on screen is still in the shoot");
        assert!(model.can_act());
    }

    #[test]
    fn a_failed_open_returns_to_welcome_with_the_reason() {
        let mut model = Model::new();
        model.begin_open(Path::new("/definitely/not/a/folder")).expect_err("a missing folder has no first photo");
        model.fail_open("boom".to_string());
        assert_eq!(model.phase(), Phase::Welcome);
        assert!(model.photos().is_empty());
        assert_eq!(model.last_error(), Some("boom"));
    }

    #[test]
    fn a_rebound_key_reaches_the_effective_map_and_the_user_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("keymap.json");
        let mut model = Model::new();
        model.attach_keymap_store(crate::keymap::KeymapStore::at(&path));
        let chord = crate::keymap::KeyChord::new(crate::keymap::KeyName::N, vec![crate::keymap::Modifier::Command]);
        model.rebind_keymap("photo.next", None, &chord).unwrap();

        let mode = RatingMode::Stars;
        assert_eq!(model.keymap().binding(&chord, mode).map(|binding| binding.command.as_str()), Some("photo.next"));
        assert_eq!(model.keymap().chords_for("photo.next", None).len(), 1, "the default arrow is replaced");

        let reread = crate::keymap::KeymapStore::at(&path);
        assert_eq!(reread.effective().binding(&chord, mode).map(|binding| binding.command.as_str()), Some("photo.next"));
        assert_eq!(reread.overrides().bindings.len(), 1, "only the command the user changed is written");
    }

    #[test]
    fn rebinding_a_mode_specific_command_keeps_its_mode() {
        let directory = tempfile::tempdir().unwrap();
        let mut model = Model::new();
        model.attach_keymap_store(crate::keymap::KeymapStore::at(&directory.path().join("keymap.json")));
        let chord = crate::keymap::KeyChord::new(crate::keymap::KeyName::Q, vec![]);
        model.rebind_keymap("flag.pick", None, &chord).unwrap();
        assert_eq!(model.keymap().binding(&chord, RatingMode::Stars).map(|binding| binding.command.as_str()), Some("flag.pick"));
        assert!(model.keymap().binding(&chord, RatingMode::KeepNotKeep).is_none(), "Stars-only P stays Stars-only");
    }

    #[test]
    fn the_settings_screens_write_viewer_metadata_and_performance_back() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("settings.json");
        let mut model = Model::new();
        model.attach_settings_store(crate::settings::SettingsStore::at(&file));

        let mut viewer = model.viewer_settings();
        viewer.zoom_lock = true;
        viewer.background_gray = 0.2;
        viewer.info_fields.retain(|field| *field != crate::settings::InfoFieldJson::Lens);
        model.set_viewer_settings(viewer.clone());

        let mut metadata = model.metadata_settings();
        metadata.write_xmp = false;
        metadata.write_sidecars_for_jpegs = false;
        metadata.xmp_write_mode = crate::settings::XmpWriteModeJson::Overwrite;
        model.set_metadata_settings(metadata.clone());

        let mut performance = model.performance_settings();
        performance.decode_threads = 6;
        performance.look_ahead_batches = 4;
        model.set_performance_settings(performance.clone());

        let reread = crate::settings::SettingsStore::at(&file);
        // JSON floats round-trip within an ulp (250/255 is not exactly representable), so the
        // thresholds compare with a tolerance; the switches and field list are exact.
        assert_eq!(reread.current().viewer.zoom_lock, viewer.zoom_lock);
        assert_eq!(reread.current().viewer.background_gray, viewer.background_gray);
        assert_eq!(reread.current().viewer.info_fields, viewer.info_fields);
        assert!((reread.current().viewer.clipping_highlight_threshold - viewer.clipping_highlight_threshold).abs() < 1e-12);
        assert_eq!(reread.current().metadata, metadata);
        assert_eq!(reread.current().performance, performance);
        assert!(!reread.current().viewer.info_fields.contains(&crate::settings::InfoFieldJson::Lens));
        assert_eq!(model.metadata_settings().xmp_write_mode, crate::settings::XmpWriteModeJson::Overwrite);
    }

    #[test]
    fn a_whole_batch_reject_is_off_by_default_and_undoes_as_one_step() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        for index in 1..=3u32 {
            std::fs::write(folder.path().join(format!("IMG_000{index}.CR3")), synthetic(index)).unwrap();
        }
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();

        assert!(!model.reject_current_batch(), "the setting is off by default");
        assert!(model.photos().iter().all(|photo| photo.rating.flag != Flag::Reject), "nothing changed");

        model.set_reject_whole_batch(true);
        assert!(model.reject_current_batch(), "the enabled command rejects the batch");
        assert_eq!(model.photos().iter().filter(|photo| photo.rating.flag == Flag::Reject).count(), 3, "every frame in the batch");

        assert!(model.undo(), "the whole batch is one step");
        assert!(model.photos().iter().all(|photo| photo.rating.flag != Flag::Reject), "one undo takes the batch back");
    }

    /// Finish reads one answer per photo and a reject wins, so a keep that left the reject in place
    /// would move a photo out that the user had just kept.
    #[test]
    fn a_keep_and_a_reject_replace_each_other() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("IMG_0001.CR3"), synthetic(1)).unwrap();
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.set_rating_mode(RatingMode::KeepNotKeep);
        let tier = |model: &Model| model.photos()[0].rating.tier(RatingMode::KeepNotKeep);

        model.reject_flag();
        model.toggle_keep();
        assert_eq!(tier(&model), Tier::Keep, "P after X keeps the photo");
        model.reject_flag();
        assert_eq!(model.photos()[0].rating, Rating { flag: Flag::Reject, ..Rating::default() }, "X takes the keep away");
        model.set_keep();
        assert_eq!(tier(&model), Tier::Keep, "the Keep command does the same");
        assert!(model.undo());
        assert_eq!(tier(&model), Tier::Rejected, "one undo step brings the reject back");

        // An older session can hold both. P then means keep, not "remove the keep".
        model.rate_current(|_| Rating { flag: Flag::Reject, keep: true, ..Rating::default() });
        model.toggle_keep();
        assert_eq!(tier(&model), Tier::Keep);
    }

    /// v1's rule: Reject Whole Batch only touches frames nobody has rated yet. A half-culled
    /// batch must keep its Good calls and star ratings.
    #[test]
    fn a_whole_batch_reject_leaves_photos_that_were_already_rated_alone() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        for index in 1..=3u32 {
            std::fs::write(folder.path().join(format!("IMG_000{index}.CR3")), synthetic(index)).unwrap();
        }
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.set_reject_whole_batch(true);
        model.rate_stars(3);
        assert!(model.photos().iter().any(|photo| photo.rating.stars == 3));

        assert!(model.reject_current_batch());
        assert_eq!(model.photos().iter().filter(|photo| photo.rating.flag == Flag::Reject).count(), 2);
        let rated = model.photos().iter().find(|photo| photo.rating.stars == 3).expect("the rated frame stays");
        assert_eq!(rated.rating.flag, Flag::None, "an already-rated frame is not rejected");

        assert!(model.undo(), "the two flags undo as one step");
        assert!(model.photos().iter().all(|photo| photo.rating.flag == Flag::None));
    }

    #[test]
    fn the_finish_sheet_walks_summary_options_dry_run_report_and_undo() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        for index in 1..=3u32 {
            std::fs::write(folder.path().join(format!("IMG_000{index}.CR3")), synthetic(index)).unwrap();
        }
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.rate_stars(5);
        assert_eq!(model.finish_stage().name(), "hidden");

        model.start_finish().unwrap();
        assert_eq!(model.finish_stage().name(), "confirm", "Confirm before Finish is on by default");
        model.confirm_finish().unwrap();
        assert_eq!(model.finish_stage().name(), "summary");
        let summary = model.finish_stage().summary().cloned().unwrap();
        assert_eq!(summary.total_photos, 3);
        assert_eq!(summary.kept_count(), 1);

        model.show_finish_options().unwrap();
        assert_eq!(model.finish_stage().name(), "options");
        model.set_finish_options(Some(firstcut_fileops::UnkeptAction::MoveToSubfolder("_Not kept".to_string())), None).unwrap();
        model.run_finish_dry_run().unwrap();
        assert_eq!(model.finish_stage().name(), "dryRun");
        let crate::finish::FinishStage::DryRun { plan, requires_typed_confirmation, .. } = model.finish_stage() else {
            panic!("the dry run is showing")
        };
        assert!(!plan.is_empty());
        assert!(!requires_typed_confirmation, "a move into a subfolder is undoable");

        model.execute_finish(None).unwrap();
        assert_eq!(model.finish_stage().name(), "report");
        let report = match model.finish_stage() {
            crate::finish::FinishStage::Report { report, .. } => report.clone(),
            other => panic!("expected a report, got {}", other.name()),
        };
        assert!(report.is_clean());
        assert!(report.undoable);
        assert_eq!(model.photos().len(), 1, "the filmstrip drops the photos that left the shoot");

        model.undo_finish().unwrap();
        let report = match model.finish_stage() {
            crate::finish::FinishStage::Report { report, .. } => report.clone(),
            other => panic!("expected a report, got {}", other.name()),
        };
        assert!(report.was_undo);
        assert_eq!(model.photos().len(), 3, "undo brings them back into the cull");
    }

    #[test]
    fn after_a_finish_the_cursor_passes_over_the_photos_that_left() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        for index in 1..=6u32 {
            std::fs::write(folder.path().join(format!("IMG_000{index}.CR3")), synthetic(index)).unwrap();
        }
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        let ids: Vec<PhotoId> = model.batches().iter().flat_map(|batch| batch.photo_ids.clone()).collect();
        let select = |model: &mut Model, id: PhotoId| {
            let (batch, photo) = model
                .batches()
                .iter()
                .enumerate()
                .find_map(|(index, batch)| batch.photo_ids.iter().position(|candidate| *candidate == id).map(|photo| (index, photo)))
                .unwrap();
            model.select_photo(batch, photo);
        };
        let (first, last) = (ids[0], ids[5]);
        for id in [last, first] {
            select(&mut model, id);
            model.rate_stars(5);
        }
        select(&mut model, first);
        walk_to_dry_run(&mut model);
        model.execute_finish(None).unwrap();
        model.cancel_finish();
        assert_eq!(model.photos().len(), 2);
        assert_eq!(model.current_photo_id(), Some(first));

        model.move_photo(1);
        assert_eq!(model.current_photo_id(), Some(last), "one arrow press reaches the next photo that is here");
        model.move_photo(1);
        assert_eq!(model.current_photo_id(), Some(last), "and stays at the end");
        model.move_photo(-1);
        assert_eq!(model.current_photo_id(), Some(first));
        model.advance();
        assert_eq!(model.current_photo_id(), Some(last));
        select(&mut model, first);
        model.move_batch(1);
        assert!(model.current_photo().is_some(), "a batch step never lands on an empty batch");
        model.jump_batch(false);
        assert_eq!(model.current_photo_id(), Some(first));
    }

    fn three_photo_model() -> (tempfile::TempDir, tempfile::TempDir, Model) {
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        for index in 1..=3u32 {
            std::fs::write(folder.path().join(format!("IMG_000{index}.CR3")), synthetic(index)).unwrap();
        }
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.rate_stars(5);
        (sessions, folder, model)
    }

    fn walk_to_dry_run(model: &mut Model) {
        model.start_finish().unwrap();
        model.confirm_finish().unwrap();
        model.show_finish_options().unwrap();
        model.set_finish_options(Some(firstcut_fileops::UnkeptAction::MoveToSubfolder("_Not kept".to_string())), None).unwrap();
        model.run_finish_dry_run().unwrap();
    }

    fn wait_for_finish(model: &mut Model) {
        let began = std::time::Instant::now();
        while model.is_finish_running() {
            assert!(began.elapsed() < std::time::Duration::from_secs(30), "the run never reported");
            std::thread::sleep(std::time::Duration::from_millis(2));
            model.drain_session_messages();
        }
    }

    #[test]
    fn a_background_finish_reports_and_can_be_undone_from_a_later_launch() {
        let (sessions, folder, mut model) = three_photo_model();
        model.set_background_finish(true);
        walk_to_dry_run(&mut model);
        model.execute_finish(None).unwrap();
        assert_eq!(model.finish_stage().name(), "running");
        assert!(!model.can_act(), "no rating while the files move");
        assert!(model.open_folder_in(folder.path(), sessions.path()).is_err(), "no second session on the same database");
        wait_for_finish(&mut model);
        assert_eq!(model.finish_stage().name(), "report");
        assert_eq!(model.photos().len(), 1);
        model.cancel_finish();
        drop(model);

        let mut model = Model::new();
        model.set_background_finish(true);
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.start_finish().unwrap();
        model.confirm_finish().unwrap();
        assert!(model.finish_stage().summary().unwrap().can_undo_last);
        model.undo_finish().unwrap();
        wait_for_finish(&mut model);
        assert_eq!(model.photos().len(), 3, "every photo is back in the cull");
        assert!(!model.finish_summary().can_undo_last, "and there is nothing left to undo");
    }

    #[test]
    fn quitting_during_a_finish_leaves_every_photo_whole_and_undoable() {
        let (sessions, folder, mut model) = three_photo_model();
        model.set_background_finish(true);
        walk_to_dry_run(&mut model);
        model.execute_finish(None).unwrap();
        model.stop_finish_and_wait();
        model.close_session();
        drop(model);

        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        if model.finish_summary().can_undo_last {
            model.start_finish().unwrap();
            model.confirm_finish().unwrap();
            model.undo_finish().unwrap();
        }
        assert_eq!(model.photos().len(), 3);
    }

    #[test]
    fn back_from_the_failure_screen_returns_to_the_options() {
        let (_sessions, _folder, mut model) = three_photo_model();
        model.finish = crate::finish::FinishStage::Failed { summary: model.finish_summary(), message: "no".to_string() };
        model.back_finish().unwrap();
        assert_eq!(model.finish_stage().name(), "options");
    }

    #[test]
    fn a_permanent_delete_needs_the_typed_word_even_through_the_registry() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        for index in 1..=2u32 {
            std::fs::write(folder.path().join(format!("IMG_000{index}.CR3")), synthetic(index)).unwrap();
        }
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        crate::registry::dispatch(&mut model, "cull.finish", &json!({})).unwrap();
        crate::registry::dispatch(&mut model, "finish.confirm", &json!({})).unwrap();
        crate::registry::dispatch(&mut model, "finish.options", &json!({})).unwrap();
        crate::registry::dispatch(&mut model, "finish.unkept", &json!({ "action": "delete" })).unwrap();
        crate::registry::dispatch(&mut model, "finish.preview", &json!({})).unwrap();
        let state = crate::registry::dispatch(&mut model, "finish.state", &json!({})).unwrap();
        assert_eq!(state["finish"]["requiresTypedConfirmation"], true);

        let refused = crate::registry::dispatch(&mut model, "finish.execute", &json!({}));
        assert!(refused.is_err(), "the model, not just the view, checks the word");
        assert_eq!(model.finish_stage().name(), "dryRun", "a refused run stays on the preview");
        assert!(folder.path().join("IMG_0001.CR3").exists());

        crate::registry::dispatch(&mut model, "finish.execute", &json!({ "confirm": "DELETE" })).unwrap();
        assert_eq!(model.finish_stage().name(), "report");
        assert!(!folder.path().join("IMG_0001.CR3").exists());
    }

    #[test]
    fn an_opened_shoot_is_a_recent_and_reopening_it_resumes_the_cursor() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        for index in 1..=3u32 {
            std::fs::write(folder.path().join(format!("IMG_000{index}.CR3")), synthetic(index)).unwrap();
        }
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.go_to_photo(1);
        let cursor = model.current_photo_id().expect("the shoot has photographs");

        let recents = model.recents();
        assert_eq!(recents.len(), 1, "the opened shoot is the one recent");
        assert_eq!(recents.first().map(|shoot| shoot.name.as_str()), Some(folder.path().file_name().unwrap().to_str().unwrap()));
        assert_eq!(recents.first().map(|shoot| shoot.photo_count), Some(3));
        assert_eq!(
            std::fs::canonicalize(&recents[0].folder).unwrap_or_else(|_| recents[0].folder.clone()),
            std::fs::canonicalize(folder.path()).unwrap()
        );

        // A fresh process (a new model) sees the list from the same sessions directory, and
        // opening the folder is all "resume" has to do: the database restores the cursor.
        let mut reopened = Model::new();
        reopened.attach_sessions_dir(sessions.path());
        assert_eq!(reopened.recents().len(), 1);
        reopened.open_folder_in(&reopened.recents()[0].folder.clone(), sessions.path()).unwrap();
        assert_eq!(reopened.current_photo_id(), Some(cursor), "the cursor comes back with the shoot");
    }

    fn shoot_of(count: u32) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        for index in 1..=count {
            std::fs::write(folder.path().join(format!("IMG_{index:04}.CR3")), synthetic(index)).unwrap();
        }
        folder
    }

    /// `bursts` bursts of three frames, 4 s apart: one play, or that many bursts.
    fn play_shoot(bursts: u32) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        for burst in 0..bursts {
            for frame in 0..3 {
                let index = burst * 3 + frame + 1;
                let bytes = firstcut_meta::meta::cr3::SyntheticCr3::r8()
                    .at(&format!("2026:08:27 19:54:{:02}", burst * 4))
                    .subsec(&format!("{:02}", frame * 10))
                    .build();
                std::fs::write(folder.path().join(format!("IMG_{index:04}.CR3")), bytes).unwrap();
            }
        }
        folder
    }

    #[test]
    fn a_new_folder_asks_once_and_a_reopened_one_keeps_its_own_modes() {
        let sessions = tempfile::tempdir().unwrap();
        let file = sessions.path().join("settings.json");
        let folder = play_shoot(4);
        let mut model = Model::new();
        model.attach_settings_store(crate::settings::SettingsStore::at(&file));
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        assert!(model.setup_pending(), "a new folder asks");
        assert_eq!(model.batches().len(), 1, "plays is the default");

        // The first batch is on screen, so it counts as seen; the answer still cuts it again.
        model.set_up_folder(BatchingMode::Bursts, RatingMode::KeepNotKeep).unwrap();
        assert!(!model.setup_pending());
        assert_eq!(model.batches().len(), 4);
        assert_eq!(model.current_batch_index(), 0);
        model.go_to_batch(2);
        let photo = model.current_photo_id();
        model.set_keep();
        model.close_folder().unwrap();
        assert_eq!((model.phase(), model.photos().len(), model.setup_pending()), (Phase::Welcome, 0, false));
        assert_eq!(model.settings().rating_mode, RatingMode::Stars, "the answer belongs to the folder, not to Settings");

        // A later launch, with the other defaults saved.
        let mut later = Model::new();
        later.attach_settings_store(crate::settings::SettingsStore::at(&file));
        later.open_folder_in(folder.path(), sessions.path()).unwrap();
        assert!(!later.setup_pending(), "a reopened folder does not ask");
        assert_eq!((later.settings().batching_mode, later.settings().rating_mode), (BatchingMode::Bursts, RatingMode::KeepNotKeep));
        assert_eq!((later.batches().len(), later.current_batch_index(), later.current_photo_id()), (4, 2, photo));
        assert_eq!(later.rated_count(), 1);

        // Saving something else in Settings must not turn the folder's modes into the defaults.
        later.set_auto_advance(true);
        let saved = crate::settings::SettingsStore::at(&file).general();
        assert_eq!((saved.rating_mode, saved.batching_mode), (RatingMode::Stars, BatchingMode::Plays));

        // Another folder opened straight after starts from the defaults and asks.
        let other = play_shoot(2);
        later.open_folder_in(other.path(), sessions.path()).unwrap();
        assert!(later.setup_pending());
        assert_eq!((later.settings().batching_mode, later.settings().rating_mode), (BatchingMode::Plays, RatingMode::Stars));
    }

    #[test]
    fn a_mode_change_re_cuts_only_unseen_batches_and_keeps_the_cursor_and_ratings() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = play_shoot(6);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.set_up_folder(BatchingMode::Bursts, RatingMode::Stars).unwrap();
        model.go_to_batch(3);
        model.move_photo(1);
        model.rate_stars(5);
        let photo = model.current_photo_id();
        let seen: Vec<PhotoId> = model.current_batch().unwrap().photo_ids.clone();

        model.set_batching_mode(BatchingMode::Plays);
        // Batches 1 and 4 were seen. 2+3 merge between them, and 5+6 merge after.
        let sizes: Vec<usize> = model.batches().iter().map(BatchVm::count).collect();
        assert_eq!(sizes, vec![3, 6, 3, 6]);
        assert_eq!(model.current_photo_id(), photo, "the cursor stays on its photo");
        assert_eq!(model.current_batch().unwrap().photo_ids, seen, "a seen batch is not cut again");
        assert_eq!(model.current_photo().unwrap().rating.stars, 5);
        assert_eq!(model.batches().iter().map(|b| b.index).collect::<Vec<_>>(), vec![0, 1, 2, 3]);

        model.set_batching_mode(BatchingMode::Bursts);
        assert_eq!(model.batches().len(), 6);
        assert_eq!(model.current_photo_id(), photo);
        model.close_folder().unwrap();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        assert_eq!((model.batches().len(), model.current_photo_id()), (6, photo));
    }

    /// The migrated state: culled in bursts before plays existed. Nothing is cut again on open,
    /// and choosing plays later still leaves the seen batches alone.
    #[test]
    fn a_folder_culled_before_plays_stays_in_bursts() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = play_shoot(4);
        let database = {
            let mut old = Model::new();
            old.open_folder_in(folder.path(), sessions.path()).unwrap();
            old.set_up_folder(BatchingMode::Bursts, RatingMode::Stars).unwrap();
            old.go_to_batch(1);
            old.rate_stars(4);
            old.close_folder().unwrap();
            std::fs::read_dir(sessions.path()).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "sqlite")).unwrap()
        };
        // What the older build left behind: schema 3, without the two columns.
        let conn = rusqlite::Connection::open(&database).unwrap();
        conn.execute_batch("ALTER TABLE session DROP COLUMN batching_mode; ALTER TABLE session DROP COLUMN setup_done; PRAGMA user_version = 3;")
            .unwrap();
        drop(conn);

        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        assert!(!model.setup_pending(), "a folder that was culled is not asked again");
        assert_eq!(model.settings().batching_mode, BatchingMode::Bursts);
        assert_eq!((model.batches().len(), model.current_batch_index(), model.rated_count()), (4, 1, 1));
        model.set_batching_mode(BatchingMode::Plays);
        assert_eq!(model.batches().iter().map(BatchVm::count).collect::<Vec<_>>(), vec![3, 3, 6]);
        assert_eq!(model.rated_count(), 1);
    }

    /// A play spans gaps that the burst batcher would cut, so losing one file must not break it.
    #[test]
    fn a_seen_play_that_loses_its_first_photo_stays_whole_and_seen() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = play_shoot(3);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.set_up_folder(BatchingMode::Plays, RatingMode::Stars).unwrap();
        model.set_batching_mode(BatchingMode::Bursts);
        assert_eq!(model.batches().len(), 1, "the play on screen was seen");
        std::fs::remove_file(folder.path().join("IMG_0001.CR3")).unwrap();
        model.rescan_folder().unwrap();
        assert_eq!(model.batches().iter().map(|b| (b.count(), b.visited)).collect::<Vec<_>>(), vec![(8, true)]);
    }

    #[test]
    fn go_to_batch_lands_where_entering_a_batch_does() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = play_shoot(5);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.set_up_folder(BatchingMode::Bursts, RatingMode::Stars).unwrap();
        model.go_to_batch(3);
        model.move_photo(2);
        model.go_to_batch(0);
        model.go_to_batch(3);
        assert_eq!((model.current_batch_index(), model.current_photo_index()), (3, 0));
        model.move_photo(1);
        model.set_entering_behavior(EnteringBatchBehavior::LastViewed);
        model.go_to_batch(0);
        model.go_to_batch(3);
        assert_eq!((model.current_batch_index(), model.current_photo_index()), (3, 1));
        model.go_to_batch(99);
        assert_eq!(model.current_batch_index(), 3, "outside the shoot does nothing");
        let seen: Vec<bool> = model.batches().iter().map(|b| b.visited).collect();
        assert_eq!(seen, vec![true, false, false, true, false], "the batches between stay unseen");
    }

    /// The saved settings are the record (v1 `AppModel.open`): a shoot opened after a restart
    /// must use them, or Finish keeps 4-star photos for a user who chose "only 5 stars".
    #[test]
    fn saved_settings_reach_a_shoot_opened_after_them() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = shoot_of(2);
        let file = sessions.path().join("settings.json");
        let mut first = Model::new();
        first.attach_settings_store(crate::settings::SettingsStore::at(&file));
        first.set_keep_stars(5);
        first.set_rating_mode(RatingMode::KeepNotKeep);
        first.set_metadata_settings(crate::settings::MetadataJson {
            write_xmp: false,
            keep_mapping: crate::settings::KeepMappingJson::ColorLabelVariant { label: crate::settings::ColorLabelJson::Green },
            ..Default::default()
        });

        let mut model = Model::new();
        model.attach_settings_store(crate::settings::SettingsStore::at(&file));
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        assert_eq!(model.settings().keep_stars, 5, "opening a shoot must not reset the user's threshold");
        let session = model.session_root().unwrap();
        assert_eq!(session.keep_stars(), 5);
        assert_eq!(session.rating_mode(), RatingMode::KeepNotKeep);

        model.set_keep();
        model.close_session();
        let sidecars = || std::fs::read_dir(folder.path()).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "xmp")).count();
        assert_eq!(sidecars(), 0, "sidecars are off, so none may appear beside the photos");

        model.set_metadata_settings(crate::settings::MetadataJson { write_xmp: true, ..model.metadata_settings() });
        model.close_session();
        assert_eq!(sidecars(), 1, "turning sidecars on writes the rating that was skipped");
        let text = std::fs::read_dir(folder.path())
            .unwrap()
            .flatten()
            .find(|e| e.path().extension().is_some_and(|x| x == "xmp"))
            .map(|e| std::fs::read_to_string(e.path()).unwrap())
            .unwrap();
        assert!(text.contains("Green"), "the keep is written as the colour the user chose: {text}");
    }

    /// Finish plans with the session's mode, so a switch in the app has to reach it.
    #[test]
    fn switching_the_rating_mode_reaches_the_open_session() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = shoot_of(2);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.set_rating_mode(RatingMode::KeepNotKeep);
        assert_eq!(model.session_root().unwrap().rating_mode(), RatingMode::KeepNotKeep);
        model.set_general_settings(GeneralSettings { rating_mode: RatingMode::Stars, ..model.settings().clone() });
        assert_eq!(model.session_root().unwrap().rating_mode(), RatingMode::Stars);
    }

    /// A background re-batch can merge batches in front of the user. The cursor must stay on its
    /// photograph: one that jumps puts the next rating on a photo the user is not looking at.
    #[test]
    fn a_background_re_batch_never_moves_the_cursor_off_its_photo() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = shoot_of(6);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        let ids: Vec<PhotoId> = model.photos().iter().map(|photo| photo.meta.id).collect();
        let batch = |index: u32, photos: &[PhotoId]| Batch { id: batch_id(photos[0]), index, photo_ids: photos.to_vec(), provisional: true };
        let install = |model: &mut Model, batches: Vec<Batch>| {
            model.pending_batches.lock().unwrap().push(batches);
            model.drain_session_messages();
        };
        install(&mut model, vec![batch(0, &ids[0..2]), batch(1, &ids[2..4]), batch(2, &ids[4..6])]);
        model.jump_batch(true);
        model.jump_batch(true);
        model.go_to_photo(1);
        assert_eq!(model.current_photo_id(), Some(ids[5]));

        install(&mut model, vec![batch(0, &ids[0..4]), batch(1, &ids[4..6])]);
        assert_eq!(model.current_photo_id(), Some(ids[5]), "the batches in front merged; the photo on screen did not change");
    }

    /// A file that lands in the folder is not the user's answer to an error on screen.
    #[test]
    fn a_rescan_does_not_dismiss_an_error_the_user_has_not_seen() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = shoot_of(2);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.pending_errors.lock().unwrap().push("the card is full".to_string());
        model.drain_session_messages();
        std::fs::write(folder.path().join("IMG_0003.CR3"), synthetic(3)).unwrap();
        model.rescan_folder().unwrap();
        assert_eq!(model.last_error(), Some("the card is full"));
    }

    /// The first batch is seen the moment it is on screen (v1 marked it on open), so a later
    /// signature cannot re-cut it under the user.
    #[test]
    fn the_batch_on_screen_is_visited_as_soon_as_the_shoot_opens() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = shoot_of(3);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        assert!(model.current_batch().unwrap().visited);
    }

    #[test]
    fn a_background_rescan_lands_only_in_the_session_it_read() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = shoot_of(3);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.go_to_photo(1);
        let cursor = model.current_photo_id();
        let session = model.background_rescan_session().expect("a shoot is open");
        std::fs::write(folder.path().join("IMG_0004.CR3"), synthetic(4)).unwrap();
        let worker = Arc::clone(&session);
        let result = std::thread::spawn(move || worker.rescan().map(|_| ()).map_err(|err| err.to_string())).join().unwrap();
        model.finish_background_rescan(&session, result);
        assert_eq!(model.photos().len(), 4, "the new photograph arrives");
        assert_eq!(model.current_photo_id(), cursor, "the cursor stays on its photograph");

        let other = shoot_of(2);
        model.open_folder_in(other.path(), sessions.path()).unwrap();
        model.finish_background_rescan(&session, Ok(()));
        assert_eq!(model.photos().len(), 2, "a rescan of the folder the user left changes nothing");
    }

    /// The batcher runs off the window thread; what it decides still reaches the model.
    #[test]
    fn thumbnail_signatures_reach_the_batcher_without_the_window_waiting() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = shoot_of(4);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        let ids: Vec<PhotoId> = model.photos().iter().map(|photo| photo.meta.id).collect();
        // Two very different frames, so the batcher has a reason to look.
        for (position, id) in ids.iter().enumerate() {
            let shade = if position < 2 { 0u8 } else { 255u8 };
            model.submit_thumbnail_pixels(*id, &[shade; 16 * 16 * 4], 16, 16);
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while model.session_root().unwrap().visual_sig_count() < ids.len() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(model.session_root().unwrap().visual_sig_count(), ids.len(), "every signature reached the session");
        model.drain_session_messages();
        assert!(model.current_photo_id().is_some(), "the model still has a cursor after the re-batch");
    }

    #[test]
    fn the_focus_sequence_crosses_batch_edges_around_the_cursor() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = shoot_of(6);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        let ids: Vec<PhotoId> = model.photos().iter().map(|photo| photo.meta.id).collect();
        let batch = |index: u32, photos: &[PhotoId]| Batch { id: batch_id(photos[0]), index, photo_ids: photos.to_vec(), provisional: true };
        model.pending_batches.lock().unwrap().push(vec![batch(0, &ids[0..2]), batch(1, &ids[2..4]), batch(2, &ids[4..6])]);
        model.drain_session_messages();
        model.jump_batch(true);
        model.go_to_photo(1);
        assert_eq!(model.focus_sequence(2, 1), ids[1..5].to_vec(), "two behind, the cursor, one ahead, over both edges");
        assert_eq!(model.focus_sequence(10, 10), ids, "clamped to the shoot");
    }

    /// A click far along the filmstrip lands in one step: the batches between stay unvisited,
    /// and a position outside the shoot does not move the cursor.
    #[test]
    fn selecting_a_photo_far_away_marks_only_its_own_batch_visited() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = shoot_of(6);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        let ids: Vec<PhotoId> = model.photos().iter().map(|photo| photo.meta.id).collect();
        let batch = |index: u32, photos: &[PhotoId]| Batch { id: batch_id(photos[0]), index, photo_ids: photos.to_vec(), provisional: true };
        model.pending_batches.lock().unwrap().push(vec![batch(0, &ids[0..2]), batch(1, &ids[2..4]), batch(2, &ids[4..6])]);
        model.drain_session_messages();
        model.select_photo(2, 1);
        assert_eq!((model.current_batch_index(), model.current_photo_index()), (2, 1));
        assert_eq!(model.current_photo_id(), Some(ids[5]));
        let visited: Vec<bool> = model.batches().iter().map(|batch| batch.visited).collect();
        assert_eq!(visited, vec![true, false, true], "the batch between was never shown");
        model.select_photo(1, 9);
        model.select_photo(7, 0);
        assert_eq!((model.current_batch_index(), model.current_photo_index()), (2, 1), "outside the shoot stays");
    }

    /// A re-batch queued from the batcher's thread must wake the window: egui paints only on
    /// input or when asked, and the first open sat in "Loading" until the user moved the mouse.
    #[test]
    fn a_re_batch_from_another_thread_wakes_the_window() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = shoot_of(2);
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut model = Model::new();
        let counter = Arc::clone(&woken);
        model.set_waker(Arc::new(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        let listener = model.session_listener();
        let ids: Vec<PhotoId> = vec![PhotoId(1)];
        std::thread::spawn(move || listener.batches_changed(vec![Batch { id: batch_id(ids[0]), index: 0, photo_ids: ids, provisional: true }]))
            .join()
            .unwrap();
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 1);
        drop((sessions, folder));
    }

    #[test]
    fn a_rescan_keeps_the_cursor_and_bumps_the_catalog_revision() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        for index in 1..=3u32 {
            std::fs::write(folder.path().join(format!("IMG_000{index}.CR3")), synthetic(index)).unwrap();
        }
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.go_to_photo(1);
        let cursor = model.current_photo_id().expect("the shoot has photographs");
        let revision = model.catalog_revision();
        let shoot = model.shoot_revision();

        std::fs::write(folder.path().join("IMG_0004.CR3"), synthetic(4)).unwrap();
        model.rescan_folder().expect("the rescan reads the new file");

        assert_eq!(model.photos().len(), 4, "the new photograph is part of the catalog");
        assert_eq!(model.current_photo_id(), Some(cursor), "the cursor follows its photograph by id");
        assert!(model.catalog_revision() > revision, "the decode bank must see a catalog change");
        assert_eq!(model.shoot_revision(), shoot, "a rescan keeps the pictures that are already on screen");
    }

    /// The signature worker of a folder can finish after the user opened the next one. Its batches
    /// replaced the open folder's, with photos that are not there.
    #[test]
    fn late_batches_of_the_last_folder_never_reach_the_next_one() {
        let sessions = tempfile::tempdir().unwrap();
        let (first, second) = (shoot_of(4), shoot_of(2));
        let mut model = Model::new();
        model.begin_open(first.path()).unwrap();
        let late = model.session_listener();
        model.open_folder_in(first.path(), sessions.path()).unwrap();
        let old: Vec<PhotoId> = model.photos().iter().map(|photo| photo.meta.id).collect();
        let stale = || vec![Batch { id: batch_id(old[0]), index: 0, photo_ids: old.clone(), provisional: true }];

        // Queued before the change, by the session that is open now, and after it, by a late thread.
        model.pending_batches.lock().unwrap().push(stale());
        model.open_folder_in(second.path(), sessions.path()).unwrap();
        late.batches_changed(stale());
        model.drain_session_messages();
        assert_eq!(model.batches().iter().map(BatchVm::count).sum::<usize>(), 2);
    }

    #[test]
    fn a_folder_that_cannot_open_leaves_the_open_shoot_alone() {
        let sessions = tempfile::tempdir().unwrap();
        let (good, empty) = (shoot_of(3), tempfile::tempdir().unwrap());
        let mut model = Model::new();
        model.open_folder_in(good.path(), sessions.path()).unwrap();
        let error = model.begin_open(empty.path()).unwrap_err();
        model.refuse_open(error);
        assert!(model.open_folder_in(&empty.path().join("gone"), sessions.path()).is_err());
        assert_eq!((model.phase(), model.photos().len(), model.folder()), (Phase::Culling, 3, Some(good.path())));
        assert!(model.last_error().is_some());
    }

    #[test]
    fn a_folder_closed_at_the_question_is_cut_again_by_the_answer() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = play_shoot(4);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.close_folder().unwrap();
        model.set_batching_mode(BatchingMode::Bursts);
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        assert!(model.setup_pending());
        model.set_up_folder(BatchingMode::Bursts, RatingMode::Stars).unwrap();
        assert_eq!(model.batches().len(), 4, "the play made by the old default is gone");
    }

    #[test]
    fn a_batch_joined_as_the_user_enters_it_is_an_opened_batch() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = shoot_of(6);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        let ids: Vec<PhotoId> = model.photos().iter().map(|photo| photo.meta.id).collect();
        let batch = |index: u32, photos: &[PhotoId]| Batch { id: batch_id(photos[0]), index, photo_ids: photos.to_vec(), provisional: true };
        model.pending_batches.lock().unwrap().push(vec![batch(0, &ids[0..2]), batch(1, &ids[2..4]), batch(2, &ids[4..6])]);
        model.drain_session_messages();
        model.go_to_batch(2);
        model.pending_batches.lock().unwrap().push(vec![batch(0, &ids[0..2]), batch(1, &ids[2..6])]);
        model.drain_session_messages();
        assert_eq!(model.current_batch_index(), 1);
        assert!(model.batches()[1].visited);
    }

    #[test]
    fn a_re_batch_that_waited_does_not_take_a_new_photo_out_of_the_batches() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = shoot_of(3);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        let old = model.session_root().unwrap().snapshot().batches;
        model.pending_batches.lock().unwrap().push(old);
        std::fs::write(folder.path().join("IMG_0009.CR3"), synthetic(9)).unwrap();
        model.rescan_folder().unwrap();
        model.drain_session_messages();
        let listed: usize = model.batches().iter().map(BatchVm::count).sum();
        assert_eq!((model.photos().len(), listed), (4, 4));
    }

    /// A re-batch waits while a rescan lands. The batch it puts the photo on screen in is visited.
    #[test]
    fn a_rescan_with_a_waiting_rebatch_marks_the_batch_on_screen() {
        let sessions = tempfile::tempdir().unwrap();
        let folder = play_shoot(4);
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).unwrap();
        model.set_up_folder(BatchingMode::Bursts, RatingMode::Stars).unwrap();
        let session = model.session.clone().unwrap();
        session.set_batching_mode(BatchingMode::Plays).unwrap();
        model.pending_batches.lock().unwrap().push(session.snapshot().batches);
        model.go_to_batch(2);
        let photo = model.current_photo_id().unwrap();
        model.rescan_folder().unwrap();
        model.drain_session_messages();

        assert_eq!(model.current_photo_id(), Some(photo));
        let current = model.current_batch().unwrap().clone();
        let saved = session.snapshot();
        assert!(current.visited && saved.visited.contains(&current.id.0));
        assert_eq!(saved.cursor.map(|cursor| cursor.batch), Some(current.id));
    }
}
