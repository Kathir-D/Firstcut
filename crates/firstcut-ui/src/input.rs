//! From an egui key event to the chord the keymap knows.

use egui::Key;
use firstcut_engine::keymap::{KeyChord, KeyName, Modifier};

/// A physical key, spelled the way the keymap file spells it. Keys with no entry here cannot be
/// recorded or bound (egui has no Caps Lock transition, so that default never fires; v1's file
/// still round-trips it).
fn key_name(key: Key) -> Option<KeyName> {
    Some(match key {
        Key::A => KeyName::A,
        Key::B => KeyName::B,
        Key::C => KeyName::C,
        Key::D => KeyName::D,
        Key::E => KeyName::E,
        Key::F => KeyName::F,
        Key::G => KeyName::G,
        Key::H => KeyName::H,
        Key::I => KeyName::I,
        Key::J => KeyName::J,
        Key::K => KeyName::K,
        Key::L => KeyName::L,
        Key::M => KeyName::M,
        Key::N => KeyName::N,
        Key::O => KeyName::O,
        Key::P => KeyName::P,
        Key::Q => KeyName::Q,
        Key::R => KeyName::R,
        Key::S => KeyName::S,
        Key::T => KeyName::T,
        Key::U => KeyName::U,
        Key::V => KeyName::V,
        Key::W => KeyName::W,
        Key::X => KeyName::X,
        Key::Y => KeyName::Y,
        Key::Z => KeyName::Z,
        Key::Num0 => KeyName::Zero,
        Key::Num1 => KeyName::One,
        Key::Num2 => KeyName::Two,
        Key::Num3 => KeyName::Three,
        Key::Num4 => KeyName::Four,
        Key::Num5 => KeyName::Five,
        Key::Num6 => KeyName::Six,
        Key::Num7 => KeyName::Seven,
        Key::Num8 => KeyName::Eight,
        Key::Num9 => KeyName::Nine,
        Key::ArrowLeft => KeyName::LeftArrow,
        Key::ArrowRight => KeyName::RightArrow,
        Key::ArrowUp => KeyName::UpArrow,
        Key::ArrowDown => KeyName::DownArrow,
        Key::Escape => KeyName::Escape,
        Key::Enter => KeyName::Return,
        Key::Tab => KeyName::Tab,
        Key::Space => KeyName::Space,
        Key::Backspace => KeyName::Delete,
        Key::Delete => KeyName::ForwardDelete,
        Key::Home => KeyName::Home,
        Key::End => KeyName::End,
        Key::PageUp => KeyName::PageUp,
        Key::PageDown => KeyName::PageDown,
        Key::Backtick => KeyName::Backtick,
        Key::Minus => KeyName::Minus,
        Key::Equals => KeyName::Equal,
        Key::OpenBracket => KeyName::LeftBracket,
        Key::CloseBracket => KeyName::RightBracket,
        Key::Backslash => KeyName::Backslash,
        Key::Semicolon => KeyName::Semicolon,
        Key::Quote => KeyName::Quote,
        Key::Comma => KeyName::Comma,
        Key::Period => KeyName::Period,
        Key::Slash => KeyName::Slash,
        _ => return None,
    })
}

/// The chord an egui key event means. `command` is the platform shortcut modifier (⌘ on the mac,
/// Ctrl elsewhere); physical Ctrl is only separate on the mac, where ⌃⌘F must not read as ⌘F.
pub(crate) fn chord_from_event(key: Key, modifiers: egui::Modifiers) -> Option<KeyChord> {
    let key = key_name(key)?;
    if key.is_modifier_key() {
        return None;
    }
    let mut names = Vec::new();
    let mac = cfg!(target_os = "macos");
    if modifiers.ctrl && (mac || !modifiers.command) {
        names.push(Modifier::Control);
    }
    if modifiers.alt {
        names.push(Modifier::Option);
    }
    if modifiers.shift {
        names.push(Modifier::Shift);
    }
    if modifiers.command {
        names.push(Modifier::Command);
    }
    Some(KeyChord::new(key, names))
}

/// Holding these keys repeats (v1's `Command.isRepeatable`): navigation, ratings, flags, labels.
/// A modal or file-affecting command fires exactly once per press.
pub(crate) fn repeatable(command: &str) -> bool {
    matches!(
        command,
        "photo.previous"
            | "photo.next"
            | "batch.previous"
            | "batch.next"
            | "rate.stars"
            | "rate.starsAndAdvance"
            | "flag.pick"
            | "keep.toggle"
            | "flag.reject"
            | "flag.clear"
            | "flag.toggle"
            | "label.set"
    )
}
