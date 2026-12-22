//! The v2 shell application (D1): wires the engine to the egui UI and owns the
//! process. At M1 it opens a shoot folder (`firstcut <folder>`), persists the
//! General settings next to the Sessions directory, and shows the culling
//! screen — filmstrip + loupe + the rating keys — through the registry. The
//! `--smoke` flag creates the window, paints a few frames and exits 0 — that is
//! the cross-OS proof the CI matrix runs (docs/v2-plan.md §6, M0/M1).

// A Windows release build is a window, not a console program: without this, every launch from
// Explorer opens an empty console beside the app. Debug builds keep the console for the logs;
// a parent that pipes stdio (CI's smoke run) still gets them, because Windows passes piped
// handles to a GUI-subsystem process too.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui;
use firstcut_decode::{DecodedImage, Histogram, RawDecode, decode_display, decode_display_at, decode_thumbnail, histogram};
use firstcut_engine::model::{Model, Phase};
use firstcut_engine::pipeline::{FALLBACK_DISPLAY_EDGE, Focus, Job, PREVIEW_EDGE, Pipeline, Source, THUMBNAIL_EDGE, Tier, TierBudgets, Viewport};
use firstcut_engine::session::Session;
use firstcut_engine::settings::SettingsStore;
use firstcut_engine::watch::{FolderWatcher, watch};
use firstcut_types::PhotoId;
use serde_json::json;

mod control;
#[cfg(target_os = "macos")]
mod mac;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut smoke = false;
    let mut control: Option<u16> = None;
    let mut folder: Option<PathBuf> = None;
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        match arg.as_str() {
            "--smoke" => smoke = true,
            "--control" => match args.get(index + 1).and_then(|p| p.parse::<u16>().ok()) {
                Some(port) => {
                    control = Some(port);
                    index += 1; // the port is consumed as a value, not a folder
                }
                None => {
                    eprintln!("firstcut: `--control` needs a TCP port number (1..=65535)");
                    std::process::exit(2);
                }
            },
            non_flag if !non_flag.starts_with("--") => match folder {
                None => folder = Some(PathBuf::from(non_flag)),
                Some(_) => {
                    eprintln!("firstcut: unexpected argument `{non_flag}` (one shoot folder)");
                    std::process::exit(2);
                }
            },
            unknown => {
                eprintln!("firstcut: unknown option `{unknown}`");
                std::process::exit(2);
            }
        }
        index += 1;
    }
    #[cfg(target_os = "macos")]
    mac::keep_menus_plain();
    if let Err(err) = run(smoke, folder, control) {
        eprintln!("firstcut: {err}");
        std::process::exit(1);
    }
}

fn run(smoke: bool, folder: Option<PathBuf>, control: Option<u16>) -> Result<(), String> {
    // The control channel starts before the window so a script can connect and drive
    // everything from the first frame; a bind failure is a startup failure, not silence.
    // `wake_slot` is filled in by the first frame: queued requests must wake the UI thread.
    let wake_slot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let control_receiver = match control {
        Some(port) => Some(control::start(port, std::sync::Arc::clone(&wake_slot))?),
        None => None,
    };
    let mut model = Model::new();
    // v1's AppModel construction order: load the settings file, seed the General
    // half from it, then open. A file that will not read is v1's defaults.
    if let Some(store) = settings_store() {
        model.attach_settings_store(store);
    }
    eframe::run_native(
        "firstcut",
        native_options(),
        Box::new(move |cc| {
            // Every thread that delivers work (decodes, the scan, a rescan, the control channel)
            // wakes the window with this. egui paints only on input or when asked, so a result
            // that lands while the user is still would otherwise wait for the next mouse move.
            if let Ok(mut wake) = wake_slot.lock() {
                *wake = Some(cc.egui_ctx.clone());
            }
            firstcut_ui::install_theme(&cc.egui_ctx);
            Ok(Box::new(Shell::new(smoke, control_receiver, wake_slot, model, folder, cc.egui_ctx.clone())))
        }),
    )
    .map_err(|e| format!("eframe failed to create the window: {e}"))
}

/// The window and renderer options every OS starts from.
///
/// `FIRSTCUT_WGPU_BACKEND=gl` (or `vulkan`, `metal`, `dx12`, or a `+`-joined list) is the
/// old-driver escape hatch: a Linux box whose Vulkan driver is too old for wgpu can run the
/// same app on GL without a rebuild. wgpu tries every backend it was built with by default,
/// so this only narrows the list when the user asks.
fn native_options() -> eframe::NativeOptions {
    use eframe::egui_wgpu::WgpuSetup;
    let viewport = egui::ViewportBuilder::default().with_title("Firstcut").with_inner_size([1200.0, 760.0]).with_min_inner_size([640.0, 380.0]);
    // The toolbar is the title bar on a Mac (`mac.rs`); elsewhere the system draws its own.
    #[cfg(target_os = "macos")]
    let viewport = viewport.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false);
    let mut options = eframe::NativeOptions {
        viewport,
        // Inter covers the UI; a system fallback would put a different glyph on each OS and
        // bring back the snapshot drift M5 exists to remove.
        system_font_fallback: false,
        ..Default::default()
    };
    if let Ok(requested) = std::env::var("FIRSTCUT_WGPU_BACKEND")
        && let WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup
    {
        use eframe::egui_wgpu::wgpu::Backends;
        let mut backends = Backends::empty();
        for name in requested.split(['+', ',']).map(str::trim).filter(|name| !name.is_empty()) {
            backends |= match name.to_ascii_lowercase().as_str() {
                "gl" | "gles" | "opengl" => Backends::GL,
                "vulkan" => Backends::VULKAN,
                "metal" => Backends::METAL,
                "dx12" => Backends::DX12,
                "all" => Backends::all(),
                other => {
                    eprintln!("firstcut: unknown FIRSTCUT_WGPU_BACKEND `{other}` (use gl, vulkan, metal, dx12 or all)");
                    Backends::all()
                }
            };
        }
        if !backends.is_empty() {
            setup.instance_descriptor.backends = backends;
        }
    }
    options
}

/// Shows the system's file panel for one of the screen's questions. `None` when it is cancelled.
fn ask_system_panel(request: firstcut_ui::PickRequest) -> Option<PathBuf> {
    use firstcut_ui::PickRequest;
    let panel = rfd::FileDialog::new();
    match request {
        PickRequest::OpenFolder => panel.set_title("Open Folder").pick_folder(),
        PickRequest::FinishFolder | PickRequest::DefaultFinishFolder | PickRequest::UnkeptFolder | PickRequest::DefaultUnkeptFolder => {
            panel.set_title("Choose Folder").pick_folder()
        }
        PickRequest::FinishList | PickRequest::DefaultFinishList => {
            panel.set_title("Save List").set_file_name("Kept photos.txt").add_filter("Text", &["txt"]).save_file()
        }
        PickRequest::KeymapImport => panel.set_title("Import Keys").add_filter("Keymap", &["json"]).pick_file(),
        PickRequest::KeymapExport => panel.set_title("Export Keys").set_file_name("Firstcut keys.json").add_filter("Keymap", &["json"]).save_file(),
    }
}

/// The settings file lives next to the Sessions directory (the `Sessions`
/// level's parent), the same place v1's `SettingsModel` wrote `settings.json`.
fn settings_store() -> Option<SettingsStore> {
    let sessions = firstcut_catalog::sessions_dir().ok()?;
    let file = sessions.parent()?.join("settings.json");
    Some(SettingsStore::at(&file))
}

/// The user's keymap overrides live beside `settings.json` (v1's `KeymapStore.defaultDirectory`).
fn keymap_store() -> Option<firstcut_engine::keymap::KeymapStore> {
    let sessions = firstcut_catalog::sessions_dir().ok()?;
    let file = sessions.parent()?.join("keymap.json");
    Some(firstcut_engine::keymap::KeymapStore::at(&file))
}

struct Shell {
    model: Model,
    screen: firstcut_ui::CullScreen,
    bank: DecodeBank,
    frames_painted: u32,
    smoke_logged: bool,
    smoke: bool,
    control_receiver: Option<mpsc::Receiver<control::Request>>,
    /// Filled in by the first frame; the control thread reads it to wake this one. It is set
    /// exactly once, so `Option` is not a state machine, it is "before the first paint".
    wake_slot: std::sync::Arc<std::sync::Mutex<Option<egui::Context>>>,
    wake_noticed: bool,
    /// The live folder watcher and the folder it watches (started on the first frame the model
    /// has a folder, restarted if the folder changes).
    watcher: Option<(FolderWatcher, mpsc::Receiver<()>)>,
    watched_folder: Option<PathBuf>,
    /// The real sessions directory, kept so the scan thread can open without asking the catalog
    /// again (and so a missing one still takes `Session::open`'s default).
    sessions_dir: Option<PathBuf>,
    /// The first-photo fast path's background scan. The placeholder is already on screen; when
    /// this delivers, `finish_open` swaps the real catalog in.
    open_job: Option<mpsc::Receiver<Result<Session, String>>>,
    /// When the watcher last reported a change that is not reconciled yet. A card copy is
    /// hundreds of events; the rescan waits for [`RESCAN_QUIET`] of silence and runs once.
    change_seen: Option<Instant>,
    /// The rescan running on its own thread, and the session it reads. The window keeps
    /// painting meanwhile: a scan of 900 RAW files is a fifth of a second.
    rescan_job: Option<RescanJob>,
    /// `FIRSTCUT_TRACE=<file>`: one JSON line per painted frame, for the navigation stress test.
    trace: Option<FrameTrace>,
    /// Settings → Performance → Debug HUD: live frame timings, decode queue and memory.
    hud: DebugHud,
    /// Handed to the threads that deliver work, so a result is painted when it lands.
    ctx: egui::Context,
    /// The system menu bar and the unified title bar.
    #[cfg(target_os = "macos")]
    mac: Option<mac::MacWindow>,
}

/// The per-frame record the stress test reads (`scripts/stress/analyze.py`): when the frame
/// ran, how long the window thread spent on it, which photo the loupe showed and which tier of
/// pixels it had for it. It only observes; nothing it records feeds back into the app.
struct FrameTrace {
    out: std::io::BufWriter<std::fs::File>,
    start: Instant,
    last: Option<Instant>,
}

impl FrameTrace {
    fn from_env() -> Option<Self> {
        let path = std::env::var_os("FIRSTCUT_TRACE")?;
        match std::fs::File::create(&path) {
            Ok(file) => Some(Self { out: std::io::BufWriter::new(file), start: Instant::now(), last: None }),
            Err(err) => {
                eprintln!("firstcut: FIRSTCUT_TRACE: {err}");
                None
            }
        }
    }

    fn record(&mut self, began: Instant, line: serde_json::Value) {
        use std::io::Write;
        let gap = self.last.map_or(0.0, |last| began.duration_since(last).as_secs_f64() * 1000.0);
        self.last = Some(began);
        let mut line = line;
        if let Some(fields) = line.as_object_mut() {
            fields.insert("t".to_string(), json!(began.duration_since(self.start).as_secs_f64() * 1000.0));
            fields.insert("gap".to_string(), json!(gap));
            let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.0).unwrap_or_default();
            fields.insert("wall".to_string(), json!(wall - began.elapsed().as_secs_f64() * 1000.0));
            fields.insert("cpu".to_string(), json!(began.elapsed().as_secs_f64() * 1000.0));
        }
        // Flushed each frame: the stress script watches the file to start the keys half a
        // second after the first photograph, as a person would.
        let _ = writeln!(self.out, "{line}");
        let _ = self.out.flush();
    }
}

/// A rescan on its own thread: the session it reads, and where its result arrives.
type RescanJob = (Arc<Session>, mpsc::Receiver<Result<(), String>>);

/// How long the folder must be quiet before a rescan starts (v1's watcher latency was 1.5 s;
/// shorter is fine now that the rescan never blocks the window).
const RESCAN_QUIET: Duration = Duration::from_millis(400);

impl Shell {
    fn new(
        smoke: bool,
        control_receiver: Option<mpsc::Receiver<control::Request>>,
        wake_slot: std::sync::Arc<std::sync::Mutex<Option<egui::Context>>>,
        mut model: Model,
        folder: Option<PathBuf>,
        ctx: egui::Context,
    ) -> Self {
        let performance = model.performance_settings();
        let fraction = if performance.memory_budget_fraction.is_finite() && performance.memory_budget_fraction > 0.0 {
            performance.memory_budget_fraction
        } else {
            0.4
        };
        let total_budget = cache_budget(physical_memory(), fraction);
        let threads = if performance.decode_threads == 0 {
            // One worker per available core, capped at eight: the measured 20 Hz ceiling is
            // decode-bound, and six/eight workers beat four by 30–45% at every fitted target
            // (§5.1). The cap leaves a machine with more cores free for the exact tier and UI.
            std::thread::available_parallelism().map_or(4, |count| count.get()).min(8)
        } else {
            performance.decode_threads.clamp(1, 16) as usize
        };
        let raw: Option<Arc<dyn RawDecode>> = firstcut_decode_libraw::backend();
        let wake = ctx.clone();
        model.set_waker(Arc::new(move || wake.request_repaint()));
        model.set_background_finish(true);
        let mut shell = Self {
            model,
            screen: firstcut_ui::CullScreen::new(),
            bank: DecodeBank::new(TierBudgets::from_total(total_budget), threads, raw, Some(ctx.clone())),
            frames_painted: 0,
            smoke_logged: false,
            smoke,
            control_receiver,
            wake_slot,
            wake_noticed: false,
            watcher: None,
            watched_folder: None,
            sessions_dir: firstcut_catalog::sessions_dir().ok(),
            open_job: None,
            change_seen: None,
            rescan_job: None,
            trace: FrameTrace::from_env(),
            hud: DebugHud::default(),
            ctx,
            #[cfg(target_os = "macos")]
            mac: None,
        };
        // The Welcome screen lists the shoots already in this sessions directory; a folder
        // argument still wins and opens immediately.
        if let Some(dir) = shell.sessions_dir.clone() {
            shell.model.attach_sessions_dir(&dir);
        }
        if let Some(store) = keymap_store() {
            shell.model.attach_keymap_store(store);
        }
        if let Some(folder) = folder {
            shell.start_open(folder);
        }
        #[cfg(target_os = "macos")]
        {
            shell.mac = mac::MacWindow::install(&shell.ctx, &shell.screen, &shell.model);
        }
        shell
    }

    /// Reads the placeholder header and starts the full scan on its own thread. The window can
    /// paint the first photograph before the scan returns; `poll_open` installs the catalog.
    ///
    /// A camera card root (`…/DCIM/100CANON`, `101CANON`) is not a shoot; it is a bundle of
    /// shoots. When more than one subfolder holds photos, the screen asks which one to cull
    /// before a scan is paid for. One subfolder opens directly; no subfolders falls through to
    /// the normal scan so the empty-folder error is still the user's answer.
    fn start_open(&mut self, folder: PathBuf) {
        if self.model.refuse_open_while_finishing() {
            return;
        }
        let shoots = card_shoots(&folder);
        if shoots.len() > 1 {
            self.screen.ask_bundle(shoots);
            return;
        }
        let folder = shoots.first().cloned().unwrap_or(folder);
        if let Err(err) = self.model.begin_open(&folder) {
            eprintln!("firstcut: {err}");
            self.model.refuse_open(err);
            return;
        }
        let listener = self.model.session_listener();
        let settings = self.model.session_settings();
        let sessions = self.sessions_dir.clone();
        let (sender, receiver) = mpsc::channel();
        let label = folder.display().to_string();
        let wake = self.ctx.clone();
        let spawned = std::thread::Builder::new().name("firstcut-open".to_string()).spawn(move || {
            let result = match sessions {
                Some(dir) => Session::open_with(&folder, &dir, listener, &settings),
                None => firstcut_catalog::sessions_dir()
                    .map_err(firstcut_engine::session::SessionError::from)
                    .and_then(|dir| Session::open_with(&folder, &dir, listener, &settings)),
            };
            let _ = sender.send(result.map_err(|err| err.to_string()));
            wake.request_repaint();
        });
        match spawned {
            Ok(_) => self.open_job = Some(receiver),
            Err(err) => {
                let message = format!("starting the scan for {label}: {err}");
                eprintln!("firstcut: {message}");
                self.model.fail_open(message);
            }
        }
    }

    /// Takes the scan's result when it lands. Before that the placeholder stays on screen.
    fn poll_open(&mut self) {
        let received = match self.open_job.as_ref() {
            Some(receiver) => receiver.try_recv(),
            None => return,
        };
        match received {
            // The folder was closed while it was still being read: nobody waits for it.
            Ok(_) if self.model.phase() == Phase::Welcome => self.open_job = None,
            Ok(Ok(session)) => {
                self.open_job = None;
                self.model.finish_open(session);
            }
            Ok(Err(message)) => {
                self.open_job = None;
                eprintln!("firstcut: {message}");
                self.model.fail_open(message);
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.open_job = None;
                let message = "the scan thread stopped without a result".to_string();
                eprintln!("firstcut: {message}");
                self.model.fail_open(message);
            }
        }
    }

    /// Starts or restarts the watcher when the open folder changes. A watcher that cannot start
    /// is a logged degradation, not a crash: the user can still reopen the folder by hand.
    fn sync_watcher(&mut self) {
        let wanted = self.model.folder().map(Path::to_path_buf);
        if wanted == self.watched_folder {
            return;
        }
        self.watcher = None;
        self.watched_folder = wanted.clone();
        if let Some(folder) = wanted {
            match watch(&folder) {
                Ok((watcher, events)) => self.watcher = Some((watcher, events)),
                Err(err) => eprintln!("firstcut: {err}"),
            }
        }
    }

    /// Drains the watcher's "something changed" token, and reconciles on a background thread
    /// once the folder has been quiet for [`RESCAN_QUIET`]. Returns how long until the next
    /// check is due, so the window wakes for it without input.
    fn poll_watcher(&mut self) -> Option<Duration> {
        if let Some((session, receiver)) = self.rescan_job.as_ref() {
            match receiver.try_recv() {
                Ok(result) => {
                    let session = Arc::clone(session);
                    self.rescan_job = None;
                    if let Err(err) = &result {
                        eprintln!("firstcut: rescan failed: {err}");
                    }
                    self.model.finish_background_rescan(&session, result);
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.rescan_job = None,
            }
        }
        // During the fast path the catalog is one placeholder and the scan is already on its way;
        // leave the token in the bounded channel so the change is reconciled once the real
        // session is in rather than being scanned into nothing.
        if self.model.phase() == Phase::Loading {
            return None;
        }
        // The same while Finish moves files: it re-reads the folder itself when it ends, and the
        // token is then reconciled after it.
        if self.model.is_finish_running() {
            return Some(Duration::from_millis(100));
        }
        if let Some((_, events)) = self.watcher.as_ref() {
            while events.try_recv().is_ok() {
                self.change_seen = Some(Instant::now());
            }
        }
        if self.rescan_job.is_some() {
            return Some(Duration::from_millis(50));
        }
        let seen = self.change_seen?;
        let quiet = seen.elapsed();
        if quiet < RESCAN_QUIET {
            return Some(RESCAN_QUIET - quiet);
        }
        self.change_seen = None;
        let session = self.model.background_rescan_session()?;
        let (sender, receiver) = mpsc::channel();
        let worker = Arc::clone(&session);
        let wake = self.ctx.clone();
        let spawned = std::thread::Builder::new().name("firstcut-rescan".to_string()).spawn(move || {
            let _ = sender.send(worker.rescan().map(|_| ()).map_err(|err| err.to_string()));
            wake.request_repaint();
        });
        match spawned {
            Ok(_) => {
                self.rescan_job = Some((session, receiver));
                Some(Duration::from_millis(50))
            }
            Err(err) => {
                eprintln!("firstcut: the rescan thread could not start: {err}");
                None
            }
        }
    }
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let began = Instant::now();
        let keys = ui.ctx().input(|input| input.events.iter().filter(|event| matches!(event, egui::Event::Key { pressed: true, .. })).count());
        if !self.wake_noticed {
            self.wake_noticed = true;
            if let Ok(mut wake) = self.wake_slot.lock() {
                *wake = Some(ui.ctx().clone());
            }
        }

        // Control clients first: their engine.execute runs inside this frame's pass, so an
        // agent's command and the result it reads back are the same frame's facts.
        if let Some(receiver) = self.control_receiver.take() {
            loop {
                match receiver.try_recv() {
                    Ok(request) => {
                        self.answer_control(request);
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        eprintln!("firstcut control: the listener is gone");
                        break;
                    }
                }
            }
            self.control_receiver = Some(receiver);
        }
        self.poll_open();
        self.sync_watcher();
        if let Some(wake) = self.poll_watcher() {
            ui.ctx().request_repaint_after(wake);
        }

        // Finished decodes land in the cache, then what the surfaces want next is queued — ahead
        // of repainting, so a decode has the whole frame's time to get back before the next try.
        let (viewport_width, viewport_height) = self.screen.viewport_size();
        let viewport = Viewport::new(viewport_width, viewport_height);
        let zoomed = self.screen.is_zoomed();
        let pump_began = Instant::now();
        let zoom = self.screen.zoom();
        if self.bank.pump(&mut self.model, viewport, zoomed, zoom, self.screen.cover_ids()) {
            ui.ctx().request_repaint();
        }
        // An exact develop is deliberately deferred while the cursor moves. Egui only repaints
        // on input or a decode result, so schedule the wake that turns the setting back on once
        // the cursor has been still for the settle window; otherwise the develop would wait for
        // the next unrelated event.
        if let Some(delay) = self.bank.exact_settle_remaining(&self.model) {
            ui.ctx().request_repaint_after(delay);
        }
        // Visual signatures may have re-cut unvisited batches; take the latest snapshot before the
        // screen paints so the strip never shows boundaries the session has already moved.
        let pump_ms = pump_began.elapsed().as_secs_f64() * 1000.0;
        self.model.drain_session_messages();

        #[cfg(target_os = "macos")]
        if let Some(window) = self.mac.as_mut() {
            window.update(ui.ctx(), &mut self.screen, &mut self.model);
            let chrome = window.chrome();
            self.screen.set_chrome(chrome);
        }

        let current_id = self.model.current_photo_id();
        let current_frame = current_id.and_then(|id| self.bank.frame(id));
        let images = firstcut_ui::FrameImages {
            current: current_id.zip(current_frame.as_ref()).map(|(id, frame)| (id, frame.image())),
            thumbs: &self.bank.thumbnails,
            histogram: current_frame.as_ref().and_then(BestFrame::histogram),
            display: &self.bank.displays,
            previews: &self.bank.preview_images,
            failures: &self.bank.failures,
            loading: self.bank.is_loading(current_id),
        };
        let show_began = Instant::now();
        self.screen.show(ui, &mut self.model, &images);
        // The decodes were queued for the size and zoom of the frame before this one. When this
        // frame changed them, the next frame must run to ask for the right pixels.
        if self.screen.viewport_size() != (viewport_width, viewport_height) || self.screen.zoom() != zoom {
            ui.ctx().request_repaint();
        }
        let show_ms = show_began.elapsed().as_secs_f64() * 1000.0;
        // `rfd` is the app's dependency, not the UI's: on macOS this is the system's own panel,
        // which also carries the permission for the Documents folder.
        if let Some(request) = self.screen.take_pick_request()
            && let Some(path) = ask_system_panel(request)
        {
            self.screen.offer_pick(&mut self.model, request, path);
        }
        // File → Open Folder… leaves a request; opening is the app's async job.
        if let Some(folder) = self.screen.take_open_request() {
            self.start_open(folder);
        }

        let current_tier = current_id.map_or("none", |id| self.bank.painted_tier(id));
        let work_ms = began.elapsed().as_secs_f64() * 1000.0;
        self.hud.record(began, work_ms);
        if self.model.performance_settings().debug_hud {
            let area = self.screen.photo_area().unwrap_or_else(|| ui.ctx().content_rect());
            self.hud.show(ui.ctx(), &self.bank, current_tier, area.right_top());
        }

        self.frames_painted += 1;
        if let Some(trace) = self.trace.as_mut() {
            let tier = current_tier;
            trace.record(
                began,
                json!({
                    "keys": keys,
                    "photo": current_id.map(|id| id.0.to_string()),
                    "batch": self.model.current_batch_index(),
                    "index": self.model.current_photo_index(),
                    "tier": tier,
                    "phase": format!("{:?}", self.model.phase()),
                    "inflight": self.bank.pipeline.in_flight(),
                    "pump": pump_ms,
                    "show": show_ms,
                }),
            );
        }
        // `--smoke`: prove the window exists and paints, then close cleanly.
        if self.smoke && self.frames_painted >= 5 {
            if !self.smoke_logged {
                self.smoke_logged = true;
                eprintln!("smoke: painting frame {}", self.frames_painted);
            }
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Flush the debounced sidecar queue and checkpoint the database on quit (docs/v2-plan.md
    /// §4.2: "flush on quit"). A rating in the last second before closing must not be lost.
    fn on_exit(&mut self) {
        self.model.stop_finish_and_wait();
        self.model.close_session();
        if let Some(trace) = self.trace.as_mut() {
            use std::io::Write;
            let _ = trace.out.flush();
        }
    }
}

// ---- the control channel's UI half --------------------------------------------------------

impl Shell {
    /// One queued request, answered against the live state inside this frame.
    fn answer_control(&mut self, request: control::Request) {
        match request {
            control::Request::Dispatch { id, params, reply } => {
                let _ = reply.send(firstcut_engine::registry::dispatch(&mut self.model, &id, &params));
            }
            control::Request::Widgets { reply } => {
                let _ = reply.send(self.ephemeral_ui_pass(None));
            }
            control::Request::Click { name, reply } => {
                let _ = reply.send(self.ephemeral_ui_pass(Some(name)));
            }
            control::Request::Screenshot { reply } => {
                let _ = reply.send(self.harness_screenshot());
            }
        }
    }

    /// Renders the live state through the same headless harness the snapshot tests use — the
    /// agents' `ui.widgets`/`ui.clickWidget` drive the real widget tree, not a shadow of it.
    /// `click` names the accessible name of the widget to click; `None` only lists.
    fn ephemeral_ui_pass(&mut self, click: Option<String>) -> Result<serde_json::Value, String> {
        use egui_kittest::kittest::{NodeT, Queryable};

        // Field-split borrows: the pass paints the model through a fresh screen (fresh texture
        // cache), the pixels come straight from the bank.
        let Shell { model, bank, .. } = self;
        let mut screen = firstcut_ui::CullScreen::new();
        let mut harness = egui_kittest::Harness::builder().with_size(control::HARNESS_SIZE).build_ui(|ui| {
            let current_id = model.current_photo_id();
            let current_frame = current_id.and_then(|id| bank.frame(id));
            let images = firstcut_ui::FrameImages {
                current: current_id.zip(current_frame.as_ref()).map(|(id, frame)| (id, frame.image())),
                thumbs: &bank.thumbnails,
                histogram: current_frame.as_ref().and_then(BestFrame::histogram),
                display: &bank.displays,
                previews: &bank.preview_images,
                failures: &bank.failures,
                loading: bank.is_loading(current_id),
            };
            screen.show(ui, model, &images);
        });
        harness.run();

        if let Some(name) = click {
            let found: Vec<_> = harness.query_all_by_label(&name).collect();
            let Some(target) = found.first() else {
                return Err(format!("no widget is named `{name}` — ui.widgets lists the names"));
            };
            target.click();
            drop(found); // the node borrows the harness; the click needs a frame to land
            harness.run();
        }

        // One entry per named node; rects so a script can also click at points.
        let mut widgets: Vec<serde_json::Value> = Vec::new();
        for node in harness.root().children_recursive() {
            let label = node.accesskit_node().label().or_else(|| node.accesskit_node().value());
            if let Some(label) = label {
                let rect = node.rect();
                widgets.push(json!({
                    "name": label,
                    "role": format!("{:?}", node.accesskit_node().role()),
                    "rect": [rect.min.x, rect.min.y, rect.width(), rect.height()],
                }));
            }
        }
        Ok(json!({ "widgets": widgets }))
    }

    /// `ui.screenshot`: the live state as a PNG, the path handed back for the caller to fetch.
    fn harness_screenshot(&mut self) -> Result<serde_json::Value, String> {
        let Shell { model, bank, .. } = self;
        let mut screen = firstcut_ui::CullScreen::new();
        let mut harness = egui_kittest::Harness::builder().with_size(control::HARNESS_SIZE).build_ui(|ui| {
            let current_id = model.current_photo_id();
            let current_frame = current_id.and_then(|id| bank.frame(id));
            let images = firstcut_ui::FrameImages {
                current: current_id.zip(current_frame.as_ref()).map(|(id, frame)| (id, frame.image())),
                thumbs: &bank.thumbnails,
                histogram: current_frame.as_ref().and_then(BestFrame::histogram),
                display: &bank.displays,
                previews: &bank.preview_images,
                failures: &bank.failures,
                loading: bank.is_loading(current_id),
            };
            screen.show(ui, model, &images);
        });
        harness.run();
        let image = harness.render()?;
        let path = std::env::temp_dir().join(format!(
            "firstcut-screenshot-{}.png",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or_default()
        ));
        image.save(&path).map_err(|e| format!("writing {}: {e}", path.display()))?;
        Ok(json!({ "path": path.display().to_string() }))
    }
}

// ---- debug HUD ----------------------------------------------------------------------------

/// What the Debug HUD shows: the last two seconds of frames, the decode queue, the cache and the
/// process's resident memory. Timings are recorded every frame whether or not it is shown, so
/// turning it on shows history at once.
#[derive(Default)]
struct DebugHud {
    /// Milliseconds between frame starts, and the window thread's own time per frame.
    gaps: std::collections::VecDeque<f64>,
    work: std::collections::VecDeque<f64>,
    last_began: Option<Instant>,
    system: Option<sysinfo::System>,
    rss: Option<u64>,
    rss_read: Option<Instant>,
}

impl DebugHud {
    const FRAMES: usize = 120;

    /// A longer gap is egui waiting for input, not a slow frame: the window paints only when
    /// something changes, so an idle second is not a stall and is left out.
    const IDLE_MS: f64 = 250.0;

    fn record(&mut self, began: Instant, work_ms: f64) {
        if let Some(last) = self.last_began {
            let gap = began.duration_since(last).as_secs_f64() * 1000.0;
            if gap < Self::IDLE_MS {
                push_capped(&mut self.gaps, gap, Self::FRAMES);
            }
        }
        self.last_began = Some(began);
        push_capped(&mut self.work, work_ms, Self::FRAMES);
    }

    /// Resident memory, read at most twice a second: the read is a system call, not free.
    fn resident_bytes(&mut self) -> Option<u64> {
        if self.rss_read.is_some_and(|at| at.elapsed() < Duration::from_millis(500)) {
            return self.rss;
        }
        self.rss_read = Some(Instant::now());
        if self.system.is_none() {
            self.system = sysinfo::System::new().ok();
        }
        let pid = sysinfo::get_current_pid().ok();
        self.rss = match (self.system.as_mut(), pid) {
            (Some(system), Some(pid)) => {
                system.refresh_processes_specifics(
                    sysinfo::ProcessesToUpdate::Some(&[pid]),
                    false,
                    sysinfo::ProcessRefreshKind::nothing().with_memory(),
                );
                system.process(pid).map(sysinfo::Process::memory)
            }
            _ => None,
        };
        self.rss
    }

    fn show(&mut self, ctx: &egui::Context, bank: &DecodeBank, tier: &str, corner: egui::Pos2) {
        let megabytes = |bytes: usize| bytes as f64 / 1_048_576.0;
        let lines = [
            format!("frame   p50 {:5.1}  max {:5.1} ms", percentile(&self.gaps, 0.5), percentile(&self.gaps, 1.0)),
            format!("window  p50 {:5.1}  max {:5.1} ms", percentile(&self.work, 0.5), percentile(&self.work, 1.0)),
            format!("decode  {} in flight · showing {tier}", bank.pipeline.in_flight()),
            format!(
                "cache   thumb {:.0} · preview {:.0} · display {:.0} · exact {:.0} MB",
                megabytes(bank.pipeline.cached_bytes(Tier::Thumbnail)),
                megabytes(bank.pipeline.cached_bytes(Tier::Preview)),
                megabytes(bank.pipeline.cached_bytes(Tier::Display)),
                megabytes(bank.pipeline.cached_bytes(Tier::ExactRaw)),
            ),
            match self.resident_bytes() {
                Some(bytes) => format!("memory  {:.2} GB resident", bytes as f64 / 1_073_741_824.0),
                None => String::from("memory  unknown"),
            },
        ];
        egui::Area::new(egui::Id::unique("debug-hud"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(corner + egui::vec2(-12.0, 12.0))
            .show(ctx, |area| {
                egui::Frame::new().fill(egui::Color32::from_black_alpha(200)).inner_margin(8.0).show(area, |frame| {
                    for line in lines {
                        frame.label(egui::RichText::new(line).monospace().size(11.0).color(egui::Color32::from_gray(220)));
                    }
                });
            });
    }
}

fn push_capped(values: &mut std::collections::VecDeque<f64>, value: f64, cap: usize) {
    if values.len() == cap {
        values.pop_front();
    }
    values.push_back(value);
}

/// The `q` quantile (0 = smallest, 1 = largest) of the recorded values, 0 when there are none.
fn percentile(values: &std::collections::VecDeque<f64>, q: f64) -> f64 {
    let mut sorted: Vec<f64> = values.iter().copied().collect();
    sorted.sort_by(f64::total_cmp);
    let index = ((sorted.len().saturating_sub(1)) as f64 * q.clamp(0.0, 1.0)).round() as usize;
    sorted.get(index).copied().unwrap_or(0.0)
}

// ---- decoding -----------------------------------------------------------------------------

/// The decode cache's byte budget: `fraction` of physical RAM, as v1 measured it. Without a
/// reading it falls back to the old fixed baseline (4 GB at the default 40%). A floor of 512 MB
/// keeps a tiny fraction from starving the loupe of its own focus window.
fn cache_budget(physical: Option<u64>, fraction: f64) -> usize {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let bytes = match physical {
        Some(total) if total > 0 => total as f64 * fraction,
        _ => 4.0 * GIB * fraction / 0.4,
    };
    let floor = 512.0 * 1024.0 * 1024.0;
    usize::try_from(bytes.max(floor) as u64).unwrap_or(usize::MAX)
}

/// Physical RAM in bytes, read once at start.
fn physical_memory() -> Option<u64> {
    let mut system = sysinfo::System::new().ok()?;
    system.refresh_memory();
    Some(system.total_memory()).filter(|bytes| *bytes > 0)
}

/// How long the cursor must rest before an exact develop is queued. A held arrow key moves
/// every ~33 ms; the develop takes every core for ~0.4 s, so starting one mid-scroll would
/// starve the preview/display decodes that keep the loupe painted. A short settle keeps the
/// exact tier progressive without ever making navigation wait on it.
const EXACT_RAW_SETTLE: Duration = Duration::from_millis(250);

/// How many photos on each side of the cursor the pipeline is told about, in capture order.
const FOCUS_SEQUENCE_REACH: usize = 48;

/// One decoded frame as the surfaces receive it: the pixels plus the histogram computed from
/// those exact (already oriented) pixels. Caching them together is what makes the Info panel's
/// data seam orientation-safe — there is no second decode to disagree with the loupe.
struct Frame {
    image: Arc<egui::ColorImage>,
    histogram: Histogram,
}

/// What the loupe can paint for the cursor: a decoded frame (which carries a histogram) or a
/// cached preview/thumbnail image (which does not). The UI only needs the pixels; the Info panel
/// keeps the histogram from the last decoded frame.
enum BestFrame<'a> {
    Decoded(&'a Arc<Frame>),
    Image(&'a Arc<egui::ColorImage>),
}

impl BestFrame<'_> {
    fn image(&self) -> &Arc<egui::ColorImage> {
        match self {
            BestFrame::Decoded(frame) => &frame.image,
            BestFrame::Image(image) => image,
        }
    }

    fn histogram(&self) -> Option<&Histogram> {
        match self {
            BestFrame::Decoded(frame) => Some(&frame.histogram),
            BestFrame::Image(_) => None,
        }
    }
}

fn frame_bytes(frame: &Arc<Frame>) -> usize {
    frame.image.pixels.len().saturating_mul(std::mem::size_of::<egui::Color32>())
}

enum DecodeResult {
    /// The worker has already converted the decoded RGBA bytes into egui's colour buffer, so the
    /// window thread only receives pixels it can upload. Doing this in the worker keeps a
    /// 3240×2160 frame's per-pixel conversion off the paint thread (§5.1).
    Done(Job, Arc<egui::ColorImage>, Box<Histogram>),
    Failed(Job, String),
}

/// Takes ownership of the decoded RGBA buffer and reinterprets it as `Color32` without a copy.
/// `DecodedImage` guarantees `width × height × 4` bytes; the empty image is the never-crash
/// fallback if a caller ever hands over a mismatched buffer.
fn color_image_from_decoded(decoded: DecodedImage) -> egui::ColorImage {
    let width = usize::try_from(decoded.width).unwrap_or(0);
    let height = usize::try_from(decoded.height).unwrap_or(0);
    let bytes = decoded.rgba.len();
    if !bytes.is_multiple_of(4) || width.checked_mul(height) != Some(bytes / 4) {
        return egui::ColorImage::default();
    }
    let words = decoded.rgba.into_words();
    if words.len().checked_mul(4) != Some(bytes) {
        return egui::ColorImage::default();
    }
    let Ok(pixels) = bytemuck::try_cast_vec::<u32, egui::Color32>(words) else {
        return egui::ColorImage::default();
    };
    egui::ColorImage { size: [width, height], source_size: egui::vec2(width as f32, height as f32), pixels }
}

/// The app-side half of the decode pipeline: threads and channels around the engine's policy
/// (`firstcut_engine::pipeline`). The policy owns the window, cancellation, tiers and budgets;
/// this type only turns jobs into pixels and hands the results back.
struct DecodeBank {
    pipeline: Pipeline<Arc<Frame>>,
    /// One job channel per worker. Separate channels are what let every worker block on recv;
    /// a shared `Receiver` would leave all but one blocked on the mutex.
    senders: Vec<mpsc::Sender<Job>>,
    next_worker: usize,
    results: mpsc::Receiver<DecodeResult>,
    /// The filmstrip's pixels, kept as the same `Arc` the pipeline caches, so eviction in the
    /// policy is the only accounting and this map never holds a private copy.
    thumbnails: HashMap<u64, Arc<egui::ColorImage>>,
    /// The fast navigation previews (the camera's small `PRVW` JPEG), same `Arc` rule. These
    /// carry a histogram, so the Info panel does not blink while the sharp frame lands.
    previews: HashMap<u64, Arc<Frame>>,
    /// The pixels of `previews` alone, for the surfaces that show many photos at once.
    preview_images: HashMap<u64, Arc<egui::ColorImage>>,
    /// Display-tier pixels by photo id, kept in step with the pipeline's cache.
    displays: HashMap<u64, Arc<egui::ColorImage>>,
    /// Photos whose display decode failed, with the reason. The pipeline never retries a
    /// failed key, so without this the loupe would say "Loading…" for ever.
    failures: HashMap<u64, String>,
    /// When the cursor last moved, so a held arrow key defers the expensive exact develop.
    last_navigation: Instant,
    last_current: Option<PhotoId>,
    catalog_revision: u64,
    /// The [`Model::shoot_revision`] the cached pixels belong to.
    shoot_revision: u64,
    inflight_limit: usize,
    /// Thumbnails already offered to the batcher. A re-decode after eviction must not submit the
    /// same signature again; the batcher would no-op, but the work is avoidable.
    signatures_sent: HashSet<u64>,
}

impl DecodeBank {
    /// `wake` asks the window for a frame when a decode lands (`None` in headless tests).
    fn new(budgets: TierBudgets, workers: usize, raw: Option<Arc<dyn RawDecode>>, wake: Option<egui::Context>) -> Self {
        let (results, receiver) = mpsc::channel::<DecodeResult>();
        let mut senders = Vec::new();
        for index in 0..workers.max(1) {
            let (sender, jobs) = mpsc::channel::<Job>();
            let results = results.clone();
            let raw = raw.clone();
            let wake = wake.clone();
            let name = format!("firstcut-decode-{index}");
            if let Err(err) = std::thread::Builder::new().name(name).spawn(move || {
                while let Ok(job) = jobs.recv() {
                    let result = match decode_job(&job, raw.as_deref()) {
                        Ok((image, histogram)) => DecodeResult::Done(job, Arc::new(color_image_from_decoded(image)), Box::new(histogram)),
                        Err(message) => DecodeResult::Failed(job, message),
                    };
                    if results.send(result).is_err() {
                        break; // the window closed; the worker is done
                    }
                    if let Some(wake) = wake.as_ref() {
                        wake.request_repaint();
                    }
                }
            }) {
                eprintln!("firstcut: the decode worker could not start: {err}");
            }
            senders.push(sender);
        }
        Self {
            pipeline: Pipeline::new(budgets, frame_bytes),
            senders,
            next_worker: 0,
            results: receiver,
            thumbnails: HashMap::new(),
            previews: HashMap::new(),
            preview_images: HashMap::new(),
            displays: HashMap::new(),
            failures: HashMap::new(),
            last_navigation: Instant::now(),
            last_current: None,
            catalog_revision: u64::MAX,
            shoot_revision: 0,
            inflight_limit: workers.max(1) * 2,
            signatures_sent: HashSet::new(),
        }
    }

    /// Another shoot is open. Its photos can have the ids of the last one's, so no pixel, no
    /// failure and no sent signature may survive. The empty catalog makes the pipeline drop its
    /// cache and refuse the jobs that still run.
    fn forget_shoot(&mut self) {
        self.pipeline.set_catalog(Vec::new());
        self.catalog_revision = u64::MAX;
        self.thumbnails.clear();
        self.previews.clear();
        self.preview_images.clear();
        self.displays.clear();
        self.failures.clear();
        self.signatures_sent.clear();
        self.last_current = None;
    }

    /// Drains finished decodes, reconciles the catalog when the model says it changed, reports
    /// the focus window, and fills the workers. `true` when pixels arrived.
    fn pump(&mut self, model: &mut Model, viewport: Viewport, zoomed: bool, zoom: f32, covers: &[PhotoId]) -> bool {
        let mut changed = false;
        // Before the results are read: a late frame of the last shoot must find its job gone.
        if self.shoot_revision != model.shoot_revision() {
            self.shoot_revision = model.shoot_revision();
            self.forget_shoot();
        }
        loop {
            match self.results.try_recv() {
                Ok(DecodeResult::Done(job, image, histogram)) => {
                    let edge = u32::try_from(image.width().max(image.height())).unwrap_or(u32::MAX);
                    let frame = Arc::new(Frame { image, histogram: *histogram });
                    if self.pipeline.complete(&job, Arc::clone(&frame), edge) {
                        if job.tier == Tier::Thumbnail {
                            self.thumbnails.insert(job.id.0, Arc::clone(&frame.image));
                            // One decode, two consumers: the filmstrip gets the pixels and the
                            // batcher gets the signature of those exact pixels. A `Color32` is
                            // four bytes with the sRGB channels in RGBA order (alpha is 255 on
                            // this path), so the signature reads the colour buffer directly.
                            if self.signatures_sent.insert(job.id.0) {
                                let rgba = bytemuck::cast_slice::<egui::Color32, u8>(&frame.image.pixels);
                                model.submit_thumbnail_pixels(
                                    job.id,
                                    rgba,
                                    u32::try_from(frame.image.width()).unwrap_or(u32::MAX),
                                    u32::try_from(frame.image.height()).unwrap_or(u32::MAX),
                                );
                            }
                        }
                        if job.tier == Tier::Preview {
                            // The loupe still prefers the display then exact tiers; this is the
                            // frame that appears within one key repeat while those decode.
                            self.preview_images.insert(job.id.0, Arc::clone(&frame.image));
                            self.previews.insert(job.id.0, Arc::clone(&frame));
                        }
                        if job.tier == Tier::Display {
                            // Compare shows frames other than the cursor's; keep the same Arcs the
                            // loupe already paints rather than decoding anything twice.
                            self.displays.insert(job.id.0, Arc::clone(&frame.image));
                        }
                        changed = true;
                    }
                }
                Ok(DecodeResult::Failed(job, message)) => {
                    eprintln!("firstcut: {message}");
                    if self.pipeline.fail(&job) && job.tier == Tier::Display {
                        self.failures.insert(job.id.0, message);
                        changed = true;
                    }
                }
                Err(_) => break,
            }
        }

        let revision = model.catalog_revision();
        if revision != self.catalog_revision {
            self.catalog_revision = revision;
            let catalog = model
                .folder()
                .map(|folder| {
                    model.photos().iter().map(|photo| Source { path: folder.join(&photo.meta.rel_path), meta: photo.meta.clone() }).collect()
                })
                .unwrap_or_default();
            self.pipeline.set_catalog(catalog);
            // The pipeline forgets failures of photos that left the catalog; so does the loupe.
            let pipeline = &self.pipeline;
            self.failures.retain(|id, _| pipeline.has_failed(PhotoId(*id), Tier::Display));
        }

        let current = model.current_photo_id();
        if current != self.last_current {
            self.last_current = current;
            self.last_navigation = Instant::now();
        }
        let exact_raw = model.exact_raw() && self.last_navigation.elapsed() >= EXACT_RAW_SETTLE;
        // The batch overview shows photos from all over the shoot. The first three windows are the
        // batches around the cursor; a window after them asks for thumbnails only.
        let mut windows = model.focus_windows();
        if !covers.is_empty() {
            windows.resize(windows.len().max(3), Vec::new());
            windows.push(covers.to_vec());
        }
        let focus = Focus {
            windows,
            // Wider than any prefetch window, so the pipeline's own budgets decide the reach.
            sequence: model.focus_sequence(FOCUS_SEQUENCE_REACH, FOCUS_SEQUENCE_REACH),
            current,
            viewport,
            zoomed,
            zoom,
            zoom_lock: model.zoom_lock(),
            exact_raw,
        };
        self.pipeline.set_focus(focus);
        self.fill_workers();

        // Drop the strip's references to thumbnails the policy evicted, so the map is a view of
        // the cache rather than a second unbounded one.
        let keep: HashSet<u64> = self.thumbnails.keys().copied().filter(|id| self.pipeline.contains(PhotoId(*id), Tier::Thumbnail)).collect();
        self.thumbnails.retain(|id, _| keep.contains(id));
        // Display and preview Arcs are views of the pipeline's cache too: drop the ones it evicted.
        self.displays.retain(|id, _| self.pipeline.contains(PhotoId(*id), Tier::Display));
        self.previews.retain(|id, _| self.pipeline.contains(PhotoId(*id), Tier::Preview));
        self.preview_images.retain(|id, _| self.previews.contains_key(id));
        changed
    }

    /// How long until the cursor has rested long enough to queue the deferred exact develop.
    /// `None` when the setting is off, there is no photograph, or the settle has already passed.
    fn exact_settle_remaining(&self, model: &Model) -> Option<Duration> {
        if !model.exact_raw() || self.last_current.is_none() {
            return None;
        }
        let elapsed = self.last_navigation.elapsed();
        (elapsed < EXACT_RAW_SETTLE).then(|| EXACT_RAW_SETTLE - elapsed)
    }

    fn fill_workers(&mut self) {
        while self.pipeline.in_flight() < self.inflight_limit {
            let Some(job) = self.pipeline.next_job() else { break };
            let Some(sender) = self.senders.get(self.next_worker % self.senders.len().max(1)) else { break };
            if sender.send(job).is_err() {
                // A worker that is gone must not wedge the queue: let the next frame retry.
                break;
            }
            self.next_worker = self.next_worker.wrapping_add(1);
        }
    }

    /// Which tier [`DecodeBank::frame`] would paint for `id`, for the frame trace.
    fn painted_tier(&self, id: PhotoId) -> &'static str {
        if self.pipeline.contains(id, Tier::ExactRaw) {
            "exact"
        } else if self.pipeline.contains(id, Tier::Display) {
            "display"
        } else if self.previews.contains_key(&id.0) {
            "preview"
        } else if self.thumbnails.contains_key(&id.0) {
            "thumbnail"
        } else {
            "none"
        }
    }

    /// Whether sharper pixels for the photo under the cursor are still on their way.
    fn is_loading(&self, id: Option<PhotoId>) -> bool {
        id.is_some_and(|id| self.painted_tier(id) != "exact" && self.pipeline.is_waiting(id, Tier::Display) && !self.failures.contains_key(&id.0))
    }

    /// The best frame under the cursor, in sharpness order: the Exact RAW develop, the full
    /// display preview, the fast navigation preview, then the filmstrip thumbnail. The last two
    /// are what keep a held arrow key painted: a thumbnail is already decoded for most of the
    /// shoot, and the ~9 ms `PRVW` decode lands inside one key repeat. The loupe therefore never
    /// blanks while the ~57–68 ms display or ~0.4 s develop is still in flight.
    fn frame(&self, id: PhotoId) -> Option<BestFrame<'_>> {
        if let Some(frame) = self.pipeline.peek(id, Tier::ExactRaw).or_else(|| self.pipeline.peek(id, Tier::Display)) {
            return Some(BestFrame::Decoded(frame));
        }
        if let Some(frame) = self.previews.get(&id.0) {
            return Some(BestFrame::Decoded(frame));
        }
        self.thumbnails.get(&id.0).map(BestFrame::Image)
    }
}

/// Decodes one job. The tier decides the source: thumbnails use the small `PRVW` JPEG, display
/// uses the full-resolution embedded JPEG at the viewer's edge, and Exact RAW develops the
/// sensor data. Every path applies EXIF orientation in `firstcut_decode`/the backend exactly
/// once, and the histogram is computed from the result — never from a second decode.
fn decode_job(job: &Job, raw: Option<&dyn RawDecode>) -> Result<(DecodedImage, Histogram), String> {
    let image = match job.tier {
        Tier::Thumbnail => decode_thumbnail(&job.path, &job.meta, THUMBNAIL_EDGE),
        // The camera's small PRVW JPEG: ~9 ms, and the frame that keeps a held arrow key painted.
        Tier::Preview => decode_thumbnail(&job.path, &job.meta, PREVIEW_EDGE),
        Tier::Display => decode_display_at(&job.path, &job.meta, if job.target_edge == 0 { FALLBACK_DISPLAY_EDGE } else { job.target_edge }),
        // Only a RAW has sensor data to develop. For a JPEG/PNG/TIFF/HEIF the photograph's own
        // pixels already *are* the exact image, so the exact tier is its display decode; asking
        // the RAW backend about a HEIF would burn a worker on a guaranteed refusal.
        Tier::ExactRaw => match (job.meta.kind, raw) {
            (firstcut_meta::meta::FileKind::Raw(_), Some(backend)) => backend.decode_raw(&job.path, &job.meta),
            // No backend on this platform: fall back to the camera's own rendering rather than
            // blanking the loupe. The exact tier still stays a tier of its own.
            _ => decode_display(&job.path, &job.meta),
        },
    }
    .map_err(|err| format!("{} ({:?}): {err}", job.path.display(), job.tier))?;
    let histogram = if job.tier == Tier::Thumbnail { Histogram::empty() } else { histogram(&image) };
    Ok((image, histogram))
}

/// The shoot folders inside a picked folder. A normal shoot answers itself; a camera card
/// answers the `DCIM/<roll>` folders that actually hold photos, so the chooser never lists an
/// empty `DCIM` or a `MISC` folder. Reading two directory levels is cheap and happens before
/// the session scan is paid for.
fn card_shoots(root: &Path) -> Vec<PathBuf> {
    fn holds_photos(dir: &Path) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else { return false };
        entries.flatten().any(|entry| {
            let path = entry.path();
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            !hidden && path.is_file() && firstcut_meta::meta::is_photo_path(&path)
        })
    }

    if holds_photos(root) {
        return vec![root.to_path_buf()];
    }
    let dcim = root.join("DCIM");
    let scan_root = if dcim.is_dir() { dcim } else { root.to_path_buf() };
    if holds_photos(&scan_root) {
        return vec![scan_root];
    }
    let mut shoots: Vec<PathBuf> = std::fs::read_dir(&scan_root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
        .filter(|path| holds_photos(path))
        .collect();
    shoots.sort();
    shoots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_root_lists_only_the_rolls_that_hold_photos() {
        let card = tempfile::tempdir().expect("card");
        let dcim = card.path().join("DCIM");
        let first = dcim.join("100CANON");
        let second = dcim.join("101CANON");
        let empty = dcim.join("MISC");
        for dir in [&first, &second, &empty] {
            std::fs::create_dir_all(dir).expect("dir");
        }
        std::fs::write(first.join("IMG_0001.CR3"), b"not really a raw").expect("photo");
        std::fs::write(second.join("IMG_0200.JPG"), b"not really a jpeg").expect("photo");

        assert_eq!(card_shoots(card.path()), vec![first, second], "the empty MISC folder is not a shoot");
    }

    #[test]
    fn a_shoot_folder_answers_itself_even_when_it_has_subfolders() {
        let shoot = tempfile::tempdir().expect("shoot");
        std::fs::write(shoot.path().join("IMG_0001.CR3"), b"not really a raw").expect("photo");
        std::fs::create_dir(shoot.path().join("Kept")).expect("subfolder");
        assert_eq!(card_shoots(shoot.path()), vec![shoot.path().to_path_buf()]);
    }

    #[test]
    fn a_folder_without_photos_falls_through_to_the_normal_open_error() {
        let folder = tempfile::tempdir().expect("folder");
        assert!(card_shoots(folder.path()).is_empty());
    }

    /// A photo the decoder cannot open must say so: the pipeline never retries a failed key,
    /// so a loupe that waits for pixels would say "Loading…" for ever. The synthetic CR3 has
    /// no embedded JPEG, so its display decode fails for real here.
    #[test]
    fn a_photo_that_cannot_decode_is_reported_not_left_decoding() {
        let sessions = tempfile::tempdir().expect("sessions");
        let folder = tempfile::tempdir().expect("folder");
        let bytes = firstcut_meta::meta::cr3::SyntheticCr3::r8().at("2026:08:27 19:54:00").build();
        std::fs::write(folder.path().join("IMG_0001.CR3"), bytes).expect("photo");
        let mut model = Model::new();
        model.open_folder_in(folder.path(), sessions.path()).expect("the shoot opens");
        let id = model.current_photo_id().expect("a photo under the cursor");
        let mut bank = DecodeBank::new(TierBudgets::default(), 2, None, None);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !bank.failures.contains_key(&id.0) && Instant::now() < deadline {
            bank.pump(&mut model, Viewport::new(800, 600), false, 1.0, &[]);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(bank.frame(id).is_none(), "the synthetic photo has no pixels to show");
        assert!(bank.failures.contains_key(&id.0), "the display failure reached the loupe's map");
    }

    /// A shoot of `count` JPEGs, all one shade, with the names every card starts with.
    fn shaded_shoot(count: u32, shade: u8) -> tempfile::TempDir {
        let folder = tempfile::tempdir().expect("folder");
        for number in 1..=count {
            let pixels = image::RgbImage::from_pixel(64, 48, image::Rgb([shade; 3]));
            pixels.save(folder.path().join(format!("IMG_{number:04}.JPG"))).expect("photo");
        }
        folder
    }

    /// Pumps until every photo has its thumbnail and its signature, and returns the shade of the
    /// first photo's thumbnail.
    fn shade_after_loading(bank: &mut DecodeBank, model: &mut Model) -> u8 {
        let ids: Vec<PhotoId> = model.photos().iter().map(|photo| photo.meta.id).collect();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            bank.pump(model, Viewport::new(800, 600), false, 1.0, &[]);
            let signatures = model.session_root().map_or(0, |session| session.visual_sig_count());
            if ids.iter().all(|id| bank.thumbnails.contains_key(&id.0)) && signatures == ids.len() {
                break;
            }
            assert!(Instant::now() < deadline, "{} thumbnails, {signatures} signatures of {}", bank.thumbnails.len(), ids.len());
            std::thread::sleep(Duration::from_millis(5));
        }
        bank.thumbnails[&ids[0].0].pixels[0].r()
    }

    /// The photo id is a hash of the file name, and every card starts at IMG_0001. The second
    /// folder showed the pictures of the first.
    #[test]
    fn a_second_folder_with_the_same_file_names_shows_its_own_pictures() {
        let sessions = tempfile::tempdir().expect("sessions");
        let (dark, light) = (shaded_shoot(3, 10), shaded_shoot(3, 240));
        let mut model = Model::new();
        let mut bank = DecodeBank::new(TierBudgets::default(), 2, None, None);
        model.open_folder_in(dark.path(), sessions.path()).expect("the first shoot opens");
        assert!(shade_after_loading(&mut bank, &mut model) < 30);

        // The way the window opens a folder: the first photo at once, the scan behind it.
        model.begin_open(light.path()).expect("the second shoot starts");
        bank.pump(&mut model, Viewport::new(800, 600), false, 1.0, &[]);
        assert!(bank.thumbnails.is_empty() && bank.displays.is_empty(), "nothing of the first shoot is left");
        model.open_folder_in(light.path(), sessions.path()).expect("the second shoot opens");
        assert!(shade_after_loading(&mut bank, &mut model) > 220, "the second shoot shows its own pictures");
    }

    /// The batcher needs the picture signatures of every opening. A reopened folder got none, so
    /// its batches were cut by time alone until the app was started again.
    #[test]
    fn a_folder_opened_again_gets_its_picture_signatures_again() {
        let sessions = tempfile::tempdir().expect("sessions");
        let folder = shaded_shoot(3, 90);
        let mut model = Model::new();
        let mut bank = DecodeBank::new(TierBudgets::default(), 2, None, None);
        for _ in 0..2 {
            model.open_folder_in(folder.path(), sessions.path()).expect("the shoot opens");
            shade_after_loading(&mut bank, &mut model);
            model.close_folder().expect("the shoot closes");
        }
    }

    /// The budget is a share of the machine's RAM: an 8 GB laptop must not be asked for the
    /// same 4 GB as a 64 GB workstation.
    #[test]
    fn the_cache_budget_is_a_share_of_physical_memory() {
        const GIB: u64 = 1024 * 1024 * 1024;
        assert_eq!(cache_budget(Some(8 * GIB), 0.4) as u64, (8 * GIB) * 2 / 5);
        assert_eq!(cache_budget(Some(64 * GIB), 0.25) as u64, 16 * GIB);
        assert_eq!(cache_budget(None, 0.4) as u64, 4 * GIB, "no reading keeps the old baseline");
        assert_eq!(cache_budget(Some(8 * GIB), 0.0001) as u64, GIB / 2, "the floor");
        assert!(physical_memory().is_some_and(|bytes| bytes >= GIB), "this machine reports its RAM");
    }

    #[test]
    fn the_hud_keeps_the_last_frames_and_reads_their_spread() {
        let mut hud = DebugHud::default();
        let start = Instant::now();
        for frame in 0..200u64 {
            hud.record(start + Duration::from_millis(frame * 16), frame as f64);
        }
        assert_eq!(hud.work.len(), DebugHud::FRAMES, "only the last frames are kept");
        assert_eq!(percentile(&hud.work, 1.0), 199.0);
        assert_eq!(percentile(&hud.work, 0.0), 80.0);
        assert!((percentile(&hud.gaps, 0.5) - 16.0).abs() < 0.01);
        assert_eq!(percentile(&std::collections::VecDeque::new(), 0.5), 0.0);
        // Six idle seconds while nobody touches the keyboard are not a six-second frame.
        hud.record(start + Duration::from_millis(200 * 16 + 6_000), 0.5);
        assert!(percentile(&hud.gaps, 1.0) < DebugHud::IDLE_MS, "the idle wait is left out");
        assert!(hud.resident_bytes().is_some_and(|bytes| bytes > 0), "this process reports its memory");
    }

    #[test]
    fn a_decoded_frame_becomes_egui_pixels_without_losing_a_channel() {
        let decoded = DecodedImage { width: 2, height: 1, rgba: vec![1, 2, 3, 255, 4, 5, 6, 255].into() };
        let image = color_image_from_decoded(decoded);
        assert_eq!(image.size, [2, 1]);
        assert_eq!((image.pixels[0].r(), image.pixels[0].g(), image.pixels[0].b(), image.pixels[0].a()), (1, 2, 3, 255));
        assert_eq!((image.pixels[1].r(), image.pixels[1].g(), image.pixels[1].b(), image.pixels[1].a()), (4, 5, 6, 255));
    }

    #[test]
    fn a_buffer_that_disagrees_with_its_dimensions_is_empty_not_a_crash() {
        let decoded = DecodedImage { width: 2, height: 2, rgba: vec![0; 8].into() };
        assert_eq!(color_image_from_decoded(decoded).size, [0, 0]);
    }
}
