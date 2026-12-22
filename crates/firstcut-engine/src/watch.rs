//! Live folder watching (docs/v2-plan.md §4.2, §4.4): `notify` tells the engine when a file
//! lands in or leaves the open shoot, and the app reconciles with [`crate::model::Model::rescan_folder`].
//!
//! The receiver carries a single "something changed" token, not the events themselves. Reconcile
//! is a full scan by identity, so batching events is both cheaper and more correct than trying to
//! apply a create/remove/rename stream (FSEvents coalesces and reorders them anyway). A bounded
//! channel means a burst of writes cannot grow a queue nobody is draining — one pending token is
//! all the next frame needs.

use std::path::Path;
use std::sync::mpsc;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

/// Keeps the platform watcher alive for as long as the app holds it. Dropping it stops watching.
pub struct FolderWatcher {
    _watcher: RecommendedWatcher,
}

/// Watches `folder` recursively and reports "the file set may have changed".
pub fn watch(folder: &Path) -> Result<(FolderWatcher, mpsc::Receiver<()>), String> {
    let (sender, receiver) = mpsc::sync_channel::<()>(1);
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        // Errors are reported as a change too: a folder that became unreadable should reconcile
        // into "the photos are gone", not silently keep showing them.
        if result.as_ref().is_ok_and(|event| !matters(event)) {
            return;
        }
        let _ = sender.try_send(());
    })
    .map_err(|err| format!("starting the folder watcher: {err}"))?;
    watcher.watch(folder, RecursiveMode::Recursive).map_err(|err| format!("watching {}: {err}", folder.display()))?;
    Ok((FolderWatcher { _watcher: watcher }, receiver))
}

/// Whether an event can change the set of photographs. Firstcut's own writes (a sidecar after
/// every rating, a kept list, a temporary file) cannot, and reporting them made every rating
/// start a full rescan of the folder on the window thread (v1 watched photo files only). A path
/// with no extension may be a folder that came or went with photos inside, so it counts.
pub fn matters(event: &notify::Event) -> bool {
    if matches!(event.kind, notify::EventKind::Access(_)) {
        return false;
    }
    if event.need_rescan() || event.paths.is_empty() {
        return true;
    }
    event.paths.iter().any(|path| {
        let hidden = path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'));
        !hidden && (path.extension().is_none() || firstcut_meta::meta::is_photo_path(path))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: notify::EventKind, path: &str) -> notify::Event {
        notify::Event::new(kind).add_path(std::path::PathBuf::from(path))
    }

    #[test]
    fn our_own_sidecar_and_list_writes_are_not_a_change_to_the_shoot() {
        let modify = notify::EventKind::Modify(notify::event::ModifyKind::Any);
        assert!(!matters(&event(modify, "/shoot/IMG_0001.xmp")), "a rating's sidecar");
        assert!(!matters(&event(modify, "/shoot/IMG_0001.xmp.tmp")), "the sidecar's temporary file");
        assert!(!matters(&event(modify, "/shoot/kept.txt")), "a kept list");
        assert!(!matters(&event(modify, "/shoot/.DS_Store")), "Finder's own file");
        assert!(!matters(&event(notify::EventKind::Access(notify::event::AccessKind::Any), "/shoot/IMG_0001.CR3")), "a read");
    }

    #[test]
    fn photos_and_folders_coming_and_going_are_a_change() {
        let create = notify::EventKind::Create(notify::event::CreateKind::Any);
        let remove = notify::EventKind::Remove(notify::event::RemoveKind::Any);
        assert!(matters(&event(create, "/shoot/IMG_0002.CR3")));
        assert!(matters(&event(remove, "/shoot/IMG_0003.jpg")));
        assert!(matters(&event(remove, "/shoot/_Not kept")), "a folder may have held photos");
        assert!(matters(&notify::Event::new(create)), "an event without a path is not dropped");
    }
    use std::time::{Duration, Instant};

    #[test]
    fn a_file_landing_in_the_folder_reports_a_change() {
        let dir = tempfile::tempdir().unwrap();
        let (_watcher, events) = watch(dir.path()).expect("the platform watcher starts");
        // Let FSEvents/inotify register the watch before writing (macOS coalesces early events).
        std::thread::sleep(Duration::from_millis(150));
        std::fs::write(dir.path().join("IMG_0001.CR3"), b"not a raw, just a change").unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = false;
        while Instant::now() < deadline {
            match events.recv_timeout(Duration::from_millis(100)) {
                Ok(()) => {
                    seen = true;
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        assert!(seen, "a write inside the watched folder must wake the reconcile");
    }
}
