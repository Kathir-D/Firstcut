//! The egui/eframe presentation: windows, panels, theme, widget ids (all stable strings). One
//! swappable crate; nothing below it knows a UI exists.
//!
//! The UI is a **surface**, not a brain (docs/v2-plan.md §4.3): it reads the model it is bound
//! to and acts on it only through [`firstcut_engine::registry::dispatch`]. Decoded pixels are not
//! the UI's business either — the app supplies [`FrameImages`] for the photos, and the crate only
//! puts them on screen, with a texture cache so an unchanged frame costs nothing.

use std::collections::HashMap;
use std::sync::Arc;

use firstcut_types::{Histogram, PhotoId};

mod batches;
mod cull;
mod finish_sheet;
mod first_open;
mod input;
mod inspector;
mod marks;
mod menu;
mod open_path;
mod photos;
mod settings_screen;
mod shortcuts;
mod theme;

pub use cull::{CullScreen, PickRequest, WindowChrome};
pub use menu::{Menu, MenuAction, MenuEntry, MenuItem};
pub use theme::install_theme;

/// What one frame may paint: the current photo's decoded pixels and the filmstrip's, keyed by
/// photo id. The app builds this per frame from its own decode cache; a photo it has not paid
/// for yet is simply absent until the decode lands.
pub struct FrameImages<'a> {
    /// The photo under the cursor — the loupe's subject. The `Arc` is what lets the texture
    /// upload borrow the decoded pixels when no size reduction is needed, instead of copying
    /// the whole frame once more (§5.1).
    pub current: Option<(PhotoId, &'a Arc<egui::ColorImage>)>,
    /// The filmstrip's photos, as far as decided to decode. Absent ids render as a placeholder.
    pub thumbs: &'a HashMap<u64, Arc<egui::ColorImage>>,
    /// The current photo's histogram (already orientation-safe). M3's Info panel paints it.
    pub histogram: Option<&'a Histogram>,
    /// Display-tier pixels by photo id, for screens that show more than the cursor's photo
    /// (Compare). Absent ids fall back to the thumbnail, then to the honest placeholder.
    pub display: &'a HashMap<u64, Arc<egui::ColorImage>>,
    /// The camera's own preview by photo id: sharper than the thumbnail, there sooner than the
    /// display tier. The grid and Compare use it.
    pub previews: &'a HashMap<u64, Arc<egui::ColorImage>>,
    /// Photos the decoder gave up on, with its reason. A photo here with no pixels shows the
    /// reason instead of "Loading…", which would otherwise wait forever.
    pub failures: &'a HashMap<u64, String>,
    /// Sharper pixels for the current photo are still on their way.
    pub loading: bool,
}

impl FrameImages<'_> {
    /// The frame before anything is decoded (a fresh Welcome, for instance).
    pub fn empty() -> FrameImages<'static> {
        FrameImages {
            current: None,
            thumbs: &EMPTY_THUMBS,
            histogram: None,
            display: &EMPTY_THUMBS,
            previews: &EMPTY_THUMBS,
            failures: &EMPTY_FAILURES,
            loading: false,
        }
    }
}

static EMPTY_THUMBS: std::sync::LazyLock<HashMap<u64, Arc<egui::ColorImage>>> = std::sync::LazyLock::new(HashMap::new);
static EMPTY_FAILURES: std::sync::LazyLock<HashMap<u64, String>> = std::sync::LazyLock::new(HashMap::new);
