use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{Event, EventKind, RecursiveMode, Watcher};

use crate::cli::output;
use crate::companion::CompanionServer;
use crate::config::{self, ConfigError};
use crate::constants;
use crate::plugin;

enum DevEvent {
    Fs(notify::Result<Event>),
    Shutdown,
}

pub fn run(port: Option<u16>, no_companion: bool) -> ExitCode {
    let Ok(root_dir) = output::current_project_dir() else {
        return ExitCode::FAILURE;
    };

    // Fail fast if there is no `rogrid.toml` in the current directory.
    let initial_config = match config::load(&root_dir) {
        Ok(cfg) => Some(cfg),
        Err(err @ ConfigError::NotFound { .. }) => {
            output::print_error(&err.to_string(), err.hint());
            return ExitCode::FAILURE;
        }
        Err(_) => None,
    };

    // Canonicalize for reliable prefix comparison against OS watcher paths (e.g. macOS `/var`).
    let watch_root = fs::canonicalize(&root_dir).unwrap_or_else(|_| root_dir.clone());
    let mut out_dir_rel = initial_config
        .as_ref()
        .map(|cfg| cfg.out_dir_path())
        .unwrap_or_else(|| PathBuf::from(constants::DEFAULT_OUT_DIR));

    output::print_dev_header();

    let initial_compile = output::run_dev_compile(&root_dir, true);
    if let Ok((ref out, _)) = initial_compile {
        out_dir_rel = out.project.config.out_dir_path();
    } else if let Err(ref err) = initial_compile {
        output::print_compile_error(err);
    }

    let mut companion_bind_failed = false;
    let mut companion = if no_companion {
        None
    } else {
        sync_outdated_plugins();
        let started = start_companion_if_config_ready(&root_dir, port, &initial_compile);
        if initial_compile.is_ok() && started.is_none() {
            companion_bind_failed = true;
        }
        started
    };

    let (tx, rx) = mpsc::channel::<DevEvent>();
    let shutdown_tx = tx.clone();
    if let Err(err) = ctrlc::set_handler(move || {
        let _ = shutdown_tx.send(DevEvent::Shutdown);
    }) {
        output::print_warning(&format!("failed to install Ctrl+C handler: {err}"), None);
    }

    let fs_tx = tx;
    let mut watcher = match notify::recommended_watcher(move |res| {
        let _ = fs_tx.send(DevEvent::Fs(res));
    }) {
        Ok(watcher) => watcher,
        Err(err) => {
            output::print_error(&format!("failed to start file watcher: {err}"), None);
            return ExitCode::FAILURE;
        }
    };

    if let Err(err) = watcher.watch(&watch_root, RecursiveMode::Recursive) {
        output::print_error(
            &format!("failed to watch `{}`: {err}", watch_root.display()),
            None,
        );
        return ExitCode::FAILURE;
    }

    output::print_kv("watching", "for changes...");

    let debounce = Duration::from_millis(constants::DEFAULT_WATCH_DEBOUNCE_MS);

    while let Ok(first) = rx.recv() {
        match first {
            DevEvent::Shutdown => break,
            DevEvent::Fs(event) => {
                if !event_is_relevant(&event, &watch_root, &out_dir_rel) {
                    continue;
                }
            }
        }

        // Wait until no relevant events arrive for `debounce` (bounded by a single deadline).
        let mut shutdown_requested = false;
        let mut deadline = Instant::now() + debounce;
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(remaining) {
                Ok(DevEvent::Shutdown) => {
                    shutdown_requested = true;
                    break;
                }
                Ok(DevEvent::Fs(next)) => {
                    if event_is_relevant(&next, &watch_root, &out_dir_rel) {
                        deadline = Instant::now() + debounce;
                    }
                }
                Err(_) => break,
            }
        }
        if shutdown_requested {
            break;
        }

        out_dir_rel = load_out_dir_rel(&root_dir);
        match output::run_dev_compile(&root_dir, false) {
            Ok((out, _)) => {
                out_dir_rel = out.project.config.out_dir_path();
                if let Some(ref mut server) = companion {
                    server.sync_lockfile(&out.project.config);
                    server.state().update_from_compile(&out);
                } else if !no_companion && !companion_bind_failed {
                    companion = start_companion_with_config(
                        &root_dir,
                        port,
                        &out.project.config,
                        Some(&out),
                    );
                    if companion.is_none() {
                        companion_bind_failed = true;
                    }
                }
            }
            Err(err) => {
                output::print_compile_error(&err);
                if let Some(ref server) = companion {
                    server.state().update_compile_error(&err.to_string());
                }
            }
        }
    }

    drop(companion);
    ExitCode::SUCCESS
}

fn sync_outdated_plugins() {
    for outcome in plugin::sync_installed_if_outdated() {
        match outcome {
            Ok(path) => output::print_kv("plugin", &format!("updated {}", path.display())),
            Err(err) => output::print_warning(
                &format!("failed to auto-update Studio plugin: {}", err.message),
                err.hint.as_deref(),
            ),
        }
    }
}

fn start_companion_if_config_ready(
    root_dir: &Path,
    port: Option<u16>,
    initial_compile: &Result<(crate::compiler::CompileOutput, u128), crate::compiler::CompileError>,
) -> Option<CompanionServer> {
    let Ok((out, _)) = initial_compile else {
        // Error was already reported above; wait until `rogrid.toml` is fixed on save.
        return None;
    };
    start_companion_with_config(root_dir, port, &out.project.config, Some(out))
}

fn start_companion_with_config(
    root_dir: &Path,
    port: Option<u16>,
    cfg: &config::ProjectConfig,
    compile_out: Option<&crate::compiler::CompileOutput>,
) -> Option<CompanionServer> {
    let requested_port = port.unwrap_or(constants::DEFAULT_COMPANION_PORT);
    match CompanionServer::start(root_dir, cfg, requested_port) {
        Ok(server) => {
            if let Some(out) = compile_out {
                server.state().update_from_compile(out);
            }
            output::print_kv("companion", &format!("127.0.0.1:{}", server.port()));
            Some(server)
        }
        Err(err) => {
            output::print_warning(&err.to_string(), err.hint());
            None
        }
    }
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

    if rel == Path::new(constants::CONFIG_FILE_NAME)
        || constants::PACKAGE_CONFIG_FILES
            .iter()
            .any(|cfg| rel == Path::new(cfg))
    {
        return true;
    }

    let mut comps = rel.components();
    let Some(Component::Normal(top_level)) = comps.next() else {
        return false;
    };
    let Some(top_str) = top_level.to_str() else {
        return false;
    };

    if constants::PACKAGE_ROOT_DIRS.contains(&top_str) {
        // Skip internal package manager folders (`_Index`, `.pesde`, etc.).
        for comp in comps {
            if let Component::Normal(name) = comp
                && let Some(s) = name.to_str()
                && (s.starts_with('_') || s.starts_with('.'))
            {
                return false;
            }
        }
        let is_lua_or_luau = rel
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext == constants::LUAU_EXTENSION || ext == constants::LUA_EXTENSION);
        return is_lua_or_luau || (is_structural && (path.is_dir() || rel.extension().is_none()));
    }

    if !constants::SOURCE_ROOT_DIRS.contains(&top_str) {
        return false;
    }

    let is_luau_or_lua = rel
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext == constants::LUAU_EXTENSION || ext == constants::LUA_EXTENSION);

    if is_luau_or_lua {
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
        assert!(path_is_relevant(
            Path::new("/tmp/proj/wally.toml"),
            root,
            out_dir,
            false
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/pesde.toml"),
            root,
            out_dir,
            false
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/Packages/Roact/init.luau"),
            root,
            out_dir,
            false
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/Packages/React.lua"),
            root,
            out_dir,
            false
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/ServerPackages/ProfileService/init.luau"),
            root,
            out_dir,
            false
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/roblox_packages/vide.luau"),
            root,
            out_dir,
            false
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/Packages/_Index/jsdotlua_react@17.1.0/react/src/init.lua"),
            root,
            out_dir,
            false
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/roblox_packages/.pesde/vide/init.luau"),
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
