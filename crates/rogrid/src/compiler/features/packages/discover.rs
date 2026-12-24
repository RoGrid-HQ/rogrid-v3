use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::compiler::features::packages::ir::{PackageDiagnostic, PackagesIr};
use crate::compiler::ir::{ProjectIr, Realm, Scope, VirtualModule};
use crate::compiler::luau;
use crate::constants;

/// Detects Wally and Pesde package directories, registers `.luaurc` aliases and
/// virtual modules for every importable package entry, and records any layout conflicts.
pub fn init(project: &mut ProjectIr) {
    // Always claim `@pkg` and `@server-pkg` prefixes so missing packages report
    // `import/not-found` even before `wally install` / `pesde install` has run.
    project
        .virtual_alias_prefixes
        .insert(constants::ALIAS_PKG.to_string());
    project
        .virtual_alias_prefixes
        .insert(constants::ALIAS_SERVER_PKG.to_string());

    let mut ir = PackagesIr::default();

    ir.shared_dir = detect_package_dir(
        &project.root_dir,
        constants::WALLY_SHARED_DIR,
        constants::PESDE_SHARED_DIR,
        "shared",
        &mut ir.init_diagnostics,
    );
    ir.server_dir = detect_package_dir(
        &project.root_dir,
        constants::WALLY_SERVER_DIR,
        constants::PESDE_SERVER_DIR,
        "server",
        &mut ir.init_diagnostics,
    );

    if let Some(shared_dir) = &ir.shared_dir {
        project
            .luaurc_aliases
            .insert(constants::ALIAS_PKG.to_string(), shared_dir.clone());
        register_package_root(
            project,
            shared_dir,
            constants::ALIAS_PKG,
            constants::SERVICE_REPLICATED_STORAGE,
            vec![Realm::Server, Realm::Client, Realm::Shared],
        );
    }

    if let Some(server_dir) = &ir.server_dir {
        project
            .luaurc_aliases
            .insert(constants::ALIAS_SERVER_PKG.to_string(), server_dir.clone());
        register_package_root(
            project,
            server_dir,
            constants::ALIAS_SERVER_PKG,
            constants::SERVICE_SERVER_SCRIPT_SERVICE,
            vec![Realm::Server],
        );
    }

    project.features.insert(ir);
}

fn detect_package_dir(
    root_dir: &Path,
    wally_name: &str,
    pesde_name: &str,
    kind_label: &str,
    diagnostics: &mut Vec<PackageDiagnostic>,
) -> Option<PathBuf> {
    let has_wally = root_dir.join(wally_name).is_dir();
    let has_pesde = root_dir.join(pesde_name).is_dir();

    if has_wally && has_pesde {
        diagnostics.push(PackageDiagnostic {
            code: constants::DIAG_PKG_CONFLICTING_DIRS,
            message: format!(
                "both Wally `{wally_name}/` and Pesde `{pesde_name}/` {kind_label} package directories exist; keep only one package manager per project"
            ),
            file: None,
        });
        return None;
    }

    if has_wally {
        Some(PathBuf::from(wally_name))
    } else if has_pesde {
        Some(PathBuf::from(pesde_name))
    } else {
        None
    }
}

fn register_package_root(
    project: &mut ProjectIr,
    rel_dir: &Path,
    alias: &str,
    service: &str,
    allowed_realms: Vec<Realm>,
) {
    let abs_dir = project.root_dir.join(rel_dir);
    let mut entries = Vec::new();
    collect_importable_entries(&abs_dir, &mut Vec::new(), &mut entries);

    for segments in entries {
        let specifier = format!("@{alias}/{}", segments.join("/"));
        let mut instance_segments = Vec::with_capacity(segments.len() + 1);
        instance_segments.push(constants::PACKAGES_MOUNT_FOLDER.to_string());
        instance_segments.extend(segments);

        let expr = luau::service_path_expr(service, &instance_segments);
        project.virtual_modules.insert(
            specifier.clone(),
            VirtualModule {
                specifier,
                scope: Scope::Root,
                allowed_realms: allowed_realms.clone(),
                roblox_require: format!("require({expr})"),
                roblox_require_by_realm: BTreeMap::new(),
            },
        );
    }
}

/// Recursively indexes importable `.luau` / `.lua` modules under a Wally or Pesde
/// package root while skipping internal index folders (`_Index`, `.pesde`, etc.).
fn collect_importable_entries(dir: &Path, prefix: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    let mut entries: Vec<_> = read_dir.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('_') || name.starts_with('.') {
            continue;
        }

        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }

        let path = entry.path();
        if file_type.is_dir() {
            prefix.push(name);
            if path.join(constants::LUAU_INIT_FILE).is_file()
                || path.join(constants::LUA_INIT_FILE).is_file()
            {
                out.push(prefix.clone());
            }
            collect_importable_entries(&path, prefix, out);
            prefix.pop();
        } else if file_type.is_file() {
            if name == constants::LUAU_INIT_FILE || name == constants::LUA_INIT_FILE {
                continue;
            }
            if constants::FORBIDDEN_SCRIPT_SUFFIXES
                .iter()
                .any(|suffix| name.ends_with(suffix))
            {
                continue;
            }
            if let Some(stem) = strip_module_extension(&name) {
                let mut full = prefix.clone();
                full.push(stem.to_string());
                out.push(full);
            }
        }
    }
}

fn strip_module_extension(file_name: &str) -> Option<&str> {
    if let Some(stem) = file_name.strip_suffix(constants::LUAU_DOT_EXTENSION) {
        return (!stem.is_empty()).then_some(stem);
    }
    if let Some(stem) = file_name.strip_suffix(&format!(".{}", constants::LUA_EXTENSION)) {
        return (!stem.is_empty()).then_some(stem);
    }
    None
}

/// Validates optional `[place]` mount paths in `wally.toml` and `pesde.toml` so
/// third-party cross-package links match RoGrid's `ReplicatedStorage.Packages` and
/// `ServerScriptService.Packages` mount locations.
pub fn validate_package_manager_configs(
    root_dir: &Path,
    has_shared: bool,
    has_server: bool,
) -> Vec<PackageDiagnostic> {
    let mut errors = Vec::new();

    if has_shared || has_server {
        validate_wally_toml(root_dir, has_shared, has_server, &mut errors);
        validate_pesde_toml(root_dir, has_shared, has_server, &mut errors);
    }

    errors
}

fn validate_wally_toml(
    root_dir: &Path,
    has_shared: bool,
    has_server: bool,
    errors: &mut Vec<PackageDiagnostic>,
) {
    let rel = PathBuf::from(constants::WALLY_CONFIG_FILE);
    let path = root_dir.join(&rel);
    let Ok(raw) = fs::read_to_string(&path) else {
        return;
    };
    let table = match toml::from_str::<toml::Table>(&raw) {
        Ok(table) => table,
        Err(err) => {
            errors.push(PackageDiagnostic {
                code: constants::DIAG_PKG_MOUNT_MISMATCH,
                message: format!("failed to parse `{}`: {err}", constants::WALLY_CONFIG_FILE),
                file: Some(rel),
            });
            return;
        }
    };
    let Some(place) = table.get("place").and_then(toml::Value::as_table) else {
        return;
    };

    if has_shared
        && let Some(shared) = place.get("shared-packages").and_then(toml::Value::as_str)
        && shared != constants::PACKAGES_SHARED_DM_PATH
    {
        errors.push(PackageDiagnostic {
            code: constants::DIAG_PKG_MOUNT_MISMATCH,
            message: format!(
                "`[place].shared-packages` in `{}` is `{shared}`, but RoGrid mounts shared packages at `{}`",
                constants::WALLY_CONFIG_FILE,
                constants::PACKAGES_SHARED_DM_PATH
            ),
            file: Some(rel.clone()),
        });
    }

    if has_server
        && let Some(server) = place.get("server-packages").and_then(toml::Value::as_str)
        && server != constants::PACKAGES_SERVER_DM_PATH
    {
        errors.push(PackageDiagnostic {
            code: constants::DIAG_PKG_MOUNT_MISMATCH,
            message: format!(
                "`[place].server-packages` in `{}` is `{server}`, but RoGrid mounts server packages at `{}`",
                constants::WALLY_CONFIG_FILE,
                constants::PACKAGES_SERVER_DM_PATH
            ),
            file: Some(rel),
        });
    }
}

fn validate_pesde_toml(
    root_dir: &Path,
    has_shared: bool,
    has_server: bool,
    errors: &mut Vec<PackageDiagnostic>,
) {
    let rel = PathBuf::from(constants::PESDE_CONFIG_FILE);
    let path = root_dir.join(&rel);
    let Ok(raw) = fs::read_to_string(&path) else {
        return;
    };
    let table = match toml::from_str::<toml::Table>(&raw) {
        Ok(table) => table,
        Err(err) => {
            errors.push(PackageDiagnostic {
                code: constants::DIAG_PKG_MOUNT_MISMATCH,
                message: format!("failed to parse `{}`: {err}", constants::PESDE_CONFIG_FILE),
                file: Some(rel),
            });
            return;
        }
    };
    let Some(place) = table.get("place").and_then(toml::Value::as_table) else {
        return;
    };

    if has_shared
        && let Some(shared) = place.get("shared").and_then(toml::Value::as_str)
        && shared != constants::PACKAGES_SHARED_DM_PATH
    {
        errors.push(PackageDiagnostic {
            code: constants::DIAG_PKG_MOUNT_MISMATCH,
            message: format!(
                "`[place].shared` in `{}` is `{shared}`, but RoGrid mounts shared packages at `{}`",
                constants::PESDE_CONFIG_FILE,
                constants::PACKAGES_SHARED_DM_PATH
            ),
            file: Some(rel.clone()),
        });
    }

    if has_server
        && let Some(server) = place.get("server").and_then(toml::Value::as_str)
        && server != constants::PACKAGES_SERVER_DM_PATH
    {
        errors.push(PackageDiagnostic {
            code: constants::DIAG_PKG_MOUNT_MISMATCH,
            message: format!(
                "`[place].server` in `{}` is `{server}`, but RoGrid mounts server packages at `{}`",
                constants::PESDE_CONFIG_FILE,
                constants::PACKAGES_SERVER_DM_PATH
            ),
            file: Some(rel),
        });
    }
}
