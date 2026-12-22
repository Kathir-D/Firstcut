//! What makes the window a Mac window: the system menu bar and the unified title bar.
//!
//! The menus come from `firstcut_ui::CullScreen::menus`, the same description the other
//! platforms draw in the window, so there is one list of commands. Everything here is a safe
//! call made on the main thread; a failure leaves the window with an ordinary title bar.

use std::sync::mpsc;

use eframe::egui;
use firstcut_engine::keymap::{KeyChord, KeyName, Modifier};
use firstcut_engine::model::Model;
use firstcut_ui::{CullScreen, MenuAction, MenuEntry, MenuItem, WindowChrome};
use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem as PlainItem, PredefinedMenuItem, Submenu};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSTitlebarSeparatorStyle, NSToolbar, NSWindow, NSWindowStyleMask, NSWindowToolbarStyle};
use objc2_foundation::{NSUserDefaults, ns_string};

/// The room the close, minimise and zoom buttons take at the left of the toolbar.
const WINDOW_BUTTONS: f32 = 78.0;

/// The native item behind one line of the menu description.
enum Handle {
    Plain(PlainItem),
    Check(CheckMenuItem),
}

struct Line {
    handle: Handle,
    /// What the native item shows now. `None` after a click: AppKit flips a check mark by
    /// itself, so the item is written again whatever it should show.
    shown: Option<MenuItem>,
    /// The accelerator the native item carries now.
    keys: Option<KeyChord>,
}

/// Which title bar the window has now.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TitleBar {
    /// The window does not exist yet, or refused: an ordinary title bar.
    System,
    /// The window buttons sit in the app's own toolbar.
    Unified,
    /// Full screen: no window buttons, and no native toolbar, which would cover the app's own.
    FullScreen,
}

pub struct MacWindow {
    /// The menu bar must outlive the window; dropping it empties the bar.
    bar: Menu,
    lines: Vec<Line>,
    clicks: mpsc::Receiver<usize>,
    title_bar: TitleBar,
}

/// AppKit adds its own lines to a View and an Edit menu. The app has its own Full Screen command,
/// and no text to dictate. AppKit reads this one time, so call it before the window opens.
pub fn keep_menus_plain() {
    let defaults = NSUserDefaults::standardUserDefaults();
    defaults.setBool_forKey(false, ns_string!("NSFullScreenMenuItemEverywhere"));
    defaults.setBool_forKey(true, ns_string!("NSDisabledDictationMenuItem"));
    defaults.setBool_forKey(true, ns_string!("NSDisabledCharacterPaletteMenuItem"));
}

impl MacWindow {
    /// Builds the menu bar and gives the window its unified title bar. `None` when the system
    /// refuses the menu bar: the window then shows its own menus.
    pub fn install(ctx: &egui::Context, screen: &CullScreen, model: &Model) -> Option<Self> {
        let (sender, clicks) = mpsc::channel();
        let wake = ctx.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            if let Ok(index) = event.id().0.parse::<usize>()
                && sender.send(index).is_ok()
            {
                wake.request_repaint();
            }
        })));
        let mut lines = Vec::new();
        match build(screen, model, &mut lines) {
            Ok(bar) => {
                bar.init_for_nsapp();
                Some(Self { bar, lines, clicks, title_bar: set_title_bar(TitleBar::System) })
            }
            Err(err) => {
                eprintln!("firstcut: the menu bar could not be built: {err}");
                None
            }
        }
    }

    /// What the screen must know about the window this frame.
    pub fn chrome(&mut self) -> WindowChrome {
        self.title_bar = set_title_bar(self.title_bar);
        let title_inset = match self.title_bar {
            TitleBar::System => None,
            TitleBar::Unified => Some(WINDOW_BUTTONS),
            TitleBar::FullScreen => Some(0.0),
        };
        WindowChrome { native_menus: true, title_inset }
    }

    /// Runs the clicked items, then brings the menus up to date with the model.
    pub fn update(&mut self, ctx: &egui::Context, screen: &mut CullScreen, model: &mut Model) {
        let mut items = flatten(screen, model);
        let mut acted = false;
        while let Ok(index) = self.clicks.try_recv() {
            // The click names a line as it was shown; the recent shoots can have moved since.
            let shown = self.lines.get(index).and_then(|line| line.shown.as_ref()).map(|shown| &shown.action);
            if let Some(item) = items.get(index)
                && item.enabled
                && shown == Some(&item.action)
            {
                screen.run_menu_action(ctx, model, &item.action);
                acted = true;
            }
            if let Some(line) = self.lines.get_mut(index) {
                line.shown = None;
            }
        }
        if acted {
            items = flatten(screen, model);
        }
        // File → Open Recent grew or shrank. The lines are numbered by their place, so the whole bar
        // is built again.
        if items.len() != self.lines.len() {
            let mut lines = Vec::new();
            match build(screen, model, &mut lines) {
                Ok(bar) => {
                    bar.init_for_nsapp();
                    self.bar = bar;
                    self.lines = lines;
                }
                Err(err) => {
                    eprintln!("firstcut: the menu bar could not be built: {err}");
                    return;
                }
            }
        }
        // The system answers a menu shortcut before the window sees the key. While a key is
        // being recorded, or a dialog is up, the window must see it.
        let gated = screen.is_recording_key() || screen.dialog_open(model);
        for (line, item) in self.lines.iter_mut().zip(items) {
            let quits = item.action == MenuAction::Quit && !screen.is_recording_key();
            let keys = if gated && !quits { None } else { item.chord.clone() };
            if line.keys != keys {
                let native = keys.as_ref().and_then(accelerator);
                let result = match &line.handle {
                    Handle::Plain(native_item) => native_item.set_accelerator(native),
                    Handle::Check(native_item) => native_item.set_accelerator(native),
                };
                if let Err(err) = result {
                    eprintln!("firstcut: a menu shortcut could not be set: {err}");
                }
                line.keys = keys;
            }
            if line.shown.as_ref() != Some(&item) {
                match &line.handle {
                    Handle::Plain(native_item) => {
                        native_item.set_text(&item.title);
                        native_item.set_enabled(item.enabled);
                    }
                    Handle::Check(native_item) => {
                        native_item.set_text(&item.title);
                        native_item.set_enabled(item.enabled);
                        native_item.set_checked(item.checked == Some(true));
                    }
                }
                line.shown = Some(item);
            }
        }
    }
}

/// Every item in the order [`build`] numbers them.
fn flatten(screen: &CullScreen, model: &Model) -> Vec<MenuItem> {
    fn walk(entries: Vec<MenuEntry>, items: &mut Vec<MenuItem>) {
        for entry in entries {
            match entry {
                MenuEntry::Item(item) => items.push(with_quit_key(item)),
                MenuEntry::Submenu(_, inner) => walk(inner, items),
                MenuEntry::Separator => {}
            }
        }
    }
    let mut items = Vec::new();
    for menu in screen.menus(model) {
        walk(menu.entries, &mut items);
    }
    items
}

/// ⌘Q belongs to the system, not to the keymap.
fn with_quit_key(mut item: MenuItem) -> MenuItem {
    if item.action == MenuAction::Quit {
        item.chord = Some(KeyChord::new(KeyName::Q, vec![Modifier::Command]));
    }
    item
}

fn build(screen: &CullScreen, model: &Model, lines: &mut Vec<Line>) -> muda::Result<Menu> {
    let app = Submenu::new("Firstcut", true);
    app.append_items(&[&PredefinedMenuItem::about(Some("About Firstcut"), None), &PredefinedMenuItem::separator()])?;
    let bar = Menu::new();
    bar.append(&app)?;
    let mut quit = None;
    for menu in screen.menus(model) {
        let native = Submenu::new(menu.title, true);
        let mut entries = menu.entries;
        if menu.title == "File" {
            // Settings and Quit are in the application menu on a Mac. They keep their place in
            // the numbering, and the separators that set them apart go.
            entries.retain(|entry| !matches!(entry, MenuEntry::Separator));
        }
        for entry in entries {
            let target = match &entry {
                MenuEntry::Item(item) if item.action == MenuAction::Key("settings.open", None) => &app,
                MenuEntry::Item(item) if item.action == MenuAction::Quit => {
                    let line = append(None, with_quit_key(item.clone()), lines)?;
                    quit = Some(line);
                    continue;
                }
                MenuEntry::Item(item) if item.action == MenuAction::Key("cull.finish", None) => {
                    native.append(&PredefinedMenuItem::separator())?;
                    &native
                }
                _ => &native,
            };
            fill(target, entry, lines)?;
        }
        if menu.title == "Help" {
            let window = Submenu::new("Window", true);
            window.append_items(&[&PredefinedMenuItem::minimize(None), &PredefinedMenuItem::maximize(Some("Zoom"))])?;
            bar.append(&window)?;
            window.set_as_windows_menu_for_nsapp();
        }
        bar.append(&native)?;
        if menu.title == "Help" {
            native.set_as_help_menu_for_nsapp();
        }
    }
    app.append_items(&[
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::hide(Some("Hide Firstcut")),
        &PredefinedMenuItem::hide_others(None),
        &PredefinedMenuItem::show_all(None),
        &PredefinedMenuItem::separator(),
    ])?;
    if let Some(quit) = quit {
        app.append(&quit)?;
    }
    Ok(bar)
}

fn fill(menu: &Submenu, entry: MenuEntry, lines: &mut Vec<Line>) -> muda::Result<()> {
    match entry {
        MenuEntry::Separator => menu.append(&PredefinedMenuItem::separator()),
        MenuEntry::Submenu(title, inner) => {
            let native = Submenu::new(title, true);
            for entry in inner {
                fill(&native, entry, lines)?;
            }
            menu.append(&native)
        }
        MenuEntry::Item(item) => append(Some(menu), item, lines).map(|_| ()),
    }
}

/// Makes the native item, numbers it, and puts it in `menu` when one is given.
fn append(menu: Option<&Submenu>, item: MenuItem, lines: &mut Vec<Line>) -> muda::Result<PlainItem> {
    let id = lines.len().to_string();
    let keys = item.chord.as_ref().and_then(accelerator);
    let plain = PlainItem::with_id(id.clone(), &item.title, item.enabled, keys);
    let handle = match item.checked {
        Some(on) => Handle::Check(CheckMenuItem::with_id(id, &item.title, item.enabled, on, keys)),
        None => Handle::Plain(plain.clone()),
    };
    if let Some(menu) = menu {
        let native: &dyn IsMenuItem = match &handle {
            Handle::Plain(native) => native,
            Handle::Check(native) => native,
        };
        menu.append(native)?;
    }
    lines.push(Line { handle, keys: item.chord.clone(), shown: Some(item) });
    Ok(plain)
}

/// The system shortcut for a chord with ⌘ and a letter, a comma or Return. The other keys stay
/// with the window: the system would answer a bare P before the window could tell a held key
/// from a new one, and it would draw arrows for keys that repeat.
fn accelerator(chord: &KeyChord) -> Option<Accelerator> {
    if !chord.modifiers.contains(&Modifier::Command) {
        return None;
    }
    let symbol = chord.key.symbol();
    let code = match chord.key {
        KeyName::Comma => Code::Comma,
        KeyName::Return => Code::Enter,
        _ if symbol.len() == 1 && symbol.chars().all(|letter| letter.is_ascii_uppercase()) => format!("Key{symbol}").parse().ok()?,
        _ => return None,
    };
    let mut modifiers = Modifiers::empty();
    for modifier in &chord.modifiers {
        modifiers |= match modifier {
            Modifier::Command => Modifiers::META,
            Modifier::Shift => Modifiers::SHIFT,
            Modifier::Option => Modifiers::ALT,
            Modifier::Control => Modifiers::CONTROL,
            _ => continue,
        };
    }
    Some(Accelerator::new(modifiers, code))
}

fn window(main_thread: MainThreadMarker) -> Option<Retained<NSWindow>> {
    NSApplication::sharedApplication(main_thread).windows().firstObject()
}

/// Brings the title bar in line with full screen, and returns what it is now. An empty unified
/// toolbar makes AppKit draw the title bar as tall as the app's own toolbar, with the window
/// buttons centred in it.
fn set_title_bar(now: TitleBar) -> TitleBar {
    let Some(main_thread) = MainThreadMarker::new() else { return now };
    let Some(window) = window(main_thread) else { return now };
    let wanted = if window.styleMask().contains(NSWindowStyleMask::FullScreen) { TitleBar::FullScreen } else { TitleBar::Unified };
    if wanted != now {
        if wanted == TitleBar::FullScreen {
            window.setToolbar(None);
        } else {
            window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
            window.setToolbarStyle(NSWindowToolbarStyle::Unified);
            window.setToolbar(Some(&NSToolbar::new(main_thread)));
        }
    }
    wanted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_command_chords_the_system_can_draw_become_menu_shortcuts() {
        let chord = |key, modifiers: &[Modifier]| KeyChord::new(key, modifiers.to_vec());
        let of = |chord: &KeyChord| accelerator(chord);
        assert_eq!(of(&chord(KeyName::O, &[Modifier::Command])), Some(Accelerator::new(Modifiers::META, Code::KeyO)));
        assert_eq!(
            of(&chord(KeyName::Z, &[Modifier::Shift, Modifier::Command])),
            Some(Accelerator::new(Modifiers::META | Modifiers::SHIFT, Code::KeyZ))
        );
        assert_eq!(of(&chord(KeyName::Comma, &[Modifier::Command])), Some(Accelerator::new(Modifiers::META, Code::Comma)));
        assert_eq!(of(&chord(KeyName::P, &[])), None, "a bare key stays with the window");
        assert_eq!(of(&chord(KeyName::RightArrow, &[Modifier::Command])), None, "a held arrow must keep its repeats");
    }
}
