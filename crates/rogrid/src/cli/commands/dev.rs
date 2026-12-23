use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{Event, EventKind, RecursiveMode, Watcher};

use crate::cli::output;
use crate::config;
use crate::constants;

pub fn run() -> ExitCode {
    let Ok(root_dir) = output::current_project_dir() else {
        return ExitCode::FAILURE;
    };

    // Canonicalize for reliable prefix comparison against OS watcher paths (e.g. macOS `/var`).
    let watch_root = fs::canonicalize(&root_dir).unwrap_or_else(|_| root_dir.clone());
    let mut out_dir_rel = load_out_dir_rel(&root_dir);

    if let Ok(out) = output::run_compile(&root_dir, true) {
        out_dir_rel = out.project.config.out_dir_path();
    }

    let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
    let mut watcher = match notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    }) {
        Ok(watcher) => watcher,
        Err(err) => {
            eprintln!("error: failed to start file watcher: {err}");
            return ExitCode::FAILURE;
        }
    };

    if let Err(err) = watcher.watch(&watch_root, RecursiveMode::Recursive) {
        eprintln!("error: failed to watch `{}`: {err}", watch_root.display());
        return ExitCode::FAILURE;
    }

    println!("rogrid: watching for changes...");

    let debounce = Duration::from_millis(constants::DEFAULT_WATCH_DEBOUNCE_MS);

    while let Ok(first) = rx.recv() {
        if !event_is_relevant(&first, &watch_root, &out_dir_rel) {
            continue;
        }

        // Wait until no relevant events arrive for `debounce` (bounded by a single deadline).
        let mut deadline = Instant::now() + debounce;
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(remaining) {
                Ok(next) => {
                    if event_is_relevant(&next, &watch_root, &out_dir_rel) {
                        deadline = Instant::now() + debounce;
                    }
                }
                Err(_) => break,
            }
        }

        out_dir_rel = load_out_dir_rel(&root_dir);
        if let Ok(out) = output::run_compile(&root_dir, true) {
            out_dir_rel = out.project.config.out_dir_path();
        }
    }

    ExitCode::SUCCESS
}

fn load_out_dir_rel(root_dir: &Path) -> PathBuf {
    config::load(root_dir)
        .map(|cfg| cfg.out_dir_path())
        .unwrap_or_else(|_| PathBuf::from(constants::DEFAULT_OUT_DIR))
}

fn event_is_relevant(event: &notify::Result<Event>, watch_root: &Path, out_dir_rel: &Path) -> bool {
    let Ok(event) = event else {
        return false;
    };
    if matches!(event.kind, EventKind::Access(_)) {
        return false;
    }
    let is_structural = matches!(
        event.kind,
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
    );
    event
        .paths
        .iter()
        .any(|path| path_is_relevant(path, watch_root, out_dir_rel, is_structural))
}

fn path_is_relevant(
    path: &Path,
    watch_root: &Path,
    out_dir_rel: &Path,
    is_structural: bool,
) -> bool {
    let Ok(rel) = path.strip_prefix(watch_root) else {
        return false;
    };

    if rel.starts_with(out_dir_rel) {
        return false;
    }

    for component in rel.components() {
        if let Component::Normal(name) = component
            && let Some(name_str) = name.to_str()
            && name_str.starts_with('.')
        {
            return false;
        }
    }

    if rel == Path::new(constants::CONFIG_FILE_NAME) {
        return true;
    }

    let Some(Component::Normal(top_level)) = rel.components().next() else {
        return false;
    };
    let Some(top_str) = top_level.to_str() else {
        return false;
    };
    if !constants::SOURCE_ROOT_DIRS.contains(&top_str) {
        return false;
    }

    let is_luau = rel
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext == constants::LUAU_EXTENSION);

    if is_luau {
        return true;
    }

    if is_structural && (path.is_dir() || rel.extension().is_none()) {
        return true;
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{RemoveKind, RenameMode};

    #[test]
    fn ignores_normalized_out_dir_and_access_events() {
        let root = Path::new("/tmp/proj");
        let out_dir = Path::new("dist");

        assert!(!path_is_relevant(
            Path::new("/tmp/proj/dist/out/ServerScriptService/RoGrid/Shop.luau"),
            root,
            out_dir,
            false
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/src/server/Shop.luau"),
            root,
            out_dir,
            false
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/rogrid.toml"),
            root,
            out_dir,
            false
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/.luaurc"),
            root,
            out_dir,
            true
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/src/server/.luaurc"),
            root,
            out_dir,
            true
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/Packages/Roact/init.luau"),
            root,
            out_dir,
            false
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/ServerPackages/ProfileService/init.luau"),
            root,
            out_dir,
            false
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/.git/HEAD"),
            root,
            out_dir,
            true
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/node_modules/pkg/index.luau"),
            root,
            out_dir,
            false
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/target/debug/rogrid"),
            root,
            out_dir,
            true
        ));

        let access_event = Ok(Event {
            kind: EventKind::Access(notify::event::AccessKind::Read),
            paths: vec![PathBuf::from("/tmp/proj/src/server/Shop.luau")],
            attrs: Default::default(),
        });
        assert!(!event_is_relevant(&access_event, root, out_dir));

        let dir_remove = Ok(Event {
            kind: EventKind::Remove(RemoveKind::Folder),
            paths: vec![PathBuf::from("/tmp/proj/places/lobby")],
            attrs: Default::default(),
        });
        assert!(event_is_relevant(&dir_remove, root, out_dir));

        let dir_rename = Ok(Event {
            kind: EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
            paths: vec![PathBuf::from("/tmp/proj/src/server/combat")],
            attrs: Default::default(),
        });
        assert!(event_is_relevant(&dir_rename, root, out_dir));

        let non_luau_delete = Ok(Event {
            kind: EventKind::Remove(RemoveKind::File),
            paths: vec![PathBuf::from("/tmp/proj/README.md")],
            attrs: Default::default(),
        });
        assert!(!event_is_relevant(&non_luau_delete, root, out_dir));
    }
}
