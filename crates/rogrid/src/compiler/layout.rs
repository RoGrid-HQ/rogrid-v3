use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use crate::compiler::ir::{ModuleIr, ProjectIr, Realm, Scope};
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

/// Describes one directory where `@rogrid/<pillar>.luau` editor stubs should be emitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoGridStubTarget {
    pub scope: Scope,
    pub realm: Option<Realm>,
    pub dir: PathBuf,
}

/// Computes the canonical `@rogrid` stub directory for a `(scope, realm)` pair.
pub fn rogrid_realm_stub_dir(out_dir: &Path, scope: &Scope, realm: Realm) -> PathBuf {
    let stubs_root = out_dir.join(constants::STUBS_DIR_NAME);
    match scope {
        Scope::Place(place) => stubs_root
            .join(constants::PLACES_DIR_NAME)
            .join(place)
            .join(realm.dir_name())
            .join(constants::ALIAS_ROGRID),
        Scope::Group(group) => stubs_root
            .join(constants::GROUPS_DIR_NAME)
            .join(group)
            .join(realm.dir_name())
            .join(constants::ALIAS_ROGRID),
        Scope::Root => stubs_root
            .join(realm.dir_name())
            .join(constants::ALIAS_ROGRID),
    }
}

/// Returns every `@rogrid` stub directory active in `project`: the default root stub
/// directory plus any per-(scope, realm) `@rogrid` directories registered in `realm_luaurc_aliases`.
pub fn rogrid_stub_targets(project: &ProjectIr) -> Vec<RoGridStubTarget> {
    let mut targets = Vec::new();
    let mut seen_dirs = BTreeSet::new();

    let default_dir = project
        .config
        .out_dir_path()
        .join(constants::STUBS_DIR_NAME)
        .join(constants::ALIAS_ROGRID);
    seen_dirs.insert(default_dir.clone());
    targets.push(RoGridStubTarget {
        scope: Scope::Root,
        realm: None,
        dir: default_dir,
    });

    for ((scope, realm, alias), dir) in &project.realm_luaurc_aliases {
        if alias != constants::ALIAS_ROGRID {
            continue;
        }
        if seen_dirs.insert(dir.clone()) {
            targets.push(RoGridStubTarget {
                scope: scope.clone(),
                realm: Some(*realm),
                dir: dir.clone(),
            });
        }
    }

    targets
}
