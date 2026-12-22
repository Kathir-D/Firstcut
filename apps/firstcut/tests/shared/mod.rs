//! What every window test uses.

use std::sync::{Arc, OnceLock};

use eframe::egui_wgpu::{RenderState, Renderer, RendererOptions};
use egui::mutex::RwLock;
use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};

/// A renderer on the one graphics device of this test program.
///
/// egui_kittest gives each window its own Vulkan instance. The Vulkan loader walks its list of
/// instances without a lock when wgpu names an object, so a test that opened or closed a window
/// while another one drew stopped the program with SIGSEGV on Linux (11 of 40 runs). The app has
/// one instance for its whole life; here a static keeps one too.
pub fn renderer() -> WgpuTestRenderer {
    static SHARED: OnceLock<RenderState> = OnceLock::new();
    let shared = SHARED.get_or_init(|| create_render_state(default_wgpu_setup(), RendererOptions::PREDICTABLE)).clone();
    let own = Renderer::new(&shared.device, shared.target_format, RendererOptions::PREDICTABLE);
    WgpuTestRenderer::from_render_state(RenderState { renderer: Arc::new(RwLock::new(own)), ..shared })
}
