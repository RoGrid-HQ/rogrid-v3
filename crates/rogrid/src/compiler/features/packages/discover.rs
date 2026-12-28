use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::ir::{Instance, PackageDiagnostic, PackagesIr};
use super::{graph, sourcemap};
use crate::compiler::ir::{ProjectIr, Realm, Scope, VirtualModule};
use crate::compiler::{layout, luau};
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

    ir.tree = Instance::new(constants::ROJO_DATA_MODEL_CLASS);
    let stubs = project
        .config
        .out_dir_path()
        .join(constants::STUBS_DIR_NAME);
    for (dir, alias, service) in [
        (
            &ir.shared_dir,
            constants::ALIAS_PKG,
            constants::SERVICE_REPLICATED_STORAGE,
        ),
        (
            &ir.server_dir,
            constants::ALIAS_SERVER_PKG,
            constants::SERVICE_SERVER_SCRIPT_SERVICE,
        ),
    ] {
        if let Some(dir) = dir {
            project
                .luaurc_aliases
                .insert(alias.into(), stubs.join(alias));
            sourcemap::mount(&mut ir.tree, &project.root_dir, dir, service);
        }
    }
    ir.tree.collect_modules(&mut Vec::new(), &mut ir.modules);
    register_modules(project, &mut ir, &stubs);
    graph::resolve(&project.root_dir, &mut ir.modules);

    // Non-public linkers still need mapped files. Sorted graph indices avoid
    // using unrepresentable instance names in editor paths.
    for (index, (path, module)) in ir.modules.iter_mut().enumerate() {
        if module.link.is_some() && module.stub.is_none() {
            let kind = if path[0] == constants::SERVICE_REPLICATED_STORAGE {
                constants::REALM_SHARED
            } else {
                constants::REALM_SERVER
            };
            module.stub = Some(
                stubs
                    .join(constants::PACKAGE_LINKERS_DIR)
                    .join(kind)
                    .join(format!("m{index}{}", constants::LUAU_DOT_EXTENSION)),
            );
        }
    }
    project.features.insert(ir);
}

/// Public aliases use the same service paths at runtime as before. Internal
/// forwarding modules have editor files only, never public virtual modules.
fn register_modules(project: &mut ProjectIr, ir: &mut PackagesIr, stubs: &Path) {
    let mut candidates = Vec::new();
    let mut spellings = BTreeMap::new();
    for (path, module) in &ir.modules {
        let [service, _, segments @ ..] = path.as_slice() else {
            continue;
        };
        if segments.is_empty()
            || !sourcemap::is_luau(&module.file)
            || !segments.iter().all(|s| is_public(s))
            || module
                .file
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| {
                    constants::FORBIDDEN_SCRIPT_SUFFIXES
                        .iter()
                        .any(|suffix| s.ends_with(suffix))
                })
        {
            continue;
        }
        // Sorted instance paths select the same spelling on every filesystem,
        // including when two differently cased ancestors have distinct children.
        let mut folded = PathBuf::from(service);
        if segments.iter().any(|name| {
            folded.push(name.to_lowercase());
            *spellings.entry(folded.clone()).or_insert(name) != name
        }) {
            continue;
        }
        let shared = service == constants::SERVICE_REPLICATED_STORAGE;
        let alias = if shared {
            constants::ALIAS_PKG
        } else {
            constants::ALIAS_SERVER_PKG
        };
        let key = stubs.join(alias).join(segments.iter().collect::<PathBuf>());
        candidates.push((path.clone(), key, alias));
    }

    let mut files = BTreeSet::new();
    let mut directories = BTreeSet::new();
    for (index, (path, key, alias)) in candidates.iter().enumerate() {
        // Descendants are adjacent in instance-path order.
        let next = candidates.get(index + 1).map(|(_, key, _)| key.as_path());
        let stub = layout::generated_module_file_path(key, next.as_slice());
        let folded = PathBuf::from(stub.to_string_lossy().to_lowercase());
        // A folder named e.g. Foo.luau can collide with a sibling Foo module.
        if directories.contains(&folded) || folded.ancestors().any(|p| files.contains(p)) {
            continue;
        }
        directories.extend(folded.ancestors().skip(1).map(Path::to_path_buf));
        files.insert(folded);
        ir.modules.get_mut(path).unwrap().stub = Some(stub);
        let service = &path[0];
        let segments = &path[2..];
        let allowed_realms = if service == constants::SERVICE_REPLICATED_STORAGE {
            vec![Realm::Server, Realm::Client, Realm::Shared]
        } else {
            vec![Realm::Server]
        };
        let specifier = format!("@{alias}/{}", segments.join("/"));
        let expr = luau::service_path_expr(service, &path[1..]);
        project.virtual_modules.insert(
            specifier.clone(),
            VirtualModule {
                specifier,
                scope: Scope::Root,
                allowed_realms,
                roblox_require: format!("require({expr})"),
                roblox_require_by_realm: BTreeMap::new(),
            },
        );
    }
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

// A project can supply arbitrary instance names. Only single safe path
// components may be used for public aliases and output paths.
fn is_public(name: &str) -> bool {
    if name.is_empty()
        || name.len() > constants::MAX_PACKAGE_STUB_SEGMENT_BYTES
        || name.starts_with(['_', '.'])
        || name.ends_with(['.', ' '])
        || name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        || name.chars().any(|c| c.is_ascii_control())
        || name.eq_ignore_ascii_case("init")
    {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    if constants::ROJO_SCRIPT_SUFFIXES
        .iter()
        .any(|suffix| lower.ends_with(suffix))
    {
        return false;
    }
    let device = lower.split('.').next().unwrap().trim_end();
    !matches!(device, "con" | "prn" | "aux" | "nul")
        && !matches!(
            device.as_bytes(),
            [b'c', b'o', b'm', b'1'..=b'9'] | [b'l', b'p', b't', b'1'..=b'9']
        )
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
