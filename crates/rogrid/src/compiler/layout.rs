use std::path::{Component, Path, PathBuf};

use crate::compiler::ir::{ModuleIr, Realm, Scope};
use crate::constants;

pub fn is_init_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == constants::LUAU_INIT_FILE)
}

/// Converts `a/b/Foo.luau` -> `a/b/Foo`, `a/b/Foo.v2.luau` -> `a/b/Foo.v2`, and `a/b/init.luau` -> `a/b`.
pub fn logical_key(path: &Path) -> PathBuf {
    if is_init_file(path) {
        return path.parent().unwrap_or(Path::new("")).to_path_buf();
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str())
        && let Some(stem) = name.strip_suffix(constants::LUAU_DOT_EXTENSION)
    {
        return match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.join(stem),
            _ => PathBuf::from(stem),
        };
    }
    path.with_extension("")
}

/// Computes the Roblox instance path represented by a Rojo `.luau` file
/// (e.g. `_Boot.server.luau` and `_Boot.luau` both map to `_Boot`; `Shop.v2.luau` maps to `Shop.v2`).
pub fn roblox_instance_key(path: &Path) -> PathBuf {
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return path.to_path_buf();
    };
    let stem = file_name
        .strip_suffix(".server.luau")
        .or_else(|| file_name.strip_suffix(".client.luau"))
        .or_else(|| file_name.strip_suffix(".plugin.luau"))
        .or_else(|| file_name.strip_suffix(constants::LUAU_DOT_EXTENSION));

    let Some(stem) = stem else {
        return path.to_path_buf();
    };
    let parent = path.parent().unwrap_or(Path::new(""));
    if stem == "init" {
        return parent.to_path_buf();
    }
    if parent.as_os_str().is_empty() {
        PathBuf::from(stem)
    } else {
        parent.join(stem)
    }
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
/// Appends `.luau` without `Path::with_extension` so dotted stems (`Shop.v2`) are never stripped.
pub fn generated_module_file_path(rel_path: &Path, all_paths: &[&Path]) -> PathBuf {
    let has_child = all_paths
        .iter()
        .any(|other| *other != rel_path && other.starts_with(rel_path));
    if has_child {
        rel_path.join(constants::LUAU_INIT_FILE)
    } else {
        let mut os = rel_path.as_os_str().to_os_string();
        os.push(constants::LUAU_DOT_EXTENSION);
        PathBuf::from(os)
    }
}

pub fn generated_module_path(out: &Path, realm: Realm, name: &str) -> PathBuf {
    realm_rogrid_dir(out, realm).join(format!("{name}{}", constants::LUAU_DOT_EXTENSION))
}
pub fn instance_segments(module: &ModuleIr, multi: bool) -> Vec<String> {
    path_segments(&logical_key(&service_subpath(module, multi)))
}
