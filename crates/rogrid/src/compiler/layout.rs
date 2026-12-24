use std::path::{Component, Path, PathBuf};

use crate::compiler::ir::{ModuleIr, Realm, Scope};
use crate::constants;

pub fn is_init_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == constants::LUAU_INIT_FILE)
}

/// Converts `a/b/Foo.luau` -> `a/b/Foo` and `a/b/init.luau` -> `a/b`.
pub fn logical_key(path: &Path) -> PathBuf {
    if is_init_file(path) {
        return path.parent().unwrap_or(Path::new("")).to_path_buf();
    }
    path.with_extension("")
}

/// Returns a module's path inside `<Service>/RoGrid/`.
pub fn service_subpath(module: &ModuleIr, is_multi_place: bool) -> PathBuf {
    if !is_multi_place {
        return module.module_path.clone();
    }

    match &module.scope {
        Scope::Root => PathBuf::from(constants::MULTI_PLACE_CORE_FOLDER).join(&module.module_path),
        Scope::Group(group) => PathBuf::from(constants::GROUPS_DIR_NAME)
            .join(group)
            .join(&module.module_path),
        Scope::Place(place) => PathBuf::from(place).join(&module.module_path),
    }
}

pub fn path_segments(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

/// Formats a path with `/` separators regardless of host OS for deterministic diagnostics.
pub fn display_forward_slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Returns the compiled Roblox service output directory for a realm: `<out_dir>/<Service>/RoGrid`.
pub fn realm_rogrid_dir(out_dir: &Path, realm: Realm) -> PathBuf {
    let service = match realm {
        Realm::Server => PathBuf::from(constants::SERVICE_SERVER_SCRIPT_SERVICE),
        Realm::Shared => PathBuf::from(constants::SERVICE_REPLICATED_STORAGE),
        Realm::Client => PathBuf::from(constants::SERVICE_STARTER_PLAYER)
            .join(constants::SERVICE_STARTER_PLAYER_SCRIPTS),
        Realm::Preload => PathBuf::from(constants::SERVICE_REPLICATED_FIRST),
    };
    out_dir.join(service).join(constants::ROGRID_SERVICE_FOLDER)
}

/// Resolves whether a generated proxy or stub module path should be emitted as
/// `<rel>/init.luau` (when another generated module sits underneath it) or `<rel>.luau`.
pub fn generated_module_file_path(rel_path: &Path, all_paths: &[&Path]) -> PathBuf {
    let has_child = all_paths
        .iter()
        .any(|other| *other != rel_path && other.starts_with(rel_path));
    if has_child {
        rel_path.join(constants::LUAU_INIT_FILE)
    } else {
        rel_path.with_extension(constants::LUAU_EXTENSION)
    }
}
