use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::Duration;

use notify::{Event, RecursiveMode, Watcher};

use crate::cli::output;
use crate::constants;

pub fn run() -> ExitCode {
    let Ok(root_dir) = output::current_project_dir() else {
        return ExitCode::FAILURE;
    };

    let mut out_dir_rel = match output::run_compile(&root_dir, true) {
        Ok(out) => PathBuf::from(out.project.config.out_dir_name()),
        Err(_) => PathBuf::from(constants::DEFAULT_OUT_DIR),
    };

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

    if let Err(err) = watcher.watch(&root_dir, RecursiveMode::Recursive) {
        eprintln!("error: failed to watch `{}`: {err}", root_dir.display());
        return ExitCode::FAILURE;
    }

    println!("rogrid: watching for changes...");

    let debounce = Duration::from_millis(constants::DEFAULT_WATCH_DEBOUNCE_MS);

    while let Ok(first) = rx.recv() {
        if !event_is_relevant(&first, &root_dir, &out_dir_rel) {
            continue;
        }

        // Drain burst events within the debounce window before rebuilding once.
        while let Ok(next) = rx.recv_timeout(debounce) {
            let _ = next;
        }

        if let Ok(out) = output::run_compile(&root_dir, true) {
            out_dir_rel = PathBuf::from(out.project.config.out_dir_name());
        }
    }

    ExitCode::SUCCESS
}

fn event_is_relevant(event: &notify::Result<Event>, root_dir: &Path, out_dir_rel: &Path) -> bool {
    let Ok(event) = event else {
        return false;
    };
    event
        .paths
        .iter()
        .any(|path| path_is_relevant(path, root_dir, out_dir_rel))
}

fn path_is_relevant(path: &Path, root_dir: &Path, out_dir_rel: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root_dir) else {
        return false;
    };

    if rel.starts_with(out_dir_rel) {
        return false;
    }

    for component in rel.components() {
        if let Component::Normal(name) = component
            && let Some(name_str) = name.to_str()
            && constants::DEFAULT_IGNORED_DIRS.contains(&name_str)
        {
            return false;
        }
    }

    let is_config = rel == Path::new(constants::CONFIG_FILE_NAME);
    let is_luau = rel
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext == constants::LUAU_EXTENSION);

    is_config || is_luau
}
