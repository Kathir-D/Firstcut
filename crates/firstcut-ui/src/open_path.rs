//! File → Open Path…: a typed or pasted path, for a folder the system panel is slow to reach. The
//! folders that match what is typed so far are listed below the field.

use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::mpsc;

use egui::text::{CCursor, CCursorRange};
use egui::vec2;

use crate::cull::list_row;
use crate::theme::{self, Emphasis};

const SUGGESTIONS: usize = 4;
const SUGGESTION_ROW: f32 = 28.0;

#[derive(Default)]
pub(crate) struct OpenPath {
    pub(crate) visible: bool,
    /// Typing must work without a click. The focus is asked for once, so a click elsewhere stands.
    focused: bool,
    text: String,
    problem: Option<&'static str>,
    /// The text the suggestions are for, and the folders found.
    asked: String,
    found: Vec<PathBuf>,
    /// The folder is read on its own thread: a card or a network disk can take seconds.
    search: Option<mpsc::Receiver<Vec<PathBuf>>>,
}

impl OpenPath {
    /// Shows the dialog. Returns the folder the user asked to open.
    pub(crate) fn show(&mut self, ctx: &egui::Context) -> Option<PathBuf> {
        if !self.visible {
            self.focused = false;
            self.problem = None;
            return None;
        }
        self.search(ctx);
        let mut chosen = None;
        let (submit, cancel) = theme::dialog(ctx, "open-path", 460.0, "Open path", |ui| {
            let edit = theme::text_field(ui, "Folder path", &mut self.text, "/Volumes/Card/DCIM/100CANON", f32::INFINITY);
            if !self.focused {
                edit.request_focus();
                self.focused = true;
            }
            if edit.changed() {
                self.problem = None;
            }
            let entered = edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            // The list keeps its height, so the dialog does not jump while the user types.
            ui.allocate_ui(vec2(ui.available_width(), SUGGESTION_ROW * SUGGESTIONS as f32), |list| {
                list.set_min_height(SUGGESTION_ROW * SUGGESTIONS as f32);
                list.spacing_mut().item_spacing.y = 0.0;
                if let Some(problem) = self.problem {
                    list.label(theme::note(problem, theme::RED));
                    list.add_space(4.0);
                }
                // The message takes the place of one row.
                for folder in self.found.iter().take(SUGGESTIONS - usize::from(self.problem.is_some())) {
                    let name = folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                    if list_row(list, SUGGESTION_ROW, &name, None, "").clicked() {
                        chosen = Some(folder.clone());
                    }
                }
            });
            if let Some(folder) = &chosen {
                self.text = format!("{}{MAIN_SEPARATOR}", folder.display());
                let mut state = egui::text_edit::TextEditState::load(ctx, edit.id).unwrap_or_default();
                state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(self.text.chars().count()))));
                state.store(ctx, edit.id);
                edit.request_focus();
            }
            theme::dialog_buttons(ui, |row| {
                let open = theme::button(row, "Open", Emphasis::Default, !self.text.trim().is_empty() && self.problem.is_none()).clicked();
                let cancel = theme::button(row, "Cancel", Emphasis::Plain, true).clicked();
                (open || entered || theme::return_pressed(ctx), cancel)
            })
        });
        if submit && !self.text.trim().is_empty() {
            let folder = expand_home(self.text.trim(), std::env::home_dir().as_deref());
            if folder.is_dir() {
                self.visible = false;
                return Some(folder);
            }
            self.problem = Some(if folder.exists() { "This is a file. Give the folder it is in." } else { "There is no folder at this path." });
            // Return took the focus out of the field; the user will want to correct the path.
            self.focused = false;
        } else if cancel {
            self.visible = false;
        }
        None
    }

    fn search(&mut self, ctx: &egui::Context) {
        if let Some(receiver) = &self.search {
            match receiver.try_recv() {
                Ok(found) => {
                    self.found = found;
                    self.search = None;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.search = None,
            }
        }
        if self.asked == self.text {
            return;
        }
        self.asked.clone_from(&self.text);
        let typed = expand_home(self.text.trim(), std::env::home_dir().as_deref());
        let whole = self.text.trim().ends_with(['/', MAIN_SEPARATOR]) || self.text.trim() == "~";
        let (sender, receiver) = mpsc::channel();
        let wake = ctx.clone();
        let started = std::thread::Builder::new().name("firstcut-paths".to_string()).spawn(move || {
            let _ = sender.send(suggestions(&typed, whole));
            wake.request_repaint();
        });
        self.search = started.is_ok().then_some(receiver);
    }
}

/// `~` and `~/…` as the shell reads them.
fn expand_home(text: &str, home: Option<&Path>) -> PathBuf {
    match (text.strip_prefix('~'), home) {
        (Some(""), Some(home)) => home.to_path_buf(),
        (Some(rest), Some(home)) if rest.starts_with(['/', MAIN_SEPARATOR]) => home.join(rest.trim_start_matches(['/', MAIN_SEPARATOR])),
        _ => PathBuf::from(text),
    }
}

/// The folders whose path starts with `typed`, by name. `whole` is a finished folder name: its
/// contents are listed.
fn suggestions(typed: &Path, whole: bool) -> Vec<PathBuf> {
    let (folder, start) = if whole {
        (typed, String::new())
    } else {
        let Some(parent) = typed.parent().filter(|parent| !parent.as_os_str().is_empty()) else { return Vec::new() };
        (parent, typed.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default())
    };
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut found: Vec<(String, PathBuf)> = entries
        .flatten()
        .map(|entry| (entry.file_name().to_string_lossy().to_lowercase(), entry.path()))
        .filter(|(name, _)| name.starts_with(&start) && (start.starts_with('.') || !name.starts_with('.')))
        .filter(|(_, path)| path.is_dir())
        .collect();
    found.sort();
    found.into_iter().map(|(_, path)| path).filter(|path| path != typed).take(SUGGESTIONS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tilde_is_the_home_folder_only_at_the_start() {
        let home = Path::new("/Users/pat");
        assert_eq!(expand_home("~", Some(home)), home);
        assert_eq!(expand_home("~/Pictures/Game", Some(home)), Path::new("/Users/pat/Pictures/Game"));
        assert_eq!(expand_home("~pat/Game", Some(home)), Path::new("~pat/Game"));
        assert_eq!(expand_home("/Volumes/~/Game", Some(home)), Path::new("/Volumes/~/Game"));
        assert_eq!(expand_home("~/Game", None), Path::new("~/Game"));
    }

    #[test]
    fn suggestions_are_the_folders_that_match_what_is_typed() {
        let root = std::env::temp_dir().join(format!("firstcut-paths-{}", std::process::id()));
        for name in ["Game1JENKS", "Game2NC", "Other", ".hidden"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        std::fs::write(root.join("Game.txt"), "a file").unwrap();
        assert_eq!(suggestions(&root.join("gam"), false), [root.join("Game1JENKS"), root.join("Game2NC")]);
        assert_eq!(suggestions(&root, true).len(), 3, "a hidden folder is not offered");
        assert!(suggestions(&root.join("Game2NC"), false).is_empty(), "the folder that is typed in full is not a suggestion");
        assert!(suggestions(&root.join("nowhere/x"), false).is_empty());
        assert!(suggestions(Path::new("Game"), false).is_empty(), "a bare name has no folder to look in");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
