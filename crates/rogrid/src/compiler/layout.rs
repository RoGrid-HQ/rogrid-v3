use std::path::{Component, Path, PathBuf};

use crate::compiler::ir::{ModuleIr, Scope};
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
