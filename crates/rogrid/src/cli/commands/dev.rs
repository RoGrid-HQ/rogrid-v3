use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{Event, EventKind, RecursiveMode, Watcher};

use crate::cli::output;
use crate::companion::state::{ActiveSync, SyncInfo};
use crate::companion::{CompanionServer, CompanionStartError};
use crate::config::{self, ConfigError};
use crate::constants;
use crate::{plugin, sync};

enum DevEvent {
    Fs(notify::Result<Event>),
    SyncExited(sync::Exit),
    Shutdown,
}

pub(crate) fn run(port: Option<u16>, no_companion: bool, options: sync::Options) -> ExitCode {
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

    if let Some(cfg) = &initial_config
        && let Err(err) = options.validate(cfg)
    {
        output::print_error(&err, None);
        return ExitCode::FAILURE;
    }

    // Canonicalize for reliable prefix comparison against OS watcher paths (e.g. macOS `/var`).
    let watch_root = fs::canonicalize(&root_dir).unwrap_or_else(|_| root_dir.clone());
    output::print_dev_header();

    let (tx, rx) = mpsc::channel::<DevEvent>();
    let shutdown_tx = tx.clone();
    if let Err(err) = ctrlc::set_handler(move || {
        let _ = shutdown_tx.send(DevEvent::Shutdown);
    }) {
        output::print_warning(&format!("failed to install shutdown handler: {err}"), None);
    }

    let sync_tx = tx.clone();
    let mut services = DevServices {
        sync: sync::Manager::new(move |exit| {
            let _ = sync_tx.send(DevEvent::SyncExited(exit));
        }),
        options,
        companion: None,
        occupied_port: None,
        requested_port: (!no_companion)
            .then_some(port.unwrap_or(constants::DEFAULT_COMPANION_PORT)),
    };
    if !no_companion {
        sync_outdated_plugins();
    }
    let mut out_dir_rel = services.compile(&root_dir, true);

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
            DevEvent::SyncExited(exit) => {
                services.on_exit(exit);
                continue;
            }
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
                Ok(DevEvent::SyncExited(exit)) => services.on_exit(exit),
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

        out_dir_rel = services.compile(&root_dir, false);
    }

    ExitCode::SUCCESS
}

struct DevServices {
    sync: sync::Manager,
    options: sync::Options,
    companion: Option<CompanionServer>,
    occupied_port: Option<u16>,
    requested_port: Option<u16>,
}

impl DevServices {
    fn compile(&mut self, root: &Path, initial: bool) -> PathBuf {
        let out = match output::run_dev_compile(root, initial) {
            Ok((out, _)) => out,
            Err(err) => {
                output::print_compile_error(&err);
                if let Some(server) = &self.companion {
                    use crate::compiler::CompileError;
                    let message = match &err {
                        CompileError::Io(_) | CompileError::Config(ConfigError::Io { .. }) => {
                            "Could not read or write project files. Check the rogrid dev terminal."
                        }
                        CompileError::Config(ConfigError::NotFound { .. }) => {
                            "Could not find rogrid.toml."
                        }
                        CompileError::Config(
                            ConfigError::Parse { message, .. }
                            | ConfigError::Validation { message },
                        ) => message,
                    };
                    server.state().update_compile_error(message);
                }
                return load_out_dir_rel(root);
            }
        };
        let config = &out.project.config;
        let reserved_port = self.update_companion(root, config);

        // Even a failed build can carry diagnostics for Companion. Only a successful
        // build has fresh project files that are safe to serve.
        if !out.diagnostics.has_errors() {
            let (changed, warnings) =
                self.sync
                    .reconcile(root, config, &self.options, reserved_port);
            for warning in warnings {
                output::print_warning(&warning.message, warning.hint.as_deref());
            }
            if changed {
                output::print_sync(&config.place_order, self.sync.active());
            }
        }
        if let Some(server) = &self.companion {
            server.state().update_from_compile(&out, self.active_sync());
        }
        config.out_dir_path()
    }

    /// Return the port sync must skip, including a failed bind to an occupied port.
    fn update_companion(&mut self, root: &Path, config: &config::ProjectConfig) -> Option<u16> {
        if let Some(server) = &mut self.companion {
            server.sync_lockfile(config);
        } else if let Some(port) = self.requested_port.take() {
            match CompanionServer::start(root, config, port) {
                Ok(server) => {
                    output::print_kv("companion", &format!("127.0.0.1:{}", server.port()));
                    self.companion = Some(server);
                }
                Err(err) => {
                    if let CompanionStartError::AddrInUse { port } = err {
                        self.occupied_port = Some(port);
                    }
                    output::print_warning(&err.to_string(), err.hint());
                }
            }
        }

        self.companion
            .as_ref()
            .map(CompanionServer::port)
            .or(self.occupied_port)
    }

    fn active_sync(&self) -> ActiveSync {
        self.sync
            .active()
            .map(|t| {
                (
                    t.place.clone(),
                    SyncInfo {
                        tool: t.tool,
                        port: t.port,
                    },
                )
            })
            .collect()
    }

    fn on_exit(&mut self, exit: sync::Exit) {
        let Some(target) = self.sync.exited(&exit) else {
            return;
        };
        if let Some(server) = &self.companion {
            server.state().update_sync(self.active_sync());
        }
        let place = target
            .place
            .map(|name| format!(" for `{name}`"))
            .unwrap_or_default();
        let status = match exit.status {
            Ok(status) => status.to_string(),
            Err(err) => err.to_string(),
        };
        let mut message = format!(
            "`{} serve`{place} on port {} exited unexpectedly ({status})",
            target.tool.as_str(),
            target.port
        );
        if !exit.output.is_empty() {
            message.push_str(&format!("\n  {}", exit.output.replace('\n', "\n  ")));
        }
        output::print_warning(&message, None);
    }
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
    let change = match event.kind {
        EventKind::Create(notify::event::CreateKind::Folder)
        | EventKind::Remove(notify::event::RemoveKind::Folder) => Change::Folder,
        EventKind::Create(notify::event::CreateKind::File)
        | EventKind::Remove(notify::event::RemoveKind::File) => Change::File,
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)) => {
            Change::Structural
        }
        _ => Change::File,
    };
    event
        .paths
        .iter()
        .any(|path| path_is_relevant(path, watch_root, out_dir_rel, change))
}

#[derive(Clone, Copy)]
enum Change {
    File,
    Folder,
    /// Some watcher backends cannot distinguish files and folders on rename.
    Structural,
}

fn path_is_relevant(path: &Path, watch_root: &Path, out_dir_rel: &Path, change: Change) -> bool {
    let Ok(rel) = path.strip_prefix(watch_root) else {
        return false;
    };

    if rel.starts_with(out_dir_rel) {
        return false;
    }

    if rel == Path::new(constants::CONFIG_FILE_NAME)
        || constants::PACKAGE_CONFIG_FILES
            .iter()
            .chain(constants::PACKAGE_LOCK_FILES)
            .any(|name| rel == Path::new(name))
    {
        return true;
    }

    let mut comps = rel.components();
    let Some(Component::Normal(root)) = comps.next() else {
        return false;
    };
    let root = root.to_string_lossy();
    let package = constants::PACKAGE_ROOT_DIRS.contains(&root.as_ref());
    if !package && !constants::SOURCE_ROOT_DIRS.contains(&root.as_ref()) {
        return false;
    }
    for component in comps {
        let name = component.as_os_str().to_string_lossy();
        if name.starts_with('.') && !(package && name == constants::PESDE_INDEX_DIR) {
            return false;
        }
    }

    let ext = rel.extension().and_then(|ext| ext.to_str());
    if package {
        let name = rel.file_name().unwrap_or_default().to_string_lossy();
        if name.ends_with(constants::ROJO_MODEL_SUFFIX) {
            return matches!(change, Change::Folder) || path.is_dir();
        }
        if ext.is_some_and(|ext| {
            constants::PACKAGE_DATA_EXTENSIONS.contains(&ext)
                || matches!(
                    ext,
                    constants::PACKAGE_TEXT_EXTENSION | constants::PACKAGE_LOCALIZATION_EXTENSION
                )
        }) {
            return true;
        }
    }
    let code = matches!(
        ext,
        Some(constants::LUAU_EXTENSION | constants::LUA_EXTENSION)
    );
    if code {
        return true;
    }
    match change {
        Change::File => false,
        Change::Folder => true,
        // A vanished package directory may have any dotted version suffix.
        Change::Structural => {
            path.is_dir() || (!path.is_file() && (package || rel.extension().is_none()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{RemoveKind, RenameMode};

    #[test]
    fn failed_companion_bind_keeps_the_port_reserved_across_builds() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let config = config::parse_str("[project]\nname='Game'").unwrap();
        let mut services = DevServices {
            sync: sync::Manager::new(|_| unreachable!()),
            options: sync::Options::default(),
            companion: None,
            occupied_port: None,
            requested_port: None,
        };
        let root = Path::new("root");
        assert_eq!(services.update_companion(root, &config), None);
        services.requested_port = Some(port);
        assert_eq!(services.update_companion(root, &config), Some(port));
        assert!(services.companion.is_none());
        assert!(services.requested_port.is_none());
        assert_eq!(services.update_companion(root, &config), Some(port));
    }

    #[test]
    fn watches_package_inputs_and_version_directories() {
        let root = Path::new("/tmp/project");
        let out = Path::new(".rogrid");
        for name in [
            "pesde.lock",
            "wally.lock",
            "Packages/_Index/a@1.0.0/default.project.json",
            "Packages/custom.project.json",
            "roblox_packages/.pesde/vide/src/init.meta.json",
            "roblox_server_packages/.pesde/a/Dep.lua",
            "Packages/Data.json",
            "ServerPackages/Settings.toml",
            "Packages/Text.txt",
            "Packages/Foo.jsonc",
            "Packages/Data.yaml",
            "Packages/Languages.csv",
        ] {
            assert!(
                path_is_relevant(&root.join(name), root, out, Change::File),
                "{name}"
            );
        }
        for name in [
            "Packages/.git/ignored.lua",
            "Packages/_Index/README.md",
            "roblox_packages/.pesde/file.tmp",
            "Packages/Scene.model.json",
        ] {
            assert!(
                !path_is_relevant(&root.join(name), root, out, Change::File),
                "{name}"
            );
        }
        assert!(!path_is_relevant(
            &root.join("Packages/Scene.model.json"),
            root,
            out,
            Change::Structural
        ));
        for dir in [
            "Packages/_Index/pkg@1.0.0",
            "Packages/Lib.v2",
            "roblox_packages/.pesde/author_lib@1.0.0-rc.alpha",
        ] {
            assert!(path_is_relevant(
                &root.join(dir),
                root,
                out,
                Change::Structural
            ));
        }
        let removed = Ok(Event {
            kind: EventKind::Remove(RemoveKind::Folder),
            paths: vec![root.join("Packages/Lib.v2")],
            attrs: Default::default(),
        });
        assert!(event_is_relevant(&removed, root, out));
    }

    #[test]
    fn ignores_normalized_out_dir_and_access_events() {
        let root = Path::new("/tmp/proj");
        let out_dir = Path::new("dist");

        assert!(!path_is_relevant(
            Path::new("/tmp/proj/dist/out/ServerScriptService/RoGrid/Shop.luau"),
            root,
            out_dir,
            Change::File
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/src/server/Shop.luau"),
            root,
            out_dir,
            Change::File
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/rogrid.toml"),
            root,
            out_dir,
            Change::File
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/.luaurc"),
            root,
            out_dir,
            Change::Structural
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/src/server/.luaurc"),
            root,
            out_dir,
            Change::Structural
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/wally.toml"),
            root,
            out_dir,
            Change::File
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/pesde.toml"),
            root,
            out_dir,
            Change::File
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/Packages/Roact/init.luau"),
            root,
            out_dir,
            Change::File
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/Packages/React.lua"),
            root,
            out_dir,
            Change::File
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/ServerPackages/ProfileService/init.luau"),
            root,
            out_dir,
            Change::File
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/roblox_packages/vide.luau"),
            root,
            out_dir,
            Change::File
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/Packages/_Index/jsdotlua_react@17.1.0/react/src/init.lua"),
            root,
            out_dir,
            Change::File
        ));
        assert!(path_is_relevant(
            Path::new("/tmp/proj/roblox_packages/.pesde/vide/init.luau"),
            root,
            out_dir,
            Change::File
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/.git/HEAD"),
            root,
            out_dir,
            Change::Structural
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/node_modules/pkg/index.luau"),
            root,
            out_dir,
            Change::File
        ));
        assert!(!path_is_relevant(
            Path::new("/tmp/proj/target/debug/rogrid"),
            root,
            out_dir,
            Change::Structural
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
